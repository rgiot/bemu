//! What the serial port of a card is wired to, on the host: nothing, its own TX, or a TCP socket.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};

/// What the serial port is wired to.
pub trait SerialLink: Send {
    /// A byte leaves the UART.
    fn send(&mut self, byte: u8);
    /// A byte arrives at the UART, if there is one.
    fn receive(&mut self) -> Option<u8>;
    /// What is sent comes back: a frame is received only once it has been sent.
    fn loops_back(&self) -> bool {
        false
    }
    /// Nothing is connected: a replay sends nothing and receives nothing either.
    fn unplugged(&self) -> bool {
        false
    }
}

/// The TX wired to the RX.
#[derive(Default)]
pub struct Loopback(VecDeque<u8>);

impl SerialLink for Loopback {
    fn send(&mut self, byte: u8) {
        self.0.push_back(byte);
    }

    fn receive(&mut self) -> Option<u8> {
        self.0.pop_front()
    }

    fn loops_back(&self) -> bool {
        true
    }
}

/// Nothing connected: what is sent is lost, nothing comes.
#[derive(Default)]
pub struct Unplugged;

impl SerialLink for Unplugged {
    fn send(&mut self, _byte: u8) {}

    fn receive(&mut self) -> Option<u8> {
        None
    }

    fn unplugged(&self) -> bool {
        true
    }
}

/// A TCP socket, as a null modem: `listen` waits for one client at a time (the last to connect
/// takes the place of the previous), `connect` joins a server. Threads read the socket.
pub struct TcpLink {
    writer: Arc<Mutex<Option<TcpStream>>>,
    incoming: Receiver<u8>,
    /// Where it listens, and the thread that does.
    listening: Option<(SocketAddr, std::thread::JoinHandle<()>)>,
    ended: Arc<AtomicBool>,
}

/// The address is free again for the next link, and the other end is told.
impl Drop for TcpLink {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        if let Some((mut address, thread)) = self.listening.take() {
            if address.ip().is_unspecified() {
                address.set_ip(Ipv4Addr::LOCALHOST.into());
            }
            // (the thread waits for a client: this one)
            if TcpStream::connect_timeout(&address, std::time::Duration::from_secs(1)).is_ok() {
                let _ = thread.join();
            }
        }
        if let Some(stream) = self.writer.lock().ok().and_then(|mut writer| writer.take()) {
            let _ = stream.shutdown(std::net::Shutdown::Both);
        }
    }
}

impl TcpLink {
    /// Serve `address` (`127.0.0.1:2323`, `:2323` for every interface).
    pub fn listen(address: &str) -> std::io::Result<Self> {
        let address = if address.starts_with(':') {
            format!("0.0.0.0{address}")
        } else {
            address.to_owned()
        };
        let listener = TcpListener::bind(address)?;
        let (sender, incoming) = channel();
        let writer: Arc<Mutex<Option<TcpStream>>> = Arc::default();
        let (accepting, ended) = (Arc::clone(&writer), Arc::new(AtomicBool::new(false)));
        let (address, over) = (listener.local_addr()?, Arc::clone(&ended));
        let thread = std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if over.load(Ordering::Acquire) {
                    return;
                }
                let _ = stream.set_nodelay(true);
                if let Ok(reader) = stream.try_clone() {
                    *accepting.lock().unwrap() = Some(stream);
                    Self::read_forever(reader, sender.clone());
                }
            }
        });
        Ok(Self { writer, incoming, listening: Some((address, thread)), ended })
    }

    /// Join the server at `address`.
    pub fn connect(address: impl ToSocketAddrs) -> std::io::Result<Self> {
        let stream = TcpStream::connect(address)?;
        stream.set_nodelay(true)?;
        let (sender, incoming) = channel();
        Self::read_forever(stream.try_clone()?, sender);
        Ok(Self {
            writer: Arc::new(Mutex::new(Some(stream))),
            incoming,
            listening: None,
            ended: Arc::default(),
        })
    }

    fn read_forever(mut stream: TcpStream, sender: Sender<u8>) {
        std::thread::spawn(move || {
            let mut buffer = [0u8; 256];
            while let Ok(count) = stream.read(&mut buffer) {
                if count == 0 {
                    break;
                }
                for byte in &buffer[..count] {
                    if sender.send(*byte).is_err() {
                        return;
                    }
                }
            }
        });
    }
}

impl SerialLink for TcpLink {
    fn send(&mut self, byte: u8) {
        let mut writer = self.writer.lock().unwrap();
        if let Some(stream) = writer.as_mut() {
            if stream.write_all(&[byte]).is_err() {
                *writer = None;
            }
        }
    }

    fn receive(&mut self) -> Option<u8> {
        self.incoming.try_recv().ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_is_free_once_its_link_is_gone() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
        let mut link = TcpLink::listen(&free).unwrap();
        let mut client = TcpStream::connect(&free).unwrap();
        client.write_all(b"a").unwrap();
        let came = (0..2_000).find_map(|_| link.receive().or_else(|| {
            std::thread::sleep(std::time::Duration::from_millis(1));
            None
        }));
        assert_eq!(came, Some(b'a'));
        drop(link);
        assert_eq!(client.read(&mut [0]).unwrap(), 0, "closed");
        drop(TcpLink::listen(&free).unwrap());
        TcpLink::listen(&free).unwrap();
    }
}

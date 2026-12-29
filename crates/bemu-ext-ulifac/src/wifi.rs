//! The ESP8266 WiFi module of the ULIfAC's port, on the host's network: the AT commands that the
//! card's |WF, |COM and |TER and its user guide use, as Espressif's AT program 1.x answers them.
//!
//! Nothing is joined: any access point is the host's network, whatever its name and its password.
//!
//! - `AT+CIPSTART` opens a TCP connection; `AT+CIPSEND=n` sends n bytes, and what comes is told by
//!   `+IPD,n:`; with `AT+CIPMODE=1`, `AT+CIPSEND` makes the port the connection itself, until
//!   `+++` comes alone.
//! - `AT+CIPMUX=1` numbers the connections (0 to 4), and `AT+CIPSERVER=1,port` takes those of
//!   others.
//!
//! Assumed: the module talks at whatever speed the card does; what `_DEF` commands keep in its
//! flash is not kept; UDP and SSL are not there.

use std::collections::VecDeque;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{channel, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use bemu_base::numbers;

const CONNECTIONS: usize = 5;
const TIMEOUT: Duration = Duration::from_secs(10);
/// The most a packet has, and what is read of a connection at once.
const PACKET: usize = 2048;
/// What waits for the CPC, from which a connection is not read (its sender waits).
const PLENTY: usize = 4 * PACKET;

#[derive(Default)]
struct Connection {
    stream: Option<TcpStream>,
    /// Opened by the other side.
    served: bool,
}

/// What the bytes the CPC sends are.
#[derive(Default)]
enum Input {
    /// A command, until its end of line.
    #[default]
    Command,
    /// The data of `AT+CIPSEND=`: the connection, and how many are left to come.
    Data(usize, usize),
    /// The connection's own: the frames since the last one.
    Transparent(u32),
}

/// The module.
pub struct Wifi {
    input: Input,
    line: Vec<u8>,
    answers: VecDeque<u8>,
    echo: bool,
    /// 1: a station, 2: an access point, 3: both.
    mode: u8,
    /// The access point it is said to have joined.
    joined: Option<String>,
    transparent: bool,
    numbered: bool,
    connections: [Connection; CONNECTIONS],
    /// It had a connection: the status 4 once it is closed, 2 before.
    had_connection: bool,
    connecting: Option<(usize, Receiver<std::io::Result<TcpStream>>)>,
    server: Option<TcpListener>,
}

impl Default for Wifi {
    fn default() -> Self {
        Self {
            input: Input::Command,
            line: Vec::new(),
            answers: VecDeque::new(),
            echo: true,
            mode: 1,
            joined: None,
            transparent: false,
            numbered: false,
            connections: Default::default(),
            had_connection: false,
            connecting: None,
            server: None,
        }
    }
}

/// The parameters of a command: numbers, and texts between quotes, separated by commas.
fn parameters(text: &str) -> Vec<String> {
    let (mut all, mut quoted, mut escaped) = (vec![String::new()], false, false);
    for c in text.chars() {
        match c {
            _ if escaped => {
                escaped = false;
                all.last_mut().unwrap().push(c);
            }
            '\\' if quoted => escaped = true,
            '"' => quoted = !quoted,
            ',' if !quoted => all.push(String::new()),
            _ => all.last_mut().unwrap().push(c),
        }
    }
    all
}

fn number(text: &str) -> Option<usize> {
    numbers::parse(text).map(|number| number as usize)
}

/// The address this computer has on its network. (Nothing is sent: the way out is looked for.)
fn own_address() -> String {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0");
    let address = socket.and_then(|socket| {
        socket.connect("192.0.2.1:9")?;
        socket.local_addr()
    });
    address.map_or_else(|_| "0.0.0.0".to_owned(), |address| address.ip().to_string())
}

impl Wifi {
    /// The connections open.
    pub fn connected(&self) -> usize {
        self.connections.iter().filter(|connection| connection.stream.is_some()).count()
    }

    /// The access point it is said to have joined.
    pub fn joined(&self) -> Option<&str> {
        self.joined.as_deref()
    }

    /// Whether the network has nothing to say, and is not listened to.
    pub fn rests(&self) -> bool {
        self.connected() == 0 && self.connecting.is_none() && self.server.is_none() && self.answers.is_empty()
    }

    /// What the CPC is to receive, `room` bytes at most.
    pub fn take(&mut self, room: usize) -> Vec<u8> {
        self.answers.drain(..room.min(self.answers.len())).collect()
    }

    fn say(&mut self, text: &str) {
        self.answers.extend(text.as_bytes());
    }

    /// A byte the CPC sends.
    pub fn send(&mut self, byte: u8) {
        match &mut self.input {
            Input::Command => {
                if self.echo {
                    self.answers.push_back(byte);
                }
                match byte {
                    b'\n' => {
                        let line = String::from_utf8_lossy(&std::mem::take(&mut self.line)).trim().to_owned();
                        self.command(&line);
                    }
                    b'\r' => {}
                    _ if self.line.len() < 256 => self.line.push(byte),
                    _ => {}
                }
            }
            Input::Data(connection, left) => {
                self.line.push(byte);
                *left -= 1;
                if *left == 0 {
                    let connection = *connection;
                    self.input = Input::Command;
                    let data = std::mem::take(&mut self.line);
                    self.say(&format!("\r\nRecv {} bytes\r\n", data.len()));
                    let sent = self.write(connection, &data);
                    self.say(if sent { "\r\nSEND OK\r\n" } else { "\r\nSEND FAIL\r\n" });
                }
            }
            Input::Transparent(silence) => {
                *silence = 0;
                self.line.push(byte);
                if self.line.len() >= PACKET {
                    self.packet();
                }
            }
        }
    }

    /// What is gathered goes to the connection, whole.
    fn packet(&mut self) {
        let data = std::mem::take(&mut self.line);
        if !data.is_empty() {
            self.write(0, &data);
        }
    }

    fn write(&mut self, connection: usize, data: &[u8]) -> bool {
        let Some(stream) = &mut self.connections[connection].stream else {
            return false;
        };
        // (a socket that is not blocking takes what it has the room for)
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let sent = stream.write_all(data).is_ok();
        let _ = stream.set_nonblocking(true);
        sent
    }

    /// A frame passes: what came from the network is told, and a packet of the transparent mode
    /// ends when none of its bytes came for that long.
    pub fn poll(&mut self) {
        if let Input::Transparent(silence) = &mut self.input {
            *silence += 1;
            if *silence > 1 && !self.line.is_empty() {
                if self.line == b"+++" {
                    self.line.clear();
                    self.input = Input::Command;
                } else {
                    self.packet();
                }
            }
        }
        self.network();
    }

    /// The network waited for, for as long as `at_most`, until the CPC has `count` bytes to read:
    /// where the card holds the Z80 for them.
    pub fn wait(&mut self, count: usize, at_most: Duration) {
        // (`+++` may be the end of it, which the next frame tells)
        if matches!(self.input, Input::Transparent(_)) && self.line != b"+++" {
            self.packet();
        }
        let end = Instant::now() + at_most;
        loop {
            self.network();
            if self.answers.len() >= count || Instant::now() >= end || self.connected() == 0 {
                return;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn network(&mut self) {
        if let Some((connection, receiver)) = &self.connecting {
            let connection = *connection;
            match receiver.try_recv() {
                Ok(Ok(stream)) => {
                    self.connecting = None;
                    self.opened(connection, stream, false);
                    self.say("\r\nOK\r\n");
                }
                Ok(Err(_)) | Err(TryRecvError::Disconnected) => {
                    self.connecting = None;
                    self.say("ERROR\r\n");
                    self.say_of(connection, "CLOSED");
                }
                Err(TryRecvError::Empty) => {}
            }
        }
        while let Some(Ok((stream, _))) = self.server.as_ref().map(TcpListener::accept) {
            match self.connections.iter().position(|connection| connection.stream.is_none()) {
                Some(connection) => self.opened(connection, stream, true),
                None => drop(stream),
            }
        }
        for number in 0..CONNECTIONS {
            if self.answers.len() < PLENTY {
                self.read(number);
            }
        }
    }

    fn read(&mut self, number: usize) {
        let Some(stream) = &mut self.connections[number].stream else {
            return;
        };
        let mut packet = [0; PACKET];
        match stream.read(&mut packet) {
            Ok(0) => self.closed(number),
            Ok(count) => {
                if !matches!(self.input, Input::Transparent(_)) {
                    let header = if self.numbered { format!("\r\n+IPD,{number},{count}:") } else { format!("\r\n+IPD,{count}:") };
                    self.say(&header);
                }
                self.answers.extend(&packet[..count]);
            }
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => {}
            Err(_) => self.closed(number),
        }
    }

    /// A line about a connection, which has its number where they have one.
    fn say_of(&mut self, connection: usize, what: &str) {
        let number = if self.numbered { format!("{connection},") } else { String::new() };
        self.say(&format!("{number}{what}\r\n"));
    }

    fn opened(&mut self, connection: usize, stream: TcpStream, served: bool) {
        let _ = stream.set_nodelay(true);
        let _ = stream.set_nonblocking(true);
        self.connections[connection] = Connection { stream: Some(stream), served };
        self.had_connection = true;
        self.say_of(connection, "CONNECT");
    }

    fn closed(&mut self, connection: usize) {
        self.connections[connection] = Connection::default();
        // (the real module tries again for ever in transparent mode, and says nothing)
        if !matches!(self.input, Input::Transparent(_)) {
            self.say_of(connection, "CLOSED");
        }
    }

    fn done(&mut self, done: bool) {
        self.say(if done { "\r\nOK\r\n" } else { "\r\nERROR\r\n" });
    }

    fn command(&mut self, line: &str) {
        if line.is_empty() {
            return;
        }
        if self.connecting.is_some() {
            self.say("busy p...\r\n");
            return;
        }
        // (looked for in what came: the card sent other bytes at the start of the CPC)
        let Some(rest) = line.to_ascii_uppercase().find("AT").map(|at| &line[at + 2..]) else {
            return self.done(false);
        };
        let at = rest.find(['=', '?']).unwrap_or(rest.len());
        let (name, rest) = rest.split_at(at);
        // (how long it is kept changes nothing here)
        let name = name.to_ascii_uppercase();
        let name = name.trim_end_matches("_CUR").trim_end_matches("_DEF");
        let (asks, with) = (rest.starts_with('?'), parameters(rest.strip_prefix('=').unwrap_or("")));
        let first = number(&with[0]);
        let set = rest.starts_with('=');
        match name {
            "" => self.done(true),
            "E0" | "E1" => {
                self.echo = name == "E1";
                self.done(true);
            }
            "+RST" | "+RESTORE" => {
                *self = Self::default();
                self.done(true);
                self.say("\r\nready\r\n");
            }
            "+GMR" => {
                self.say("AT version:1.7.0.0(bemu)\r\nSDK version:3.0.0(bemu)\r\n");
                self.done(true);
            }
            "+CWMODE" if asks => {
                self.say(&format!("+CWMODE:{}\r\n", self.mode));
                self.done(true);
            }
            "+CWMODE" => {
                let mode = first.filter(|mode| (1..=3).contains(mode));
                self.mode = mode.map_or(self.mode, |mode| mode as u8);
                self.done(mode.is_some());
            }
            "+CWJAP" if asks => {
                let said = match &self.joined {
                    Some(name) => format!("+CWJAP:\"{name}\",\"02:00:00:00:00:01\",1,-50\r\n"),
                    None => "No AP\r\n".to_owned(),
                };
                self.say(&said);
                self.done(true);
            }
            "+CWJAP" if set && !with[0].is_empty() => {
                self.joined = Some(with[0].clone());
                self.say("WIFI CONNECTED\r\nWIFI GOT IP\r\n");
                self.done(true);
            }
            "+CWQAP" => {
                self.joined = None;
                self.connections = Default::default();
                self.done(true);
                self.say("WIFI DISCONNECT\r\n");
            }
            "+CWLAP" => {
                self.say("+CWLAP:(3,\"The computer's network\",-50,\"02:00:00:00:00:01\",1)\r\n");
                self.done(true);
            }
            "+CIFSR" => {
                let address = if self.joined.is_some() { own_address() } else { "0.0.0.0".to_owned() };
                self.say(&format!("+CIFSR:STAIP,\"{address}\"\r\n+CIFSR:STAMAC,\"02:00:00:00:00:02\"\r\n"));
                self.done(true);
            }
            "+CIPSTATUS" => self.status(),
            "+CIPMUX" | "+CIPMODE" if asks => {
                let is = if name == "+CIPMUX" { self.numbered } else { self.transparent };
                self.say(&format!("{name}:{}\r\n", u8::from(is)));
                self.done(true);
            }
            // (numbered connections and the transparent mode do not go together, nor change with one open)
            "+CIPMUX" => {
                let set = first.is_some_and(|on| on < 2) && self.connected() == 0 && self.server.is_none() && !(self.transparent && first == Some(1));
                if set {
                    self.numbered = first == Some(1);
                }
                self.done(set);
            }
            "+CIPMODE" => {
                let set = first.is_some_and(|on| on < 2) && !(self.numbered && first == Some(1));
                if set {
                    self.transparent = first == Some(1);
                }
                self.done(set);
            }
            "+CIPSTART" if set => self.start(with),
            "+CIPSEND" => self.start_sending(set, &with),
            "+CIPCLOSE" => {
                let wanted = if self.numbered { first } else { Some(0) };
                // (5: all of them)
                let all = self.numbered && wanted == Some(CONNECTIONS);
                let open: Vec<usize> = (0..CONNECTIONS)
                    .filter(|&number| (all || wanted == Some(number)) && self.connections[number].stream.is_some())
                    .collect();
                open.iter().for_each(|&number| self.closed(number));
                self.done(all || !open.is_empty());
            }
            "+CIPSERVER" => self.serve(first, with.get(1)),
            // taken, and of no effect here
            "+CIPSTO" | "+UART" | "+CWSAP" | "+CWDHCP" | "+CWAUTOCONN" | "+SLEEP" | "+CIPDINFO" => self.done(true),
            _ => self.done(false),
        }
    }

    fn status(&mut self) {
        let open: Vec<usize> = (0..CONNECTIONS).filter(|&number| self.connections[number].stream.is_some()).collect();
        let status = match (&self.joined, open.is_empty()) {
            (None, _) => 5,
            (_, false) => 3,
            (_, true) if self.had_connection => 4,
            _ => 2,
        };
        self.say(&format!("STATUS:{status}\r\n"));
        for number in open {
            let Connection { stream: Some(stream), served } = &self.connections[number] else { continue };
            let (peer, own) = (stream.peer_addr().ok(), stream.local_addr().map_or(0, |address| address.port()));
            let (ip, port) = peer.map_or_else(Default::default, |peer| (peer.ip().to_string(), peer.port()));
            let line = format!("+CIPSTATUS:{number},\"TCP\",\"{ip}\",{port},{own},{}\r\n", u8::from(*served));
            self.say(&line);
        }
        self.done(true);
    }

    fn start(&mut self, mut with: Vec<String>) {
        let connection = if self.numbered { number(&with.remove(0)) } else { Some(0) };
        let port = with.get(2).and_then(|port| number(port)).and_then(|port| u16::try_from(port).ok());
        let (Some(connection), Some(port)) = (connection.filter(|&number| number < CONNECTIONS), port) else {
            return self.done(false);
        };
        if self.joined.is_none() {
            self.say("no ip\r\n");
            return self.done(false);
        }
        if self.connections[connection].stream.is_some() {
            self.say("ALREADY CONNECTED\r\n");
            return self.done(false);
        }
        if !with[0].eq_ignore_ascii_case("TCP") {
            return self.done(false);
        }
        let (sender, receiver) = channel();
        let host = with.swap_remove(1);
        std::thread::spawn(move || {
            let addresses = (host.as_str(), port).to_socket_addrs().map(Iterator::collect::<Vec<_>>);
            let opened = addresses.and_then(|addresses| {
                let mut last = std::io::Error::new(ErrorKind::NotFound, "no address");
                for address in addresses {
                    match TcpStream::connect_timeout(&address, TIMEOUT) {
                        Ok(stream) => return Ok(stream),
                        Err(error) => last = error,
                    }
                }
                Err(last)
            });
            let _ = sender.send(opened);
        });
        self.connecting = Some((connection, receiver));
    }

    fn start_sending(&mut self, set: bool, with: &[String]) {
        if !set {
            // the connection itself
            let ready = self.transparent && self.connections[0].stream.is_some();
            self.done(ready);
            if ready {
                self.say("\r\n>");
                self.input = Input::Transparent(0);
            }
            return;
        }
        let (connection, count) = match with {
            [connection, count] if self.numbered => (number(connection), number(count)),
            [count] if !self.numbered => (Some(0), number(count)),
            _ => (None, None),
        };
        match (connection, count) {
            (Some(connection), Some(count @ 1..=PACKET)) if self.connections.get(connection).is_some_and(|is| is.stream.is_some()) => {
                self.done(true);
                self.say("> ");
                self.input = Input::Data(connection, count);
            }
            (Some(_), Some(1..=PACKET)) => self.say("link is not valid\r\n\r\nERROR\r\n"),
            _ => self.done(false),
        }
    }

    fn serve(&mut self, on: Option<usize>, port: Option<&String>) {
        match on {
            Some(0) => {
                self.server = None;
                self.done(true);
            }
            Some(1) if self.numbered && self.server.is_none() => {
                let port = port.map_or(Some(333), |port| number(port)).and_then(|port| u16::try_from(port).ok());
                let server = port.and_then(|port| {
                    let server = TcpListener::bind(("0.0.0.0", port)).ok()?;
                    server.set_nonblocking(true).ok()?;
                    Some(server)
                });
                self.done(server.is_some());
                self.server = server;
            }
            Some(1) if self.numbered => {
                self.say("no change\r\n");
                self.done(true);
            }
            _ => self.done(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What it says to a line, once it has said `until`.
    fn said(wifi: &mut Wifi, line: &str, until: &str) -> String {
        line.bytes().chain(*b"\r\n").for_each(|byte| wifi.send(byte));
        heard(wifi, until)
    }

    fn heard(wifi: &mut Wifi, until: &str) -> String {
        let mut text = String::new();
        for _ in 0..5_000 {
            wifi.poll();
            text += &String::from_utf8_lossy(&wifi.take(usize::MAX));
            if text.contains(until) {
                return text;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        panic!("{until:?} not in {text:?}");
    }

    /// The commands of the card's |WF, in its order, then a program at the other end.
    #[test]
    fn it_connects_as_the_cards_wf_asks_and_becomes_the_connection() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let mut wifi = Wifi::default();
        // (what the card's ROM asks the USB chip when the CPC starts comes first)
        assert_eq!(said(&mut wifi, "W\x06\x01ATE0", "OK"), "W\x06\x01ATE0\r\n\r\nOK\r\n");
        assert_eq!(said(&mut wifi, "AT+UART_DEF=921600,8,1,0,0", "OK"), "\r\nOK\r\n");
        said(&mut wifi, "AT+CWMODE=1", "OK");
        said(&mut wifi, "at+cwjap=\"CAT\",\"\"", "OK");
        assert_eq!(wifi.joined(), Some("CAT"));
        said(&mut wifi, "AT+CWQAP", "WIFI DISCONNECT");
        // (the program reads the digit after seven characters)
        assert!(said(&mut wifi, "AT+CIPSTATUS", "OK").starts_with("STATUS:5"));
        assert!(said(&mut wifi, "AT+CIPSTART=\"TCP\",\"127.0.0.1\",80", "ERROR").contains("no ip"));
        assert!(said(&mut wifi, "AT+CWJAP_DEF=\"home\",\"secret\"", "OK").contains("WIFI GOT IP"));
        assert!(said(&mut wifi, "AT+CIPSTATUS", "OK").starts_with("STATUS:2"));
        said(&mut wifi, &format!("AT+CIPSTART=\"TCP\",\"127.0.0.1\",{port}"), "CONNECT\r\n\r\nOK");
        assert!(said(&mut wifi, "AT+CIPSTATUS", "OK").starts_with("STATUS:3"));
        said(&mut wifi, "AT+CIPMODE=1", "OK");
        said(&mut wifi, "AT+CIPSEND", ">");
        let (mut peer, _) = server.accept().unwrap();
        b"+++a".iter().for_each(|&byte| wifi.send(byte));
        (0..3).for_each(|_| wifi.poll());
        let mut came = [0; 4];
        peer.read_exact(&mut came).unwrap();
        assert_eq!(&came, b"+++a", "not alone: data");
        peer.write_all(b"hello").unwrap();
        wifi.wait(5, Duration::from_secs(5));
        assert_eq!(wifi.take(9), b"hello");
        b"+++".iter().for_each(|&byte| wifi.send(byte));
        wifi.wait(1, Duration::from_millis(5));
        (0..3).for_each(|_| wifi.poll());
        // back to the commands, the connection open
        said(&mut wifi, "AT+CIPSEND=2", "> ");
        b"ok".iter().for_each(|&byte| wifi.send(byte));
        heard(&mut wifi, "SEND OK");
        peer.read_exact(&mut came[..2]).unwrap();
        assert_eq!(&came[..2], b"ok");
        peer.write_all(b"abc").unwrap();
        heard(&mut wifi, "\r\n+IPD,3:abc");
        drop(peer);
        heard(&mut wifi, "CLOSED");
        assert!(said(&mut wifi, "AT+CIPSTATUS", "OK").starts_with("STATUS:4"));
        assert!(said(&mut wifi, "AT+NOTHING", "ERROR").contains("ERROR"));
    }

    #[test]
    fn it_serves_and_numbers_its_connections() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut wifi = Wifi::default();
        said(&mut wifi, &format!("AT+CIPSERVER=1,{free}"), "ERROR");
        said(&mut wifi, "AT+CIPMUX=1", "OK");
        said(&mut wifi, &format!("AT+CIPSERVER=1,{free}"), "OK");
        let mut client = TcpStream::connect(("127.0.0.1", free)).unwrap();
        heard(&mut wifi, "0,CONNECT");
        client.write_all(b"hi").unwrap();
        heard(&mut wifi, "+IPD,0,2:hi");
        said(&mut wifi, "AT+CIPSEND=0,3", "> ");
        b"yes".iter().for_each(|&byte| wifi.send(byte));
        heard(&mut wifi, "SEND OK");
        let mut came = [0; 3];
        client.read_exact(&mut came).unwrap();
        assert_eq!(&came, b"yes");
        said(&mut wifi, "AT+CIPCLOSE=0", "0,CLOSED\r\n\r\nOK");
    }
}

//! How bemus find each other: on a local network a bemu that waits answers those that look for
//! one; on the Internet the router is asked to let them in ([`Door`]).

use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::io::ErrorKind;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use igd_next::{AddPortError, Gateway, PortMappingProtocol, SearchOptions};

use crate::PORT;

/// What a bemu that looks for one says to all the computers of its network, and what one that
/// waits answers: its number, its port, its code.
const ASKS: &[u8] = b"bemu link: who waits?";
const ANSWERS: &[u8] = b"bemu link: here ";
/// Said by one that begins to wait, to know whether the system lets it speak: nobody answers.
const TRIES: &[u8] = b"bemu link: hello";
/// The letters of a code: none that looks like another.
const LETTERS: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";
const CODE_LETTERS: usize = 6;
/// The wait for a bemu to answer a connection.
const CONNECTS_WITHIN: Duration = Duration::from_secs(10);

/// A number nobody can guess (the seeds of the standard library's maps, from the system).
fn random() -> u64 {
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

/// What only those who were told the address know: a port open to the Internet is tried by
/// strangers.
pub fn new_code() -> String {
    let random = random();
    (0..CODE_LETTERS)
        .map(|nth| char::from(LETTERS[(random >> (nth * 5) & 31) as usize]))
        .collect()
}

/// Where a bemu waits, as it is told to another player and typed there: `192.168.1.20`,
/// `name:port`, `1.2.3.4/k7m2qx`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    /// (with its port)
    pub at: String,
    pub code: String,
}

/// Why nothing was sent to a computer of this network, and what to do about it.
fn not_sent(why: &std::io::Error) -> String {
    // (macOS gives no other sign of it, and counts a program started from an application as it)
    let hint = if cfg!(target_os = "macos") && why.kind() == ErrorKind::HostUnreachable {
        ". macOS may keep bemu from the local network: in System Settings > Privacy & Security > Local Network, allow bemu or the application it was started from (Visual Studio Code...), then start both again"
    } else {
        ""
    };
    format!("{why}{hint}")
}

impl Address {
    pub fn new(ip: IpAddr, port: u16, code: &str) -> Self {
        Self {
            at: SocketAddr::new(ip, port).to_string(),
            code: code.to_owned(),
        }
    }

    /// This computer's, on its network.
    pub fn here(port: u16, code: &str) -> Self {
        Self::new(my_ip().unwrap_or(Ipv4Addr::LOCALHOST.into()), port, code)
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim();
        let (at, code) = text.split_once('/').unwrap_or((text, ""));
        if at.is_empty() || text.chars().any(char::is_whitespace) {
            return Err("the address of the other bemu: 192.168.1.20, or name:port".to_owned());
        }
        let has_port = match at.rsplit_once(':') {
            // (an IPv6 address: its colons are not a port's, unless it is in brackets)
            Some((host, port)) => {
                (!host.contains(':') || host.ends_with(']')) && port.parse::<u16>().is_ok()
            }
            None => false,
        };
        let at = if has_port {
            at.to_owned()
        } else if at.contains(':') && !at.starts_with('[') {
            format!("[{at}]:{PORT}")
        } else {
            format!("{at}:{PORT}")
        };
        Ok(Self {
            at,
            code: code.to_ascii_lowercase(),
        })
    }

    pub fn connect(&self) -> Result<TcpStream, String> {
        let mut why = "no such computer".to_owned();
        for address in self.at.to_socket_addrs().map_err(|e| e.to_string())? {
            match TcpStream::connect_timeout(&address, CONNECTS_WITHIN) {
                Ok(stream) => return Ok(stream),
                Err(e) => why = not_sent(&e),
            }
        }
        Err(why)
    }
}

/// As short as another player can type it.
impl std::fmt::Display for Address {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(
            self.at
                .strip_suffix(&format!(":{PORT}"))
                .unwrap_or(&self.at),
        )?;
        if !self.code.is_empty() {
            write!(f, "/{}", self.code)?;
        }
        Ok(())
    }
}

/// This computer's address on its network. (Nothing is sent: the system only chooses the way it
/// would take to an address, here one kept for documentation.)
fn my_ip() -> Option<IpAddr> {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).ok()?;
    socket.connect((Ipv4Addr::new(192, 0, 2, 1), 9)).ok()?;
    socket
        .local_addr()
        .ok()
        .map(|address| address.ip())
        .filter(|ip| !ip.is_unspecified())
}

/// Answers the bemus of the local network that look for one that waits.
pub struct Beacon {
    socket: UdpSocket,
    answer: Vec<u8>,
}

impl Beacon {
    /// An error: another program has the port they ask on. (They still can be given the address.)
    pub fn new(asked_on: u16, port: u16, code: &str) -> Result<Self, String> {
        let open = || {
            let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, asked_on))?;
            socket.set_nonblocking(true)?;
            socket.set_broadcast(true)?;
            Ok(socket)
        };
        let socket = open().map_err(|e: std::io::Error| format!("UDP port {asked_on}: {e}"))?;
        let answer = [ANSWERS, format!("{:x} {port} {code}", random()).as_bytes()].concat();
        Ok(Self { socket, answer })
    }

    /// Whether the system lets this bemu speak to the others of its network: known before one
    /// asks, whose question may be all that comes.
    pub fn try_network(&self) -> Result<(), String> {
        let sent = self.socket.send_to(TRIES, (Ipv4Addr::BROADCAST, PORT));
        sent.map(drop).map_err(|e| not_sent(&e))
    }

    #[cfg(test)]
    pub fn port(&self) -> u16 {
        self.socket.local_addr().unwrap().port()
    }

    /// Answers those that asked since the last time: whether the last answer left (`None`: nobody
    /// asked).
    pub fn answer(&self) -> Option<Result<(), String>> {
        let mut asked = [0; 64];
        let mut answered = None;
        // (a few at a time: the frame goes on)
        for _ in 0..8 {
            match self.socket.recv_from(&mut asked) {
                Ok((len, from)) if asked[..len] == *ASKS => {
                    let sent = self.socket.send_to(&self.answer, from);
                    answered = Some(sent.map(drop).map_err(|e| not_sent(&e)));
                }
                // (nobody, or an error the system has of an answer sent before)
                Ok(_) => {}
                Err(_) => break,
            }
        }
        answered
    }
}

/// The bemu that waits on this local network, or on this computer: asked for on the port
/// `asked_on`.
pub fn look_for_one(asked_on: u16) -> Result<Address, String> {
    /// The network may lose a question; and one that waits answers between two frames.
    const ASKED_EVERY: Duration = Duration::from_millis(400);
    const LOOKED_FOR: Duration = Duration::from_secs(5);
    /// Whether another one answers too.
    const OTHERS_WITHIN: Duration = Duration::from_millis(600);
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|e| e.to_string())?;
    socket.set_broadcast(true).map_err(|e| e.to_string())?;
    let mut until = Instant::now() + LOOKED_FOR;
    let mut ask_at = Instant::now();
    // by its number: this computer's answers by two ways
    let mut found: BTreeMap<String, Address> = BTreeMap::new();
    let mut unsent = None;
    while Instant::now() < until {
        if Instant::now() >= ask_at {
            ask_at += ASKED_EVERY;
            unsent = socket.send_to(ASKS, (Ipv4Addr::BROADCAST, asked_on)).err();
            // (without a network, this computer is still there)
            let _ = socket.send_to(ASKS, (Ipv4Addr::LOCALHOST, asked_on));
        }
        let left = ask_at
            .min(until)
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        socket
            .set_read_timeout(Some(left))
            .map_err(|e| e.to_string())?;
        let mut answer = [0; 128];
        let Ok((len, from)) = socket.recv_from(&mut answer) else {
            continue;
        };
        if let Some((number, address)) = read_answer(&answer[..len], from.ip()) {
            if found.is_empty() {
                until = until.min(Instant::now() + OTHERS_WITHIN);
            }
            found.entry(number).or_insert(address);
        }
    }
    let mut found = found.into_values();
    match (found.next(), found.next()) {
        (Some(one), None) => Ok(one),
        (Some(one), Some(two)) => Err(format!(
            "several bemus wait ({one}, {two}...): give the address of one"
        )),
        (None, _) => Err(match unsent {
            Some(why) => format!("this network cannot be asked who waits: {}", not_sent(&why)),
            None => "no bemu found waiting on this network: give the address the other one shows"
                .to_owned(),
        }),
    }
}

/// The number and the address of the bemu that answered from `ip`.
fn read_answer(answer: &[u8], ip: IpAddr) -> Option<(String, Address)> {
    let answer = std::str::from_utf8(answer.strip_prefix(ANSWERS)?).ok()?;
    let mut words = answer.split(' ');
    let (number, port, code) = (words.next()?, words.next()?.parse().ok()?, words.next()?);
    let is_code = code.bytes().all(|letter| LETTERS.contains(&letter));
    is_code.then(|| (number.to_owned(), Address::new(ip, port, code)))
}

/// The router lets the bemus of the Internet in, as long as this is kept.
pub struct Door {
    /// The address of this bemu on the Internet, or why it has none: said once.
    news: Receiver<Result<IpAddr, String>>,
    /// (dropped: the door closes)
    keep: Option<Sender<()>>,
    closed: Receiver<()>,
}

impl Door {
    /// Asks the router found by `search` to send the TCP port `port` to this computer.
    pub fn open(port: u16, search: SearchOptions) -> Self {
        let (tell, news) = channel();
        let (keep, kept) = channel::<()>();
        let (closes, closed) = channel();
        std::thread::spawn(move || {
            keep_open(port, search, &tell, &kept);
            let _ = closes.send(());
        });
        Self {
            news,
            keep: Some(keep),
            closed,
        }
    }

    pub fn news(&self) -> Option<Result<IpAddr, String>> {
        self.news.try_recv().ok()
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        // (bemu may be ending: the router is given the time to close the port)
        self.keep = None;
        let _ = self.closed.recv_timeout(Duration::from_secs(2));
    }
}

/// How long the router keeps the port open by itself, in seconds: bemu ended by force, it
/// closes (but on a router that only knows ports open for ever).
const LEASE: u32 = 3600;

fn keep_open(
    port: u16,
    search: SearchOptions,
    tell: &Sender<Result<IpAddr, String>>,
    kept: &Receiver<()>,
) {
    let is_kept = |wait: Duration| kept.recv_timeout(wait) == Err(RecvTimeoutError::Timeout);
    let refused = |why: String| {
        let _ = tell.send(Err(format!(
            "{why}. Open the TCP port {port} to this computer in the router's settings, or have both computers on the same VPN"
        )));
    };
    let router = match igd_next::search_gateway(search) {
        Ok(router) => router,
        Err(e) => return refused(format!("no router answers (its UPnP may be off): {e}")),
    };
    // (left while the router was looked for)
    if !is_kept(Duration::ZERO) {
        return;
    }
    let Some(me) = my_ip() else {
        return refused("this computer has no network".to_owned());
    };
    let me = SocketAddr::new(me, port);
    let ip = match router.get_external_ip() {
        Ok(ip) if is_public(ip) => ip,
        // (nothing sent to that address comes to this router)
        Ok(ip) => {
            return refused(format!(
            "the router is not on the Internet itself: its address, {ip}, is of another network"
        ))
        }
        Err(e) => return refused(format!("the router does not tell its address: {e}")),
    };
    if let Err(e) = open(&router, me) {
        return refused(format!("the router does not open the port: {e}"));
    }
    let _ = tell.send(Ok(ip));
    while is_kept(Duration::from_secs(u64::from(LEASE) / 2)) {
        // (one that does not answer now may at the next time)
        let _ = open(&router, me);
    }
    let _ = router.remove_port(PortMappingProtocol::TCP, port);
}

fn open(router: &Gateway, me: SocketAddr) -> Result<(), AddPortError> {
    let open = |lease| router.add_port(PortMappingProtocol::TCP, me.port(), me, lease, "bemu");
    match open(LEASE) {
        Err(AddPortError::OnlyPermanentLeasesSupported) => open(0),
        opened => opened,
    }
}

/// An address of the Internet: not one of a network inside another, nor one a provider shares
/// between its customers.
fn is_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => {
            let [a, b, ..] = ip.octets();
            let shared = a == 100 && (64..128).contains(&b);
            !(shared
                || ip.is_private()
                || ip.is_loopback()
                || ip.is_link_local()
                || ip.is_unspecified())
        }
        IpAddr::V6(ip) => !(ip.is_loopback() || ip.is_unspecified()),
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    #[test]
    fn addresses() {
        let at = |text: &str| {
            Address::parse(text)
                .map(|address| (address.at, address.code))
                .ok()
        };
        let is = |at: &str, code: &str| Some((at.to_owned(), code.to_owned()));
        assert_eq!(at("192.168.1.20"), is("192.168.1.20:6128", ""));
        assert_eq!(at(" cpc.local:7000 "), is("cpc.local:7000", ""));
        assert_eq!(at("::1"), is("[::1]:6128", ""));
        assert_eq!(at("[::1]:7000"), is("[::1]:7000", ""));
        assert_eq!(at("1.2.3.4/K7M2QX"), is("1.2.3.4:6128", "k7m2qx"));
        assert_eq!(at(""), None);
        assert_eq!(at("two words"), None);
        // what is told is what is typed
        for text in ["192.168.1.20", "1.2.3.4:7000/k7m2qx", "1.2.3.4/k7m2qx"] {
            assert_eq!(Address::parse(text).unwrap().to_string(), text);
        }
        assert!(
            !is_public("100.70.1.2".parse().unwrap()) && !is_public("192.168.1.1".parse().unwrap())
        );
        assert!(is_public("81.2.3.4".parse().unwrap()));
        assert_ne!(new_code(), new_code());
        assert_eq!(new_code().len(), CODE_LETTERS);
    }

    /// One that waits on this computer is found, once though it answers by two ways; what is not
    /// a bemu's answer is none.
    #[test]
    fn a_bemu_that_waits_is_found() {
        let beacon = Beacon::new(0, 7000, "k7m2qx").unwrap();
        let port = beacon.port();
        let looks = std::thread::spawn(move || look_for_one(port));
        while !looks.is_finished() {
            assert_ne!(beacon.answer().map(|sent| sent.is_ok()), Some(false));
            std::thread::sleep(Duration::from_millis(5));
        }
        let found = looks.join().unwrap().unwrap();
        assert!(found.at.ends_with(":7000"), "{found}");
        assert_eq!(found.code, "k7m2qx");
        assert_eq!(read_answer(b"hello", Ipv4Addr::LOCALHOST.into()), None);
        assert_eq!(
            read_answer(b"bemu link: here 1 70000 abc", Ipv4Addr::LOCALHOST.into()),
            None
        );
    }

    /// What the system refuses to send is said, with what to do on the Mac; and so is a port that
    /// another program has.
    #[test]
    fn what_keeps_them_apart_is_said() {
        let refused = not_sent(&ErrorKind::HostUnreachable.into());
        assert_eq!(
            refused.contains("Privacy & Security > Local Network"),
            cfg!(target_os = "macos"),
            "{refused}"
        );
        assert!(!not_sent(&ErrorKind::ConnectionRefused.into()).contains("macOS"));
        let first = Beacon::new(0, 7000, "").unwrap();
        let second = Beacon::new(first.port(), 7000, "").err().unwrap();
        assert!(second.contains(&first.port().to_string()), "{second}");
    }

    /// A router that is not one: it says `external` is its address, and the thread ends with the
    /// actions it was asked once it was asked to close the port, or to tell an address of no use.
    fn router(external: &'static str) -> (SocketAddr, std::thread::JoinHandle<Vec<String>>) {
        let asked = UdpSocket::bind("127.0.0.1:0").unwrap();
        let at = asked.local_addr().unwrap();
        let web = TcpListener::bind("127.0.0.1:0").unwrap();
        let page = web.local_addr().unwrap();
        let serves = std::thread::spawn(move || {
            let mut question = [0; 1500];
            let (_, from) = asked.recv_from(&mut question).unwrap();
            let answer = format!(
                "HTTP/1.1 200 OK\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\nLOCATION: http://{page}/root.xml\r\n\r\n"
            );
            asked.send_to(answer.as_bytes(), from).unwrap();
            let mut actions = Vec::new();
            loop {
                let (mut stream, _) = web.accept().unwrap();
                let request = read_request(&mut stream);
                let (path, _) = request.split_once(" HTTP").unwrap();
                let body = match path {
                    "GET /root.xml" => ROOT.to_owned(),
                    "GET /schema.xml" => schema(),
                    _ => {
                        let action = ACTIONS
                            .iter()
                            .find(|(name, _)| request.contains(&format!("#{name}\"")))
                            .unwrap()
                            .0;
                        actions.push(action.to_owned());
                        let more = match action {
                            "GetExternalIPAddress" => {
                                format!("<NewExternalIPAddress>{external}</NewExternalIPAddress>")
                            }
                            _ => String::new(),
                        };
                        format!(
                            "<?xml version=\"1.0\"?><s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body>\
                             <u:{action}Response xmlns:u=\"urn:schemas-upnp-org:service:WANIPConnection:1\">{more}</u:{action}Response>\
                             </s:Body></s:Envelope>"
                        )
                    }
                };
                write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                let last = actions.last().map(String::as_str);
                if last == Some("DeletePortMapping")
                    || last.is_some() && !is_public(external.parse().unwrap())
                {
                    return actions;
                }
            }
        });
        (at, serves)
    }

    const ACTIONS: [(&str, &[&str]); 3] = [
        ("GetExternalIPAddress", &[]),
        (
            "AddPortMapping",
            &[
                "NewRemoteHost",
                "NewExternalPort",
                "NewProtocol",
                "NewInternalPort",
                "NewInternalClient",
                "NewEnabled",
                "NewPortMappingDescription",
                "NewLeaseDuration",
            ],
        ),
        (
            "DeletePortMapping",
            &["NewRemoteHost", "NewExternalPort", "NewProtocol"],
        ),
    ];

    const ROOT: &str = "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device>\
        <deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType><serviceList><service>\
        <serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/control</controlURL>\
        <SCPDURL>/schema.xml</SCPDURL></service></serviceList></device></root>";

    fn schema() -> String {
        let action = |(name, arguments): &(&str, &[&str])| {
            let argument = |name: &&str| {
                format!("<argument><name>{name}</name><direction>in</direction></argument>")
            };
            let arguments: String = arguments.iter().map(argument).collect();
            format!("<action><name>{name}</name><argumentList>{arguments}</argumentList></action>")
        };
        let actions: String = ACTIONS.iter().map(action).collect();
        format!("<?xml version=\"1.0\"?><scpd xmlns=\"urn:schemas-upnp-org:service-1-0\"><actionList>{actions}</actionList></scpd>")
    }

    fn read_request(stream: &mut TcpStream) -> String {
        let (mut request, mut byte) = (Vec::new(), [0]);
        while !request.ends_with(b"\r\n\r\n") {
            stream.read_exact(&mut byte).unwrap();
            request.push(byte[0]);
        }
        let head = String::from_utf8(request).unwrap();
        let length = head.lines().find_map(|line| {
            line.to_ascii_lowercase()
                .strip_prefix("content-length:")?
                .trim()
                .parse()
                .ok()
        });
        let mut body = vec![0; length.unwrap_or(0)];
        stream.read_exact(&mut body).unwrap();
        head + &String::from_utf8(body).unwrap()
    }

    fn door(router: SocketAddr) -> (Door, Result<IpAddr, String>) {
        let mut search = SearchOptions::default();
        search.broadcast_address = router;
        // (a router on this computer is not believed otherwise)
        search.allowed_gateway_ips.push(router.ip());
        let door = Door::open(7000, search);
        let news = door.news.recv_timeout(Duration::from_secs(20)).unwrap();
        (door, news)
    }

    /// The router opens the port, and closes it when the session ends.
    #[test]
    fn a_door_is_opened_then_closed() {
        let (at, router) = router("81.2.3.4");
        let (door, news) = door(at);
        assert_eq!(news, Ok("81.2.3.4".parse().unwrap()));
        drop(door);
        assert_eq!(
            router.join().unwrap(),
            [
                "GetExternalIPAddress",
                "AddPortMapping",
                "DeletePortMapping"
            ]
        );
    }

    /// A router behind another one: nobody would come, the port is not opened.
    #[test]
    fn a_router_that_is_not_on_the_internet_is_said() {
        let (at, router) = router("100.70.1.2");
        let (_door, news) = door(at);
        assert!(news.unwrap_err().contains("not on the Internet itself"));
        assert_eq!(router.join().unwrap(), ["GetExternalIPAddress"]);
    }
}

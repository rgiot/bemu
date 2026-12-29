//! What bemus say to one another, and the connections it goes by.
//!
//! A message is its length (32 bits, little endian), then itself (postcard). Each connection has
//! two threads: one reads, one writes, so that the CPCs never wait for the network. They
//! measure the time a message takes there and back, and find out that the other is gone.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bemu_core::motherboard::STATE_VERSION;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::machine::Link;
use crate::run::Keys;

/// Another version of what is said here is refused.
pub const PROTOCOL: u32 = 1;
const MAGIC: [u8; 4] = *b"bemu";
/// The version of this bemu: another one may not emulate the CPCs to the same microsecond.
const VERSION: &str = env!("CARGO_PKG_VERSION");
/// The longest message taken, and the longest a machine is once unpacked: a CPC of 4M with an HFE
/// disc in each drive is far under it.
const MOST: usize = 64 << 20;
/// The longest message of one that did not say who it is yet.
const MOST_AT_FIRST: usize = 4096;
/// The other bemu is asked for an answer this often.
const PING_EVERY: Duration = Duration::from_millis(500);
/// Without a word from it for this long, it is gone.
const GONE_AFTER: Duration = Duration::from_secs(10);

#[derive(Debug, Serialize, Deserialize)]
pub enum Message {
    /// The first of a bemu that joins: who may play with whom is told by these. `code`: that of
    /// the address it was given (see `find::new_code`).
    Hello {
        magic: [u8; 4],
        protocol: u32,
        state: u32,
        link: Link,
        bemu: String,
        code: String,
    },
    /// Not taken, with the reason; or the session is over.
    Refused(String),
    /// The CPCs stop before that turn (now, for one that does not play yet), and each bemu gives
    /// its own. The gatherings are numbered: a CPC given for one is not for the next.
    Gather {
        number: u32,
        at: Option<u64>,
    },
    /// A bemu's CPC (see `pack`), and the T-states it is past the turn's start.
    Machine {
        number: u32,
        ahead: u64,
        image: Vec<u8>,
    },
    /// Every CPC starts from these. `you`: the place of the one this bemu gave.
    Start {
        you: u8,
        delay: u64,
        machines: Vec<(u64, Vec<u8>)>,
    },
    /// The keys of a CPC at a turn.
    Keys {
        place: u8,
        turn: u64,
        keys: Keys,
    },
    /// The host of this CPC changed it (a disc, a reset...): it is to be given again.
    Changed,
    /// The fingerprints of the CPCs at the start of a turn.
    Sums {
        turn: u64,
        sums: Vec<u64>,
    },
    Ping(u64),
    Pong(u64),
}

impl Message {
    pub fn hello(link: Link, code: &str) -> Self {
        let (bemu, code) = (VERSION.to_owned(), code.to_owned());
        Self::Hello {
            magic: MAGIC,
            protocol: PROTOCOL,
            state: STATE_VERSION,
            link,
            bemu,
            code,
        }
    }

    /// Why the bemu that says this hello cannot play with one whose CPC has `mine` and whose
    /// address has `my_code`.
    pub fn refusal(&self, mine: Link, my_code: &str) -> Option<String> {
        match self {
            Self::Hello {
                magic,
                protocol,
                state,
                link,
                bemu,
                code,
            } if *magic == MAGIC => {
                if code != my_code {
                    Some(
                        "the address is not complete: its end, after the /, is needed too"
                            .to_owned(),
                    )
                } else if (*protocol, *state, bemu.as_str()) != (PROTOCOL, STATE_VERSION, VERSION) {
                    // (a CPC emulated a microsecond apart is another CPC)
                    Some(other_version(*protocol, *state, bemu))
                } else if *link != mine {
                    Some(format!(
                        "the other CPC has the {}, this one the {}",
                        mine.name(),
                        link.name()
                    ))
                } else {
                    None
                }
            }
            _ => Some("not a bemu".to_owned()),
        }
    }
}

/// Both versions, that of this bemu (which waits) and that of the one that joins: builds of the same
/// version may differ by what they say, and those numbers tell which is the older. Read on both
/// sides, so that neither is "this one".
fn other_version(protocol: u32, state: u32, bemu: &str) -> String {
    let (mine, other) = ((PROTOCOL, STATE_VERSION), (protocol, state));
    let is_older = |older: bool| {
        if older {
            " (the older one: update it)"
        } else {
            ""
        }
    };
    format!(
        "the same version is needed. The bemu that waits is {VERSION}, machine format {STATE_VERSION}, network format {PROTOCOL}{}; the one that joins is {bemu}, machine format {state}, network format {protocol}{}",
        is_older(mine < other),
        is_older(other < mine),
    )
}

/// `value` as bytes, compressed.
pub fn pack<T: Serialize>(value: &T) -> Result<Vec<u8>, String> {
    let bytes = postcard::to_stdvec(value).map_err(|e| e.to_string())?;
    Ok(lz4_flex::compress_prepend_size(&bytes))
}

/// What [`pack`] made, from the network: nothing larger than a machine can be is unpacked.
pub fn unpack<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    let size = bytes
        .first_chunk()
        .map_or(usize::MAX, |size| u32::from_le_bytes(*size) as usize);
    if size > MOST {
        return Err("a damaged machine".to_owned());
    }
    let bytes = lz4_flex::decompress_size_prepended(bytes).map_err(|e| e.to_string())?;
    postcard::from_bytes(&bytes).map_err(|e| e.to_string())
}

/// What came by a connection, whose number it has.
pub enum Event {
    Said(Message),
    Gone,
}

/// A connection to another bemu. Dropped, it is closed once what was said is sent.
pub struct Peer {
    say: Sender<(Instant, Message)>,
    /// The shortest time there and back so far, in microseconds.
    round_trip: Arc<AtomicU32>,
    /// Each message is kept this long before it leaves: a slow network, for the tests.
    lag: Duration,
}

impl Peer {
    /// `stream`, whose messages go to `events` as those of `number`.
    pub fn new(
        stream: TcpStream,
        number: u32,
        events: Sender<(u32, Event)>,
        lag: Duration,
    ) -> std::io::Result<Self> {
        stream.set_nonblocking(false)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(GONE_AFTER))?;
        stream.set_write_timeout(Some(GONE_AFTER))?;
        let round_trip = Arc::new(AtomicU32::new(u32::MAX));
        let (say, said) = channel();
        let reader = stream.try_clone()?;
        let (answer, measured) = (say.clone(), Arc::clone(&round_trip));
        std::thread::spawn(move || {
            read_all(reader, number, &events, &answer, lag, &measured);
            let _ = events.send((number, Event::Gone));
        });
        let ping = say.clone();
        std::thread::spawn(move || write_all(stream, &said, &ping, lag));
        Ok(Self {
            say,
            round_trip,
            lag,
        })
    }

    pub fn say(&self, message: Message) {
        // (one that is gone is told by its reader)
        let _ = self.say.send((Instant::now() + self.lag, message));
    }

    /// The shortest time a message took there and back, once measured.
    pub fn round_trip(&self) -> Option<Duration> {
        let us = self.round_trip.load(Ordering::Relaxed);
        (us != u32::MAX).then(|| Duration::from_micros(us.into()))
    }
}

impl Drop for Peer {
    fn drop(&mut self) {
        // (the threads' own senders keep the channel open: an empty farewell ends the writer)
        self.say(Message::Refused(String::new()));
    }
}

fn read_all(
    mut stream: TcpStream,
    number: u32,
    events: &Sender<(u32, Event)>,
    answer: &Sender<(Instant, Message)>,
    lag: Duration,
    round_trip: &AtomicU32,
) {
    let mut most = MOST_AT_FIRST;
    while let Some(message) = read(&mut stream, most) {
        match message {
            Message::Ping(at) => drop(answer.send((Instant::now() + lag, Message::Pong(at)))),
            Message::Pong(at) => {
                let took = clock().saturating_sub(at).min(u64::from(u32::MAX - 1)) as u32;
                round_trip.fetch_min(took, Ordering::Relaxed);
            }
            message => {
                most = MOST;
                if events.send((number, Event::Said(message))).is_err() {
                    break;
                }
            }
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn read(stream: &mut TcpStream, most: usize) -> Option<Message> {
    let mut length = [0; 4];
    stream.read_exact(&mut length).ok()?;
    let length = u32::from_le_bytes(length) as usize;
    if length > most {
        return None;
    }
    // (as it comes: a length alone makes nobody keep that much)
    let mut bytes = Vec::new();
    stream.take(length as u64).read_to_end(&mut bytes).ok()?;
    (bytes.len() == length).then(|| postcard::from_bytes(&bytes).ok())?
}

fn write_all(
    mut stream: TcpStream,
    said: &Receiver<(Instant, Message)>,
    ping: &Sender<(Instant, Message)>,
    lag: Duration,
) {
    let mut ping_at = Instant::now();
    loop {
        let now = Instant::now();
        if now >= ping_at {
            ping_at = now + PING_EVERY;
            let _ = ping.send((now + lag, Message::Ping(clock())));
        }
        let (due, message) = match said.recv_timeout(ping_at - now.min(ping_at)) {
            Ok(said) => said,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break,
        };
        std::thread::sleep(due.saturating_duration_since(Instant::now()));
        let last = matches!(&message, Message::Refused(reason) if reason.is_empty());
        if last || write(&mut stream, &message).is_err() {
            break;
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
}

fn write(stream: &mut TcpStream, message: &Message) -> std::io::Result<()> {
    let bytes = postcard::to_stdvec(message).map_err(std::io::Error::other)?;
    let length = u32::try_from(bytes.len()).map_err(std::io::Error::other)?;
    // (in one go: a length alone would leave in a packet of its own)
    let mut whole = length.to_le_bytes().to_vec();
    whole.extend(bytes);
    stream.write_all(&whole)
}

/// This computer's own microseconds.
fn clock() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_micros() as u64
}

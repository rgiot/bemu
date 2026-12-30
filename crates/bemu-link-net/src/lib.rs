//! CPCs of bemus on several computers, linked by their printer ports.
//!
//! The programs of the Virtual Net 96 and of the crossed cable time their bits by the
//! instruction, 11 to 23 microseconds each, and a CPC answers another within some tens of them:
//! no network carries the wire itself. So it does not travel. Each bemu runs *all* the CPCs of the
//! session, linked in the same program ([`Together`]): the games see the wire they expect, whatever
//! the network. What travels:
//!
//! - when the session starts, each CPC whole ([`MachineImage`]): its chips, its RAM, its ROMs, its
//!   discs and its tape;
//! - then the keys, fifty times a second. Those pressed now count for a turn some fiftieths of a
//!   second later, the same in every bemu: by then they have reached the others. A bemu that
//!   lacks the keys of a CPC waits for them.
//!
//! A CPC given the same keys at the same time does the same everywhere, so all the bemus go on
//! with the same machines; they compare them once a second.
//!
//! What a user does to their CPC other than press its keys (a disc, a reset, a poke) changes it in
//! their bemu alone. All then stop before the same turn, each gives its own CPC again, and they
//! start from there: so does a session that another bemu joins or leaves, or whose machines are
//! found to differ. The CPC of a bemu's window is never replaced by another's idea of it.
//!
//! One bemu waits for the others on a TCP port ([`Session::host`]), they join it
//! ([`Session::join`]), and it passes on what each says to the others. On a local network they find
//! it by themselves; for the Internet it has the router open the port
//! ([`Session::host_on_the_internet`]).

mod find;
mod machine;
mod run;
mod wire;

use std::collections::BTreeMap;
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

use bemu_core::monitor::AnyMonitor;
use bemu_core::motherboard::Motherboard;
use image::RgbImage;

use find::{look_for_one, new_code, Address, Beacon, Door};
pub use machine::{fingerprint, Link, MachineImage, SharedLine};
pub use run::{Keys, Stop, Together, NO_KEY, TURN};
use wire::{pack, unpack, Event, Message, Peer};

/// The TCP port a bemu waits on.
pub const PORT: u16 = 6128;
/// The longest a frame waits for the network: the window answers meanwhile.
const PATIENCE: Duration = Duration::from_millis(15);
/// One that connects says who it is within this time.
const HELLO_WITHIN: Duration = Duration::from_secs(10);

/// What a turn of the window's loop did.
pub enum Ran {
    /// Nobody plays yet: the CPC runs as it does without a session.
    Alone,
    /// The next frame of this bemu's CPC.
    Frame(RgbImage),
    /// The others are waited for: no frame yet.
    Waiting,
}

/// A bemu that joined this one.
struct Guest {
    number: u32,
    peer: Peer,
    since: Instant,
    /// It said who it is, and plays (from the next start on).
    plays: bool,
    /// Its place among the CPCs started together (the host's is 0), whoever left since.
    place: usize,
    /// Its CPC, while they are gathered.
    machine: Option<(u64, Vec<u8>)>,
}

/// This bemu's part.
enum Role {
    Host {
        listener: TcpListener,
        guests: Vec<Guest>,
        next: u32,
        /// What the others join: `None` while the router did not say it.
        address: Option<Address>,
        /// What an address must end with (empty: nothing).
        code: String,
        beacon: Option<Beacon>,
        /// Why the others of this network do not find it by themselves.
        hidden: Option<String>,
        door: Option<Door>,
    },
    Guest {
        host: Option<Peer>,
        connects: Option<Receiver<Result<(TcpStream, Address), String>>>,
        /// (`None`: the one that is found)
        address: Option<Address>,
    },
}

/// The machine as a run left it: another one was changed by its user.
#[derive(Clone, Copy, PartialEq)]
struct Mark {
    identity: (u64, u64),
    edits: u64,
    disc_writes: u64,
    sum: u64,
}

impl Mark {
    fn of(machine: &Motherboard) -> Self {
        Self {
            identity: machine.host_identity(),
            edits: machine.host_edits(),
            disc_writes: machine.fdc().disc_writes(),
            sum: fingerprint(machine),
        }
    }
}

/// The CPCs being gathered for a new start.
struct Gathering {
    number: u32,
    /// This bemu's own is given.
    mine: Option<(u64, Vec<u8>)>,
    /// The turn they stop before (`None`: at once).
    at: Option<u64>,
}

/// What its user is told of a bemu that waits, and that the others do not find.
fn not_found(why: String) -> String {
    format!("the others of this network cannot find this bemu: {why}")
}

/// CPCs that play together over the network.
pub struct Session {
    role: Role,
    link: Link,
    says: Sender<(u32, Event)>,
    said: Receiver<(u32, Event)>,
    play: Option<Together>,
    gathering: Option<Gathering>,
    /// The number of the last gathering.
    gathered: u32,
    /// This bemu's CPC as it was given, or as the last run left it.
    left: Option<Mark>,
    /// The fingerprints the guests gave, by turn, until this bemu's CPCs are there.
    claimed: BTreeMap<u64, Vec<Vec<u64>>>,
    notes: Vec<String>,
    /// The CPC whose keys are waited for, and since when.
    awaited: Option<(usize, Instant)>,
    over: bool,
    lag: Duration,
}

impl Session {
    /// This bemu waits for others on the TCP port `port` (0: one the system chooses): those of its
    /// network find it.
    pub fn host(machine: &Motherboard, port: u16) -> Result<Self, String> {
        Self::wait_for(machine, port, String::new())
    }

    /// As [`Self::host`], for bemus of the Internet too: the router is asked to let them in, and
    /// only those given the whole address are taken.
    pub fn host_on_the_internet(machine: &Motherboard, port: u16) -> Result<Self, String> {
        let mut session = Self::wait_for(machine, port, new_code())?;
        let port = session.port().unwrap_or(port);
        if let Role::Host { door, address, .. } = &mut session.role {
            *door = Some(Door::open(port, Default::default()));
            *address = None;
        }
        Ok(session)
    }

    fn wait_for(machine: &Motherboard, port: u16, code: String) -> Result<Self, String> {
        let link = MachineImage::of(machine)?.link();
        let listener = TcpListener::bind((Ipv4Addr::UNSPECIFIED, port))
            .map_err(|e| format!("port {port}: {e}"))?;
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let address = Address::here(port, &code);
        let beacon = Beacon::new(PORT, port, &code);
        let hidden = match &beacon {
            Ok(beacon) => beacon.try_network().err(),
            Err(why) => Some(why.clone()),
        };
        let guests = Vec::new();
        let role = Role::Host {
            listener,
            guests,
            next: 0,
            address: Some(address),
            code,
            beacon: beacon.ok(),
            hidden: hidden.clone(),
            door: None,
        };
        let mut session = Self::new(role, link);
        session.notes.extend(hidden.map(not_found));
        Ok(session)
    }

    /// This bemu joins the one at `address` (`192.168.1.20`, `name:port`, `1.2.3.4/k7m2qx`), or, with
    /// an empty one, the one that waits on this network.
    pub fn join(machine: &Motherboard, address: &str) -> Result<Self, String> {
        let link = MachineImage::of(machine)?.link();
        let address = match address.trim() {
            "" => None,
            address => Some(Address::parse(address)?),
        };
        let (tell, connects) = channel();
        let to = address.clone();
        // (a name looked for and a computer that does not answer take their time)
        std::thread::spawn(move || {
            let to = to.map_or_else(|| look_for_one(PORT), Ok);
            let _ = tell.send(to.and_then(|to| match to.connect() {
                Ok(stream) => Ok((stream, to)),
                Err(e) => Err(format!("{to}: {e}")),
            }));
        });
        Ok(Self::new(
            Role::Guest {
                host: None,
                connects: Some(connects),
                address,
            },
            link,
        ))
    }

    fn new(role: Role, link: Link) -> Self {
        let (says, said) = channel();
        Self {
            role,
            link,
            says,
            said,
            play: None,
            gathering: None,
            gathered: 0,
            left: None,
            claimed: BTreeMap::new(),
            notes: Vec::new(),
            awaited: None,
            over: false,
            lag: Duration::ZERO,
        }
    }

    /// Each message leaves `lag` late: a slow network, to try one.
    pub fn with_lag(mut self, lag: Duration) -> Self {
        self.lag = lag;
        self
    }

    /// The port this bemu waits on (`None`: it joined another).
    pub fn port(&self) -> Option<u16> {
        match &self.role {
            Role::Host { listener, .. } => listener.local_addr().ok().map(|address| address.port()),
            Role::Guest { .. } => None,
        }
    }

    /// The CPCs that play, this one included (1: nobody else does).
    pub fn players(&self) -> usize {
        self.play.as_ref().map_or(1, Together::len)
    }

    /// The session ended (its host left, it could not be joined): the notes say why.
    pub fn is_over(&self) -> bool {
        self.over
    }

    /// What happened, for the user to know.
    pub fn take_notes(&mut self) -> Vec<String> {
        std::mem::take(&mut self.notes)
    }

    /// The session in a line.
    pub fn status(&self) -> String {
        if let Some(play) = &self.play {
            let keys = format!(
                "{} CPCs, a key answered {} ms later",
                play.len(),
                play.delay() * 20
            );
            return match &self.awaited {
                Some((_, since)) if since.elapsed() > Duration::from_millis(500) => {
                    format!("{keys}; waiting for another bemu")
                }
                _ if self.gathering.is_some() => format!("{keys}; gathering the CPCs"),
                _ => keys,
            };
        }
        match &self.role {
            Role::Host { address: None, .. } => {
                "asking the router to let the other bemus in".to_owned()
            }
            Role::Host {
                address: Some(address),
                door: Some(_),
                ..
            } => {
                format!("waiting for other bemus: from the Internet they join {address}")
            }
            Role::Host {
                address: Some(address),
                hidden: Some(_),
                ..
            } => format!("waiting for other bemus: they do not find this one, and join {address}"),
            Role::Host {
                address: Some(address),
                ..
            } => {
                format!("waiting for other bemus: those of this network find this one, or join {address}")
            }
            Role::Guest { address: None, .. } => {
                "looking for a bemu that waits on this network".to_owned()
            }
            Role::Guest {
                address: Some(address),
                connects: Some(_),
                ..
            } => format!("joining {address}"),
            Role::Guest {
                address: Some(address),
                ..
            } => format!("joined {address}, its CPC not there yet"),
        }
    }

    /// This bemu leaves: its CPC goes on alone, its link's device with nothing at the other end.
    pub fn leave(self, machine: &mut Motherboard) {
        alone(machine);
    }

    /// The CPCs run to the next frame of `machine`, on `monitor`.
    pub fn run_frame(&mut self, machine: &mut Motherboard, monitor: &mut dyn AnyMonitor) -> Ran {
        let until = Instant::now() + PATIENCE;
        self.hear(machine);
        self.look_for_a_change(machine);
        loop {
            if self.over {
                (self.play, self.left) = (None, None);
                alone(machine);
                return Ran::Alone;
            }
            let Some(play) = &mut self.play else {
                if self.gathering.is_none() {
                    return Ran::Alone;
                }
                self.give_mine(machine);
                self.start_when_all_are_there(machine);
                if self.play.is_some() {
                    continue;
                }
                match self.wait(until, machine) {
                    true => continue,
                    false => return Ran::Waiting,
                }
            };
            let stop = play.run(machine, monitor);
            self.tell_what_ran();
            self.left = Some(Mark::of(machine));
            match stop {
                Stop::Frame(frame) => {
                    self.awaited = None;
                    return Ran::Frame(frame);
                }
                Stop::Keys(place) => {
                    if self.awaited.is_none_or(|(awaited, _)| awaited != place) {
                        self.awaited = Some((place, Instant::now()));
                    }
                }
                Stop::Barrier => {
                    self.give_mine(machine);
                    self.start_when_all_are_there(machine);
                    if self.gathering.is_none() {
                        continue;
                    }
                }
            }
            if !self.wait(until, machine) {
                return Ran::Waiting;
            }
        }
    }

    /// Waits for a word from the others: `false` when none came before `until`.
    fn wait(&mut self, until: Instant, machine: &mut Motherboard) -> bool {
        let Some(left) = until.checked_duration_since(Instant::now()) else {
            return false;
        };
        match self.said.recv_timeout(left) {
            Ok((number, event)) => {
                self.take(number, event, machine);
                self.hear(machine);
                true
            }
            Err(_) => false,
        }
    }

    /// Takes what the others said, those that come and those that go.
    fn hear(&mut self, machine: &mut Motherboard) {
        self.welcome();
        while let Ok((number, event)) = self.said.try_recv() {
            self.take(number, event, machine);
        }
    }

    /// The connections made since the last time.
    fn welcome(&mut self) {
        let (says, lag) = (self.says.clone(), self.lag);
        match &mut self.role {
            Role::Host {
                listener,
                guests,
                next,
                address,
                code,
                beacon,
                hidden,
                door,
            } => {
                if let Some(sent) = beacon.as_ref().and_then(Beacon::answer) {
                    let why = sent.err();
                    if why.is_some() && *hidden != why {
                        self.notes.extend(why.clone().map(not_found));
                    }
                    *hidden = why;
                }
                if let Some(news) = door.as_ref().and_then(Door::news) {
                    let port = listener.local_addr().map_or(PORT, |address| address.port());
                    *address = Some(match news {
                        Ok(ip) => {
                            let there = Address::new(ip, port, code);
                            self.notes.push(format!(
                                "the port is open: from the Internet the other bemus join {there}"
                            ));
                            there
                        }
                        // (it still waits for those of the network, and for who opens the port)
                        Err(why) => {
                            *door = None;
                            self.notes.push(format!(
                                "{why}. The others then join this computer's address there, with /{code} after it"
                            ));
                            Address::here(port, code)
                        }
                    });
                }
                guests.retain(|guest| guest.plays || guest.since.elapsed() < HELLO_WITHIN);
                // (one a turn, and not an army of them that say nothing)
                if guests.len() >= 2 * self.link.most() {
                    return;
                }
                if let Ok((stream, _)) = listener.accept() {
                    let number = *next;
                    *next += 1;
                    if let Ok(peer) = Peer::new(stream, number, says, lag) {
                        guests.push(Guest {
                            number,
                            peer,
                            since: Instant::now(),
                            plays: false,
                            place: 0,
                            machine: None,
                        });
                    }
                }
            }
            Role::Guest {
                host,
                connects,
                address,
            } => {
                let Some(answer) = connects
                    .as_ref()
                    .and_then(|connects| connects.try_recv().ok())
                else {
                    return;
                };
                *connects = None;
                let peer = answer.and_then(|(stream, at)| {
                    let peer = Peer::new(stream, 0, says, lag).map_err(|e| e.to_string())?;
                    Ok((peer, at))
                });
                match peer {
                    Ok((peer, at)) => {
                        peer.say(Message::hello(self.link, &at.code));
                        *host = Some(peer);
                        *address = Some(at);
                    }
                    Err(e) => {
                        self.notes.push(e);
                        self.over = true;
                    }
                }
            }
        }
    }

    fn take(&mut self, number: u32, event: Event, machine: &mut Motherboard) {
        match &self.role {
            Role::Host { .. } => self.take_from_guest(number, event),
            Role::Guest { .. } => self.take_from_host(event, machine),
        }
    }

    // ---- the host's side

    fn take_from_guest(&mut self, number: u32, event: Event) {
        let mut gather = false;
        let play = self.play.as_mut();
        let Role::Host { guests, code, .. } = &mut self.role else {
            return;
        };
        // (one that was dismissed may still say something)
        let Some(at) = guests.iter().position(|guest| guest.number == number) else {
            return;
        };
        let taken = guests.iter().filter(|guest| guest.plays).count() + 1;
        let place = guests[at].place;
        let guest = &mut guests[at];
        let mut gone = None;
        match event {
            Event::Gone => gone = Some(None),
            Event::Said(hello @ Message::Hello { .. }) if !guest.plays => {
                let refusal = hello.refusal(self.link, code).or_else(|| {
                    (taken >= self.link.most()).then(|| format!("{taken} CPCs are linked already"))
                });
                if let Some(refusal) = refusal {
                    self.notes.push(format!("a bemu could not join: {refusal}"));
                    gone = Some(Some(refusal));
                } else {
                    guest.plays = true;
                    self.notes.push("another bemu joins".to_owned());
                    // (or it is called with the others)
                    if self.gathering.is_some() {
                        guest.peer.say(Message::Gather {
                            number: self.gathered,
                            at: None,
                        });
                    }
                    gather = true;
                }
            }
            Event::Said(Message::Refused(why)) => {
                self.notes.push(format!("the other bemu leaves: {why}"));
                gone = Some(None);
            }
            Event::Said(_) if !guest.plays => gone = Some(Some("not a bemu".to_owned())),
            Event::Said(Message::Machine {
                number,
                ahead,
                image,
            }) if number == self.gathered => {
                guest.machine = Some((ahead, image));
                // (changed after it was given, the start being on its way)
                gather = self.gathering.is_none();
            }
            Event::Said(Message::Changed) => gather = true,
            // (place 0: it is not started yet)
            Event::Said(Message::Keys { turn, keys, .. }) if place > 0 => {
                if play.is_some_and(|play| play.give_keys(place, turn, keys)) {
                    for (other, guest) in guests.iter().enumerate() {
                        if other != at && guest.plays {
                            guest.peer.say(Message::Keys {
                                place: place as u8,
                                turn,
                                keys,
                            });
                        }
                    }
                }
            }
            Event::Said(Message::Sums { turn, sums }) => {
                // (those of a turn this bemu ran long ago, or never will, are of no use)
                if play.is_some_and(|play| turn + 200 > play.turn() && turn < play.turn() + 200) {
                    self.claimed.entry(turn).or_default().push(sums);
                    gather = self.differ();
                }
            }
            Event::Said(_) => {}
        }
        if let Some(why) = gone {
            self.dismiss(number, why);
        } else if gather {
            self.gather();
        }
    }

    /// The guest `number` is gone, told `why` when it is this bemu that sends it away.
    fn dismiss(&mut self, number: u32, why: Option<String>) {
        let Role::Host { guests, .. } = &mut self.role else {
            return;
        };
        let Some(at) = guests.iter().position(|guest| guest.number == number) else {
            return;
        };
        let guest = guests.remove(at);
        if let Some(why) = why {
            guest.peer.say(Message::Refused(why));
        }
        if guest.plays {
            self.notes.push("another bemu left".to_owned());
            // the turns that were to come are of a session that is no more: its keys will not
            // come, and everyone stops where they are
            self.gathering = None;
            if let Some(play) = &mut self.play {
                play.barrier = None;
            }
            self.gather_at(None);
        }
    }

    /// The machines of this bemu and those the guests claim are not the same.
    fn differ(&mut self) -> bool {
        let Some(play) = &mut self.play else {
            return false;
        };
        let mut differ = false;
        self.claimed.retain(|turn, claimed| {
            let mine = play
                .sums
                .get(turn)
                .and_then(|sums| sums.iter().copied().collect::<Option<Vec<u64>>>());
            let Some(mine) = mine else { return true };
            differ |= claimed.iter().any(|claimed| *claimed != mine);
            false
        });
        let old = play.turn().saturating_sub(200);
        play.sums.retain(|turn, _| *turn >= old);
        if differ && self.gathering.is_none() {
            self.notes.push(
                "the CPCs were not the same any more: they start again from each one's own"
                    .to_owned(),
            );
        }
        differ && self.gathering.is_none()
    }

    /// Everyone stops before a turn nobody can have begun, and gives their CPC again.
    fn gather(&mut self) {
        if self.gathering.is_none() {
            // (the others have this bemu's keys up to its turn and the delay)
            let at = self
                .play
                .as_ref()
                .map(|play| play.turn() + play.delay() + 1);
            self.gather_at(at);
        }
    }

    fn gather_at(&mut self, at: Option<u64>) {
        let Role::Host { guests, .. } = &mut self.role else {
            return;
        };
        self.gathered = self.gathered.wrapping_add(1);
        for guest in guests.iter_mut().filter(|guest| guest.plays) {
            guest.machine = None;
            guest.peer.say(Message::Gather {
                number: self.gathered,
                at,
            });
        }
        self.gathering = Some(Gathering {
            number: self.gathered,
            mine: None,
            at,
        });
        self.stop_at(at);
    }

    /// The host has every CPC: they start.
    fn start_when_all_are_there(&mut self, machine: &mut Motherboard) {
        let Role::Host { guests, .. } = &mut self.role else {
            return;
        };
        let Some(Gathering {
            mine: Some(mine), ..
        }) = &self.gathering
        else {
            return;
        };
        let playing = || guests.iter().filter(|guest| guest.plays);
        let mut trips = Vec::new();
        for guest in playing() {
            let (Some(_), Some(trip)) = (&guest.machine, guest.peer.round_trip()) else {
                return;
            };
            trips.push(trip);
        }
        if trips.is_empty() {
            // nobody is left
            (self.gathering, self.play, self.left) = (None, None, None);
            alone(machine);
            return;
        }
        let delay = delay_for(&trips);
        let machines: Vec<_> = std::iter::once(mine.clone())
            .chain(playing().filter_map(|guest| guest.machine.clone()))
            .collect();
        for (you, guest) in playing().enumerate() {
            guest.peer.say(Message::Start {
                you: you as u8 + 1,
                delay,
                machines: machines.clone(),
            });
        }
        let numbers: Vec<u32> = playing().map(|guest| guest.number).collect();
        for guest in guests.iter_mut() {
            guest.machine = None;
            guest.place = 0;
        }
        for (you, guest) in guests.iter_mut().filter(|guest| guest.plays).enumerate() {
            guest.place = you + 1;
        }
        if let Err((place, why)) = self.start(machine, &machines, 0, delay) {
            // (a CPC that cannot be built: its bemu goes)
            match place.checked_sub(1).and_then(|guest| numbers.get(guest)) {
                Some(number) => self.dismiss(*number, Some(why)),
                None => self.end(why),
            }
        }
    }

    // ---- the guest's side

    fn take_from_host(&mut self, event: Event, machine: &mut Motherboard) {
        match event {
            Event::Gone => self.end("the bemu that waited for the others is gone".to_owned()),
            Event::Said(Message::Refused(why)) => self.end(format!("the other bemu says: {why}")),
            Event::Said(Message::Gather { number, at }) => {
                self.gathering = Some(Gathering {
                    number,
                    mine: None,
                    at,
                });
                self.stop_at(at);
            }
            Event::Said(Message::Start {
                you,
                delay,
                machines,
            }) => {
                let you = usize::from(you);
                let sound = (1..=1_000).contains(&delay)
                    && you < machines.len()
                    && machines.len() <= self.link.most();
                let started = if sound {
                    self.start(machine, &machines, you, delay)
                } else {
                    Err((0, "a damaged start".to_owned()))
                };
                if let Err((_, why)) = started {
                    self.say(Message::Refused(why.clone()));
                    self.end(why);
                }
            }
            Event::Said(Message::Keys { place, turn, keys }) => {
                if let Some(play) = &mut self.play {
                    play.give_keys(place.into(), turn, keys);
                }
            }
            Event::Said(_) => {}
        }
    }

    // ---- both

    fn end(&mut self, why: String) {
        if !std::mem::replace(&mut self.over, true) {
            self.notes.push(why);
        }
    }

    /// To the host, or to every guest that plays.
    fn say(&self, message: Message) {
        match &self.role {
            Role::Guest { host, .. } => {
                if let Some(host) = host {
                    host.say(message);
                }
            }
            Role::Host { guests, .. } => {
                for guest in guests.iter().filter(|guest| guest.plays) {
                    // (only the small ones are said to all: see `start_when_all_are_there`)
                    if let Message::Keys { place, turn, keys } = &message {
                        guest.peer.say(Message::Keys {
                            place: *place,
                            turn: *turn,
                            keys: *keys,
                        });
                    }
                }
            }
        }
    }

    /// The CPCs stop before the turn `at`; those that play stop now without one.
    fn stop_at(&mut self, at: Option<u64>) {
        match (&mut self.play, at) {
            (Some(play), Some(at)) => play.barrier = Some(at),
            _ => self.play = None,
        }
    }

    /// This bemu's CPC is given, when it was not since they are gathered.
    fn give_mine(&mut self, machine: &mut Motherboard) {
        let Some(&Gathering {
            number,
            mine: None,
            at,
        }) = self.gathering.as_ref()
        else {
            return;
        };
        let ahead = match (&self.play, at) {
            (Some(play), Some(_)) => play.ahead(play.me()),
            _ => 0,
        };
        // what is changed from now on is another change
        self.left = Some(Mark::of(machine));
        let image = MachineImage::of(machine).and_then(|image| match image.link() == self.link {
            true => pack(&image),
            false => Err(format!("the {} is unplugged", self.link.name())),
        });
        match image {
            Ok(image) => {
                if matches!(self.role, Role::Guest { .. }) {
                    self.say(Message::Machine {
                        number,
                        ahead,
                        image,
                    });
                    if let Some(gathering) = &mut self.gathering {
                        gathering.mine = Some((ahead, Vec::new()));
                    }
                } else if let Some(gathering) = &mut self.gathering {
                    gathering.mine = Some((ahead, image));
                }
            }
            Err(why) => {
                if let Role::Host { guests, .. } = &self.role {
                    for guest in guests {
                        guest.peer.say(Message::Refused(why.clone()));
                    }
                } else {
                    self.say(Message::Refused(why.clone()));
                }
                self.end(why);
            }
        }
    }

    /// The CPCs `machines` start, this bemu's (as it is) at the place `me`. An error comes with the
    /// place of the CPC it is about.
    fn start(
        &mut self,
        machine: &mut Motherboard,
        machines: &[(u64, Vec<u8>)],
        me: usize,
        delay: u64,
    ) -> Result<(), (usize, String)> {
        let line = SharedLine::default();
        let mut others = Vec::new();
        for (place, (ahead, image)) in machines.iter().enumerate() {
            let at_place = |why: String| (place, why);
            if *ahead >= TURN {
                return Err(at_place("a damaged start".to_owned()));
            }
            let mut other = if place == me {
                None
            } else {
                let image: MachineImage = unpack(image).map_err(at_place)?;
                Some(Box::new(image.build().map_err(at_place)?))
            };
            // (in the order of the CPCs in every bemu)
            line.take(other.as_deref_mut().unwrap_or(machine), ahead / 4)
                .map_err(at_place)?;
            others.push(other);
        }
        let ahead: Vec<u64> = machines.iter().map(|(ahead, _)| *ahead).collect();
        if self
            .play
            .as_ref()
            .is_none_or(|play| play.len() != ahead.len())
        {
            self.notes.push(format!(
                "{} CPCs are linked: a key is answered {} ms later",
                ahead.len(),
                delay * 20
            ));
        }
        self.play = Some(Together::new(others, &ahead, me, delay));
        self.gathering = None;
        self.claimed.clear();
        self.awaited = None;
        Ok(())
    }

    /// The user changed the CPC since it was given, or since the last run: it is to be given again.
    fn look_for_a_change(&mut self, machine: &Motherboard) {
        if self.left.is_none_or(|left| left == Mark::of(machine)) {
            return;
        }
        self.left = None;
        if let Some(gathering) = &mut self.gathering {
            // (not given yet: it will be, as it is now)
            gathering.mine = None;
            return;
        }
        match self.role {
            Role::Host { .. } => self.gather(),
            Role::Guest { .. } => self.say(Message::Changed),
        }
    }

    /// The keys pressed and the fingerprints of what just ran, to the others.
    fn tell_what_ran(&mut self) {
        let Some(play) = &mut self.play else { return };
        let place = play.me();
        let pressed = std::mem::take(&mut play.pressed);
        let mut sums = Vec::new();
        if matches!(self.role, Role::Guest { .. }) {
            while let Some((&turn, all)) = play.sums.first_key_value() {
                let Some(all) = all.iter().copied().collect::<Option<Vec<u64>>>() else {
                    break;
                };
                sums.push((turn, all));
                play.sums.pop_first();
            }
        }
        for (turn, keys) in pressed {
            self.say(Message::Keys {
                place: place as u8,
                turn,
                keys,
            });
        }
        for (turn, sums) in sums {
            self.say(Message::Sums { turn, sums });
        }
        if matches!(self.role, Role::Host { .. }) && self.differ() {
            self.gather();
        }
    }
}

/// The link's device of `machine` has nothing at its other end.
fn alone(machine: &mut Motherboard) {
    let _ = SharedLine::default().take(machine, 0);
}

/// The turns a key takes to count, for its CPC as for the others: those the longest way between
/// two bemus takes, by the host, and two more, as no two computers start a turn together.
fn delay_for(round_trips: &[Duration]) -> u64 {
    let mut trips: Vec<Duration> = round_trips.to_vec();
    trips.sort_unstable();
    let way: Duration = trips.iter().rev().take(2).sum::<Duration>() / 2;
    // (a way is not always as short as the shortest)
    let ms = way.as_millis() as u64 * 5 / 4 + 3;
    2 + ms / 20
}

#[cfg(test)]
mod test;

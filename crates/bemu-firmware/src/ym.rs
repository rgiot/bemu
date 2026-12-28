//! YM songs played with no converter (where the desktop's tools cannot run: Android, the web, a
//! desktop offline): the song is read here, its AY registers made the CPC's (1 MHz), and a player of
//! our own writes them at each VSYNC.
//!
//! A YM file (Leonard's format, LHA-packed or not: YM2, YM3, YM3b, YM5, YM6) holds the 14 AY
//! registers of each 50 Hz frame. What is put in memory is the changes only: for each frame, a
//! 16-bit mask of the registers written then their values (R13, the envelope's shape, is written
//! whenever the song gives one: writing it restarts the envelope); `&FFFF` ends the song, which
//! then goes back to its loop frame, written whole. The changes fill 16K pages, the extra RAM's
//! first (seen at `&4000`), then the base RAM's around the player, the screen's last: a 6128 holds
//! about 110K, some 3 minutes. A longer song is cut.
//!
//! The player, at `&0100` (with the ROMs off and the interrupts disabled), turns the screen black,
//! then waits for each VSYNC and writes the frame's registers. Its digidrums and other effects of
//! the Atari ST are not played.

use std::collections::HashMap;
use std::io::Read;

use bemu_core::motherboard::Motherboard;

/// A YM song, its registers made the CPC's.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct YmSong {
    /// What the song says of itself (empty when nothing: a YM3 says nothing).
    pub title: String,
    pub author: String,
    /// The registers R0 to R13 of each frame, R13 &FF when it is not written.
    pub frames: Vec<[u8; 14]>,
    /// Where the song goes on once at its end.
    pub loop_frame: usize,
}

/// Whether `name` is a YM file, by its extension.
pub fn is_ym(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("ym"))
}

/// The CPC's AY clock.
const CPC_CLOCK: u64 = 1_000_000;

impl YmSong {
    /// The YM file `bytes`, LHA-packed or not.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let unpacked;
        let data = if is_lha(bytes) {
            unpacked = unlha(bytes)?;
            unpacked.as_slice()
        } else {
            bytes
        };
        let id = data.get(..4).ok_or("too short for a YM")?;
        let (frames, loop_frame, clock, title, author) = match id {
            b"YM2!" | b"YM3!" => (interleaved(&data[4..], 14, (data.len() - 4) / 14), 0, 2_000_000, "", ""),
            b"YM3b" => {
                if data.len() < 8 {
                    return Err("too short for a YM3b".into());
                }
                let count = (data.len() - 8) / 14;
                let end = data.len() - 4;
                let looped = u32::from_le_bytes(data[end..].try_into().map_err(|_| "too short")?);
                (interleaved(&data[4..end], 14, count), looped as usize, 2_000_000, "", "")
            }
            b"YM5!" | b"YM6!" => return Self::parse_ym5(data),
            b"YM4!" => return Err("YM4 songs are not played".into()),
            _ => return Err("not a YM song".into()),
        };
        Ok(Self::of_frames(frames, loop_frame, clock, title.into(), author.into()))
    }

    /// A YM5 or YM6: a header, digidrums, three texts, the frames (16 registers).
    fn parse_ym5(data: &[u8]) -> Result<Self, String> {
        let short = || "a YM cut short".to_string();
        if data.get(4..12) != Some(b"LeOnArD!") {
            return Err("not a YM song".into());
        }
        let be16 = |at: usize| data.get(at..at + 2).map(|b| u16::from_be_bytes([b[0], b[1]]) as usize).ok_or_else(short);
        let be32 = |at: usize| {
            data.get(at..at + 4)
                .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize)
                .ok_or_else(short)
        };
        let count = be32(12)?;
        let interleave = be32(16)? & 1 == 1;
        let drums = be16(20)?;
        let clock = be32(22)? as u64;
        let loop_frame = be32(28)?;
        let mut at = 34 + be16(32)?;
        for _ in 0..drums {
            at += 4 + be32(at)?;
        }
        let mut text = || -> Result<String, String> {
            let len = data.get(at..).and_then(|rest| rest.iter().position(|&b| b == 0)).ok_or_else(short)?;
            // Latin-1: as good a guess as any, and never wrong
            let text = data[at..at + len].iter().map(|&b| char::from(b)).collect::<String>();
            at += len + 1;
            Ok(text.trim().to_owned())
        };
        let (title, author, _comment) = (text()?, text()?, text()?);
        let body = data.get(at..at + count * 16).ok_or_else(short)?;
        let frames = if interleave {
            interleaved(body, 16, count)
        } else {
            body.chunks(16).map(|f| f[..14].try_into().unwrap()).collect()
        };
        Ok(Self::of_frames(frames, loop_frame, if clock == 0 { 2_000_000 } else { clock }, title, author))
    }

    /// The song of `frames` (the AY's at `clock` Hz), made the CPC's.
    fn of_frames(frames: Vec<[u8; 14]>, loop_frame: usize, clock: u64, title: String, author: String) -> Self {
        let frames: Vec<[u8; 14]> = frames.iter().map(|f| cpc_registers(f, clock)).collect();
        let loop_frame = if loop_frame < frames.len() { loop_frame } else { 0 };
        Self { title, author, frames, loop_frame }
    }

    /// How long the song plays, in seconds (50 frames a second).
    pub fn seconds(&self) -> f64 {
        self.frames.len() as f64 / 50.0
    }
}

/// `count` frames of `width` registers stored register by register (all the R0s, then the
/// R1s...): the first 14 of each.
fn interleaved(data: &[u8], width: usize, count: usize) -> Vec<[u8; 14]> {
    let count = count.min(data.len() / width);
    (0..count)
        .map(|f| std::array::from_fn(|r| data[r * count + f]))
        .collect()
}

/// An LHA archive (`-lh5-` and the like at 2).
fn is_lha(bytes: &[u8]) -> bool {
    bytes.len() > 21 && &bytes[2..5] == b"-lh" && bytes[6] == b'-'
}

/// The first file of the LHA archive `bytes`.
fn unlha(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut reader = delharc::LhaDecodeReader::new(bytes).map_err(|e| format!("LHA: {e}"))?;
    if !reader.is_decoder_supported() {
        return Err("LHA: a compression method not known".into());
    }
    let mut data = Vec::new();
    reader.read_to_end(&mut data).map_err(|e| format!("LHA: {e}"))?;
    reader.crc_check().map_err(|e| format!("LHA: {e}"))?;
    Ok(data)
}

/// One frame of an AY clocked at `clock` Hz, for the CPC's: its periods scaled, the bits the AY
/// has not (the Atari ST's effects, in the high bits) dropped, the mixer's I/O port A an input.
fn cpc_registers(ym: &[u8; 14], clock: u64) -> [u8; 14] {
    let scale = |period: u64, max: u64| -> u64 {
        if clock == CPC_CLOCK || period == 0 {
            return period.min(max);
        }
        ((period * CPC_CLOCK + clock / 2) / clock).clamp(1, max)
    };
    let mut cpc = [0u8; 14];
    for channel in 0..3 {
        let period = u64::from(ym[2 * channel]) | u64::from(ym[2 * channel + 1] & 0x0f) << 8;
        let period = scale(period, 0xfff);
        cpc[2 * channel] = period as u8;
        cpc[2 * channel + 1] = (period >> 8) as u8;
    }
    cpc[6] = scale(u64::from(ym[6] & 0x1f), 0x1f) as u8;
    cpc[7] = ym[7] & 0x3f;
    for volume in 8..11 {
        cpc[volume] = ym[volume] & 0x1f;
    }
    let envelope = scale(u64::from(ym[11]) | u64::from(ym[12]) << 8, 0xffff);
    cpc[11] = envelope as u8;
    cpc[12] = (envelope >> 8) as u8;
    cpc[13] = if ym[13] == 0xff { 0xff } else { ym[13] & 0x0f };
    cpc
}

/// The changes of `frames` (see the module), and where each frame starts in them; `whole` frame
/// written whole (the loop's).
fn changes(frames: &[[u8; 14]], whole: usize) -> (Vec<u8>, Vec<usize>) {
    let mut stream = Vec::new();
    let mut starts = Vec::with_capacity(frames.len());
    let mut last = [None::<u8>; 13];
    for (index, frame) in frames.iter().enumerate() {
        if index == whole {
            last = [None; 13];
        }
        starts.push(stream.len());
        let mut mask = 0u16;
        let mut values = Vec::new();
        for (register, &value) in frame.iter().enumerate() {
            let write = match register {
                13 => value != 0xff,
                _ => last[register] != Some(value),
            };
            if write {
                mask |= 1 << register;
                values.push(value);
                if register < 13 {
                    last[register] = Some(value);
                }
            }
        }
        stream.extend(mask.to_le_bytes());
        stream.extend(values);
    }
    (stream, starts)
}

/// Where the player is, and starts.
pub const PLAYER_ADDRESS: u16 = 0x0100;

/// A 16K page of the changes: the gate array's RAM configuration showing it, where it is seen
/// (`&4000` for an extra bank) and up to where, and which bank and offset it is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Page {
    mmr: u8,
    start: u16,
    /// The high byte past its end (0 at the top of memory).
    end_high: u8,
    bank: u16,
}

impl Page {
    fn size(&self) -> usize {
        (usize::from(self.end_high).wrapping_sub(1) & 0xff) * 256 + 256 - usize::from(self.start)
    }
}

/// A song ready to be put in a machine's memory: the player, its pages of changes.
#[derive(Debug, Clone)]
pub struct Image {
    player: Vec<u8>,
    pages: Vec<(Page, Vec<u8>)>,
    /// The frames kept (all of the song's, unless it is too long for the memory).
    pub frames: usize,
}

impl YmSong {
    /// The song made ready for `motherboard`'s memory (see [`Image::start`]).
    pub fn image(&self, motherboard: &Motherboard) -> Result<Image, String> {
        if self.frames.is_empty() {
            return Err("a song of no frame".into());
        }
        let extra_banks = match motherboard.large_ram_expansion_bank_count() {
            // a card beyond 512K: its banks are not chosen as the 6128's are
            Some(_) => 0,
            None => motherboard.extra_ram_pages().min(8) * 4,
        };
        // the player's size does not depend on where the pages are, only on how many
        let page_count = extra_banks + 4;
        let player_end = PLAYER_ADDRESS as usize + player(&[], 0, 0).len() + 3 * page_count;
        let bank0_start = (player_end.div_ceil(256) * 256) as u16;
        let mut pages: Vec<Page> = (0..extra_banks)
            .map(|n| Page {
                mmr: 0xc4 | (n % 4) as u8 | (((n / 4) as u8) << 3),
                start: 0x4000,
                end_high: 0x80,
                bank: 4 + n as u16,
            })
            .collect();
        let base = |bank: u16, start: u16, end_high: u8| Page { mmr: 0xc0, start, end_high, bank };
        pages.extend([
            base(1, 0x4000, 0x80),
            base(2, 0x8000, 0xc0),
            base(0, bank0_start, 0x40),
            base(3, 0xc000, 0x00),
        ]);
        let room: usize = pages.iter().map(Page::size).sum();
        // the frames that fit, with the end
        let mut kept = self.frames.len();
        let mut loop_frame = self.loop_frame;
        let (stream, starts) = loop {
            let (mut stream, starts) = changes(&self.frames[..kept], loop_frame);
            if stream.len() + 2 <= room {
                stream.extend([0xff, 0xff]);
                break (stream, starts);
            }
            // cut where the room ends
            kept = starts.iter().rposition(|&s| s + 2 <= room).unwrap_or(0).max(1).min(kept - 1);
            if loop_frame >= kept {
                loop_frame = 0;
            }
            if kept <= 1 {
                return Err("no room for the song".into());
            }
        };
        // the changes in the pages; where the loop frame is
        let loop_at = starts[loop_frame];
        let mut filled = Vec::new();
        let mut loop_point = (0u8, 0u16);
        let mut at = 0;
        for (index, page) in pages.iter().enumerate() {
            if at >= stream.len() {
                break;
            }
            let end = (at + page.size()).min(stream.len());
            if (at..end).contains(&loop_at) {
                loop_point = (index as u8, page.start + (loop_at - at) as u16);
            }
            filled.push((*page, stream[at..end].to_vec()));
            at = end;
        }
        let table: Vec<u8> = pages
            .iter()
            .flat_map(|p| [p.mmr, (p.start >> 8) as u8, p.end_high])
            .collect();
        let player = player(&table, loop_point.0, loop_point.1);
        debug_assert!(PLAYER_ADDRESS as usize + player.len() <= bank0_start as usize);
        Ok(Image { player, pages: filled, frames: kept })
    }
}

impl Image {
    /// The player and the song put in memory, the player started: the ROMs off, the interrupts
    /// disabled. Whatever ran is over.
    pub fn start(&self, motherboard: &mut Motherboard) {
        for (i, &byte) in self.player.iter().enumerate() {
            motherboard.write_bank_byte(0, PLAYER_ADDRESS + i as u16, byte);
        }
        for (page, bytes) in &self.pages {
            let offset = page.start & 0x3fff;
            for (i, &byte) in bytes.iter().enumerate() {
                motherboard.write_bank_byte(page.bank, offset + i as u16, byte);
            }
        }
        motherboard.disable_lower_rom();
        motherboard.disable_upper_rom();
        motherboard.cpu_mut().iff1 = false;
        motherboard.cpu_mut().iff2 = false;
        motherboard.set_pc(PLAYER_ADDRESS);
    }
}

/// The player (see the module), its page `table` (3 bytes a page: RAM configuration, start's high
/// byte, end's high byte) after it, the song looping to `loop_address` of page `loop_page`.
fn player(table: &[u8], loop_page: u8, loop_address: u16) -> Vec<u8> {
    let mut asm = Asm::default();
    // set up: the ROMs off (mode 1), the inks black, the PPI's port A an output
    asm.bytes(&[0xf3]); // DI
    asm.bytes(&[0x31, 0x00, 0x01]); // LD SP,&0100
    asm.bytes(&[0x01, 0x8d, 0x7f, 0xed, 0x49]); // LD BC,&7F8D / OUT (C),C
    asm.bytes(&[0x01, 0x10, 0x7f]); // LD BC,&7F10: from the border (pen 16) to pen 0
    asm.label("ink");
    asm.bytes(&[0xed, 0x49, 0x3e, 0x54, 0xed, 0x79, 0x0d]); // OUT (C),C / LD A,&54 / OUT (C),A / DEC C
    asm.jp(0xf2, "ink"); // JP P,ink
    asm.bytes(&[0x01, 0x82, 0xf7, 0xed, 0x49]); // LD BC,&F782 / OUT (C),C
    asm.bytes(&[0xaf]); // XOR A
    asm.jp(0xcd, "set_page"); // CALL set_page
    // each frame: its VSYNC, its mask, its registers
    asm.label("main");
    asm.bytes(&[0x06, 0xf5]); // LD B,&F5
    asm.label("vsync_off");
    asm.bytes(&[0xed, 0x78, 0x1f]); // IN A,(C) / RRA
    asm.jr(0x38, "vsync_off"); // JR C
    asm.label("vsync_on");
    asm.bytes(&[0xed, 0x78, 0x1f]);
    asm.jr(0x30, "vsync_on"); // JR NC
    asm.label("frame");
    asm.jp(0xcd, "get_byte");
    asm.bytes(&[0x5f]); // LD E,A
    asm.jp(0xcd, "get_byte");
    asm.bytes(&[0x57, 0xa3, 0x3c]); // LD D,A / AND E / INC A
    asm.jr(0x28, "end"); // JR Z: &FFFF
    asm.bytes(&[0xaf]); // XOR A
    asm.ld_to(0x32, "register"); // LD (register),A
    asm.label("register_loop");
    asm.bytes(&[0xcb, 0x3a, 0xcb, 0x1b]); // SRL D / RR E
    asm.jr(0x30, "next"); // JR NC
    asm.jp(0xcd, "get_byte");
    asm.bytes(&[0xf5]); // PUSH AF
    asm.ld_to(0x3a, "register"); // LD A,(register)
    asm.bytes(&[0x06, 0xf4, 0xed, 0x79]); // LD B,&F4 / OUT (C),A
    asm.bytes(&[0x01, 0xc0, 0xf6, 0xed, 0x49]); // LD BC,&F6C0 / OUT (C),C: select
    asm.bytes(&[0x01, 0x00, 0xf6, 0xed, 0x49]); // LD BC,&F600 / OUT (C),C
    asm.bytes(&[0xf1]); // POP AF
    asm.bytes(&[0x06, 0xf4, 0xed, 0x79]); // LD B,&F4 / OUT (C),A
    asm.bytes(&[0x01, 0x80, 0xf6, 0xed, 0x49]); // LD BC,&F680 / OUT (C),C: write
    asm.bytes(&[0x01, 0x00, 0xf6, 0xed, 0x49]); // LD BC,&F600 / OUT (C),C
    asm.label("next");
    asm.ld_to(0x3a, "register");
    asm.bytes(&[0x3c]); // INC A
    asm.ld_to(0x32, "register");
    asm.bytes(&[0x7a, 0xb3]); // LD A,D / OR E
    asm.jr(0x20, "register_loop"); // JR NZ
    asm.jr(0x18, "main"); // JR
    // the end: the loop frame, at once
    asm.label("end");
    asm.ld_to(0x3a, "loop_page"); // LD A,(loop_page)
    asm.jp(0xcd, "set_page");
    asm.ld_to(0x2a, "loop_address"); // LD HL,(loop_address)
    asm.jr(0x18, "frame");
    // A: the next byte of the changes, the page after at the end of one (DE kept)
    asm.label("get_byte");
    asm.bytes(&[0x7e, 0x23, 0xf5]); // LD A,(HL) / INC HL / PUSH AF
    asm.ld_to(0x3a, "page_end"); // LD A,(page_end)
    asm.bytes(&[0xbc]); // CP H
    asm.jr(0x20, "got"); // JR NZ
    asm.ld_to(0x3a, "page"); // LD A,(page)
    asm.bytes(&[0x3c]); // INC A
    asm.jp(0xcd, "set_page");
    asm.label("got");
    asm.bytes(&[0xf1, 0xc9]); // POP AF / RET
    // page A shown, HL at its start (DE kept)
    asm.label("set_page");
    asm.ld_to(0x32, "page"); // LD (page),A
    asm.bytes(&[0x4f, 0x87, 0x81, 0x4f, 0x06, 0x00]); // LD C,A / ADD A,A / ADD A,C / LD C,A / LD B,0
    asm.ld_to(0x21, "table"); // LD HL,table
    asm.bytes(&[0x09, 0x7e, 0x23]); // ADD HL,BC / LD A,(HL) / INC HL
    asm.bytes(&[0x06, 0x7f, 0xed, 0x79]); // LD B,&7F / OUT (C),A
    asm.bytes(&[0x7e, 0x23, 0x4e, 0x67, 0x2e, 0x00, 0x79]); // LD A,(HL) / INC HL / LD C,(HL) / LD H,A / LD L,0 / LD A,C
    asm.ld_to(0x32, "page_end"); // LD (page_end),A
    asm.bytes(&[0xc9]); // RET
    // its variables, then the table
    for (name, size) in [("register", 1), ("page", 1), ("page_end", 1)] {
        asm.label(name);
        asm.bytes(&vec![0; size]);
    }
    asm.label("loop_page");
    asm.bytes(&[loop_page]);
    asm.label("loop_address");
    asm.bytes(&loop_address.to_le_bytes());
    asm.label("table");
    asm.bytes(table);
    asm.finish()
}

/// Enough of an assembler for the player: bytes, labels, jumps to them.
#[derive(Default)]
struct Asm {
    code: Vec<u8>,
    labels: HashMap<&'static str, u16>,
    /// Where a label's address goes: (offset, label, relative).
    uses: Vec<(usize, &'static str, bool)>,
}

impl Asm {
    fn here(&self) -> u16 {
        PLAYER_ADDRESS + self.code.len() as u16
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.code.extend_from_slice(bytes);
    }

    fn label(&mut self, name: &'static str) {
        self.labels.insert(name, self.here());
    }

    /// `opcode` then a label's address (JP, CALL, LD to or from memory).
    fn jp(&mut self, opcode: u8, label: &'static str) {
        self.code.push(opcode);
        self.uses.push((self.code.len(), label, false));
        self.code.extend([0, 0]);
    }

    fn ld_to(&mut self, opcode: u8, label: &'static str) {
        self.jp(opcode, label);
    }

    /// `opcode` then a label's distance (JR).
    fn jr(&mut self, opcode: u8, label: &'static str) {
        self.code.push(opcode);
        self.uses.push((self.code.len(), label, true));
        self.code.push(0);
    }

    fn finish(mut self) -> Vec<u8> {
        for (at, label, relative) in &self.uses {
            let target = self.labels[label];
            if *relative {
                let distance = i32::from(target) - i32::from(PLAYER_ADDRESS + *at as u16 + 1);
                assert!((-128..128).contains(&distance), "{label}: too far for JR");
                self.code[*at] = distance as i8 as u8;
            } else {
                self.code[*at..*at + 2].copy_from_slice(&target.to_le_bytes());
            }
        }
        self.code
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file cut short is refused, not read past its end.
    #[test]
    fn a_ym3b_too_short_is_refused() {
        for length in 4..8 {
            assert!(YmSong::parse(&b"YM3b\0\0\0"[..length]).is_err(), "{length} bytes");
        }
    }

    /// The frames of a test song: R0/R1 the frame's number (so that it is told by the AY), the
    /// rest changing at their own paces.
    fn song(count: usize, loop_frame: usize) -> YmSong {
        let frames = (0..count)
            .map(|f| {
                let mut regs = [0u8; 14];
                regs[0] = f as u8;
                regs[1] = (f >> 8) as u8 & 0x0f;
                for r in 2..13 {
                    regs[r] = (f as u8).wrapping_mul(r as u8 + 7).wrapping_add(r as u8);
                }
                regs[3] &= 0x0f;
                regs[5] &= 0x0f;
                regs[6] &= 0x1f;
                regs[7] &= 0x3f;
                regs[8] &= 0x1f;
                regs[9] &= 0x1f;
                regs[10] &= 0x1f;
                regs[13] = if f % 50 == 0 { 0x0e } else { 0xff };
                regs
            })
            .collect();
        YmSong { title: String::new(), author: String::new(), frames, loop_frame }
    }

    /// The machine at BASIC's prompt.
    fn machine() -> Motherboard {
        let mut motherboard = Motherboard::default();
        while motherboard.t_state_counter().value() < 4_000_000 {
            motherboard.execute_next_opcode_no_video();
        }
        motherboard
    }

    /// The frame the AY plays (by R0/R1), the AY's R0 to R12 checked against it.
    fn frame_played(motherboard: &Motherboard, song: &YmSong) -> usize {
        let psg = motherboard.psg();
        let frame = usize::from(psg.register(0)) | usize::from(psg.register(1)) << 8;
        let expected = &song.frames[frame];
        for r in 2..13 {
            assert_eq!(psg.register(r as u8), expected[r], "frame {frame}, R{r}");
        }
        frame
    }

    fn run_frames(motherboard: &mut Motherboard, frames: usize) {
        // 19968 µs a frame, 4 T-states a µs
        let end = motherboard.t_state_counter().value() + frames * 19_968 * 4;
        while motherboard.t_state_counter().value() < end {
            motherboard.execute_next_opcode_no_video();
        }
    }

    /// A frame a VSYNC, through the pages (the extra RAM's, then the base's), and back to the
    /// loop frame at the end.
    #[test]
    fn a_song_is_played_a_frame_a_vsync_through_its_pages_then_loops() {
        let song = song(2_300, 800);
        let mut motherboard = machine();
        let image = song.image(&motherboard).unwrap();
        assert_eq!(image.frames, 2_300);
        // more than a page
        assert!(image.pages.len() >= 2, "{} pages", image.pages.len());
        image.start(&mut motherboard);
        run_frames(&mut motherboard, 3);
        let mut last = frame_played(&motherboard, &song);
        assert!(last < 4, "{last}");
        // a frame each frame, past the pages' ends
        for _ in 0..22 {
            run_frames(&mut motherboard, 100);
            let frame = frame_played(&motherboard, &song);
            assert!((99..=101).contains(&(frame - last)), "{last} then {frame}");
            last = frame;
        }
        // past the end: back at the loop frame
        run_frames(&mut motherboard, 2_300 - last + 10);
        let frame = frame_played(&motherboard, &song);
        assert!((805..815).contains(&frame), "{frame}");
    }

    /// A song too long for the memory is cut where it ends.
    #[test]
    fn a_song_too_long_is_cut() {
        let song = song(30_000, 0);
        let motherboard = Motherboard::default();
        let image = song.image(&motherboard).unwrap();
        assert!(image.frames < 30_000 && image.frames > 2_000, "{}", image.frames);
    }

    /// The registers of an Atari ST (2 MHz) made the CPC's: the periods halved, its effects' bits
    /// dropped, R13 left unwritten as the song says.
    #[test]
    fn an_atari_song_is_made_the_cpcs() {
        let ym = [0x10, 0x8f, 0x00, 0x01, 0xff, 0x0f, 0x3f, 0xff, 0xff, 0x1f, 0x10, 0x00, 0x10, 0xff];
        let cpc = cpc_registers(&ym, 2_000_000);
        assert_eq!(cpc, [0x88, 0x07, 0x80, 0x00, 0x00, 0x08, 0x10, 0x3f, 0x1f, 0x1f, 0x10, 0x00, 0x08, 0xff]);
        assert_eq!(cpc_registers(&ym, 1_000_000)[0..2], [0x10, 0x0f]);
    }

    /// A YM6, as the songs of cpclib's tests are (1 MHz, interleaved), with its title and author.
    #[test]
    fn a_ym6_is_read() {
        let mut data = b"YM6!LeOnArD!".to_vec();
        data.extend(3u32.to_be_bytes()); // frames
        data.extend(1u32.to_be_bytes()); // interleaved
        data.extend(0u16.to_be_bytes()); // digidrums
        data.extend(1_000_000u32.to_be_bytes());
        data.extend(50u16.to_be_bytes());
        data.extend(1u32.to_be_bytes()); // loop
        data.extend(0u16.to_be_bytes());
        data.extend(b"Tune\0Someone\0\0");
        for r in 0..16u8 {
            data.extend([r, r + 1, r + 2]);
        }
        data.extend(b"End!");
        let song = YmSong::parse(&data).unwrap();
        assert_eq!((song.title.as_str(), song.author.as_str()), ("Tune", "Someone"));
        assert_eq!(song.frames.len(), 3);
        assert_eq!(song.loop_frame, 1);
        assert_eq!(song.frames[2][0], 2);
        assert_eq!(song.frames[1][8], 9);
        assert!(YmSong::parse(b"YM9!rest").is_err());
    }

    /// The songs of cpclib-bndbuild's tests, in a checkout of cpclib next to bemu when there is one
    /// (the CI has one).
    #[test]
    fn the_songs_of_cpclib_are_read() {
        let folder = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../rust.cpcdemotools/cpclib-bndbuild/tests/ay_players/ym");
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            let song = YmSong::parse(&std::fs::read(&path).unwrap()).unwrap();
            assert!(!song.title.is_empty() && song.seconds() > 10.0, "{}", path.display());
        }
    }
}


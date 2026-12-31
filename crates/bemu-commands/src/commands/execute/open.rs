//! `file-open`: whatever a person or a catalogue gives, put where it belongs (File > Open file,
//! the Run button of the catalogue windows): a disc in drive A (and started by itself, see
//! File > Autorun), a cartridge in a CPC+, an AMSDOS file in memory, a snapshot, a tape. An
//! source opens in the window it is written in (Code menu): assembly, bndbuild project, CSL script,
//! BASIC listing, this one put in memory; a text is typed on the CPC keyboard. An archive opens the best of what it holds, and its other files stay in File > Archive entry.
//! A song is made into a program that plays it, as `music-open` (File > Open music file) does:
//! by cpclib-bndbuild's tools with the `music` feature, else (and when they fail: offline) a YM
//! by bemu's own player ([`bemu_firmware::ym`]).

use std::sync::Arc;

use super::*;
use bemu_media::disc_image::split_disc_spec;
use bemu_firmware::open_media::{self, ArchiveEntry, ArchiveHold, Kind, Unknown};

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    match command.id {
        id!("file-open") => {
            let arg = arg!(command, "Open a file", ArgKind::OpenFile(&[]));
            // `file.cro#3`, its group, in an archive or not
            if bemu_base::roms::split_cro(&arg.text()).1.is_some() {
                let (name, data, group) = media::cartridge_file(&arg)?;
                return media::insert_cartridge(target, &name, &data, group.as_deref(), cro::Machine::Best);
            }
            // `archive.zip#file`, as the discs of an archive are named
            if let (true, Ok(path)) = (target.has_file_system(), arg.path()) {
                let spec = path.display().to_string();
                if let (archive, Some(entry)) = split_disc_spec(&spec) {
                    let (name, bytes) = Arg::Path(archive.into()).bytes()?;
                    hold_archive(target, &name, bytes, true)?;
                    return open_archive_entry(target, entry);
                }
            }
            // a script keeps its path: its files (discs, snapshots) are searched in its folder
            if let Some(done) = open_written(target, &arg)? {
                return Ok(done);
            }
            if let Arg::Path(path) = &arg {
                if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("csl")) {
                    return execute(Command::with_arg(id!("csl-load"), arg.clone())?, target);
                }
            }
            let (name, bytes) = arg.bytes()?;
            let on_disk = target.has_file_system() && arg.path().is_ok();
            open_named(target, &name, bytes, on_disk)
        }
        id!("music-open") => {
            let (name, bytes) = arg!(command, "Open a song", ArgKind::OpenFile(SONGS)).bytes()?;
            open_song(target, &name, bytes)
        }
        id!("open-archive-entry") => {
            let path = arg!(command, "File of the archive", ArgKind::Text).text();
            open_archive_entry(target, &path)
        }
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
pub(super) fn state(id: Id, cx: &StateCx) -> Option<CommandState> {
    Some(match id {
        id!("file-open") | id!("music-open") => CommandState::enabled(true),
        id!("open-archive-entry") => CommandState::enabled(
            cx.settings
                .and_then(|s| s.media.archive.as_ref())
                .is_some_and(|archive| archive.entries.len() > 1),
        ),
        _ => return None,
    })
}

/// The assembly sources known by their extension.
const ASSEMBLY: &[&str] = &["asm", "z80", "a80", "s", "i"];
pub(crate) const LISTINGS: &[&str] = &["bas", "asc"];

/// Whether a file is a text: not a file of a disc with its AMSDOS header, nor a tokenised program,
/// which may have the same extension.
pub(super) fn is_text(data: &[u8]) -> bool {
    // (CP/M's end of a text is a &1A, then what the sector had)
    let end = data.iter().rposition(|byte| !matches!(byte, 0 | 0x1a)).map_or(0, |last| last + 1);
    !bemu_firmware::amsdos_file::has_header(data) && !data[..end].contains(&0)
}

/// A listing opened in the BASIC program window, or an AMSDOS file's program put in memory, not run.
pub(super) fn open_listing(target: &mut dyn CommandTarget, arg: Arg) -> CommandResult {
    let (name, data) = arg.bytes()?;
    if is_text(&data) {
        return media::open_source(target, View::BasicEditor, arg);
    }
    load_amsdos(target, &name, &data, false)
}

/// The program of an AMSDOS file in memory, started if `run`.
pub(super) fn load_amsdos(target: &mut dyn CommandTarget, name: &str, bytes: &[u8], run: bool) -> CommandResult {
    let program = bemu_firmware::amsdos_file::parse(bytes).map_err(|e| failed(format!("{name}: {e}")))?;
    media::start_program(target, program, run)?;
    said(format!("{name}: {}", if run { "run" } else { "loaded" }))
}

/// The text of a listing: up to CP/M's end of a text.
pub(super) fn listing(data: &[u8]) -> &[u8] {
    &data[..data.iter().position(|byte| *byte == 0x1a).unwrap_or(data.len())]
}

/// Open `arg` in the window of its language, if it is a source and this host has the window (a CSL
/// script is played otherwise).
fn open_written(target: &mut dyn CommandTarget, arg: &Arg) -> Result<Option<Outcome>, CommandError> {
    let path = match arg {
        Arg::Path(path) => path.clone(),
        Arg::Text(path) => path.into(),
        Arg::Bytes { name, .. } => name.into(),
        Arg::Number(_) => return Ok(None),
    };
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
    let is = |known: &[&str]| known.contains(&extension.as_str());
    if is(&["txt"]) {
        let (name, data) = arg.bytes()?;
        if !is_text(&data) {
            return Ok(None);
        }
        execute(Command::with_arg(id!("autotype-file"), Arg::Bytes { name: name.clone(), data: listing(&data).to_vec() })?, target)?;
        return said(format!("{name}: typed on the CPC keyboard")).map(Some);
    }
    let view = match () {
        () if is(ASSEMBLY) => View::Assembler,
        () if is(media::PROJECTS) => View::Build,
        () if is(&["csl"]) => View::Script,
        () if is(LISTINGS) => View::BasicEditor,
        () => return Ok(None),
    };
    let (name, data) = arg.bytes()?;
    if !is_text(&data) {
        return Ok(None);
    }
    // without its file, it could not be saved where it is from
    let there = !matches!(arg, Arg::Bytes { .. })
        && target.can(&HostRequest::OpenSource { view, file: PathBuf::new(), text: String::new(), line: None });
    if !there && view == View::BasicEditor {
        execute(Command::with_arg(id!("basic-put"), Arg::Bytes { name, data: listing(&data).to_vec() })?, target)?;
        return said("the BASIC program is in memory").map(Some);
    }
    if !there {
        return Ok(None);
    }
    let arg = Arg::Path(path);
    media::open_source(target, view, arg).map(Some)
}

/// Open the file `name` (its `bytes`), a file of the host's when `on_disk`: see the module.
fn open_named(target: &mut dyn CommandTarget, name: &str, bytes: Vec<u8>, on_disk: bool) -> CommandResult {
    // before the archives: an Arkos Tracker song is a zip
    if is_song(name) {
        return open_song(target, name, bytes);
    }
    if bemu_media::disc_image::is_archive(&bytes) {
        hold_archive(target, name, bytes, on_disk)?;
        return open_entry(target, 0);
    }
    if let Some(settings) = target.settings_mut() {
        settings.media.archive = None;
    }
    let file = on_disk.then(|| name.to_owned());
    open_one(target, name, bytes, file)
}

/// Keep the archive `name`, for its files to be opened from.
fn hold_archive(target: &mut dyn CommandTarget, name: &str, bytes: Vec<u8>, on_disk: bool) -> Result<(), CommandError> {
    let entries = open_media::archive_entries(&bytes, SONGS);
    if entries.is_empty() {
        return Err(failed(format!("{name}: nothing to open in the archive")));
    }
    let hold = ArchiveHold { name: name.to_owned(), on_disk, bytes: Arc::new(bytes), entries, current: 0 };
    if let Some(settings) = target.settings_mut() {
        settings.media.archive = Some(hold);
    }
    Ok(())
}

/// Another file of the archive opened last (File > Archive entry).
fn open_archive_entry(target: &mut dyn CommandTarget, path: &str) -> CommandResult {
    let index = target
        .settings()
        .and_then(|s| s.media.archive.as_ref())
        .and_then(|archive| archive.entries.iter().position(|e| e.path.eq_ignore_ascii_case(path)))
        .ok_or_else(|| failed(format!("{path}: not in the archive opened last")))?;
    open_entry(target, index)
}

/// The file `index` of the archive held, opened.
fn open_entry(target: &mut dyn CommandTarget, index: usize) -> CommandResult {
    let (archive, entry, file): (Arc<Vec<u8>>, ArchiveEntry, Option<String>) = {
        let hold = target
            .settings()
            .and_then(|s| s.media.archive.as_ref())
            .ok_or_else(|| failed("no archive opened"))?;
        let entry = hold.entries[index].clone();
        // (an archive whose name does not say it is one cannot be named with its file)
        let spec = format!("{}#{}", hold.name, entry.path);
        let named = hold.on_disk && split_disc_spec(&spec).1.is_some();
        (hold.bytes.clone(), entry, named.then_some(spec))
    };
    let data = open_media::archive_file(&archive, &entry.path).map_err(failed)?;
    if let Some(hold) = target.settings_mut().and_then(|s| s.media.archive.as_mut()) {
        hold.current = index;
    }
    let name = entry.path.rsplit(['/', '\\']).next().unwrap_or(&entry.path).to_owned();
    if entry.kind == Kind::Song {
        return open_song(target, &name, data);
    }
    open_one(target, &name, data, file)
}

/// The songs' extensions (YM only without the `music` feature).
#[cfg(all(feature = "music", not(target_arch = "wasm32")))]
pub(crate) const SONGS: &[&str] = crate::music::EXTENSIONS;
#[cfg(not(all(feature = "music", not(target_arch = "wasm32"))))]
pub(crate) const SONGS: &[&str] = &["ym"];

/// Whether the file `name` is a song, by its extension.
fn is_song(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(_, ext)| SONGS.iter().any(|s| s.eq_ignore_ascii_case(ext)))
}

/// The song `name` made into a program (see [`crate::music`]), put in memory and started; a YM
/// the tools could not make (offline) played by bemu's player.
#[cfg(all(feature = "music", not(target_arch = "wasm32")))]
fn open_song(target: &mut dyn CommandTarget, name: &str, bytes: Vec<u8>) -> CommandResult {
    match crate::music::build(name, &bytes) {
        Ok(player) => {
            let told = player.said(name);
            play(target, player.address, player.program)?;
            said(told)
        }
        Err(_) if bemu_firmware::ym::is_ym(name) => play_ym(target, name, &bytes),
        Err(e) => Err(failed(e)),
    }
}

/// A song's program put in memory at `address` once the firmware is ready, and started there
/// (it kills the firmware): whatever File > Autorun says, opening a song is playing it.
#[cfg(any(test, all(feature = "music", not(target_arch = "wasm32"))))]
fn play(
    target: &mut dyn CommandTarget,
    address: u16,
    program: Vec<u8>,
) -> Result<(), CommandError> {
    let program = bemu_firmware::amsdos_file::Program::binary(address, address, program);
    media::start_program(target, program, true)
}

#[cfg(not(all(feature = "music", not(target_arch = "wasm32"))))]
fn open_song(target: &mut dyn CommandTarget, name: &str, bytes: Vec<u8>) -> CommandResult {
    if bemu_firmware::ym::is_ym(name) {
        return play_ym(target, name, &bytes);
    }
    Err(failed(format!(
        "{name}: this bemu plays only YM songs (built without the feature music)"
    )))
}

/// The YM song `name` played by bemu's player ([`bemu_firmware::ym`]), at once: whatever ran is
/// over.
fn play_ym(target: &mut dyn CommandTarget, name: &str, bytes: &[u8]) -> CommandResult {
    let song = bemu_firmware::ym::YmSong::parse(bytes).map_err(|e| failed(format!("{name}: {e}")))?;
    let image = song
        .image(target.motherboard())
        .map_err(|e| failed(format!("{name}: {e}")))?;
    image.start(target.motherboard_mut());
    let title = if song.title.is_empty() { name } else { &song.title };
    let by = if song.author.is_empty() { String::new() } else { format!(" by {}", song.author) };
    let cut = if image.frames < song.frames.len() {
        format!(" (its first {} s: the memory is full)", image.frames / 50)
    } else {
        String::new()
    };
    said(format!("{title}{by}: played by bemu's YM player{cut}"))
}

/// A file that is not an archive, opened by what it is.
/// `file` is where it is on the host, if it is there: its path, or `archive.zip#file`.
fn open_one(target: &mut dyn CommandTarget, name: &str, bytes: Vec<u8>, file: Option<String>) -> CommandResult {
    let kind = open_media::classify(name, &bytes).map_err(|why| match why {
        Unknown::Page => failed(format!("{name} is a web page, not a file")),
        Unknown::Unrecognised => failed(format!(
            "{name}: not a disc, a cartridge, a snapshot, a tape, an AMSDOS file or a source"
        )),
    })?;
    let with = |id: Id, data: Vec<u8>| {
        Command::with_arg(id, Arg::Bytes { name: name.to_owned(), data })
    };
    match kind {
        Kind::Disc => insert_disc(
            target,
            FdcDrive::A,
            0,
            // (with its file, it is saved there)
            &match file {
                Some(file) => Arg::Text(file),
                None => Arg::Bytes { name: name.to_owned(), data: bytes },
            },
        ),
        // (with its file, the next session finds it)
        Kind::Cartridge => {
            let file = file.unwrap_or_else(|| name.to_owned());
            media::insert_cartridge(target, &file, &bytes, None, cro::Machine::Best)
        }
        Kind::Snapshot => match file.filter(|file| file == name) {
            Some(file) => execute(Command::with_arg(id!("snapshot-load"), Arg::Path(file.into()))?, target),
            None => execute(with(id!("snapshot-load"), bytes)?, target),
        },
        Kind::Tape => execute(with(id!("tape-insert"), bytes)?, target),
        Kind::Script => execute(with(id!("csl-load"), bytes)?, target),
        // by its extension, before (see `open_file`)
        Kind::Song => open_song(target, name, bytes),
        Kind::Amsdos => {
            let run = target.settings().is_none_or(|s| s.autorun);
            load_amsdos(target, name, &bytes, run)
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    struct Host(bemu_core::motherboard::Motherboard);

    impl CommandTarget for Host {
        fn motherboard(&self) -> &bemu_core::motherboard::Motherboard {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut bemu_core::motherboard::Motherboard {
            &mut self.0
        }
    }

    /// A host with the windows of the sources: what it was asked.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    struct Windows(Host, Vec<(View, PathBuf)>);

    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    impl CommandTarget for Windows {
        fn motherboard(&self) -> &bemu_core::motherboard::Motherboard {
            &self.0 .0
        }
        fn motherboard_mut(&mut self) -> &mut bemu_core::motherboard::Motherboard {
            &mut self.0 .0
        }
        fn can(&self, _: &HostRequest) -> bool {
            true
        }
        fn type_text(&mut self, _: &str) -> Result<(), CommandError> {
            Ok(())
        }
        fn request(&mut self, request: HostRequest) -> Result<(), CommandError> {
            if let HostRequest::OpenSource { view, file, .. } = request {
                self.1.push((view, file));
            }
            Ok(())
        }
    }

    /// What it is asked to type.
    struct Typist(Host, Vec<String>);

    impl CommandTarget for Typist {
        fn motherboard(&self) -> &bemu_core::motherboard::Motherboard {
            &self.0 .0
        }
        fn motherboard_mut(&mut self) -> &mut bemu_core::motherboard::Motherboard {
            &mut self.0 .0
        }
        fn type_text(&mut self, text: &str) -> Result<(), CommandError> {
            self.1.push(text.to_owned());
            Ok(())
        }
    }

    /// File > Open file gives a source to its window; what only has its name is not one.
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    #[test]
    fn a_source_opens_in_its_window() {
        let folder = std::env::temp_dir().join(format!("bemu-open-source-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut host = Windows(Host(Default::default()), Vec::new());
        // a program is loaded once BASIC is there
        while host.0 .0.t_state_counter().value() < 4_000_000 {
            host.0 .0.execute_next_opcode_no_video();
        }
        let mut open = |name: &str, bytes: &[u8]| {
            let file = folder.join(name);
            std::fs::write(&file, bytes).unwrap();
            let result = execute(Command::with_arg(id!("file-open"), Arg::Path(file.clone())).unwrap(), &mut host);
            (result.is_ok(), std::mem::take(&mut host.1).into_iter().map(|(view, at)| (view, at == file)).collect::<Vec<_>>())
        };
        assert_eq!(open("a.ASM", b" ret\n"), (true, vec![(View::Assembler, true)]));
        assert_eq!(open("bndbuild.yml", b"- tgt: a\n"), (true, vec![(View::Build, true)]));
        assert_eq!(open("a.csl", b"reset\n"), (true, vec![(View::Script, true)]));
        assert_eq!(open("b.asm", b"\0\x01"), (false, vec![]));
        // a listing has its window, a CPC's file of the same name is loaded
        assert_eq!(open("a.bas", b"10 PRINT\r\n\x1a\0"), (true, vec![(View::BasicEditor, true)]));
        let saved = amsdos_basic(&[0x05, 0, 0x0a, 0, 0, 0, 0]);
        assert_eq!(open("a.bas", &saved), (true, vec![]));
        assert_eq!(open("a.txt", &saved), (true, vec![]));
        assert_eq!(open("a.asm", &saved), (true, vec![]));
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A tokenised program with its AMSDOS header.
    fn amsdos_basic(program: &[u8]) -> Vec<u8> {
        let mut file = vec![0; 128];
        file[1..12].copy_from_slice(b"A       BAS");
        file[21..23].copy_from_slice(&0x170u16.to_le_bytes());
        for at in [24, 64] {
            file[at..at + 2].copy_from_slice(&(program.len() as u16).to_le_bytes());
        }
        let sum: u16 = file[..67].iter().map(|byte| u16::from(*byte)).sum();
        file[67..69].copy_from_slice(&sum.to_le_bytes());
        file.extend_from_slice(program);
        file
    }

    /// A `.txt` is typed, up to its end.
    #[test]
    fn a_text_is_typed() {
        let folder = std::env::temp_dir().join(format!("bemu-open-text-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.txt");
        std::fs::write(&file, b"PRINT 1\n\x1aPRINT 2\0").unwrap();
        let mut host = Typist(Host(Default::default()), Vec::new());
        execute(Command::with_arg(id!("file-open"), Arg::Path(file)).unwrap(), &mut host).unwrap();
        assert_eq!(host.1, ["PRINT 1\n"]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// A song's program goes where it says and starts there, from BASIC's prompt.
    #[test]
    fn a_song_program_is_put_in_memory_and_started() {
        let mut host = Host(Default::default());
        while host.0.t_state_counter().value() < 4_000_000 {
            host.0.execute_next_opcode_no_video();
        }
        // LD A,&42 / LD (&4000),A / JR $
        play(
            &mut host,
            0x500,
            vec![0x3e, 0x42, 0x32, 0x00, 0x40, 0x18, 0xfe],
        )
        .unwrap();
        for _ in 0..200_000 {
            host.0.execute_next_opcode_no_video();
        }
        assert_eq!(host.0.read_byte(0x4000), 0x42);
        assert_eq!(host.0.pc(), 0x505);
    }

    /// File > Open file gives a song to the songs, even one that looks like an archive (an
    /// Arkos Tracker song is a zip).
    #[cfg(all(feature = "music", not(target_arch = "wasm32")))]
    #[test]
    fn open_file_plays_a_zipped_song() {
        let mut host = Host(Default::default());
        let Err(CommandError::Failed(why)) =
            open_named(&mut host, "tune.ym", b"PK\x03\x04 no song".to_vec(), false)
        else {
            panic!("opened");
        };
        assert!(why.starts_with("tune.ym: "), "{why}");
        assert!(!why.contains("archive"), "{why}");
    }

    /// A YM played by bemu's player, wherever it is: an Atari ST's YM3 (2 MHz), its periods
    /// halved for the CPC.
    #[test]
    fn a_ym_is_played_by_bemus_player() {
        let mut host = Host(Default::default());
        while host.0.t_state_counter().value() < 4_000_000 {
            host.0.execute_next_opcode_no_video();
        }
        // 100 frames, register by register: R0 &40 (&20 on the CPC), R7, R8 volume 15, R13 not
        // written, the rest 0
        let mut registers = [0u8; 14];
        registers[0] = 0x40;
        registers[7] = 0x3e;
        registers[8] = 15;
        registers[13] = 0xff;
        let mut ym = b"YM3!".to_vec();
        for value in registers {
            ym.extend([value; 100]);
        }
        let Outcome::Done(Some(told)) = play_ym(&mut host, "tune.ym", &ym).unwrap() else {
            panic!("nothing said");
        };
        assert!(told.contains("bemu's YM player"), "{told}");
        for _ in 0..100_000 {
            host.0.execute_next_opcode_no_video();
        }
        assert_eq!(host.0.psg().register(0), 0x20);
        assert_eq!(host.0.psg().register(8), 15);
    }

    /// Without the `music` feature, a song is not taken for something else.
    #[cfg(not(all(feature = "music", not(target_arch = "wasm32"))))]
    #[test]
    fn without_the_songs_a_song_says_so() {
        let mut host = Host(Default::default());
        let Err(CommandError::Failed(why)) = open_song(&mut host, "tune.aks", vec![1]) else {
            panic!("opened");
        };
        assert!(why.contains("feature music"), "{why}");
    }
}

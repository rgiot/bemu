//! The changes of the disc editor (Tools > Disc tools > Disc editor) to the disc of a drive: its
//! AMSDOS files (by cpclib-disc's manager, see [`bemu_media::amsdos`]) and its sectors. One
//! command, `disc-edit`, takes them as JSON, so that the window, the palette and the debug API
//! change a disc alike; `drive-x-import-file` puts a file of the host on a disc.

use super::*;
use bemu_media::amsdos;
use bemu_media::disc_image::{DiscImage, SectorEdit};
use serde_json::Value;

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    match command.id {
        "disc-edit" => {
            let arg = arg!(
                command,
                "Change a disc: JSON {op, drive, ...} (see the disc editor)",
                ArgKind::Text
            );
            let change: Value = serde_json::from_str(&arg.text())
                .map_err(|e| CommandError::Invalid(format!("disc-edit: {e}")))?;
            edit(target, &change)
        }
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
pub(super) fn state(id: &str, _cx: &StateCx) -> Option<CommandState> {
    match id {
        "disc-edit" => Some(CommandState::enabled(true)),
        _ => None,
    }
}

fn drive_named(change: &Value) -> Result<(FdcDrive, char), CommandError> {
    match change["drive"].as_str().unwrap_or("a") {
        "a" | "A" | "0" => Ok((FdcDrive::A, 'A')),
        "b" | "B" | "1" => Ok((FdcDrive::B, 'B')),
        other => Err(CommandError::Invalid(format!("drive {other}: A or B"))),
    }
}

/// Change the disc of `drive` with `change`; the disc is then modified.
fn change_disc<T>(
    target: &mut dyn CommandTarget,
    (drive, letter): (FdcDrive, char),
    change: impl FnOnce(&mut DiscImage) -> Result<T, String>,
) -> Result<T, CommandError> {
    target
        .motherboard_mut()
        .fdc_mut()
        .edit_image(drive, change)
        .ok_or_else(|| CommandError::Unavailable(format!("drive {letter}: no disc")))?
        .map_err(failed)
}

fn disc_of(target: &dyn CommandTarget, (drive, letter): (FdcDrive, char)) -> Result<&DiscImage, CommandError> {
    target
        .motherboard()
        .fdc()
        .image(drive)
        .ok_or_else(|| CommandError::Unavailable(format!("drive {letter}: no disc")))
}

fn number(change: &Value, key: &str) -> Result<u64, CommandError> {
    change[key]
        .as_u64()
        .ok_or_else(|| CommandError::Invalid(format!("disc-edit: `{key}` (a number) is missing")))
}

fn byte(change: &Value, key: &str) -> Result<u8, CommandError> {
    u8::try_from(number(change, key)?)
        .map_err(|_| CommandError::Invalid(format!("disc-edit: `{key}` is a byte")))
}

fn text<'v>(change: &'v Value, key: &str) -> Result<&'v str, CommandError> {
    change[key]
        .as_str()
        .ok_or_else(|| CommandError::Invalid(format!("disc-edit: `{key}` (a text) is missing")))
}

fn files(change: &Value) -> Result<Vec<String>, CommandError> {
    let list: Vec<String> = change["files"]
        .as_array()
        .map(|files| files.iter().filter_map(|f| f.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    if list.is_empty() {
        return Err(CommandError::Invalid("disc-edit: `files` (user:NAME.EXT...) is missing".into()));
    }
    Ok(list)
}

/// The changes, by their `op`:
/// - `write {side, track, sector (its index in the track), copy, offset, bytes: [..]}`
/// - `sector {side, track, sector, c, h, r, n, deleted, id_error, data_error, stored}`
/// - `add-copy` / `remove-copy {side, track, sector}`
/// - `delete {files}`, `rename {file, to}`, `attributes {file, read_only, system}`
/// - `header {file, type, load, exec}`
/// - `copy {files, to: "a"|"b"}`: to the disc of the other drive
/// - `export {files, folder, header}`: to the host (downloaded where there is no folder)
fn edit(target: &mut dyn CommandTarget, change: &Value) -> CommandResult {
    let drive = drive_named(change)?;
    let op = text(change, "op")?;
    let place = |change: &Value| -> Result<(u8, u8, usize), CommandError> {
        Ok((
            change["side"].as_u64().unwrap_or(0) as u8,
            byte(change, "track")?,
            number(change, "sector")? as usize,
        ))
    };
    match op {
        "write" => {
            let (side, track, index) = place(change)?;
            let bytes: Vec<u8> = change["bytes"]
                .as_array()
                .ok_or_else(|| CommandError::Invalid("disc-edit: `bytes` is missing".into()))?
                .iter()
                .map(|b| b.as_u64().and_then(|b| u8::try_from(b).ok()))
                .collect::<Option<_>>()
                .ok_or_else(|| CommandError::Invalid("disc-edit: `bytes` are bytes".into()))?;
            let copy = change["copy"].as_u64().unwrap_or(0) as usize;
            let offset = number(change, "offset")? as usize;
            change_disc(target, drive, |disc| {
                disc.write_sector_bytes(side, track, index, copy, offset, &bytes)
            })?;
            done()
        }
        "sector" => {
            let (side, track, index) = place(change)?;
            let flag = |key: &str| change[key].as_bool().unwrap_or(false);
            let edit = SectorEdit {
                c: byte(change, "c")?,
                h: byte(change, "h")?,
                r: byte(change, "r")?,
                n: byte(change, "n")?,
                deleted: flag("deleted"),
                id_error: flag("id_error"),
                data_error: flag("data_error"),
                stored: number(change, "stored")? as usize,
            };
            change_disc(target, drive, |disc| disc.edit_sector(side, track, index, &edit))?;
            said(format!("track {track}: sector &{:02X} changed", edit.r))
        }
        "add-copy" | "remove-copy" => {
            let (side, track, index) = place(change)?;
            let copies = change_disc(target, drive, |disc| {
                disc.sector_copies(side, track, index, op == "add-copy")
            })?;
            said(format!("track {track}: {copies} copies of the sector"))
        }
        "delete" => {
            let list = files(change)?;
            change_disc(target, drive, |disc| {
                list.iter().try_for_each(|file| amsdos::delete_file(disc, file))
            })?;
            said(format!("{} deleted", list.join(", ")))
        }
        "rename" => {
            let (file, to) = (text(change, "file")?, text(change, "to")?);
            change_disc(target, drive, |disc| amsdos::rename_file(disc, file, to))?;
            said(format!("{file} renamed {to}"))
        }
        "attributes" => {
            let file = text(change, "file")?;
            let (read_only, system) = (
                change["read_only"].as_bool().unwrap_or(false),
                change["system"].as_bool().unwrap_or(false),
            );
            change_disc(target, drive, |disc| {
                amsdos::set_attributes(disc, file, read_only, system)
            })?;
            done()
        }
        "header" => {
            let file = text(change, "file")?;
            let (file_type, load, exec) = (
                byte(change, "type")?,
                number(change, "load")? as u16,
                number(change, "exec")? as u16,
            );
            change_disc(target, drive, |disc| {
                amsdos::set_header(disc, file, file_type, load, exec)
            })?;
            done()
        }
        "copy" => {
            let list = files(change)?;
            let to = drive_named(&serde_json::json!({ "drive": text(change, "to")? }))?;
            if to.0 == drive.0 {
                return Err(CommandError::Invalid("copy: to the other drive".into()));
            }
            let source = disc_of(target, drive)?;
            let contents = list
                .iter()
                .map(|file| amsdos::read_file(source, file, true).map(|bytes| (file, bytes)))
                .collect::<Result<Vec<_>, _>>()
                .map_err(failed)?;
            change_disc(target, to, |disc| {
                contents
                    .iter()
                    .try_for_each(|(file, bytes)| amsdos::add_file(disc, file, bytes, false))
            })?;
            said(format!("{} copied to drive {}", list.join(", "), to.1))
        }
        "export" => {
            let list = files(change)?;
            let header = change["header"].as_bool().unwrap_or(true);
            let source = disc_of(target, drive)?;
            let contents = list
                .iter()
                .map(|file| {
                    let name = file.rsplit(':').next().unwrap_or(file).to_owned();
                    amsdos::read_file(source, file, header).map(|bytes| (name, bytes))
                })
                .collect::<Result<Vec<_>, _>>()
                .map_err(failed)?;
            match change["folder"].as_str() {
                Some(folder) if target.has_file_system() => {
                    for (name, bytes) in &contents {
                        let path = std::path::Path::new(folder).join(name);
                        std::fs::write(&path, bytes)
                            .map_err(|e| failed(format!("{}: {e}", path.display())))?;
                    }
                    said(format!("{} written in {folder}", list.join(", ")))
                }
                _ => {
                    for (name, data) in contents {
                        target.request(HostRequest::SaveFile { name, data })?;
                    }
                    done()
                }
            }
        }
        other => Err(CommandError::Invalid(format!("disc-edit: no change `{other}`"))),
    }
}

/// The AMSDOS name of a file of the host: its name cut to 8 characters, its extension to 3, in
/// capitals, without the characters AMSDOS refuses.
pub(super) fn amsdos_name(host_name: &str) -> String {
    let file = host_name.rsplit(['/', '\\']).next().unwrap_or(host_name);
    let keep = |part: &str, len: usize| -> String {
        part.chars()
            .filter(|c| c.is_ascii_graphic() && !"<>.,;:=?*[]\"|".contains(*c))
            .take(len)
            .collect::<String>()
            .to_ascii_uppercase()
    };
    match file.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => {
            let extension = keep(extension, 3);
            let stem = keep(stem, 8);
            if extension.is_empty() {
                stem
            } else {
                format!("{stem}.{extension}")
            }
        }
        _ => keep(file, 8),
    }
}

/// `drive-x-import-file`: a file of the host on the disc of the drive. Its argument is the file,
/// or JSON `{path, name, user, header}`: the AMSDOS name (by default the host's name, cut), the
/// user (0) and whether a binary header is added to data without one (false).
pub(super) fn import(
    target: &mut dyn CommandTarget,
    drive: FdcDrive,
    letter: char,
    arg: &Arg,
) -> CommandResult {
    let (source, name, user, header) = match arg {
        Arg::Text(json) if json.trim_start().starts_with('{') => {
            let options: Value = serde_json::from_str(json)
                .map_err(|e| CommandError::Invalid(format!("import: {e}")))?;
            let path = text(&options, "path")?;
            (
                Arg::Path(path.into()),
                options["name"].as_str().map(str::to_owned),
                options["user"].as_u64().unwrap_or(0).min(15),
                options["header"].as_bool().unwrap_or(false),
            )
        }
        other => (other.clone(), None, 0, false),
    };
    let (host_name, data) = source.bytes()?;
    let name = name.unwrap_or_else(|| amsdos_name(&host_name));
    let key = format!("{user}:{name}");
    change_disc(target, (drive, letter), |disc| {
        amsdos::add_file(disc, &key, &data, header)
    })?;
    said(format!("{name} written on the disc of drive {letter}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_names_become_amsdos_names() {
        assert_eq!(amsdos_name("/tmp/my program.bin"), "MYPROGRA.BIN");
        assert_eq!(amsdos_name("C:\\x\\loader.basic"), "LOADER.BAS");
        assert_eq!(amsdos_name("README"), "README");
        assert_eq!(amsdos_name(".hidden"), "HIDDEN");
    }

    /// A formatted DATA disc: 40 tracks of 9 sectors &C1-&C9, filled with &E5.
    fn data_disc() -> DiscImage {
        use bemu_media::disc_image::{Sector, Track};
        let mut disc = DiscImage::new(40, 1);
        for track in 0..40 {
            let sectors = [0xc1, 0xc6, 0xc2, 0xc7, 0xc3, 0xc8, 0xc4, 0xc9, 0xc5]
                .iter()
                .map(|&r| Sector::new(track, 0, r, 2, 0xe5))
                .collect();
            disc.set_track(0, track, Track { track, head: 0, gap3: 0x4e, filler: 0xe5, sectors })
                .unwrap();
        }
        disc
    }

    fn run_edit(target: &mut dyn CommandTarget, change: serde_json::Value) -> CommandResult {
        Command::with_arg("disc-edit", Arg::Text(change.to_string()))
            .unwrap()
            .execute(target)
    }

    /// A machine on a host with files.
    #[derive(Default)]
    struct Host(super::super::Mb);

    impl CommandTarget for Host {
        fn motherboard(&self) -> &super::super::Mb {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut super::super::Mb {
            &mut self.0
        }
        fn has_file_system(&self) -> bool {
            true
        }
    }

    #[test]
    fn the_disc_editor_changes_the_files_and_sectors_of_a_drive() {
        let mut target = Host::default();
        target.0.fdc_mut().insert_image(FdcDrive::A, Some(data_disc()));
        target.0.fdc_mut().insert_image(FdcDrive::B, Some(data_disc()));
        let folder = std::env::temp_dir().join(format!("bemu-disc-editor-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let host_file = folder.join("my program.bin");
        std::fs::write(&host_file, [1u8, 2, 3]).unwrap();

        // a file of the host, with a header added
        let import = json!({ "path": host_file, "header": true }).to_string();
        Command::with_arg("drive-a-import-file", Arg::Text(import))
            .unwrap()
            .execute(&mut target)
            .unwrap();
        assert!(target.0.fdc().is_modified(FdcDrive::A));
        let disc = target.0.fdc().image(FdcDrive::A).unwrap();
        let files = amsdos::catalogue(disc).unwrap().files;
        assert_eq!(files[0].key(), "0:MYPROGRA.BIN");
        assert_eq!(files[0].header.as_ref().unwrap().length, 3);

        run_edit(&mut target, json!({ "op": "header", "drive": "a", "file": "0:MYPROGRA.BIN", "type": 2, "load": 0x4000, "exec": 0x4001 })).unwrap();
        run_edit(&mut target, json!({ "op": "attributes", "drive": "a", "file": "0:MYPROGRA.BIN", "read_only": true, "system": false })).unwrap();
        run_edit(&mut target, json!({ "op": "rename", "drive": "a", "file": "0:MYPROGRA.BIN", "to": "PROG.BIN" })).unwrap();
        run_edit(&mut target, json!({ "op": "copy", "drive": "a", "files": ["0:PROG.BIN"], "to": "b" })).unwrap();
        let b = amsdos::catalogue(target.0.fdc().image(FdcDrive::B).unwrap()).unwrap();
        assert_eq!(b.files[0].name, "PROG.BIN");
        assert_eq!(b.files[0].header.as_ref().unwrap().load, 0x4000);
        assert!(!b.files[0].read_only, "a copy is a new file");

        // exported without its header
        run_edit(&mut target, json!({ "op": "export", "drive": "a", "files": ["0:PROG.BIN"], "folder": folder, "header": false })).unwrap();
        assert_eq!(std::fs::read(folder.join("PROG.BIN")).unwrap(), [1, 2, 3]);

        run_edit(&mut target, json!({ "op": "delete", "drive": "a", "files": ["0:PROG.BIN"] })).unwrap();
        assert!(amsdos::catalogue(target.0.fdc().image(FdcDrive::A).unwrap()).unwrap().files.is_empty());
        let error = run_edit(&mut target, json!({ "op": "delete", "drive": "a", "files": ["0:PROG.BIN"] }));
        assert!(error.is_err());

        // the sectors: a byte, the ID and flags, a copy
        run_edit(&mut target, json!({ "op": "write", "drive": "a", "track": 3, "sector": 0, "offset": 2, "bytes": [0xab, 0xcd] })).unwrap();
        run_edit(&mut target, json!({ "op": "sector", "drive": "a", "track": 3, "sector": 0, "c": 3, "h": 0, "r": 0xc1, "n": 2,
                                     "deleted": true, "data_error": true, "stored": 512 })).unwrap();
        run_edit(&mut target, json!({ "op": "add-copy", "drive": "a", "track": 3, "sector": 0 })).unwrap();
        let sector = &target.0.fdc().image(FdcDrive::A).unwrap().track(0, 3).unwrap().sectors[0];
        assert_eq!(&sector.data[2..4], &[0xab, 0xcd]);
        assert_eq!((sector.copies(), &sector.data[514..516]), (2, &[0xab, 0xcd][..]));
        let flags = SectorEdit::of(sector);
        assert!(flags.deleted && flags.data_error && !flags.id_error);

        assert!(run_edit(&mut target, json!({ "op": "nothing", "drive": "a" })).is_err());
        target.0.fdc_mut().insert_image(FdcDrive::B, None);
        assert!(run_edit(&mut target, json!({ "op": "delete", "drive": "b", "files": ["X"] })).is_err());
        std::fs::remove_dir_all(folder).ok();
    }
}

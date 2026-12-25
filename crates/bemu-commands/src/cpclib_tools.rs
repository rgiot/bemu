//! cpclib-lsp and bndbuild downloaded from cpclib's releases, for a machine without them: kept in
//! bemu's folder, looked at again once a day. What is downloaded is checked against the digest the
//! release gives.

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

/// The release: its files, their addresses and digests.
const RELEASE: &str = "https://api.github.com/repos/cpcsdk/rust.cpclib/releases/tags/latest";
/// The editor's extension, which has cpclib-lsp for every system: some are not files of the release.
const EXTENSION: &str = "cpclib-vscode.vsix";
/// Seconds between two looks at the release.
const LOOK: u64 = 24 * 3600;
/// No tool is as big.
const MOST: u64 = 400 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Lsp,
    Bndbuild,
}

/// Where a download is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum State {
    /// Not asked since bemu started.
    Idle,
    /// Bytes had, of so many (0: not known yet).
    Running(u64, u64),
    /// The tool is there, the release's.
    Done,
    Failed(String),
}

static STATES: Mutex<[State; 2]> = Mutex::new([State::Idle, State::Idle]);

pub fn state(tool: Tool) -> State {
    STATES.lock().map_or(State::Idle, |states| states[tool as usize].clone())
}

fn set(tool: Tool, state: State) {
    if let Ok(mut states) = STATES.lock() {
        states[tool as usize] = state;
    }
}

impl Tool {
    pub fn name(self) -> &'static str {
        match self {
            Self::Lsp => "cpclib-lsp",
            Self::Bndbuild => "bndbuild",
        }
    }

    /// Where it is kept once downloaded.
    fn path(self) -> Option<PathBuf> {
        let name = format!("{}{}", self.name(), std::env::consts::EXE_SUFFIX);
        Some(folder()?.join(name))
    }

    /// It, if it was downloaded.
    pub fn downloaded(self) -> Option<PathBuf> {
        self.path().filter(|program| program.is_file())
    }

    /// Whether the release was not looked at for a day.
    pub fn due(self) -> bool {
        let checked = folder().and_then(|folder| Kept::read(&folder, self)).map_or(0, |kept| kept.checked);
        self.downloaded().is_none() || now().abs_diff(checked) > LOOK
    }

    /// Get it, or what replaced it in the release, in the background; [`state`] tells the rest.
    pub fn download(self) {
        {
            let Ok(mut states) = STATES.lock() else { return };
            if matches!(states[self as usize], State::Running(..)) {
                return;
            }
            states[self as usize] = State::Running(0, 0);
        }
        std::thread::spawn(move || {
            let got = folder()
                .ok_or_else(|| "bemu has no folder of its own here".to_owned())
                .and_then(|folder| get(self, &folder));
            set(self, got.map_or_else(State::Failed, |()| State::Done));
        });
    }
}

fn folder() -> Option<PathBuf> {
    crate::session_store::config_dir().map(|dir| dir.join("tools"))
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What is known of a tool downloaded.
struct Kept {
    /// The digest of the release's file it is from.
    digest: String,
    /// When the release was last looked at.
    checked: u64,
    /// Why that file is of no use here (it asks a newer system): it is not downloaded again.
    trouble: Option<String>,
}

impl Kept {
    fn file(tool: Tool) -> String {
        format!("{}.json", tool.name())
    }

    fn read(folder: &Path, tool: Tool) -> Option<Self> {
        let text = std::fs::read(folder.join(Self::file(tool))).ok()?;
        let kept: serde_json::Value = serde_json::from_slice(&text).ok()?;
        Some(Self {
            digest: kept["digest"].as_str()?.to_owned(),
            checked: kept["checked"].as_u64()?,
            trouble: kept["trouble"].as_str().map(str::to_owned),
        })
    }

    fn write(&self, folder: &Path, tool: Tool) -> Result<(), String> {
        let text = serde_json::json!({
            "digest": self.digest, "checked": self.checked, "trouble": self.trouble,
        }).to_string();
        crate::session_store::write(folder, &Self::file(tool), text.as_bytes())
    }
}

/// A file of the release, and the one wanted in it if it is an archive.
#[derive(Debug, PartialEq, Eq)]
struct Asset {
    url: String,
    digest: String,
    size: u64,
    entry: Option<String>,
}

/// The file of the release `tool` is in, for the system `os` on `arch`: its own archive, else what
/// the releases had before (the program itself, the editor's extension).
fn asset(release: &serde_json::Value, tool: Tool, os: &str, arch: &str) -> Result<Asset, String> {
    let name = tool.name();
    let none = || format!("cpclib's release has no {name} for {os} on {arch}");
    let (system, exe, alone, packed) = match (os, arch) {
        ("windows", "x86_64") => ("windows-x86_64.zip", ".exe", ".exe", "windows"),
        ("windows", "aarch64") => ("windows-aarch64.zip", ".exe", "-windows-aarch64.exe", "windows-arm64"),
        // one program for both processors
        ("macos", "x86_64" | "aarch64") => ("macos-universal.tar.gz", "", "-macos", "macos"),
        ("linux", "x86_64") => ("linux-x86_64.tar.gz", "", "", "linux"),
        ("linux", "aarch64") => ("linux-aarch64.tar.gz", "", "-linux-aarch64", "linux-arm64"),
        _ => return Err(none()),
    };
    let find = |file: &str, entry: Option<String>| {
        let asset = release["assets"].as_array()?.iter().find(|asset| asset["name"] == file)?;
        Some(Asset {
            url: asset["browser_download_url"].as_str()?.to_owned(),
            digest: asset["digest"].as_str()?.strip_prefix("sha256:")?.to_ascii_lowercase(),
            size: asset["size"].as_u64()?,
            entry,
        })
    };
    let program = format!("{name}{exe}");
    find(&format!("{name}-{system}"), Some(program.clone()))
        .or_else(|| find(&format!("{name}{alone}"), None))
        .or_else(|| (tool == Tool::Lsp).then(|| find(EXTENSION, Some(format!("extension/bin/{packed}/{program}"))))?)
        .ok_or_else(none)
}

fn get(tool: Tool, folder: &Path) -> Result<(), String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .user_agent("bemu")
        .build();
    let release = agent.get(RELEASE).call().map_err(|e| format!("cpclib's release: {e}"))?;
    let release = serde_json::from_reader(release.into_reader()).map_err(|e| format!("cpclib's release: {e}"))?;
    let asset = asset(&release, tool, std::env::consts::OS, std::env::consts::ARCH)?;
    let program = folder.join(format!("{}{}", tool.name(), std::env::consts::EXE_SUFFIX));
    let known = Kept::read(folder, tool).filter(|kept| kept.digest == asset.digest);
    let mut trouble = known.as_ref().and_then(|kept| kept.trouble.clone());
    if trouble.is_none() && !(known.is_some() && program.is_file()) {
        let url = &asset.url;
        let mut reader = agent.get(url).call().map_err(|e| format!("{url}: {e}"))?.into_reader().take(MOST);
        let mut bytes = Vec::new();
        let mut piece = vec![0; 256 << 10];
        loop {
            let had = reader.read(&mut piece).map_err(|e| format!("{url}: {e}"))?;
            if had == 0 {
                break;
            }
            bytes.extend_from_slice(&piece[..had]);
            set(tool, State::Running(bytes.len() as u64, asset.size));
        }
        let bytes = unpack(bytes, &asset)?;
        trouble = install(&bytes, &program)?;
    }
    Kept { digest: asset.digest, checked: now(), trouble: trouble.clone() }.write(folder, tool)?;
    trouble.map_or(Ok(()), Err)
}

/// The program in the file `bytes`, once it is known to be the release's.
fn unpack(bytes: Vec<u8>, asset: &Asset) -> Result<Vec<u8>, String> {
    let digest: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
    if digest != asset.digest {
        return Err(format!("{}: not the file the release announces, left out", asset.url));
    }
    let Some(entry) = &asset.entry else { return Ok(bytes) };
    let mut content = Vec::new();
    if asset.url.ends_with(".tar.gz") {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(Cursor::new(bytes)));
        for file in tar.entries().map_err(|e| e.to_string())? {
            let file = file.map_err(|e| e.to_string())?;
            if file.path().is_ok_and(|path| path.file_name() == Path::new(entry).file_name()) {
                file.take(MOST).read_to_end(&mut content).map_err(|e| format!("{entry}: {e}"))?;
                return Ok(content);
            }
        }
        return Err(format!("{}: no {entry} in it", asset.url));
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let file = zip.by_name(entry).map_err(|e| format!("{entry}: {e}"))?;
    file.take(MOST).read_to_end(&mut content).map_err(|e| format!("{entry}: {e}"))?;
    Ok(content)
}

/// `bytes` put at `program`, if they run on this machine; else why they do not.
fn install(bytes: &[u8], program: &Path) -> Result<Option<String>, String> {
    let failed = |e: std::io::Error| format!("{}: {e}", program.display());
    let folder = program.parent().ok_or("no folder")?;
    std::fs::create_dir_all(folder).map_err(failed)?;
    // whole and tried, then in place: the one in use stays until then
    let name = program.file_name().ok_or("no name")?.to_string_lossy();
    let partial = folder.join(format!("new-{name}"));
    std::fs::write(&partial, bytes).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&partial, std::fs::Permissions::from_mode(0o755)).map_err(failed)?;
    }
    if let Some(trouble) = refused(&partial) {
        let _ = std::fs::remove_file(&partial);
        return Ok(Some(trouble));
    }
    std::fs::rename(&partial, program).map_err(failed)?;
    Ok(None)
}

/// Why `program` does not start.
fn refused(program: &Path) -> Option<String> {
    let mut command = std::process::Command::new(program);
    command.arg("--version").stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // no console
        command.creation_flags(0x0800_0000);
    }
    let mut tries = 0;
    let output = loop {
        match command.output() {
            // another thread starting a program holds the file just written for a moment
            Err(e) if e.kind() == std::io::ErrorKind::ExecutableFileBusy && tries < 50 => {
                tries += 1;
                std::thread::sleep(Duration::from_millis(20));
            }
            output => break output,
        }
    };
    let said = match output {
        Ok(output) if output.status.success() => return None,
        Ok(output) => String::from_utf8_lossy(&output.stderr).trim().to_owned(),
        Err(e) => e.to_string(),
    };
    Some(match said.split_once("version `GLIBC_").and_then(|(_, rest)| rest.split_once('\'')) {
        Some((version, _)) => {
            format!("cpclib's release is built for a newer Linux than this one (it asks glibc {version})")
        }
        None => format!("cpclib's release does not start on this machine: {said}"),
    })
}

#[cfg(test)]
mod test {
    use super::*;

    fn release(files: &[&str]) -> serde_json::Value {
        let assets: Vec<_> = files
            .iter()
            .map(|name| {
                serde_json::json!({
                    "name": name, "browser_download_url": format!("https://x/{name}"),
                    "digest": "sha256:AB", "size": 3,
                })
            })
            .collect();
        serde_json::json!({ "assets": assets })
    }

    #[test]
    fn each_system_has_its_file() {
        const SYSTEMS: [(&str, &str, &str, &str); 6] = [
            ("linux", "x86_64", "linux-x86_64.tar.gz", ""),
            ("linux", "aarch64", "linux-aarch64.tar.gz", ""),
            ("macos", "x86_64", "macos-universal.tar.gz", ""),
            ("macos", "aarch64", "macos-universal.tar.gz", ""),
            ("windows", "x86_64", "windows-x86_64.zip", ".exe"),
            ("windows", "aarch64", "windows-aarch64.zip", ".exe"),
        ];
        let of = |release: &serde_json::Value, tool, os, arch| {
            asset(release, tool, os, arch).map(|asset| (asset.url.replace("https://x/", ""), asset.entry))
        };
        let own = |name: &str| Ok((name.to_owned(), None));
        let packed = |file: &str, entry: &str| Ok((file.to_owned(), Some(entry.to_owned())));
        for tool in [Tool::Lsp, Tool::Bndbuild] {
            for (os, arch, system, exe) in SYSTEMS {
                let archive = format!("{}-{system}", tool.name());
                // the old file is not looked at
                let release = release(&[tool.name(), &format!("{}.exe", tool.name()), EXTENSION, &archive]);
                assert_eq!(of(&release, tool, os, arch), packed(&archive, &format!("{}{exe}", tool.name())));
            }
        }
        // a release before the archives
        let before = release(&["bndbuild", "bndbuild.exe", "bndbuild-linux-aarch64", "cpclib-lsp.exe", EXTENSION]);
        assert_eq!(of(&before, Tool::Bndbuild, "linux", "x86_64"), own("bndbuild"));
        assert_eq!(of(&before, Tool::Bndbuild, "linux", "aarch64"), own("bndbuild-linux-aarch64"));
        assert_eq!(of(&before, Tool::Lsp, "windows", "x86_64"), own("cpclib-lsp.exe"));
        let lsp = |os, arch| of(&before, Tool::Lsp, os, arch);
        assert_eq!(lsp("linux", "aarch64"), packed(EXTENSION, "extension/bin/linux-arm64/cpclib-lsp"));
        assert_eq!(lsp("macos", "aarch64"), packed(EXTENSION, "extension/bin/macos/cpclib-lsp"));
        assert!(of(&before, Tool::Bndbuild, "macos", "aarch64").is_err());
        assert!(lsp("linux", "arm").is_err());
    }

    #[test]
    fn only_the_file_announced_is_taken_if_it_runs() {
        let folder = std::env::temp_dir().join(format!("bemu-tools-test-{}", std::process::id()));
        let program = folder.join("tool");
        let mut asset = Asset {
            url: "https://x/tool".into(),
            // of "abc"
            digest: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".into(),
            size: 3,
            entry: None,
        };
        assert!(unpack(b"abd".to_vec(), &asset).is_err());
        assert_eq!(unpack(b"abc".to_vec(), &asset).unwrap(), b"abc");
        asset.entry = Some("extension/bin/linux/cpclib-lsp".into());
        assert!(unpack(b"abc".to_vec(), &asset).is_err(), "not an archive");
        // a tar's program
        let gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        let mut tar = tar::Builder::new(gz);
        let mut header = tar::Header::new_gnu();
        header.set_size(3);
        header.set_cksum();
        tar.append_data(&mut header, "cpclib-lsp", &b"abc"[..]).unwrap();
        let packed = tar.into_inner().unwrap().finish().unwrap();
        asset.url = "https://x/cpclib-lsp-linux-x86_64.tar.gz".into();
        asset.digest = Sha256::digest(&packed).iter().map(|byte| format!("{byte:02x}")).collect();
        asset.entry = Some("cpclib-lsp".into());
        assert_eq!(unpack(packed.clone(), &asset).unwrap(), b"abc");
        asset.entry = Some("bndbuild".into());
        assert!(unpack(packed, &asset).is_err());
        // one that starts is put in place, one that does not leaves it there
        #[cfg(unix)]
        {
            let good = b"#!/bin/sh\nexit 0\n";
            assert_eq!(install(good, &program).unwrap(), None);
            let bad = b"#!/bin/sh\necho \"x: version \\`GLIBC_9.99' not found\" >&2\nexit 1\n";
            assert!(install(bad, &program).unwrap().unwrap().contains("glibc 9.99"));
            assert_eq!(std::fs::read(&program).unwrap(), good);
            assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// The release itself.
    #[test]
    #[ignore = "downloads cpclib-lsp and bndbuild"]
    fn the_release_has_the_tools() {
        let release = ureq::get(RELEASE).call().unwrap().into_reader();
        let release: serde_json::Value = serde_json::from_reader(release).unwrap();
        for os in ["linux", "macos", "windows"] {
            for arch in ["x86_64", "aarch64"] {
                for tool in [Tool::Lsp, Tool::Bndbuild] {
                    asset(&release, tool, os, arch).unwrap();
                }
            }
        }
        let folder = std::env::temp_dir().join(format!("bemu-release-test-{}", std::process::id()));
        for tool in [Tool::Lsp, Tool::Bndbuild] {
            // a release this machine is too old for says so, and is not downloaded twice
            if let Err(why) = get(tool, &folder) {
                assert!(why.contains("glibc"), "{why}");
                let started = std::time::Instant::now();
                assert_eq!(get(tool, &folder), Err(why));
                assert!(started.elapsed() < Duration::from_secs(5));
                continue;
            }
            let program = folder.join(format!("{}{}", tool.name(), std::env::consts::EXE_SUFFIX));
            // again: nothing to download
            let before = std::fs::metadata(&program).unwrap().modified().unwrap();
            get(tool, &folder).unwrap();
            assert_eq!(std::fs::metadata(&program).unwrap().modified().unwrap(), before);
        }
        let _ = std::fs::remove_dir_all(&folder);
    }
}

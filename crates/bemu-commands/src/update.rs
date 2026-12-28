//! bemu replaced by a newer one of its releases on GitHub (`--update`, Help > Update): the last
//! release, or the last build of master (the release tagged `latest`, which every push on master
//! refreshes). The archive of this system is downloaded, checked against the digest the release
//! announces, and its program takes the place of the one that runs; the next start is the new one.

use std::io::{Cursor, Read};
use std::sync::Mutex;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

const RELEASES: &str = "https://api.github.com/repos/rgiot/bemu/releases?per_page=30";
/// The tag of the build of master's last commit.
const LATEST: &str = "latest";
/// More than any archive of bemu.
const MOST: u64 = 512 << 20;

/// The commit this program was built from, where its build knew it (the releases' do).
pub const COMMIT: &str = env!("BEMU_COMMIT");

/// Which release.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// The last release with a version; the build of master while there is none.
    Release,
    /// The build of master's last commit.
    Latest,
}

/// A release's archive for a system.
#[derive(Debug, PartialEq, Eq)]
struct Found {
    tag: String,
    /// The commit the release was built from, when it says so.
    commit: Option<String>,
    url: String,
    /// The SHA-256 the release announces, when it does.
    digest: Option<String>,
    /// The program's name in the archive.
    program: &'static str,
}

/// The name of the archive for `os` on `arch`, and of the program in it.
fn archive(os: &str, arch: &str) -> Option<(&'static str, &'static str)> {
    Some(match (os, arch) {
        ("linux", "x86_64") => ("bemu-linux-x86_64.tar.gz", "bemu"),
        ("macos", "aarch64") => ("bemu-macos-arm64.tar.gz", "bemu"),
        ("windows", "x86_64") => ("bemu-windows-x86_64.zip", "bemu.exe"),
        ("windows", "aarch64") => ("bemu-windows-aarch64.zip", "bemu.exe"),
        _ => return None,
    })
}

/// The commit a release was built from: its notes link the tree, else its target when that is a
/// commit and not a branch.
fn commit_of(release: &Value) -> Option<String> {
    let hex = |text: &str| {
        let commit: String = text.chars().take_while(char::is_ascii_hexdigit).collect();
        (commit.len() == 40).then_some(commit)
    };
    let body = release["body"].as_str().unwrap_or_default();
    body.split("/tree/")
        .skip(1)
        .find_map(hex)
        .or_else(|| release["target_commitish"].as_str().filter(|target| target.len() == 40).and_then(hex))
}

/// The release of `channel` among `releases` (GitHub's list, the newest first), with its archive
/// for `os` on `arch`.
fn find(releases: &Value, channel: Channel, os: &str, arch: &str) -> Result<Found, String> {
    let (name, program) = archive(os, arch).ok_or_else(|| format!("bemu's releases have no build for {os} on {arch}"))?;
    let list = releases.as_array().ok_or("GitHub's answer is not a list of releases")?;
    let published = |release: &&Value| release["draft"].as_bool() != Some(true);
    let tagged = |release: &&Value| release["tag_name"].as_str() != Some(LATEST);
    let latest = || list.iter().filter(published).find(|release| !tagged(release));
    let release = match channel {
        Channel::Release => list.iter().filter(published).find(tagged).or_else(latest),
        Channel::Latest => latest(),
    }
    .ok_or("bemu has no release there yet")?;
    let tag = release["tag_name"].as_str().unwrap_or_default().to_owned();
    let asset = release["assets"]
        .as_array()
        .and_then(|assets| assets.iter().find(|asset| asset["name"].as_str() == Some(name)))
        .ok_or_else(|| format!("the release {tag} has no {name}"))?;
    Ok(Found {
        commit: commit_of(release),
        url: asset["browser_download_url"].as_str().ok_or("an archive without its address")?.to_owned(),
        digest: asset["digest"].as_str().and_then(|digest| digest.strip_prefix("sha256:")).map(str::to_ascii_lowercase),
        program,
        tag,
    })
}

/// The program of the archive `bytes` downloaded for `found`, once it is the one announced.
fn program_of(bytes: &[u8], found: &Found) -> Result<Vec<u8>, String> {
    if let Some(announced) = &found.digest {
        let digest: String = Sha256::digest(bytes).iter().map(|byte| format!("{byte:02x}")).collect();
        if &digest != announced {
            return Err(format!("{}: not the file the release announces, left out", found.url));
        }
    }
    let mut program = Vec::new();
    let missing = || format!("{}: no {} in it", found.url, found.program);
    if found.url.ends_with(".tar.gz") {
        let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(Cursor::new(bytes)));
        for file in tar.entries().map_err(|e| e.to_string())? {
            let file = file.map_err(|e| e.to_string())?;
            if file.path().is_ok_and(|path| path.file_name().is_some_and(|name| name == found.program)) {
                file.take(MOST).read_to_end(&mut program).map_err(|e| e.to_string())?;
                return Ok(program);
            }
        }
        return Err(missing());
    }
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let file = zip.by_name(found.program).map_err(|_| missing())?;
    file.take(MOST).read_to_end(&mut program).map_err(|e| e.to_string())?;
    Ok(program)
}

/// `commit` as the messages write it.
fn short(commit: &str) -> &str {
    &commit[..commit.len().min(8)]
}

/// Replace this program by the one of `channel`'s release, `say`ing each step. What it answers
/// is for the person: the program was replaced, or was that release's already.
pub fn run(channel: Channel, say: &mut dyn FnMut(String)) -> Result<String, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(60))
        .user_agent("bemu")
        .build();
    say("looking at bemu's releases".into());
    let releases = agent.get(RELEASES).call().map_err(|e| format!("bemu's releases: {e}"))?;
    let releases: Value =
        serde_json::from_reader(releases.into_reader()).map_err(|e| format!("bemu's releases: {e}"))?;
    let found = find(&releases, channel, std::env::consts::OS, std::env::consts::ARCH)?;
    let built = found.commit.as_deref().map_or(String::new(), |commit| format!(" ({})", short(commit)));
    if !COMMIT.is_empty() && found.commit.as_deref() == Some(COMMIT) {
        return Ok(format!("bemu is up to date: this is the release {}{built}", found.tag));
    }
    say(format!("downloading the release {}{built}", found.tag));
    let mut bytes = Vec::new();
    agent
        .get(&found.url)
        .call()
        .map_err(|e| format!("{}: {e}", found.url))?
        .into_reader()
        .take(MOST)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("{}: {e}", found.url))?;
    let program = program_of(&bytes, &found)?;
    // beside nothing of the user's: the program is copied over this one, then this file goes
    let new = std::env::temp_dir().join(format!("bemu-update-{}{}", std::process::id(), std::env::consts::EXE_SUFFIX));
    let failed = |e: std::io::Error| format!("{}: {e}", new.display());
    std::fs::write(&new, &program).map_err(failed)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755)).map_err(failed)?;
    }
    let replaced = self_replace::self_replace(&new);
    let _ = std::fs::remove_file(&new);
    replaced.map_err(|e| format!("bemu's program could not be replaced: {e}"))?;
    Ok(format!("bemu is updated to the release {}{built}: the next start is the new one", found.tag))
}

/// The update asked from the menus: it runs in the background.
static RUNNING: Mutex<bool> = Mutex::new(false);
static FINISHED: Mutex<Option<Result<String, String>>> = Mutex::new(None);

/// Start [`run`] in the background; false when one runs already. [`take_finished`] tells its end.
pub fn start(channel: Channel) -> bool {
    {
        let Ok(mut running) = RUNNING.lock() else { return false };
        if std::mem::replace(&mut *running, true) {
            return false;
        }
    }
    std::thread::spawn(move || {
        let result = run(channel, &mut |_| {});
        if let Ok(mut finished) = FINISHED.lock() {
            *finished = Some(result);
        }
        if let Ok(mut running) = RUNNING.lock() {
            *running = false;
        }
    });
    true
}

/// Whether an update asked from the menus runs.
pub fn running() -> bool {
    RUNNING.lock().is_ok_and(|running| *running)
}

/// How the update started by [`start`] ended, once.
pub fn take_finished() -> Option<Result<String, String>> {
    FINISHED.lock().ok()?.take()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const COMMIT_A: &str = "0123456789abcdef0123456789abcdef01234567";
    const COMMIT_B: &str = "89abcdef0123456789abcdef0123456789abcdef";

    fn release(tag: &str, commit: &str, draft: bool) -> Value {
        let asset = |name: &str| json!({
            "name": name,
            "browser_download_url": format!("https://example.invalid/{tag}/{name}"),
            "digest": "sha256:AB12",
        });
        json!({
            "tag_name": tag,
            "draft": draft,
            "target_commitish": "master",
            "body": format!("notes\n- https://github.com/rgiot/bemu/tree/{commit}\n"),
            "assets": [asset("bemu-linux-x86_64.tar.gz"), asset("bemu-windows-x86_64.zip"), asset("bemu-web.zip")],
        })
    }

    #[test]
    fn the_last_release_with_a_version_is_the_release() {
        let releases = json!([
            release("latest", COMMIT_A, false),
            release("v2.0.0", COMMIT_B, true),
            release("v1.0.0", COMMIT_B, false),
            release("v0.9.0", COMMIT_A, false),
        ]);
        let found = find(&releases, Channel::Release, "linux", "x86_64").unwrap();
        assert_eq!(found.tag, "v1.0.0", "not the draft, not master's build");
        assert_eq!(found.commit.as_deref(), Some(COMMIT_B));
        assert_eq!(found.url, "https://example.invalid/v1.0.0/bemu-linux-x86_64.tar.gz");
        assert_eq!(found.digest.as_deref(), Some("ab12"));
        assert_eq!(found.program, "bemu");
        let found = find(&releases, Channel::Latest, "windows", "x86_64").unwrap();
        assert_eq!((found.tag.as_str(), found.program), ("latest", "bemu.exe"));
        assert_eq!(found.commit.as_deref(), Some(COMMIT_A));
    }

    #[test]
    fn master_s_build_is_the_release_while_there_is_no_other() {
        let releases = json!([release("latest", COMMIT_A, false)]);
        assert_eq!(find(&releases, Channel::Release, "linux", "x86_64").unwrap().tag, "latest");
        assert!(find(&json!([]), Channel::Release, "linux", "x86_64").is_err());
    }

    #[test]
    fn a_system_without_a_build_is_told() {
        let releases = json!([release("latest", COMMIT_A, false)]);
        let error = find(&releases, Channel::Latest, "freebsd", "x86_64").unwrap_err();
        assert!(error.contains("freebsd"), "{error}");
        // (a build the releases have, but not this one)
        let error = find(&releases, Channel::Latest, "macos", "aarch64").unwrap_err();
        assert!(error.contains("bemu-macos-arm64.tar.gz"), "{error}");
    }

    #[test]
    fn a_release_s_commit_is_its_notes_or_its_target() {
        let mut release = release("latest", COMMIT_A, false);
        release["body"] = json!("no link");
        assert_eq!(commit_of(&release), None, "a branch is not a commit");
        release["target_commitish"] = json!(COMMIT_B);
        assert_eq!(commit_of(&release).as_deref(), Some(COMMIT_B));
    }

    #[test]
    fn the_program_is_taken_out_of_the_archive_announced() {
        // a tar.gz as the releases' are: the files under "./"
        let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
        for (name, content) in [("./README.md", &b"read me"[..]), ("./bemu", &b"the program"[..])] {
            let mut header = tar::Header::new_gnu();
            header.set_size(content.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            tar.append_data(&mut header, name, content).unwrap();
        }
        let bytes = tar.into_inner().unwrap().finish().unwrap();
        let digest: String = Sha256::digest(&bytes).iter().map(|byte| format!("{byte:02x}")).collect();
        let mut found = Found {
            tag: "latest".into(),
            commit: None,
            url: "https://example.invalid/bemu-linux-x86_64.tar.gz".into(),
            digest: Some(digest),
            program: "bemu",
        };
        assert_eq!(program_of(&bytes, &found).unwrap(), b"the program");
        found.digest = Some("00".into());
        assert!(program_of(&bytes, &found).unwrap_err().contains("not the file"));
        // a zip, as Windows' are
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        use std::io::Write;
        zip.start_file("bemu.exe", zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(b"the windows program").unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let found = Found { url: "https://example.invalid/bemu-windows-x86_64.zip".into(), digest: None, program: "bemu.exe", ..found };
        assert_eq!(program_of(&bytes, &found).unwrap(), b"the windows program");
    }
}

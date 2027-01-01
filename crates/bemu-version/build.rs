//! The commit of the build, and the tag of the version it is (`v1.0.0`), if it is one.

use std::path::Path;
use std::process::Command;

fn git(args: &[&str]) -> Option<String> {
    let output = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(output.stdout).ok()?.trim().to_owned();
    (output.status.success() && !text.is_empty()).then_some(text)
}

fn env(name: &str) -> Option<String> {
    println!("cargo:rerun-if-env-changed={name}");
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// The commit a crate of crates.io was packaged from (cargo writes it there).
fn packaged() -> Option<String> {
    let text = std::fs::read_to_string(".cargo_vcs_info.json").ok()?;
    let (_, rest) = text.split_once("\"sha1\"")?;
    Some(rest.split('"').nth(1)?.to_owned())
}

/// A tag of a version: `v1.0.0`, and not `latest`, which follows master.
fn is_version(tag: &str) -> bool {
    tag.strip_prefix('v').is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// The tag of a version on the commit checked out.
fn tag_here() -> Option<String> {
    let tags = git(&["tag", "--points-at", "HEAD", "--sort=-version:refname"])?;
    tags.lines().find(|tag| is_version(tag)).map(str::to_owned)
}

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    // GitHub's builds say it: what a pull request has checked out is a merge nobody pushed
    let asked = env("BEMU_BUILT_FROM");
    let tagged = env("GITHUB_REF").and_then(|name| name.strip_prefix("refs/tags/").map(str::to_owned));
    let (commit, tag) = if let Some(commit) = packaged() {
        (Some(commit), None)
    } else {
        // (a commit, a checkout, a tag: compiled again; a path that is not there always would be)
        for name in ["HEAD", "logs/HEAD", "refs/tags", "packed-refs"] {
            if let Some(path) = git(&["rev-parse", "--git-path", name]).filter(|path| Path::new(path).exists()) {
                println!("cargo:rerun-if-changed={path}");
            }
        }
        let here = git(&["rev-parse", "HEAD"]);
        let tag = if asked.is_none() || asked == here { tag_here() } else { None };
        (asked.or(here), tagged.filter(|tag| is_version(tag)).or(tag))
    };
    let commit = commit.filter(|c| c.len() == 40 && c.bytes().all(|b| b.is_ascii_hexdigit())).unwrap_or_default();
    let tag = tag.unwrap_or_default();
    let name = match (tag.as_str(), commit.get(..8)) {
        ("", Some(short)) => short,
        ("", None) => "unknown build",
        (tag, _) => tag,
    };
    let url = if commit.is_empty() { String::new() } else { format!("https://github.com/rgiot/bemu/commit/{commit}") };
    let long = match (tag.as_str(), url.as_str()) {
        (_, "") => name.to_owned(),
        ("", url) => format!("{name} ({url})"),
        (tag, url) => format!("{tag}, commit {} ({url})", &commit[..8]),
    };
    for (key, value) in [("COMMIT", commit.as_str()), ("TAG", &tag), ("NAME", name), ("URL", &url), ("LONG", &long)] {
        println!("cargo:rustc-env=BEMU_VERSION_{key}={value}");
    }
}

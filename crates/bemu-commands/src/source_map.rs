//! The source map `basm --sourcemap` writes: the source line each address was assembled from.

use bemu_base::source_lines::{Row, SourceLines};

#[derive(serde::Deserialize)]
struct File {
    map: Map,
    /// The memory once the program is there, in base 64.
    #[serde(default)]
    image: String,
    #[serde(default)]
    breakpoints: Vec<MapBreakpoint>,
}

/// A `BREAKPOINT` of the source, or a label named `BRK...`.
#[derive(serde::Deserialize)]
struct MapBreakpoint {
    address: u16,
    page: u8,
    kind: serde_json::Value,
    /// More than an address: a condition, a size...
    details: Option<serde_json::Value>,
}

#[derive(serde::Deserialize)]
struct Map {
    files: Vec<String>,
    rows: Vec<MapRow>,
}

#[derive(serde::Deserialize)]
struct MapRow {
    file: u16,
    line: u32,
    logical: u32,
    physical: u32,
    page: u8,
    len: u16,
}

/// The lines `bytes` say, or a snapshot chunk's (`None`: it is neither).
pub fn read(bytes: &[u8]) -> Option<SourceLines> {
    if bytes.first() != Some(&b'{') {
        return SourceLines::from_chunk(bytes);
    }
    let File { map, image, .. } = serde_json::from_slice(bytes).ok()?;
    let image = base64(&image);
    let rows = map
        .rows
        .iter()
        .map(|row| Row {
            file: row.file,
            line: row.line,
            address: row.logical as u16,
            len: row.len,
            page: row.page,
            first: image.get(row.physical as usize).copied().unwrap_or(0),
        })
        .collect();
    Some(SourceLines::new(map.files, rows))
}

/// The breakpoints the source asks for in the source map `bytes`, each an address and its RAM page,
/// and how many others are not an address alone.
pub fn breakpoints(bytes: &[u8]) -> (Vec<(u16, u8)>, usize) {
    let Ok(file) = serde_json::from_slice::<File>(bytes) else {
        return Default::default();
    };
    let (plain, others): (Vec<_>, Vec<_>) = file
        .breakpoints
        .into_iter()
        .partition(|at| at.kind == "Execution" && at.details.is_none());
    (
        plain.iter().map(|at| (at.address, at.page)).collect(),
        others.len(),
    )
}

fn base64(text: &str) -> Vec<u8> {
    let digits: Vec<u32> = text
        .bytes()
        .filter_map(|c| {
            Some(u32::from(match c {
                b'A'..=b'Z' => c - b'A',
                b'a'..=b'z' => c - b'a' + 26,
                b'0'..=b'9' => c - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return None,
            }))
        })
        .collect();
    digits
        .chunks(4)
        .flat_map(|group| {
            let bits = group.iter().enumerate().fold(0, |bits, (at, digit)| bits | digit << (18 - 6 * at));
            [16, 8, 0].map(|shift| (bits >> shift) as u8).into_iter().take(group.len().saturating_sub(1))
        })
        .collect()
}

/// How many lines `was` and `now` have the same at their start, and after that at their end.
pub fn same_lines(was: &[&str], now: &[&str]) -> (usize, usize) {
    let above = was
        .iter()
        .zip(now)
        .take_while(|(was, now)| was == now)
        .count();
    let under = was[above..].iter().rev().zip(now[above..].iter().rev());
    (above, under.take_while(|(was, now)| was == now).count())
}

/// Where line `line` of the text `was`, from 1, is in `now`, edited since. `None`: it was changed.
pub fn moved(was: &str, now: &str, line: usize) -> Option<usize> {
    if was == now {
        return Some(line);
    }
    let (was, now): (Vec<&str>, Vec<&str>) = (was.lines().collect(), now.lines().collect());
    let (above, under) = same_lines(&was, &now);
    if line <= above {
        return Some(line);
    }
    (line <= was.len() && line > was.len() - under).then(|| line + now.len() - was.len())
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn a_source_map_is_read() {
        let map = br#"{"version":"cpclib-source-map-1","map":{"files":["main.asm"],"rows":[
            {"file":0,"line":2,"logical":1,"physical":1,"page":0,"column":1,"column_end":4,"len":2,"is_data":false}]},
            "symbols":{},"image":"AD4ByQ=="}"#;
        let lines = read(map).unwrap();
        let memory = [0, 0x3E, 1, 0xC9];
        assert_eq!(lines.at(2, |address| memory[usize::from(address)]), Some(("main.asm", 2)));
        assert_eq!(lines.at(3, |address| memory[usize::from(address)]), None);
        assert_eq!(read(b"{}"), None);
        assert_eq!(read(&lines.to_chunk().unwrap()), Some(lines));
    }
}

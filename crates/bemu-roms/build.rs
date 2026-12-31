//! Makes the files `src/lib.rs` embeds, `$OUT_DIR/NAME.lz4`, from those of `roms/`: a CRO for each
//! system and each application (`archives`, below), which holds its variants and its ROMs with the slot
//! of each, and the other files (a device's ROM, a card's firmware and its programs) as they are. All
//! are crunched by cpclib, the size before them: the executable unpacks one when it is first used.

use std::path::{Path, PathBuf};

use cpclib_cpr::Cpr;
use cpclib_cro::{Cro, Group, Machines, Rom, RomKind};

/// The files embedded alone.
const ALONE: &[&str] = &[
    "dmp2000.rom",
    "multiface2.rom",
    "mirageimager.rom",
    "sp0256-al2.rom",
    "ulifac5.hex",
    "ulifac-galachip.bin",
    "ulifac-pacman.bin",
    "ulifac-kgor.bin",
];

fn main() {
    println!("cargo:rerun-if-changed=roms");
    for (name, groups) in archives() {
        let groups: Vec<_> = (0..).zip(groups).map(|(number, group)| Group { number, ..group }).collect();
        pack(name, &Cro::from(groups).to_bytes());
    }
    for name in ALONE {
        pack(name, &read(name));
    }
}

/// The CRO files, each with its groups, numbered from 0.
fn archives() -> Vec<(&'static str, Vec<Group>)> {
    let any = Machines::default();
    let plus = Machines::CPC6128_PLUS | Machines::CPC464_PLUS;
    let cpc6128 = |label, os, basic| set(label, Machines::CPC6128, &[(None, os), (Some(0), basic), (Some(7), "amsdos")]);
    let cpc464 = |label, os, basic| set(label, Machines::CPC464, &[(None, os), (Some(0), basic)]);
    vec![
        ("cpc.cro", vec![
            cpc6128("CPC 6128", "os6128", "basic6128"),
            cpc6128("CPC 6128, French", "os6128_azerty", "basic6128_azerty"),
            cpc6128("CPC 6128, Spanish", "os6128_es", "basic6128_es"),
            // (its BASIC is the English one)
            cpc6128("CPC 6128, Danish", "os6128_dk", "basic6128"),
            set("CPC 664", Machines::CPC664, &[(None, "os664"), (Some(0), "basic664"), (Some(7), "amsdos")]),
            cpc464("CPC 464", "os464", "basic464"),
            cpc464("CPC 464, French", "os464_fr", "basic464_fr"),
        ]),
        ("cpcplus.cro", vec![
            cartridge("CPC+ system cartridge, English", plus, "plus_basic_uk.cpr"),
            cartridge("CPC+ system cartridge, French", plus, "plus_basic_fr.cpr"),
            cartridge("CPC+ system cartridge, Spanish", plus, "plus_basic_es.cpr"),
        ]),
        ("m4.cro", vec![set("M4 board, ROM v2.0.8", any, &[(Some(6), "m4=m4rom")])]),
        ("rulezcharge.cro", vec![set("RulezCharge 0.9b3m4", any, &[(Some(5), "rulezcharge")])]),
        ("parados.cro", vec![set("ParaDOS 1.2+", any, &[(Some(7), "parados")])]),
        ("unidos.cro", vec![
            set("UniDOS 1.51", any, &[(Some(7), "unidos"), (Some(14), "unitools")]),
            set("Its node for the Nova", any, &[(Some(1), "unidos-nova")]),
            set("Its node for the Albireo", any, &[(Some(27), "unidos-albireo")]),
            set("Its node for the M4", any, &[(Some(1), "unidos-m4")]),
        ]),
        ("symbos.cro", vec![
            set("SymbOS 4.0", any, &[
                (Some(2), "symbos-a"),
                (Some(3), "symbos-b"),
                (Some(4), "symbos-c"),
                (Some(8), "symbos-d"),
            ]),
            cartridge("SymbOS 4.0, its cartridge for the CPC+", plus, "symbos-plus.cpr"),
        ]),
        ("orgams.cro", vec![set("Orgams, beta L", any, &[
            (Some(10), "orgams"),
            (Some(11), "orgext"),
            (Some(12), "monogams"),
            (Some(13), "bricbrac"),
            (Some(14), "orgass"),
        ])]),
        ("hxc.cro", vec![set("HxC manager 5.1", any, &[(Some(9), "hxc")])]),
        ("catrun.cro", vec![set("CATRUN 2.0", any, &[(Some(2), "catrun")])]),
        ("vortex.cro", vec![
            set("BOS 2.1 for the CPC 464", Machines::CPC464, &[(Some(6), "bos21")]),
            set("BOS 2.1 for the CPC 664", Machines::CPC664, &[(Some(6), "bos21_664")]),
            set("BOS 1.0 for the CPC 464", Machines::CPC464, &[(Some(6), "bos10")]),
        ]),
    ]
}

/// A set of ROMs: the slot of each (`None`: the lower ROM) and its name, its file's but for the
/// `.rom` (`name=file`: another).
fn set(label: &str, machines: Machines, roms: &[(Option<u32>, &str)]) -> Group {
    let rom = |(page, &(slot, name)): (u32, &(Option<u32>, &str))| {
        let (name, file) = name.split_once('=').unwrap_or((name, name));
        let kind = if slot.is_some() { RomKind::High } else { RomKind::Low };
        let mut data = read(&format!("{file}.rom"));
        // a ROM is 16K: a file a little short (RulezCharge's 16383 bytes) is filled with zeros
        data.resize(0x4000, 0);
        Rom::new(kind, slot.unwrap_or(0), page, name, data)
    };
    Group { machines, roms: (0..).zip(roms).map(rom).collect(), ..Group::new(0, label) }
}

/// A cartridge: the CPR `file`.
fn cartridge(label: &str, machines: Machines, file: &str) -> Group {
    let cpr = Cpr::from_buffer(read(file)).unwrap_or_else(|e| panic!("roms/{file}: {e}"));
    Group { machines, ..Group::from_cpr(0, label, &cpr) }
}

fn read(name: &str) -> Vec<u8> {
    let path = Path::new("roms").join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

fn pack(name: &str, bytes: &[u8]) {
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    let mut packed = (bytes.len() as u32).to_le_bytes().to_vec();
    packed.extend(cpclib_crunchers::lz4::compress(bytes));
    std::fs::write(out.join(format!("{name}.lz4")), packed).expect("OUT_DIR");
}

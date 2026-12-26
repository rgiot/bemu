//! The Gate Array of `ga40010.rs` against two references:
//!   * Gerald's chronogram of the real chip (`doc/gerald/GA_Timings.png`) for the clocks;
//!   * the pins of a simulated 40010 for everything (fixtures/ga40010, made by tools/ga40010:
//!     the README there says from what and how).
use std::io::Read;

use super::*;

/// One period of a fixture: the inputs the clock edge sees, the outputs the edges before left.
struct Period {
    pins: Pins,
    /// The 21 output bits, as `tools/ga40010/pack.py` orders them.
    outputs: u32,
}

/// Unpacks a fixture (see `tools/ga40010/pack.py`).
fn fixture(name: &str) -> Vec<Period> {
    let path = format!("{}/fixtures/ga40010/{name}", env!("CARGO_MANIFEST_DIR"));
    let mut planes = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(path).unwrap())
        .read_to_end(&mut planes)
        .unwrap();
    let n = planes.len() / 5;
    let mut records: Vec<[u8; 5]> = Vec::with_capacity(n);
    for i in 0..n {
        let mut record: [u8; 5] = std::array::from_fn(|k| planes[k * n + i]);
        if i >= 16 {
            for k in 0..5 {
                record[k] ^= records[i - 16][k];
            }
        }
        records.push(record);
    }
    records
        .iter()
        .map(|r| {
            let word = u32::from_be_bytes([r[1], r[2], r[3], r[4]]);
            let bit = |i: u32| word & (1 << (29 - i)) != 0;
            Period {
                pins: Pins {
                    m1_n: bit(0),
                    iorq_n: bit(1),
                    rd_n: bit(2),
                    mreq_n: bit(3),
                    a15: bit(4),
                    a14: bit(5),
                    d: r[0],
                    hsync: bit(6),
                    vsync: bit(7),
                    dispen: bit(8),
                },
                outputs: word & 0x1f_ffff,
            }
        })
        .collect()
}

/// The output pins, as a fixture packs them.
fn outputs(ga: &Ga<Ga40010>) -> u32 {
    let rgb = ga.rgb();
    [
        (ga.phi() as u32, 1),
        (ga.cclk() as u32, 1),
        (ga.ready() as u32, 1),
        (ga.cpu_n() as u32, 1),
        (ga.ras_n() as u32, 1),
        (ga.cas_n() as u32, 1),
        (ga.casad_n() as u32, 1),
        (ga.mwe_n() as u32, 1),
        (ga.e244_n() as u32, 1),
        (ga.sync_n() as u32, 1),
        (ga.int_n() as u32, 1),
        (rgb[0] as u32, 2),
        (rgb[1] as u32, 2),
        (rgb[2] as u32, 2),
        (ga.romen_n() as u32, 1),
        (ga.ramrd_n() as u32, 1),
        (ga.shown_mode() as u32, 2),
    ]
    .iter()
    .fold(0, |word, (value, bits)| word << bits | value)
}

const OUTPUT_NAMES: [&str; 21] = [
    "PHI", "CCLK", "READY", "/CPU", "/RAS", "/CAS", "/CASAD", "/MWE", "/244E", "/SYNC", "/INT",
    "red", "red", "green", "green", "blue", "blue", "/ROMEN", "/RAMRD", "mode", "mode",
];

/// Replays a fixture: every output pin of every period must be the simulated chip's.
fn conforms(name: &str) {
    let periods = fixture(name);
    let mut ga = Ga::<Ga40010>::default();
    // the fixture starts one period after the start state of the simulation
    ga.clock();
    let mut wrong = [0usize; 21];
    let mut first = None;
    let (mut interrupts, mut int_n) = (0, true);
    for (i, period) in periods.iter().enumerate() {
        ga.give_inputs(period.pins);
        // (the RGB flip-flops of the simulation are unknown for one period)
        let mut differ = if i == 0 { 0 } else { outputs(&ga) ^ period.outputs };
        // (the mode is not the schematic's while the monitor's HSYNC lasts, where the simulation
        // still shows the one before, nor on the tick or two after it: see `GaKind::MODE_TICKS`)
        if ga.monitor_hsync() || ga.mode_wait > 0 {
            differ &= !0b11;
        }
        if differ != 0 {
            first.get_or_insert(i);
            for (bit, count) in wrong.iter_mut().enumerate() {
                *count += (differ >> (20 - bit) & 1) as usize;
            }
        }
        interrupts += usize::from(int_n && !ga.int_n());
        int_n = ga.int_n();
        ga.clock();
    }
    let report: Vec<String> = OUTPUT_NAMES
        .iter()
        .zip(wrong)
        .filter(|(_, count)| *count != 0)
        .map(|(name, count)| format!("{name}: {count}"))
        .collect();
    assert!(
        report.is_empty(),
        "{name}: periods that differ, per pin: {report:?}; the first one is period {first:?}"
    );
    // the fixture does exercise the chip
    assert!(periods.len() > 200_000 && interrupts >= 2, "{name}: {interrupts} interrupts");
}

/// The CRTC moves HSYNC, VSYNC and DISPEN right after the fall of CCLK (CRTC 2).
#[test]
fn conforms_with_a_crtc_that_answers_at_once() {
    conforms("crtc0.bin.gz");
}

/// ... one period of 16 MHz later (CRTC 0).
#[test]
fn conforms_with_a_crtc_one_period_late() {
    conforms("crtc1.bin.gz");
}

/// ... two periods later (CRTC 1).
#[test]
fn conforms_with_a_crtc_two_periods_late() {
    conforms("crtc2.bin.gz");
}

/// The periods a signal is high in, over the sixteen of the sequencer.
fn high_periods(signal: impl Fn(&Ga<Ga40010>) -> bool) -> Vec<u8> {
    let mut ga = Ga::<Ga40010>::default();
    for _ in 0..64 {
        ga.clock();
    }
    let mut high = Vec::new();
    for _ in 0..16 {
        if signal(&ga) {
            high.push(ga.period());
        }
        ga.clock();
    }
    high.sort();
    high
}

/// Gerald's chronogram, measured on a 40010: where each clock rises and falls, RAS rising on
/// period 0. The test looks at the middle of each period, after the falling edge of the clock:
/// READY is high from 12.5 to 16.5, /CAS falls on 3.5, 7.5 and 13.5.
#[test]
fn the_clocks_are_those_of_the_measured_chronogram() {
    assert_eq!(high_periods(|ga| ga.phi()), [1, 2, 5, 6, 9, 10, 13, 14]);
    assert_eq!(high_periods(|ga| ga.cclk()), [6, 7, 8, 9, 10]);
    assert_eq!(high_periods(|ga| ga.cpu_n()), [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]);
    assert_eq!(high_periods(|ga| ga.ras_n()), [0, 1, 10, 11]);
    assert_eq!(high_periods(|ga| ga.ready()), [12, 13, 14, 15]);
    assert_eq!(high_periods(|ga| ga.mwe_n()), [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13]);
    // with no Z80 asking for memory on period 13, /CAS stays high until S2 falls on period 3
    assert_eq!(high_periods(|ga| ga.cas_n()), [0, 1, 2, 6, 11, 12, 13, 14, 15]);
    // the schematic: /RAS half a period later. (The chronogram draws its rises with /RAS's.)
    assert_eq!(high_periods(|ga| ga.casad_n()), [0, 1, 10, 11]);
}

//! MONSYNC (`validation/hardware_tests/monsync`): the ten pictures of its cartridge on bemu's CM14,
//! against what the captures of a real one show, line by line. (Each picture from its own line 30: where
//! the whole of it is on the glass is not compared.)

use crate::common::{press_and_release, run_us};
use bemu::asic::Cartridge;
use bemu::keyboard::CpcKey;
use bemu::monitor::{Cm14Krusty, MonitorModel, MonitorOf, Raw};
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};

const DIR: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/validation/hardware_tests/monsync"
);

/// Where the card's left edge is on each line of the picture shown, from its place.
fn edges<M: MonitorModel>(mb: &mut Motherboard) -> Vec<i32> {
    let mut monitor = MonitorOf::<M>::default();
    let mut frame = None;
    // (the first frames lock it)
    for _ in 0..3 {
        frame = None;
        while frame.is_none() {
            frame = mb.step_video(&mut monitor);
        }
    }
    let frame = frame.expect("a frame");
    if let Ok(folder) = std::env::var("BEMU_MONSYNC_SHOTS") {
        let at = mb.t_state_counter().value();
        frame
            .save(format!("{folder}/{}-{at:012}.png", M::NAME))
            .expect("the picture is saved");
    }
    // (the frame shows 48 usec of the lines, 40 before the card's first one)
    (0..200)
        .map(|line| {
            let border = *frame.get_pixel(4, 20);
            let edge = (0..frame.width()).find(|&x| *frame.get_pixel(x, 40 + line) != border);
            edge.map_or(0, |x| x as i32 - 64)
        })
        .collect()
}

#[test]
fn the_pictures_bend_as_on_the_real_cm14() {
    let real = std::fs::read_to_string(format!("{DIR}/real.csv")).expect("the measures");
    let real: Vec<Vec<f64>> = real
        .lines()
        .skip(1)
        .map(|line| {
            line.split(',')
                .map(|value| value.parse().expect("a number"))
                .collect()
        })
        .collect();
    let mut builder = MotherboardBuilder::default();
    builder.set_model(CpcModel::Cpc6128Plus);
    let mut mb = builder.build();
    let cartridge = std::fs::read(format!("{DIR}/monsync.cpr")).expect("the cartridge");
    mb.insert_cartridge(Some(
        Cartridge::from_bytes(&cartridge, "monsync.cpr", None).expect("a cartridge"),
    ));
    mb.restart();
    run_us(&mut mb, 1_000_000);
    let mut report = Vec::new();
    for picture in 1..=10 {
        let bent = edges::<Cm14Krusty>(&mut mb);
        assert_eq!(
            bent,
            edges::<Raw>(&mut mb),
            "{picture}: the raw picture is a CM14's on a CPC+"
        );
        // the lines where the real picture is not on its way: there a line more or less is 8 ticks
        let (mut worst, mut sum, mut count) = ((0., 0), 0., 0);
        for row in &real {
            let line = row[0] as usize;
            if (64..72).contains(&line)
                || (127..152).contains(&line)
                || (picture == 9 && (78..90).contains(&line))
            {
                continue;
            }
            let off = (f64::from(bent[line]) - bent[30] as f64 - row[picture]).abs();
            sum += off * off;
            count += 1;
            if off > worst.0 {
                worst = (off, line);
            }
        }
        report.push(format!(
            "{picture}: rms {:.2}, worst {:.1} at line {}",
            (sum / f64::from(count)).sqrt(),
            worst.0,
            worst.1
        ));
        assert!(
            (sum / f64::from(count)).sqrt() < 1.5 && worst.0 < 4.5,
            "{report:#?}\n{bent:?}"
        );
        press_and_release(&mut mb, CpcKey::Space);
        // (the cartridge waits for a steady release, then draws the card again)
        run_us(&mut mb, 700_000);
    }
    println!("{report:#?}");
}

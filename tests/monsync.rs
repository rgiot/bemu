//! MONSYNC and MULTISYNC (`validation/hardware_tests`): the pictures of their cartridges on bemu's CM14,
//! against what the captures of a real one show, line by line. (Each picture from its own line 30: where
//! the whole of it is on the glass is not compared.)

use bemu::asic::Cartridge;
use bemu::keyboard::CpcKey;
use bemu::monitor::{Cm14Krusty, MonitorModel, MonitorOf, Raw};
use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/validation/hardware_tests");

/// Where the card's left edge is on each line of each of the cartridge's pictures, from its place, on a
/// monitor of model `M` plugged in all along: with several syncs a line, which one it is locked on
/// depends on where it was before.
fn edges<M: MonitorModel>(cartridge: &str, pictures: usize) -> Vec<Vec<Option<i32>>> {
    let mut builder = MotherboardBuilder::default();
    builder.set_model(CpcModel::Cpc6128Plus);
    let mut mb = builder.build();
    let name = format!("{cartridge}.cpr");
    let file = std::fs::read(format!("{DIR}/{cartridge}/{name}")).expect("the cartridge");
    mb.insert_cartridge(Some(
        Cartridge::from_bytes(&file, &name, None).expect("a cartridge"),
    ));
    mb.restart();
    let mut monitor = MonitorOf::<M>::default();
    let mut frames = |mb: &mut Motherboard, count| {
        let mut frame = None;
        for _ in 0..count {
            frame = None;
            while frame.is_none() {
                frame = mb.step_video(&mut monitor);
            }
        }
        frame.expect("a frame")
    };
    let mut found = Vec::new();
    frames(&mut mb, 25);
    for picture in 1..=pictures {
        // (the cartridge waits for a steady release, then draws the card again)
        let frame = frames(&mut mb, 35);
        if let Ok(folder) = std::env::var("BEMU_MONSYNC_SHOTS") {
            frame
                .save(format!("{folder}/{cartridge}{picture}-{}.png", M::NAME))
                .expect("the picture is saved");
        }
        // (the frame shows 48 usec of the lines, 40 before the card's first one)
        found.push((0..200).map(|line| edge(&frame, 40 + line)).collect());
        mb.keyboard_mut().set_pressed(CpcKey::Space, true);
        frames(&mut mb, 8);
        mb.keyboard_mut().set_pressed(CpcKey::Space, false);
    }
    found
}

/// Where the card's left edge is on a line of the frame, or None if a sync's black hides it: the
/// border, the black first pixels of the card, its white.
fn edge(frame: &image::RgbImage, y: u32) -> Option<i32> {
    let border = *frame.get_pixel(384, 20);
    let white = |x: u32| frame.get_pixel(x, y).0.iter().all(|&level| level > 200);
    (4..frame.width() - 8)
        .find(|&x| {
            *frame.get_pixel(x - 1, y) == border
                && !white(x)
                && *frame.get_pixel(x, y) != border
                && white(x + 4)
        })
        .map(|x| x as i32 - 64)
}

struct Case {
    cartridge: &'static str,
    pictures: usize,
    /// The columns of `real.csv`: which picture each is.
    measured: &'static [usize],
    /// The lines where the real picture is on its way: there a line more or less is 8 ticks.
    moving: fn(usize, usize) -> bool,
    /// How far each may be, on the whole (rms) and on one line.
    near: fn(usize) -> (f64, f64),
}

fn compare(case: &Case) {
    let dir = format!("{DIR}/{}", case.cartridge);
    let real = std::fs::read_to_string(format!("{dir}/real.csv")).expect("the measures");
    let real: Vec<Vec<Option<f64>>> = real
        .lines()
        .skip(1)
        .map(|line| line.split(',').map(|value| value.parse().ok()).collect())
        .collect();
    // (the raw picture is a CM14's on a CPC+)
    let (cm14, raw) = std::thread::scope(|scope| {
        let cm14 = scope.spawn(|| edges::<Cm14Krusty>(case.cartridge, case.pictures));
        let raw = edges::<Raw>(case.cartridge, case.pictures);
        (cm14.join().expect("its pictures"), raw)
    });
    assert!(
        cm14 == raw,
        "{}: the raw picture bends as the CM14's",
        case.cartridge
    );
    let (mut report, mut far) = (Vec::new(), false);
    for (picture, bent) in (1..).zip(cm14) {
        if let Some(column) = case
            .measured
            .iter()
            .position(|&measured| measured == picture)
        {
            let place = bent[30].expect("an ordinary line") as f64;
            let (mut worst, mut sum, mut count) = ((0., 0), 0., 0);
            for row in &real {
                let line = row[0].expect("a line") as usize;
                let (Some(real), Some(here)) = (row[column + 1], bent[line]) else {
                    continue;
                };
                if (case.moving)(picture, line) {
                    continue;
                }
                let off = (f64::from(here) - place - real).abs();
                sum += off * off;
                count += 1;
                if off > worst.0 {
                    worst = (off, line);
                }
            }
            let rms = (sum / f64::from(count)).sqrt();
            report.push(format!(
                "{picture}: {count} lines, rms {rms:.2}, worst {:.1} at line {}",
                worst.0, worst.1
            ));
            let (all, one) = (case.near)(picture);
            far |= rms > all || worst.0 > one || count < 60;
        }
    }
    println!("{}: {report:#?}", case.cartridge);
    assert!(!far, "{}: {report:#?}", case.cartridge);
}

#[test]
fn the_pictures_bend_as_on_the_real_cm14() {
    compare(&Case {
        cartridge: "monsync",
        pictures: 10,
        measured: &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        moving: |picture, line| {
            (64..72).contains(&line)
                || (127..152).contains(&line)
                || (picture == 9 && (78..90).contains(&line))
        },
        // (of picture 3 there is one photograph only)
        near: |picture| if picture == 3 { (2., 6.) } else { (1.8, 5.5) },
    });
}

/// Shaker AT F is picture 2, D4 picture 7.
#[test]
fn several_syncs_bend_it_as_on_the_real_cm14() {
    compare(&Case {
        cartridge: "multisync",
        pictures: 7,
        measured: &[2, 3, 4, 5, 7],
        moving: |picture, line| {
            !matches!(picture, 2 | 5)
                && ((39..48).contains(&line)
                    || (if picture == 7 { 101..124 } else { 127..154 }).contains(&line))
        },
        // (5 turns at once, from 7 pixels a line one way to 6 the other)
        near: |picture| if picture == 5 { (3.2, 10.5) } else { (2.3, 7.) },
    });
}

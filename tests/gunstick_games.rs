//! Gunstick games, played from their menu: Target Plus (Dinamic, 1988).
//!
//! Its tape takes some 13,000 frames to load, so the test starts from a snapshot of its menu
//! (`validation/games/Target Plus (1988)(Dinamic) menu.sna`). There, POLLO and PLATO are shot
//! at to pick a game. The game samples the sensor about 256 times over a frame, counting the
//! lit samples in 8 bits: a dark frame first (no light allowed), then each target alone in
//! white. The target that lit the gun goes to &82 (1: POLLO, 2: PLATO).

use bemu::machine::{Config, Input, Machine};

const MENU: &str = "validation/games/Target Plus (1988)(Dinamic) menu.sna";

/// Where the game put the shot (the first target it told), the gun aimed `at` and fired on
/// frames 10 to 15 of the menu, and the picture after `frames` frames.
fn shoot(at: (f32, f32), frames: usize) -> (u8, image::RgbImage) {
    let config = Config { mouse: "gunstick".into(), display: "raw".into(), audio: false, autorun: false, ..Config::default() };
    let mut machine = Machine::new(config, std::env::temp_dir()).unwrap();
    bemu::snapshot::load_sna_bytes(&mut machine.motherboard, &std::fs::read(MENU).unwrap()).unwrap();
    let input = Input::default();
    let mut shot = 0;
    let mut picture = None;
    for frame in 0..frames {
        input.mouse_at(Some(at), [(10..16).contains(&frame), false, false]);
        picture = machine.run_frame(&input).or(picture);
        // cleared again once the game starts
        if shot == 0 {
            shot = machine.motherboard.read_byte(0x82);
        }
    }
    (shot, picture.unwrap())
}

/// The picture's share of the green of the game's field.
fn green(picture: &image::RgbImage) -> f32 {
    let field = picture.pixels().filter(|p| p[1] > 100 && p[0] < 80 && p[2] < 80).count();
    field as f32 / (picture.width() * picture.height()) as f32
}

#[test]
fn target_plus_is_played_with_the_gunstick() {
    let (shot, menu) = shoot((0.33, 0.5), 41);
    assert_eq!(shot, 1, "POLLO");
    assert_eq!(green(&menu), 0.0, "still the menu");
    let (shot, _) = shoot((0.5, 0.62), 41);
    assert_eq!(shot, 0, "the dark between them: nothing");
    let (shot, game) = shoot((0.647, 0.5), 200);
    assert_eq!(shot, 2, "PLATO");
    assert!(green(&game) > 0.1, "the game's field: {}", green(&game));
}

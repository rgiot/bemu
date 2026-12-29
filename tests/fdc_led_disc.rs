//! Big Cheese 2 (Mortel, 1996) makes a level meter of drive A's LED: in its second part it sends the
//! FDC a command chosen by the volume of the PSG's channel C, the drive's motor off.

use bemu::csl_runner::CslRunner;
use bemu::fdc::LedMeter;
use bemu::motherboard::Precision;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/validation/demos/bigcheese2");

/// The PSG's register of channel C's volume.
const VOLUME_C: u8 = 10;

/// What the demo writes to the FDC's data register on a loud note: Read Track, on drive A (it
/// writes 0 or 1, invalid commands, on the others).
const LIGHT: (u16, u8) = (0xfb7f, 0x02);

/// The LED, as every front end shows it, flashes each time an OUT of the demo asks for it and
/// never else, and one does on the loudest notes. (It reads the volume once a frame: a note may slip between
/// two reads.)
#[test]
fn big_cheese_2_lights_the_led_with_its_music() {
    let mut runner = CslRunner::new(std::env::temp_dir().join("bemu_big_cheese_2"));
    let run = |runner: &mut CslRunner, script: &str| {
        runner.run_text(script, DIR).unwrap_or_else(|e| panic!("the CSL fails: {e}"));
    };
    run(
        &mut runner,
        "csl_version 1.4\ncrtc_select 0\nreset\nwait 3000000\ndisk_insert 'bigcheese2.dsk'\n\
         key_delay 70000 70000 400000\nkey_output 'RUN\"-CHEESE2\"\\(RET)'\n",
    );
    runner.set_precision(Precision::Nop);
    run(&mut runner, "wait 14000000\nkey_output ' '\nwait 24000000\n");
    runner.motherboard_mut().watch_io_writes(true);
    let mut meter = LedMeter::default();
    meter.look(runner.motherboard().fdc());
    let (mut loud, mut asked, mut lit) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..400 {
        // (a note is at its loudest for less than a frame)
        let mut loudest = false;
        for _ in 0..8 {
            run(&mut runner, "wait 2496\n");
            loudest |= runner.motherboard().psg().register(VOLUME_C) & 0x1f == 15;
        }
        asked.push(runner.motherboard_mut().take_io_writes().any(|write| write == LIGHT));
        let machine = runner.motherboard();
        assert!(!machine.fdc().motor(), "the motor is off");
        loud.push(loudest);
        // (the demo's frame is not 19968 us: a flash half in this look, half in the next, is at 0.7 in both)
        lit.push(meter.look(machine.fdc())[0] > 0.6);
    }
    let shown = |frames: &[bool]| frames.iter().map(|&on| if on { '#' } else { '.' }).collect::<String>();
    println!("loud  {}\nasked {}\nlit   {}", shown(&loud), shown(&asked), shown(&lit));
    let starts = |frames: &[bool]| -> Vec<usize> { (1..frames.len()).filter(|&i| frames[i] && !frames[i - 1]).collect() };
    let (notes, asked, flashes) = (starts(&loud), starts(&asked), starts(&lit));
    assert!(flashes.len() >= 20, "{} flashes in 8 s", flashes.len());
    // (one asked at the very end may show after it)
    assert!((0..=1).contains(&(asked.len() as i64 - flashes.len() as i64)), "{asked:?} {flashes:?}");
    for (asked, flash) in asked.iter().zip(&flashes) {
        assert!((*asked..=asked + 2).contains(flash), "asked at {asked}, lit at {flash}");
        assert!(notes.iter().any(|note| (*note..=note + 2).contains(asked)), "no loud note at {asked}");
    }
    assert!(notes.len() <= flashes.len() + 3, "{} notes, {} flashes", notes.len(), flashes.len());
}

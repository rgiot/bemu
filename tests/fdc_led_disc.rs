//! Big Cheese 2 (Mortel, 1996) makes a level meter of drive A's LED: in its second part it sends the
//! FDC a command chosen by the volume of the PSG's channel C, the drive's motor off.

use bemu::csl_runner::CslRunner;
use bemu::fdc::LedMeter;
use bemu::motherboard::Precision;

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/validation/demos/bigcheese2");

/// The PSG's register of channel C's volume.
const VOLUME_C: u8 = 10;

/// The LED, as every front end shows it, is lit on the frames of the loudest notes and on no other.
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
    let mut meter = LedMeter::default();
    meter.look(runner.motherboard().fdc());
    let (mut loud, mut lit) = (Vec::new(), Vec::new());
    for _ in 0..400 {
        run(&mut runner, "wait 19968\n");
        let machine = runner.motherboard();
        assert!(!machine.fdc().motor(), "the motor is off");
        loud.push(machine.psg().register(VOLUME_C) & 0x1f == 15);
        lit.push(meter.look(machine.fdc())[0] > 0.8);
    }
    let shown = |frames: &[bool]| frames.iter().map(|&on| if on { '#' } else { '.' }).collect::<String>();
    println!("loud {}\nlit  {}", shown(&loud), shown(&lit));
    let flashes = lit.windows(2).filter(|pair| !pair[0] && pair[1]).count();
    assert!(flashes >= 20, "{flashes} flashes in 8 s");
    // the demo reads the volume in one frame and sends the command in the same one or the next
    let differ = |late: usize| loud.iter().zip(&lit[late..]).filter(|(loud, lit)| loud != lit).count();
    let least = (0..=2).map(differ).min().unwrap_or(usize::MAX);
    assert!(least <= 2, "{least} frames of 400 are not as the music is");
}

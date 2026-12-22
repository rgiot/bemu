//! The tape heard on the speaker: the 464's deck is wired to it through its preamplifier, so a
//! tape loading is heard under the music; the deck of a 664 or a 6128 is external, it is not.

use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};
use bemu::psg::AudioConfig;
use bemu::tape::Tape;
use bemu::z80::{HasValue, Reg16};

/// A 1 kHz tone (pulses of 1750 T-states at 3.5 MHz) of four seconds.
fn tone() -> Tape {
    let mut cdt = b"ZXTape!\x1a\x01\x14".to_vec();
    cdt.push(0x12);
    cdt.extend_from_slice(&1750u16.to_le_bytes());
    cdt.extend_from_slice(&8000u16.to_le_bytes());
    Tape::from_cdt(&cdt).unwrap()
}

/// A `model` with the tone in its deck, its program starting the motor (port C's bit 4) and
/// waiting; the PSG silent.
fn machine(model: CpcModel) -> Motherboard {
    let prog = [
        0x01, 0x00, 0xf7, 0x3e, 0x82, 0xed, 0x79, // the PPI: A out, B in, C out
        0x01, 0x00, 0xf6, 0x3e, 0x10, 0xed, 0x79, // the motor on
        0x18, 0xfe, // JR $
    ];
    let mut motherboard = MotherboardBuilder::default()
        .set_model(model)
        .disable_lower_rom()
        .disable_upper_rom()
        .build();
    motherboard.write_buffer(0x4000, &prog);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
    motherboard.cpu_mut().reg16_mut(Reg16::Sp).set(0x9000);
    motherboard.set_audio_output(Some(AudioConfig::mono(48_000)));
    motherboard.insert_tape(Some(tone()));
    motherboard
}

/// How loud half a second is, once the deck's motor is up to speed (RMS around the mean).
fn loudness(motherboard: &mut Motherboard) -> f32 {
    let mut run = |seconds: f64| {
        let end = motherboard.t_state_counter().value() + (seconds * 4_000_000.0) as usize;
        while motherboard.t_state_counter().value() < end {
            motherboard.execute_next_opcode_no_video();
        }
        motherboard.take_audio_samples()
    };
    run(0.1 + f64::from(bemu::tape::MOTOR_SPIN_UP_US) / 1e6);
    let samples = run(0.5);
    let mean = samples.iter().sum::<f32>() / samples.len() as f32;
    (samples.iter().map(|s| (s - mean).powi(2)).sum::<f32>() / samples.len() as f32).sqrt()
}

#[test]
fn a_464_plays_the_tape_on_its_speaker() {
    let mut cpc464 = machine(CpcModel::Cpc464);
    let heard = loudness(&mut cpc464);
    assert!(cpc464.tape_deck().unwrap().position_seconds() > 0.5, "the tape ran");
    assert!(heard > 0.02, "the tone is heard: {heard}");
}

#[test]
fn a_464_plus_plays_the_tape_on_its_speaker_too() {
    let mut plus = machine(CpcModel::Cpc464Plus);
    let heard = loudness(&mut plus);
    assert!(plus.tape_deck().unwrap().position_seconds() > 0.5, "the tape ran");
    assert!(heard > 0.02, "the tone is heard: {heard}");
}

#[test]
fn the_external_deck_of_a_6128_is_not_heard() {
    let mut cpc6128 = machine(CpcModel::Cpc6128);
    let heard = loudness(&mut cpc6128);
    assert!(cpc6128.tape_deck().unwrap().position_seconds() > 0.5, "the tape ran");
    assert!(heard < 0.001, "silence: {heard}");
}

#[test]
fn the_464_speaker_can_be_kept_silent() {
    let mut cpc464 = machine(CpcModel::Cpc464);
    cpc464.set_tape_speaker(false);
    let heard = loudness(&mut cpc464);
    assert!(heard < 0.001, "silence: {heard}");
    // and back on
    cpc464.set_tape_speaker(true);
    assert!(loudness(&mut cpc464) > 0.02);
}

#[test]
fn the_tape_stopped_is_not_heard() {
    let mut cpc464 = machine(CpcModel::Cpc464);
    cpc464.tape_deck_mut().unwrap().set_playing(false);
    let heard = loudness(&mut cpc464);
    assert!(heard < 0.001, "PLAY up: {heard}");
}

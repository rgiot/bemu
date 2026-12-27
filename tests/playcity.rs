#![cfg(all(feature = "ext-playcity", feature = "ext-digiblaster"))]
//! The PlayCity, the Play2CPC, the speech synthesisers and the Digiblaster driven by Z80 code, as a
//! program does, heard through the emulator's sound output.

use bemu::motherboard::{Motherboard, MotherboardBuilder};
use bemu::psg::AudioConfig;
use bemu::z80::{HasValue, Reg16};

const RATE: u32 = 48_000;

fn machine(program: &[u8]) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder
        .disable_lower_rom()
        .disable_upper_rom()
        .enable_interruptions()
        .plug::<bemu::sound_cards::PlayCity>()
        .plug_digiblaster();
    let mut motherboard = builder.build();
    motherboard.write_buffer(0x100, program);
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x100);
    motherboard.set_audio_output(Some(AudioConfig::stereo(RATE)));
    motherboard
}

/// Run for `seconds` and give the left and right samples.
fn listen(motherboard: &mut Motherboard, seconds: f64) -> (Vec<f32>, Vec<f32>) {
    let end = motherboard.t_state_counter().value() + (seconds * 4_000_000.0) as usize;
    while motherboard.t_state_counter().value() < end {
        motherboard.execute_next_opcode_no_video();
    }
    let samples = motherboard.take_audio_samples();
    let left = samples.iter().step_by(2).copied().collect();
    let right = samples.iter().skip(1).step_by(2).copied().collect();
    (left, right)
}

/// The frequency of a square-ish wave, from its rising zero crossings (the DC filter centres it).
fn frequency(samples: &[f32]) -> f64 {
    let settled = &samples[samples.len() / 4..];
    let crossings = settled
        .windows(2)
        .filter(|w| w[0] < 0.0 && w[1] >= 0.0)
        .count();
    crossings as f64 * f64::from(RATE) / settled.len() as f64
}

fn energy(samples: &[f32]) -> f32 {
    let settled = &samples[samples.len() / 4..];
    settled.iter().map(|s| s * s).sum::<f32>() / settled.len() as f32
}

#[test]
fn the_left_ay_plays_a_tone_at_2_mhz() {
    // the left AY (select &F988, data &F888): channel A, period &100, tone only, volume 15
    let program = cpclib_macros::assemble!(
        "
        di : ld bc,0xf988 : ld a,0 : out (c),a : ld b,0xf8 : ld a,0x00 : out (c),a
        ld b,0xf9 : ld a,1 : out (c),a : ld b,0xf8 : ld a,0x01 : out (c),a
        ld b,0xf9 : ld a,7 : out (c),a : ld b,0xf8 : ld a,0x3e : out (c),a
        ld b,0xf9 : ld a,8 : out (c),a : ld b,0xf8 : ld a,15 : out (c),a
        loop: jr loop
        "
    );
    let mut motherboard = machine(program);
    let (left, right) = listen(&mut motherboard, 0.5);
    // 2 MHz / 16 / 256
    let expected = 2_000_000.0 / 16.0 / 256.0;
    let measured = frequency(&left);
    assert!(
        (measured - expected).abs() < expected * 0.03,
        "{measured} Hz, not {expected}"
    );
    assert!(
        energy(&left) > 100.0 * energy(&right),
        "the left AY is on the left"
    );
}

#[test]
fn ctc_channel_0_changes_the_ay_clock() {
    // channel 0 as a counter of the 4 MHz, constant 4: 1 MHz, halved: 500 kHz
    let program = cpclib_macros::assemble!(
        "
        di : ld bc,0xf880 : ld a,0x47 : out (c),a : ld a,4 : out (c),a
        ld bc,0xf984 : ld a,0 : out (c),a : ld b,0xf8 : ld a,0x40 : out (c),a
        ld b,0xf9 : ld a,7 : out (c),a : ld b,0xf8 : ld a,0x3e : out (c),a
        ld b,0xf9 : ld a,8 : out (c),a : ld b,0xf8 : ld a,15 : out (c),a
        loop: jr loop
        "
    );
    let mut motherboard = machine(program);
    let (left, right) = listen(&mut motherboard, 0.5);
    let expected = 500_000.0 / 16.0 / 64.0;
    let measured = frequency(&right);
    assert!(
        (measured - expected).abs() < expected * 0.03,
        "{measured} Hz, not {expected}"
    );
    assert!(
        energy(&right) > 100.0 * energy(&left),
        "the right AY is on the right"
    );
}

#[test]
fn the_digiblaster_plays_what_is_written_to_the_printer_port() {
    // a square wave: +&40 then -&40, about every 100 us
    let program = cpclib_macros::assemble!(
        "
        di : ld bc,0xef00
        loop: ld a,0x40 : out (c),a : ld d,20 : w1: dec d : jr nz,w1
              ld a,0xc0 : out (c),a : ld d,20 : w2: dec d : jr nz,w2
              jr loop
        "
    );
    let mut motherboard = machine(program);
    let (left, right) = listen(&mut motherboard, 0.3);
    let measured = frequency(&left);
    assert!(measured > 1000.0 && measured < 10_000.0, "{measured} Hz");
    assert!((energy(&left) - energy(&right)).abs() < 1e-6, "mono");
    assert!(energy(&left) > 0.01);
}

/// The same square wave on an AmDrum: its bytes are unsigned, on any port of its page.
#[test]
fn the_amdrum_plays_what_is_written_to_its_port() {
    let program = cpclib_macros::assemble!(
        "
        di : ld bc,0xff50
        loop: ld a,0xc0 : out (c),a : ld d,20 : w1: dec d : jr nz,w1
              ld a,0x40 : out (c),a : ld d,20 : w2: dec d : jr nz,w2
              jr loop
        "
    );
    let mut motherboard = machine(program);
    let (silent, _) = listen(&mut motherboard, 0.3);
    assert!(energy(&silent) < 1e-6, "no AmDrum: nothing");
    let mut motherboard = machine(program);
    motherboard.plug_expansion(Box::new(bemu::sound_cards::AmDrum::default()));
    let (left, right) = listen(&mut motherboard, 0.3);
    let measured = frequency(&left);
    assert!(measured > 1000.0 && measured < 10_000.0, "{measured} Hz");
    assert!((energy(&left) - energy(&right)).abs() < 1e-6, "mono");
    assert!(energy(&left) > 0.01);
}

#[test]
fn ctc_channel_1_counts_the_crtc_cursor_to_nmis() {
    // the cursor: on the character at &3000 + 10 rows of 40 (R12/R13 at reset: &3000), its 8
    // lines (R10 = 0, steady, R11 = 7); channel 1 counts its rising edges, an NMI every 4
    let program = cpclib_macros::assemble!(
        "
        ld sp,0xc000 : di
        ld bc,0xbc0e : out (c),c : ld bc,0xbd31 : out (c),c
        ld bc,0xbc0f : out (c),c : ld bc,0xbd90 : out (c),c
        ld bc,0xbc0a : out (c),c : ld bc,0xbd00 : out (c),c
        ld bc,0xbc0b : out (c),c : ld bc,0xbd07 : out (c),c
        ld bc,0xf881 : ld a,0x57 : out (c),a : ld a,4 : out (c),a
        loop: jr loop
        "
    );
    let mut motherboard = machine(program);
    motherboard.write_buffer(
        0x66,
        cpclib_macros::assemble!(
            " push hl : ld hl,(0x8000) : inc hl : ld (0x8000),hl : pop hl : retn"
        ),
    );
    // one second: 50 frames, 8 cursor lines each
    listen(&mut motherboard, 1.0);
    let nmis = motherboard.read_word(0x8000);
    let expected = 50 * 8 / 4;
    assert!(
        (i32::from(nmis) - expected).abs() <= 2,
        "{nmis} NMIs, not {expected}"
    );
}

#[test]
fn ctc_timer_interrupts_through_its_im2_vector() {
    // vector &20; channel 2: timer, prescaler 256, interrupts, constant 250 (62.5 Hz)
    let program = cpclib_macros::assemble!(
        "
        ld sp,0xc000 : ld a,0x90 : ld i,a : im 2
        ld bc,0xf880 : ld a,0x20 : out (c),a
        ld bc,0xf882 : ld a,0xa5 : out (c),a : ld a,250 : out (c),a
        ei
        loop: jr loop
        "
    );
    let mut motherboard = machine(program);
    // channel 2's entry: vector | 2 << 1 = &24; the gate array's interrupts read &FF
    motherboard.write_buffer(0x9024, &[0x00, 0x50]);
    motherboard.write_buffer(0x90ff, &[0x00, 0x60]);
    motherboard.write_buffer(0x6000, cpclib_macros::assemble!(" ei : reti"));
    motherboard.write_buffer(
        0x5000,
        cpclib_macros::assemble!(
            " push hl : ld hl,(0x8000) : inc hl : ld (0x8000),hl : pop hl : ei : reti"
        ),
    );
    listen(&mut motherboard, 1.0);
    let interrupts = motherboard.read_word(0x8000);
    assert!(
        (i32::from(interrupts) - 62).abs() <= 2,
        "{interrupts} interrupts, not 62"
    );
}

/// The speech synthesisers are heard, at their ports.
#[cfg(feature = "ext-speech")]
#[test]
fn the_speech_synthesisers_speak() {
    use bemu::expansion_port::ExpansionDevice;
    use bemu::sound_cards::{DkSpeech, Ssa1, TechniMusique};
    /// What is heard of a card given `bytes` at `port`.
    fn heard<T: ExpansionDevice + Default>(port: u16, bytes: &[u8]) -> f32 {
        let [low, high] = port.to_le_bytes();
        let mut program = vec![0xf3, 0x01, low, high]; // di : ld bc,port
        for byte in bytes {
            program.extend([0x3e, *byte, 0xed, 0x79]); // ld a,byte : out (c),a
        }
        program.extend([0x18, 0xfe]); // jr $
        let mut motherboard = machine(&program);
        motherboard.plug_expansion(Box::<T>::default());
        energy(&listen(&mut motherboard, 0.2).0)
    }
    // the allophone OW, 240 ms
    assert!(heard::<Ssa1>(0xfbee, &[0x35]) > 1e-4);
    assert!(heard::<DkSpeech>(0xfbfe, &[0x35]) > 1e-4);
    assert!(heard::<Ssa1>(0xfbfe, &[0x35]) < 1e-6, "not its port");
    // the pitch, then a frame
    assert!(heard::<TechniMusique>(0xfbfe, &[60, 0xa9, 0xb0, 0xc6, 0x60]) > 1e-5);
}

/// The Play2CPC on a CPC of its own firmware: its AY at the ports of the PlayCity's left one, the RAM in the
/// place of a ROM, and the interrupt of the CURSOR.
#[cfg(feature = "ext-play2cpc")]
#[test]
fn the_play2cpc_gives_an_ay_a_ram_and_an_interrupt() {
    let program = cpclib_macros::assemble!(
        "
        org 0x100
        di : ld sp,0x1000
        ld bc,0xf988 : ld a,1 : out (c),a : ld b,0xf8 : out (c),a
        ld b,0xf9 : ld a,7 : out (c),a : ld b,0xf8 : ld a,0x3e : out (c),a
        ld b,0xf9 : ld a,8 : out (c),a : ld b,0xf8 : ld a,15 : out (c),a
        ld bc,0x7f85 : out (c),c
        ld bc,0xdfe3 : out (c),c
        ld a,0x5a : ld (0xc123),a
        ld a,(0xc123) : ld (0x2000),a
        ld bc,0x7f8d : out (c),c
        ld a,(0xc123) : ld (0x2001),a
        ld bc,0xbc0a : out (c),c : ld bc,0xbd00 : out (c),c
        ld bc,0xbc0e : out (c),c : ld bc,0xbd30 : out (c),c
        ld bc,0xbc0f : out (c),c : ld bc,0xbd00 : out (c),c
        ld bc,0x7e8d : out (c),c
        loop: jr loop
        "
    );
    let mut motherboard = machine(program);
    motherboard.unplug_expansion::<bemu::sound_cards::PlayCity>();
    motherboard.plug_expansion(Box::new(bemu::sound_cards::Play2Cpc::default()));
    // the NMI: counted at &2002
    motherboard.write_buffer(0x66, &[0x21, 0x02, 0x20, 0x34, 0xed, 0x45]);
    motherboard.write_byte(0xc123, 0x11);
    let (left, _) = listen(&mut motherboard, 0.5);
    let measured = frequency(&left);
    let expected = 2_000_000.0 / 16.0 / 256.0;
    assert!((measured - expected).abs() < expected * 0.03, "{measured} Hz, not {expected}");
    assert_eq!(motherboard.read_byte(0x2000), 0x5a, "the RAM of the card, as the ROM &E3");
    assert_eq!(motherboard.read_byte(0x2001), 0x11, "the CPC's under it kept its byte");
    let interrupts = motherboard.read_byte(0x2002);
    assert!(interrupts > 0, "the CURSOR gives an NMI");
}

/// The AY is as loud with a card that makes no sound as alone: half of the mix is for a card heard.
#[cfg(feature = "ext-multiface")]
#[test]
fn only_a_card_that_is_heard_takes_half_of_the_mix() {
    use bemu::sound_cards::PlayCity;
    let mut motherboard = Motherboard::default();
    assert_eq!(motherboard.psg().share_of_the_mix(), 1.0);
    motherboard.plug_expansion(Box::new(bemu::hackit::Hackit::new(&[0; 0x4000]).unwrap()));
    assert_eq!(motherboard.psg().share_of_the_mix(), 1.0, "a silent card");
    motherboard.plug_expansion(Box::new(PlayCity::default()));
    assert_eq!(motherboard.psg().share_of_the_mix(), 0.5);
    assert_eq!(motherboard.expansion_port().unwrap().names(), ["Hackit", "PlayCity"]);
    motherboard.unplug_expansion::<PlayCity>();
    assert_eq!(motherboard.psg().share_of_the_mix(), 1.0, "the silent card is left");
}

/// Another machine takes the cards of the one before, but those of a kind it comes with.
#[cfg(feature = "ext-multiface")]
#[test]
fn the_cards_are_carried_onto_another_machine() {
    use bemu::sound_cards::PlayCity;
    let mut old = Motherboard::default();
    old.plug_expansion(Box::new(bemu::hackit::Hackit::new(&[0; 0x4000]).unwrap()));
    old.plug_expansion(Box::new(PlayCity::default()));
    let mut new = Motherboard::default();
    new.plug_expansion(Box::new(PlayCity::default()));
    new.plug_expansions_missing(old.unplug_expansions());
    assert_eq!(new.expansion_port().unwrap().names(), ["PlayCity", "Hackit"]);
    assert!(old.expansion_port().is_none());
    assert_eq!(old.psg().share_of_the_mix(), 1.0);
}

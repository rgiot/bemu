//! The tape deck with the whole machine (it was in `tape.rs`).

use crate::tape::cdt_of_binary;

    /// The sound of a CDT as a cassette plays it: a WAV file, 8 bits at 44.1 kHz.
    fn wav_of(cdt: &[u8]) -> Vec<u8> {
        use crate::tape::{Tape, TapeDeck, MOTOR_SPIN_UP_US};
        let mut deck = TapeDeck::new(Tape::from_cdt(cdt).unwrap());
        (0..MOTOR_SPIN_UP_US).for_each(|_| deck.advance_us(true));
        let (mut sound, mut phase, mut head) = (Vec::new(), 0, 128f32);
        while !deck.at_end() {
            deck.advance_us(true);
            // the head and its amplifier follow the level in some 30 us
            head += (if deck.level() { 210.0 } else { 60.0 } - head) / 30.0;
            phase += 44_100;
            if phase >= 1_000_000 {
                phase -= 1_000_000;
                sound.push(head as u8);
            }
        }
        let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0".to_vec();
        for value in [44_100u32, 44_100, 0x0008_0001] {
            wav.extend_from_slice(&value.to_le_bytes());
        }
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&(sound.len() as u32).to_le_bytes());
        wav.extend(sound);
        wav
    }

    /// A 6128 (`|TAPE`) loads and runs a binary from a CDT as the firmware wrote it.
    #[test]
    fn the_firmware_loads_a_tape() {
        load("test.cdt", |cdt| cdt);
    }

    #[test]
    fn the_firmware_loads_the_sound_of_a_tape() {
        load("test.wav", |cdt| wav_of(&cdt));
    }

    fn load(name: &str, file: fn(Vec<u8>) -> Vec<u8>) {
        use crate::csl_runner::{CslRunner, MemFiles, PngFiles};
        // LD A,&42 : LD (&4100),A : JR $
        let code = [0x3e, 0x42, 0x32, 0x00, 0x41, 0x18, 0xfe];
        let mut files = MemFiles::default();
        files.insert(
            name,
            file(cdt_of_binary("test", 0x4000, 0x4000, &code, 2000)),
        );
        let mut runner =
            CslRunner::with_io(Box::new(files), Box::new(PngFiles), std::env::temp_dir());
        let script = format!("csl_version 1.0\nreset\nwait 3000000\ntape_insert '{name}'\n\
                      key_output '|TAPE\\(RET)RUN\"\\(RET)'\nwait 2000000\ntape_play\nkey_output ' '\nwait 16000000\n");
        let report = runner.run_text(&script, ".").unwrap();
        assert!(report.ignored.is_empty(), "{:?}", report.ignored);
        assert_eq!(
            runner.motherboard().read_byte(0x4100),
            0x42,
            "the program ran"
        );
        assert_eq!(runner.motherboard().cpu().pc(), 0x4005);
    }

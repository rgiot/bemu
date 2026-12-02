//! The tape deck with the whole machine (it was in `tape.rs`).

use crate::tape::cdt_of_binary;

    /// A 6128 (`|TAPE`) loads and runs a binary from a CDT as the firmware wrote it.
    #[test]
    fn the_firmware_loads_a_tape() {
        use crate::csl_runner::{CslRunner, MemFiles, PngFiles};
        // LD A,&42 : LD (&4100),A : JR $
        let code = [0x3e, 0x42, 0x32, 0x00, 0x41, 0x18, 0xfe];
        let mut files = MemFiles::default();
        files.insert(
            "test.cdt",
            cdt_of_binary("test", 0x4000, 0x4000, &code, 2000),
        );
        let mut runner =
            CslRunner::with_io(Box::new(files), Box::new(PngFiles), std::env::temp_dir());
        let script = "csl_version 1.0\nreset\nwait 3000000\ntape_insert 'test.cdt'\n\
                      key_output '|TAPE\\(RET)RUN\"\\(RET)'\nwait 2000000\ntape_play\nkey_output ' '\nwait 16000000\n";
        let report = runner.run_text(script, ".").unwrap();
        assert!(report.ignored.is_empty(), "{:?}", report.ignored);
        assert_eq!(
            runner.motherboard().read_byte(0x4100),
            0x42,
            "the program ran"
        );
        assert_eq!(runner.motherboard().cpu().pc(), 0x4005);
    }

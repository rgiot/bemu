//! The CSL runner (`bemu::csl_runner`) plays the scripts of the Shaker
//! test-suite; these tests check its own behaviour on small synthetic
//! scripts. `tests/shaker_suite.rs` and `tests/play_demo.rs` are the
//! end-to-end checks against the real, vendored Shaker/Benediction discs.

use crate::common;

use bemu::crtc::CrtcType;
use bemu::csl_runner::CslRunner;
use bemu::z80::{HasValue, Reg16};
use common::screen_lines;
use std::path::PathBuf;

fn scratch_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("bemu_csl_{name}_{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn csl_load_chains_scripts_and_the_last_crtc_select_wins() {
    let dir = scratch_dir("chain");
    std::fs::write(
        dir.join("first.csl"),
        "csl_version 1.0\ncrtc_select 3\nreset\nwait 1000\ncsl_load 'SECOND'\n",
    )
    .unwrap();
    // the chained name has another case and no extension, as in the Shaker files
    std::fs::write(
        dir.join("second.CSL"),
        "csl_version 1.0\ncrtc_select 4\nreset\ntape_play\nwait 500\n",
    )
    .unwrap();

    let mut runner = CslRunner::new(&dir);
    let report = runner.run_file(dir.join("first.csl")).unwrap();

    assert_eq!(runner.motherboard().crtc_type(), CrtcType::Crtc4);
    assert_eq!(
        report.ignored,
        vec!["tape_play: no tape inserted".to_owned()]
    );
    // and told while playing, in the log too
    assert_eq!(runner.take_new_notes(), report.ignored);
    assert!(runner.log().text().contains("note: tape_play: no tape inserted"));
    // the time is the script's: 1000 + 500 microseconds, to an instruction
    assert!(
        (1500..1520).contains(&report.elapsed_us),
        "{} µs",
        report.elapsed_us
    );
}

#[test]
fn reset_rebuilds_the_machine_with_the_selected_crtc() {
    let mut runner = CslRunner::new(scratch_dir("reset"));
    for crtc in CrtcType::ALL {
        let script = format!("crtc_select {}\nreset\nwait 100\n", crtc.label());
        runner.run_text(&script, ".").unwrap();
        assert_eq!(runner.motherboard().crtc_type(), crtc);
        // CRTC 3 is a CPC+'s, the others a CPC's (also coming back from the CPC+)
        assert_eq!(runner.motherboard().model().is_plus(), crtc == CrtcType::Crtc3);
    }
}

/// How finely the machine is stepped is its host's choice, not the script's: the machine a
/// `reset` builds (another CRTC, a CPC+) is stepped as the one it replaces, whether the host
/// gave the precision to the runner (the command line's `--precision`) or to the machine that
/// runs (Machine > Precision while a script plays), and it keeps what the host said of its
/// own speed.
#[test]
fn reset_keeps_the_precision_of_the_host() {
    use bemu::motherboard::{Fallback, Precision};
    let all = [Precision::Ga, Precision::Nop, Precision::Auto];
    for (precision, later) in all.into_iter().zip([Precision::Auto, Precision::Ga, Precision::Nop]) {
        let mut runner = CslRunner::new(scratch_dir("precision"));
        runner.set_precision(precision);
        for crtc in CrtcType::ALL {
            let script = format!("crtc_select {}\nreset\nwait 100\n", crtc.label());
            runner.run_text(&script, ".").unwrap();
            let machine = runner.motherboard();
            assert_eq!(machine.crtc_type(), crtc);
            assert_eq!(machine.precision(), precision, "after a reset to CRTC {}", crtc.label());
            // (nothing forces the ticks on a bare machine: it is stepped as asked)
            assert_eq!(machine.precision_shown(), precision.name());
        }
        runner.motherboard_mut().set_precision(later);
        runner.motherboard_mut().set_fallback(Fallback::TooSlow);
        runner.run_text("crtc_select 1\nreset\nwait 100\ncrtc_select 0\nreset\nwait 100\n", ".").unwrap();
        assert_eq!(runner.motherboard().precision(), later, "chosen on the machine, from {precision:?}");
        assert_eq!(runner.motherboard().fallback(), Fallback::TooSlow);
    }
}

/// A script played from the window or a page takes over from the machine that runs: it is
/// stepped at the precision chosen on that machine (not the one the machine was built with),
/// through the script's `reset` too, and the machine handed back at its end keeps it.
#[test]
fn a_script_takes_the_precision_of_the_machine_it_takes_over_from() {
    use bemu::motherboard::{Fallback, MotherboardBuilder, Precision};
    for chosen in [Precision::Ga, Precision::Nop, Precision::Auto] {
        let mut builder = MotherboardBuilder::default();
        builder.enable_interruptions();
        builder.set_precision(if chosen == Precision::Ga { Precision::Auto } else { Precision::Ga });
        let mut machine = builder.build();
        machine.set_precision(chosen);
        machine.set_fallback(Fallback::Accelerated);

        let mut runner = CslRunner::new(scratch_dir("taken_over"));
        runner.set_machine(builder);
        bemu::frame::start_script(&mut runner, &mut machine);
        assert_eq!(runner.motherboard().precision(), chosen);
        assert_eq!(runner.motherboard().fallback(), Fallback::Accelerated);
        runner.run_text("wait 100\ncrtc_select 1\nreset\nwait 100\n", ".").unwrap();
        assert_eq!(runner.motherboard().crtc_type(), CrtcType::Crtc1A);
        assert_eq!(runner.motherboard().precision(), chosen);
        assert_eq!(runner.motherboard().fallback(), Fallback::Accelerated);
        assert_eq!(bemu::frame::end_script(&mut runner).precision(), chosen);
    }
}

#[test]
fn unknown_scripts_and_discs_are_errors_not_panics() {
    let mut runner = CslRunner::new(scratch_dir("missing"));
    assert!(runner.run_text("disk_insert 'nowhere.dsk'\n", ".").is_err());
    assert!(runner.run_text("csl_load 'nowhere'\n", ".").is_err());
    assert!(runner.run_text("this is not csl\n", ".").is_err());
}

#[test]
#[ignore = "slow: boots the firmware and types on it"]
fn typing_reaches_basic_and_screenshot_saves_the_frame() {
    let dir = scratch_dir("typing");
    let mut runner = CslRunner::new(&dir);
    let report = runner
        .run_text(
            "crtc_select 2\nreset\nwait 3000000\nkey_delay 70000 70000 400000\n\
             key_output 'PRINT 6*7\\(RET)'\nwait 2000000\nscreenshot\n",
            ".",
        )
        .unwrap();

    let screen = screen_lines(runner.motherboard()).join("\n");
    assert!(screen.lines().any(|line| line.trim() == "42"), "{screen}");

    let shot = &report.screenshots[0];
    assert_eq!(shot.crtc, CrtcType::Crtc2);
    use image::GenericImageView;
    let (width, height) = image::open(&shot.path).unwrap().dimensions();
    assert_eq!(width, 832);
    assert!((300..=320).contains(&height), "{height} lines");
}

/// A tiny program that executes exactly one SSM pair (`ED <low> ED <high>`)
/// then parks on `JR $`, at a fixed address - enough to drive `wait_ssm`
/// without booting real firmware. `code`'s low and high bytes must each be
/// one of the SSM standard's 177 "neutral" codes (`SSM-STANDARD-EN.pdf`) -
/// simplest is to keep both within `0x00-0x3F`, as the standard's own
/// worked example does (`ED 3E ED 3D` -> code `0x3D3E`). A byte outside the
/// neutral ranges is a real Z80 instruction (e.g. `0xAB` is `OUTD`) and is
/// correctly never treated as part of a pair - the CSL standard's own
/// `wait_ssm 0xABCD` example is illustrative only, `0xAB` is not neutral.
fn load_one_ssm_pair(runner: &mut CslRunner, code: u16) {
    let motherboard = runner.motherboard_mut();
    let [low, high] = [(code & 0xff) as u8, (code >> 8) as u8];
    // DI first: CslRunner's machine runs with interrupts enabled (real
    // scripts need that), and a HSYNC interrupt landing between the two ED
    // <suffix> instructions - Z80 only accepts one between whole
    // instructions, but that is exactly where this pair's boundary is -
    // would execute other instructions in between and break the pairing
    // (any non-ED-suffix instruction resets it, correctly, per the
    // standard's own "or any other code <> ED resets the expectation").
    motherboard.write_buffer(0x4000, &[0xf3, 0xed, low, 0xed, high, 0x18, 0xfe]); // DI; ED ll ED hh; JR $
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
    motherboard.cpu_mut().reg16_mut(Reg16::Sp).set(0x8000);
}

#[test]
fn wait_ssm_returns_as_soon_as_its_own_code_is_raised() {
    let mut runner = CslRunner::new(scratch_dir("wait_ssm"));
    // the SSM standard's own worked example: ED 3E ED 3D -> code 0x3D3E
    load_one_ssm_pair(&mut runner, 0x3d3e);
    let report = runner
        .run_text("csl_version 1.5\nwait_ssm 0x3D3E\n", ".")
        .unwrap();
    assert_eq!(report.ssm_codes, vec![0x3d3e]);
    assert!(report.ignored.is_empty(), "{:?}", report.ignored);
}

/// The reserved codes: FFFE is a screenshot and FFFF a snapshot, named by the script or by the
/// code, and the others are for other tools: no picture.
#[test]
fn the_reserved_ssm_codes_do_what_the_standard_says() {
    let dir = scratch_dir("ssm_reserved");
    let play = |code: u16, names: &str| {
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut runner = CslRunner::new(&dir);
        load_one_ssm_pair(&mut runner, code);
        let report = runner
            .run_text(
                &format!("csl_version 1.5\n{names}wait_ssm 0x{code:04X}\n"),
                &dir,
            )
            .unwrap();
        assert_eq!(report.ssm_codes, vec![code]);
        assert!(report.ignored.is_empty(), "{:?}", report.ignored);
        let mut files: Vec<String> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        files.sort();
        files
    };
    let names = "screenshot_name 'picture'\nsnapshot_name 'state'\n";
    assert_eq!(play(0xfffe, ""), ["BEMU_0_FFFE.png"]);
    assert_eq!(play(0xfffe, names), ["picture.png"]);
    assert_eq!(play(0xffff, ""), ["BEMU_0_FFFF.sna"]);
    assert_eq!(play(0xffff, names), ["state.sna"]);
    for marks in [0xfffd, 0xfffc, 0xff12, 0x0000] {
        assert!(play(marks, names).is_empty(), "{marks:04X}");
    }
    assert_eq!(
        play(0x02e3, names),
        ["BEMU_0_02E3.png"],
        "the name is for FFFE"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `reset soft` keeps the memory (the firmware clears the 64K it uses) and the time played.
#[test]
fn a_soft_reset_keeps_the_extra_memory() {
    for (reset, kept) in [("soft", true), ("hard", false)] {
        let mut runner = CslRunner::new(scratch_dir("reset"));
        runner.motherboard_mut().write_bank_byte(5, 0x1234, 0xa5);
        let script = format!("csl_version 1.0\nwait 10000\nreset {reset}\nwait 1000\n");
        let report = runner.run_text(&script, ".").unwrap();
        assert!(
            (11_000..11_100).contains(&report.elapsed_us),
            "{reset}: {}",
            report.elapsed_us
        );
        assert_eq!(
            runner.motherboard().read_bank_byte(5, 0x1234) == Some(0xa5),
            kept,
            "{reset}"
        );
    }
}

/// `screenshot vsync` and `snapshot vsync` wait for the VSYNC to start.
#[test]
fn a_picture_waits_for_the_vsync() {
    let dir = scratch_dir("vsync");
    for what in ["screenshot", "snapshot"] {
        let mut runner = CslRunner::new(&dir);
        let script = format!("csl_version 1.0\nreset\nwait 1000000\n{what} vsync\n");
        runner.run_text(&script, &dir).unwrap();
        assert!(runner.motherboard().crtc_vsync(), "{what}");
        let before = runner.elapsed_us();
        runner
            .run_text(&script.replace("reset\nwait 1000000\n", ""), &dir)
            .unwrap();
        let frame = runner.elapsed_us() - before;
        assert!(
            (19_900..20_050).contains(&frame),
            "{what}: the next one, {frame} µs later"
        );
    }
}

/// A script that stops says where, on what and why, with its version and the one supported.
#[test]
fn an_error_says_where_the_script_stopped() {
    let mut runner = CslRunner::new(scratch_dir("error"));
    let error = runner
        .run_text(
            "; a\ncsl_version 1.1\nsnapshot_load 'none.sna'\n",
            "/nowhere",
        )
        .unwrap_err();
    assert!(
        error.starts_with("script, line 3: snapshot_load 'none.sna': /nowhere/none.sna: "),
        "{error}"
    );
    assert!(
        error.ends_with("(csl_version 1.1; bemu plays up to 1.6)"),
        "{error}"
    );
}

/// A script that says 1.0 and waits for a code (CSL 1.5), as the Shaker's: played, with a note.
#[test]
fn an_instruction_newer_than_the_script_is_played() {
    let script = "; a\ncsl_version 1.0\nwait_ssm 0x0102\n";
    assert_eq!(bemu::csl_runner::check(script), Ok(()));
    let mut runner = CslRunner::new(scratch_dir("newer"));
    runner.set_wait_timeout_us(10_000);
    let report = runner.run_text(script, ".").unwrap();
    assert!(
        report.ignored[0].starts_with("played as CSL 1.6: "),
        "{:?}",
        report.ignored
    );
    assert!(
        report.ignored[1].contains("SSM code 0102"),
        "{:?}",
        report.ignored
    );
    // another error is still one
    assert!(runner.run_text("csl_version 1.0\nwat 1\n", ".").is_err());
}

#[test]
fn wait_ssm_gives_up_on_a_code_that_never_comes() {
    let mut runner = CslRunner::new(scratch_dir("wait_ssm_miss"));
    runner.set_wait_timeout_us(10_000); // keep this test fast; the JR $ it parks on never raises anything more
    load_one_ssm_pair(&mut runner, 0x3d3e); // raises 0x3d3e, not the 0x0102 we wait for
    let report = runner
        .run_text("csl_version 1.5\nwait_ssm 0x0102\n", ".")
        .unwrap();
    assert_eq!(
        report.ssm_codes,
        vec![0x3d3e],
        "the other code was still seen and recorded"
    );
    assert_eq!(report.ignored.len(), 1, "{:?}", report.ignored);
    assert!(
        report.ignored[0].contains("wait_ssm"),
        "{:?}",
        report.ignored
    );
}

#[test]
fn wait_driveonoff_returns_once_the_motor_has_cycled() {
    let mut runner = CslRunner::new(scratch_dir("wait_drive"));
    let motherboard = runner.motherboard_mut();
    // Through the real bus, the way firmware does it (see
    // Motherboard::is_fdc_motor_addr): OUT (C),1 to &FAxx turns the drive
    // motor on, OUT (C),0 turns it off. LD BC,&FA01 / OUT (C),C / a short
    // delay / LD BC,&FA00 / OUT (C),C / JR $.
    motherboard.write_buffer(
        0x4000,
        &[
            0x01, 0x01, 0xfa, 0xed, 0x49, 0x06, 0x10, 0x10, 0xfe, 0x01, 0x00, 0xfa, 0xed, 0x49,
            0x18, 0xfe,
        ],
    );
    motherboard.cpu_mut().reg16_mut(Reg16::Pc).set(0x4000);
    motherboard.cpu_mut().reg16_mut(Reg16::Sp).set(0x8000);
    assert!(
        !motherboard.fdc().motor(),
        "starts off, as the program assumes"
    );

    let report = runner
        .run_text("csl_version 1.0\nwait_driveonoff\n", ".")
        .unwrap();
    assert!(report.ignored.is_empty(), "{:?}", report.ignored);
    assert!(
        !runner.motherboard().fdc().motor(),
        "off again once wait_driveonoff returns"
    );
}

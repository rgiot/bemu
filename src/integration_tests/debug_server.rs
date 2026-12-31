//! The debug server's API requests that run a command of the menus (exec, step, run to, config,
//! drive, quit): with the commands behind the server, which are above it. They were
//! `debug_server.rs`'s tests.

use std::sync::mpsc;

use serde_json::{json, Value};

use crate::debug_server::*;
use crate::motherboard::{Motherboard, MotherboardBuilder};
use crate::z80::{HasValue, Reg16, Reg8};

fn machine() -> Motherboard {
    MotherboardBuilder::default()
        .disable_lower_rom()
        .disable_upper_rom()
        .build()
}

fn call(
    server: &mut DebugServer,
    motherboard: &mut Motherboard,
    method: &str,
    path: &str,
    body: &str,
) -> (u16, Value) {
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap();
            (k.to_owned(), v.to_owned())
        })
        .collect();
    let request = ApiRequest {
        method: method.to_owned(),
        path: path.to_owned(),
        query,
        body: body.as_bytes().to_vec(),
    };
    let response = server.handle(&request, motherboard);
    (
        response.status,
        serde_json::from_slice(&response.body).unwrap(),
    )
}

fn server() -> DebugServer {
    DebugServer::with_requests(mpsc::channel().1).with_command_runner(crate::commands::run_for_debugger)
}

/// Run up to `n` instructions, reporting each to the server, stopping
/// when it pauses - as the emulation loop does.
fn run(server: &mut DebugServer, mb: &mut Motherboard, n: usize) {
    for _ in 0..n {
        mb.execute_next_opcode_no_video();
        server.after_instruction(mb);
        if server.paused() {
            break;
        }
    }
}

/// `PC` at 0x4000, paused.
fn paused_at_4000(server: &mut DebugServer, mb: &mut Motherboard) {
    call(server, mb, "POST", "/api/exec", r#"{"addr":16384}"#);
    call(server, mb, "POST", "/api/config", r#"{"paused":true}"#);
    server.poll(mb);
}

#[test]
fn memmap_and_ga_follow_the_mmr_and_the_inks() {
    let (mut server, mut mb) = (server(), machine());
    // LD BC,0x7FC4: OUT (C),C (page 0 bank 0 at 0x4000);
    // LD C,0: OUT (C),C (pen 0); LD C,0x54: OUT (C),C (hardware 20).
    mb.write_buffer(
        0x4000,
        &[
            0x01, 0xc4, 0x7f, 0xed, 0x49, 0x0e, 0x00, 0xed, 0x49, 0x0e, 0x54, 0xed, 0x49,
        ],
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    // The code runs from 0x4000 in bank 1: copy it into the bank about
    // to be mapped there.
    for i in 0..13 {
        let byte = mb.read_bank_byte(1, i).unwrap();
        mb.write_bank_byte(4, i, byte);
    }
    run(&mut server, &mut mb, 6);
    let (status, memmap) = call(&mut server, &mut mb, "GET", "/api/memmap", "");
    assert_eq!(status, 200);
    assert_eq!(memmap["ram_mode"], 4);
    assert_eq!(memmap["regions"][1]["ram_bank"], 4);
    assert_eq!(memmap["regions"][1]["ext"], true);
    assert_eq!(memmap["regions"][1]["rom"], false);
    assert_eq!(memmap["regions"][3]["ram_bank"], 3);
    let (_, ga) = call(&mut server, &mut mb, "GET", "/api/ga", "");
    assert_eq!(ga["ink_idx"][0], 20, "{ga}");
    assert_eq!(ga["ink_firmware"][0], 0);
    assert_eq!(ga["pen"], 0);
    for path in ["/api/crtc", "/api/psg", "/api/fdc"] {
        assert_eq!(call(&mut server, &mut mb, "GET", path, "").0, 200, "{path}");
    }
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/state", "");
    assert_eq!(state["fdc"]["msr"], 128);
}

#[test]
fn counters_count_nops_while_running() {
    let (mut server, mut mb) = (server(), machine());
    // NOP; NOP; LD A,1 (2 NOPs); JR -5 (3 NOPs).
    mb.write_buffer(0x4000, &[0x00, 0x00, 0x3e, 0x01, 0x18, 0xfa]);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    server.after_instruction(&mut mb);
    let (status, _) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/counters",
        r#"{"name":"loop"}"#,
    );
    assert_eq!(status, 200);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/counters",
        r#"{"name":"idle","running":false}"#,
    );
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "POST",
            "/api/counters",
            r#"{"name":"loop"}"#
        )
        .0,
        400,
        "exists"
    );
    run(&mut server, &mut mb, 4);
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/counters", "");
    assert_eq!(
        list["counters"][0],
        json!({ "name": "idle", "nops": 0, "running": false })
    );
    assert_eq!(list["counters"][1]["nops"], 7, "{list}");
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/counters",
        r#"{"name":"loop","action":"stop"}"#,
    );
    run(&mut server, &mut mb, 4);
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/counters", "");
    assert_eq!(list["counters"][1]["nops"], 7);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/counters",
        r#"{"name":"loop","action":"reset"}"#,
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/counters",
        r#"{"name":"loop","action":"start"}"#,
    );
    run(&mut server, &mut mb, 2);
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/counters", "");
    assert_eq!(list["counters"][1]["nops"], 2, "{list}");
    // In the stop events.
    let events = server.subscribe_events(None);
    call(&mut server, &mut mb, "POST", "/api/z80_bp", "0x4000");
    run(&mut server, &mut mb, 4);
    let stop = events.drain()
        .into_iter()
        .find(|e| e.starts_with("event: z80_bp"))
        .unwrap();
    assert!(stop.contains(r#""counters":{"idle":0,"loop":"#), "{stop}");
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "DELETE",
            "/api/counters?name=idle",
            ""
        )
        .0,
        200
    );
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "DELETE",
            "/api/counters?name=idle",
            ""
        )
        .0,
        400
    );
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "POST",
            "/api/counters",
            r#"{"name":"loop","action":"x"}"#
        )
        .0,
        400
    );
    let (_, list) = call(&mut server, &mut mb, "DELETE", "/api/counters", "");
    assert_eq!(list["counters"], json!([]));
}

#[test]
fn breakpoints_drive_the_counters_and_count_their_hits() {
    let (mut server, mut mb) = (server(), machine());
    // LD B,10; loop: NOP; NOP; DJNZ loop; JR $
    mb.write_buffer(0x4000, &[0x06, 0x0a, 0x00, 0x00, 0x10, 0xfc, 0x18, 0xfe]);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    let add = |server: &mut DebugServer, mb: &mut Motherboard, body: &str| {
        call(server, mb, "POST", "/api/breakpoints", body)
    };
    assert_eq!(
        add(
            &mut server,
            &mut mb,
            r#"{"addr":"0x4002","run":"count","reset":"loop","start":"loop","after":0}"#
        )
        .0,
        200
    );
    // Only reset at the first pass: from the second on, keep counting.
    call(&mut server, &mut mb, "DELETE", "/api/breakpoints", "");
    add(
        &mut server,
        &mut mb,
        r#"{"addr":"0x4000","run":"count","reset":"loop"}"#,
    );
    add(
        &mut server,
        &mut mb,
        r#"{"addr":"0x4002","run":"count","start":"loop"}"#,
    );
    add(
        &mut server,
        &mut mb,
        r#"{"addr":"0x4006","stop":"loop","name":"done"}"#,
    );
    let events = server.subscribe_events(None);
    run(&mut server, &mut mb, 100);
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4006);
    let (_, counters) = call(&mut server, &mut mb, "GET", "/api/counters", "");
    assert_eq!(
        counters["counters"][0],
        json!({ "name": "loop", "nops": 9 * 6 + 5, "running": false }),
        "{counters}"
    );
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/breakpoints", "");
    assert_eq!(list["advanced"][1]["hits"], 10);
    assert_eq!(
        list["advanced"][1]["counters"],
        json!([{ "action": "start", "name": "loop" }])
    );
    let all = events.drain();
    assert!(
        !all.iter().any(|e| e.starts_with("event: watch")),
        "count mode is silent"
    );
    let stop = all.iter().find(|e| e.starts_with("event: z80_bp")).unwrap();
    assert!(
        stop.contains(r#""counters":{"loop":59}"#) && stop.contains(r#""hits":1"#),
        "{stop}"
    );

    // A pass count: stop at the 5th hit inside the loop.
    call(&mut server, &mut mb, "DELETE", "/api/breakpoints", "");
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    add(&mut server, &mut mb, r#"{"addr":"0x4003","after":4}"#);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/config",
        r#"{"paused":false}"#,
    );
    run(&mut server, &mut mb, 100);
    assert_eq!(
        (mb.pc(), mb.cpu().reg8(crate::z80::Reg8::B).value()),
        (0x4003, 6)
    );
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/breakpoints", "").1["advanced"][0]["hits"],
        5
    );

    assert_eq!(
        add(&mut server, &mut mb, r#"{"addr":1,"run":"count"}"#).0,
        400,
        "count without counters"
    );
    assert_eq!(add(&mut server, &mut mb, r#"{"addr":1,"start":5}"#).0, 400);
}

#[test]
fn soft_resets_keep_the_ram_hard_ones_clear_it() {
    let (mut server, mut mb) = (server(), MotherboardBuilder::default().build());
    mb.write_bank_byte(1, 0x10, 0x42);
    mb.write_bank_byte(5, 0x10, 0x43);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/config",
        r#"{"do_soft_reset":true}"#,
    );
    assert_eq!(
        (
            mb.pc(),
            mb.read_bank_byte(1, 0x10),
            mb.read_bank_byte(5, 0x10)
        ),
        (0, Some(0x42), Some(0x43))
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/config",
        r#"{"do_hard_reset":true}"#,
    );
    assert_eq!(
        (mb.read_bank_byte(1, 0x10), mb.read_bank_byte(5, 0x10)),
        (Some(0), Some(0))
    );
    mb.execute_next_opcode_no_video();
    assert_ne!(mb.pc(), 0, "runs after a hard reset");
}

#[test]
fn step_runs_one_instruction_then_pauses() {
    let (mut server, mut mb) = (server(), machine());
    mb.write_buffer(0x4000, &[0x3e, 0x42, 0x00]); // LD A,0x42; NOP
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/config",
        r#"{"paused":true}"#,
    );
    server.poll(&mut mb);
    let (_, step) = call(&mut server, &mut mb, "POST", "/api/step", "");
    assert!(!server.paused());
    mb.execute_next_opcode_no_video();
    server.after_instruction(&mut mb);
    assert!(server.paused());
    let (_, ping) = call(&mut server, &mut mb, "GET", "/api/ping", "");
    assert_eq!(ping["emu"]["applied_cmd_seq"], step["cmd_seq"]);
    assert_eq!(mb.cpu().reg8(Reg8::A).get(), 0x42);
    assert_eq!(mb.pc(), 0x4002);
}

#[test]
fn breakpoints_pause_on_the_address() {
    let (mut server, mut mb) = (server(), machine());
    mb.write_buffer(0x4000, &[0x00, 0x00, 0x00, 0x18, 0xfb]); // NOP x3; JR 0x4000
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    assert_eq!(
        call(&mut server, &mut mb, "POST", "/api/z80_bp", "0x4002, 16387").0,
        200
    );
    for _ in 0..2 {
        mb.execute_next_opcode_no_video();
        server.after_instruction(&mut mb);
    }
    assert!(server.paused());
    assert_eq!(server.take_stop(), Some(0x4002));
    let bank_count = mb.physical_bank_count();
    let missing = format!("B{bank_count:02X}:0000");
    assert_eq!(
        call(&mut server, &mut mb, "POST", "/api/z80_bp", &missing).0,
        400
    );
    assert_eq!(call(&mut server, &mut mb, "POST", "/api/z80_bp", "").0, 200);
    assert!(server.has_no_exec_breakpoint());
}

#[test]
fn a_step_is_told_with_its_reason_and_command() {
    let (mut server, mut mb) = (server(), machine());
    mb.write_buffer(0x4000, &[0x00, 0x00]); // NOP; NOP
    paused_at_4000(&mut server, &mut mb);
    let events = server.subscribe_events(None);
    let (_, step) = call(&mut server, &mut mb, "POST", "/api/step", "");
    run(&mut server, &mut mb, 1);
    let stops: Vec<String> = events.drain()
        .into_iter()
        .filter(|e| e.starts_with("event: z80_bp"))
        .collect();
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert!(stops[0].contains(r#""reason":"step""#), "{}", stops[0]);
    assert!(
        stops[0].contains(&format!(r#""cmd_seq":{}"#, step["cmd_seq"])),
        "{} {step}",
        stops[0]
    );
}

#[test]
fn step_over_runs_a_call_whole_and_step_out_leaves_the_routine() {
    let (mut server, mut mb) = (server(), machine());
    // 0x4000: CALL 0x4010; NOP. 0x4010: NOP; NOP; RET
    mb.write_buffer(0x4000, &[0xcd, 0x10, 0x40, 0x00]);
    mb.write_buffer(0x4010, &[0x00, 0x00, 0xc9]);
    mb.cpu_mut().reg16_mut(Reg16::Sp).set(0xbf00);
    paused_at_4000(&mut server, &mut mb);

    let (status, _) = call(&mut server, &mut mb, "POST", "/api/step?mode=over", "");
    assert_eq!(status, 200);
    run(&mut server, &mut mb, 100);
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4003, "after the CALL");

    // Into the routine, then out of it.
    call(&mut server, &mut mb, "POST", "/api/exec", r#"{"addr":16384}"#);
    server.poll(&mut mb);
    call(&mut server, &mut mb, "POST", "/api/step", "");
    run(&mut server, &mut mb, 1);
    assert_eq!(mb.pc(), 0x4010);
    call(&mut server, &mut mb, "POST", "/api/step?mode=out", "");
    run(&mut server, &mut mb, 100);
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4003, "back after the CALL");

    let (status, refused) = call(&mut server, &mut mb, "POST", "/api/step?mode=sideways", "");
    assert_eq!(status, 400, "{refused}");
}

#[test]
fn step_over_runs_a_halt_to_its_end_past_the_bad_syncs() {
    let (mut server, mut mb) = (server(), machine());
    // the usual screen; at 0x4100, IM 1; EI; HALT; NOP; JR $
    crtc_program(&mut mb, 0x4000, STANDARD_CRTC);
    run(&mut server, &mut mb, frames(2));
    mb.write_buffer(0x4100, &[0xed, 0x56, 0xfb, 0x76, 0x00, 0x18, 0xfe]);
    mb.write_buffer(0x0038, &[0xfb, 0xc9]); // EI; RET
    mb.cpu_mut().reg16_mut(Reg16::Sp).set(0xbf00);
    mb.set_pc(0x4100);
    server.run_to(0x4103);
    run(&mut server, &mut mb, 10);
    assert_eq!(mb.pc(), 0x4103, "on the HALT");

    // lines of 63 NOPs: every HSYNC is a bad one, the first met while halted
    crtc_program(&mut mb, 0x4200, &[(0, 62)]);
    // (without the server, still paused)
    for _ in 0..20 {
        mb.execute_next_opcode_no_video();
    }
    mb.set_pc(0x4103);
    server.set_break_on_bad_hsync(true, &mut mb);
    server.set_paused(false);
    run(&mut server, &mut mb, 1000);
    assert!(server.paused(), "stopped by a bad HSYNC");
    assert_eq!(mb.pc(), 0x4103, "while halted");

    call(&mut server, &mut mb, "POST", "/api/step?mode=over", "");
    run(&mut server, &mut mb, 100_000);
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4104, "after the HALT");

    // and the stop on a bad HSYNC is back
    call(&mut server, &mut mb, "POST", "/api/config", r#"{"paused":false}"#);
    server.poll(&mut mb);
    run(&mut server, &mut mb, 1000);
    assert!(server.paused());
}

#[test]
fn run_to_stops_once_at_the_address() {
    let (mut server, mut mb) = (server(), machine());
    mb.write_buffer(0x4000, &[0x00, 0x00, 0x00, 0x18, 0xfb]); // NOP x3; JR 0x4000
    paused_at_4000(&mut server, &mut mb);
    let events = server.subscribe_events(None);
    let (status, _) = call(&mut server, &mut mb, "POST", "/api/run_to", r#"{"addr":"0x4002"}"#);
    assert_eq!(status, 200);
    run(&mut server, &mut mb, 100);
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4002);
    assert!(events.drain()
        .iter()
        .any(|e| e.starts_with("event: z80_bp") && e.contains(r#""reason":"run_to""#)));
    // Once: resumed, it does not stop there again.
    call(&mut server, &mut mb, "POST", "/api/config", r#"{"paused":false}"#);
    server.poll(&mut mb);
    run(&mut server, &mut mb, 20);
    assert!(!server.paused());

    let (status, _) = call(&mut server, &mut mb, "POST", "/api/run_to", r#"{"nothing":1}"#);
    assert_eq!(status, 400);
}

#[test]
fn a_physical_breakpoint_fires_only_on_its_bank() {
    let (mut server, mut mb) = (server(), machine());
    mb.write_buffer(0x4000, &[0x00, 0x00, 0x00, 0x18, 0xfb]); // NOPs; JR 0x4000
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    // 0x4002 is B01:0002 here: a breakpoint on B04:0002 must not fire.
    call(&mut server, &mut mb, "POST", "/api/z80_bp", "B04:0002");
    run(&mut server, &mut mb, 10);
    assert!(!server.paused());
    call(&mut server, &mut mb, "POST", "/api/z80_bp", "B01:0002");
    run(&mut server, &mut mb, 10);
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4002);
}

#[test]
fn memory_write_breakpoints_stop_or_watch() {
    let (mut server, mut mb) = (server(), machine());
    let events = server.subscribe_events(None);
    // LD A,0x81; LD (0xC005),A; NOP; JR -6
    mb.write_buffer(0x4000, &[0x3e, 0x81, 0x32, 0x05, 0xc0, 0x00, 0x18, 0xf8]);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    let (status, added) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/breakpoints",
        r#"{"kind":"mem","access":"w","run":"watch","addr":"0xC000","size":16,"name":"screen"}"#,
    );
    assert_eq!((status, added["index"].clone()), (200, json!(0)));
    run(&mut server, &mut mb, 2);
    assert!(!server.paused(), "watch only reports");
    let watch: Vec<_> = events.drain()
        .into_iter()
        .filter(|e| e.starts_with("event: watch"))
        .collect();
    assert_eq!(watch.len(), 1);
    assert!(
        watch[0].contains(r#""addr":"0xC005""#) && watch[0].contains(r#""name":"screen""#),
        "{}",
        watch[0]
    );
    // made by `ld (&C005),a` at &4002
    assert!(watch[0].contains(r#""by":"0x4002""#), "{}", watch[0]);

    // Now stop, written as rasm/basm store it in REMU.
    call(&mut server, &mut mb, "DELETE", "/api/breakpoints", "");
    let (status, _) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/breakpoints",
        r#"{"remu":"MEM,W,STOP,addr=49157,value=129,valmask=255"}"#,
    );
    assert_eq!(status, 200);
    run(&mut server, &mut mb, 4);
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4005, "stops after the writing instruction");
    let stops = events.drain();
    assert!(
        stops
            .iter()
            .any(|e| e.starts_with("event: z80_bp") && e.contains(r#""kind":"mem""#)),
        "{stops:?}"
    );
    // which instruction it was, PC being already past it
    assert!(
        stops
            .iter()
            .any(|e| e.starts_with("event: z80_bp") && e.contains(r#""by":"0x4002""#)),
        "{stops:?}"
    );
    assert!(
        stops
            .iter()
            .any(|e| e.starts_with("event: pause") && e.contains("true")),
        "{stops:?}"
    );
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/breakpoints", "");
    assert_eq!(list["advanced"][0]["addr"], 0xc005);
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "POST",
            "/api/breakpoints",
            r#"{"addr":1,"condition":"A=="}"#
        )
        .0,
        400
    );
}

#[test]
fn conditions_select_the_hits() {
    let (mut server, mut mb) = (server(), machine());
    // INC A; LD (0xC000),A; JR -5 - writes 1, 2, 3...
    mb.write_buffer(0x4000, &[0x3c, 0x32, 0x00, 0xc0, 0x18, 0xfa]);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    let (status, _) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/breakpoints",
        r#"{"kind":"mem","access":"w","addr":"0xC000","condition":"value == 3 && A = 3 && peek(0xC000) = 3"}"#,
    );
    assert_eq!(status, 200);
    run(&mut server, &mut mb, 100);
    assert!(server.paused());
    assert_eq!(mb.read_byte(0xc000), 3);
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/breakpoints", "");
    assert_eq!(
        list["advanced"][0]["condition"],
        "value == 3 && A = 3 && peek(0xC000) = 3"
    );
}

#[test]
fn reset_and_resume_events() {
    let (mut server, mut mb) = (server(), machine());
    let events = server.subscribe_events(Some(vec!["reset".to_owned()]));
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/config",
        r#"{"do_hard_reset":true,"paused":true}"#,
    );
    server.poll(&mut mb);
    // Filtered on "reset": the pause event is not delivered.
    assert_eq!(
        events.drain(),
        vec!["event: reset\ndata: {\"hard\":true}\n\n".to_owned()]
    );
}

#[test]
fn history_keeps_the_bytes_as_fetched() {
    let (mut server, mut mb) = (server(), machine());
    // LD A,7; XOR A; LD (0x4001),A - the last one zeroes the operand of the first.
    mb.write_buffer(0x4000, &[0x3e, 0x07, 0xaf, 0x32, 0x01, 0x40, 0x00]);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/exec",
        r#"{"addr":16384}"#,
    );
    server.after_instruction(&mut mb); // what a loop does once before running
    run(&mut server, &mut mb, 3);
    let (_, history) = call(&mut server, &mut mb, "GET", "/api/history", "");
    let history = history.as_array().unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(
        (history[0]["pc"].clone(), history[0]["hex"].clone()),
        (json!(0x4000), json!("3E07AF32"))
    );
    assert_eq!(history[0]["current_hex"], "3E00AF32");
    assert_eq!(history[2]["pc"], 0x4003);
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/history?n=1", "")
            .1
            .as_array()
            .unwrap()
            .len(),
        1
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/config",
        r#"{"history_size":1}"#,
    );
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/history", "")
            .1
            .as_array()
            .unwrap()
            .len(),
        0
    );
}

#[test]
fn quit_is_reported_to_the_loop() {
    let (mut server, mut mb) = (server(), machine());
    assert!(!server.quit_requested());
    assert_eq!(call(&mut server, &mut mb, "POST", "/api/quit", "").0, 200);
    assert!(server.quit_requested());
}

/// Code writing the CRTC registers `(register, value)` from `address`, then looping (`JR $`).
fn crtc_program(mb: &mut Motherboard, address: u16, registers: &[(u8, u8)]) {
    let mut code = Vec::new();
    for &(register, value) in registers {
        // LD BC,&BC00+r; OUT (C),C; LD BC,&BD00+v; OUT (C),C
        code.extend([0x01, register, 0xbc, 0xed, 0x49, 0x01, value, 0xbd, 0xed, 0x49]);
    }
    code.extend([0x18, 0xfe]);
    mb.write_buffer(address, &code);
    mb.set_pc(address);
}

const STANDARD_CRTC: &[(u8, u8)] = &[
    (0, 63),
    (1, 40),
    (2, 46),
    (3, 0x8e),
    (4, 38),
    (5, 0),
    (6, 25),
    (7, 30),
    (9, 7),
];

/// Instructions for about `frames` frames of `JR $` (3 NOPs each).
fn frames(frames: usize) -> usize {
    frames * 19968 / 3
}

#[test]
fn sync_breakpoints_stop_on_an_unusual_vsync_or_hsync() {
    let (mut server, mut mb) = (server(), machine());
    crtc_program(&mut mb, 0x4000, STANDARD_CRTC);
    run(&mut server, &mut mb, frames(2));
    server.set_break_on_bad_vsync(true, &mut mb);
    server.set_break_on_bad_hsync(true, &mut mb);
    assert!(server.has_breakpoints() && server.is_active());
    // a standard screen: no stop
    run(&mut server, &mut mb, frames(4));
    assert!(!server.paused(), "{:?}", server.take_stop_note());

    // 38 character rows: the next VSYNC comes 8 lines early (304 lines)
    server.set_break_on_bad_hsync(false, &mut mb);
    crtc_program(&mut mb, 0x4100, &[(4, 37)]);
    run(&mut server, &mut mb, frames(3));
    assert!(server.paused());
    assert!(server.take_stop().is_some());
    let note = server.take_stop_note().unwrap();
    assert!(note.starts_with("VSYNC 19456 NOPs"), "{note}");

    // 63-NOP lines: the next HSYNC comes a NOP early (the VSYNC too, but it is not watched)
    server.set_break_on_bad_vsync(false, &mut mb);
    server.set_break_on_bad_hsync(true, &mut mb);
    server.set_paused(false);
    crtc_program(&mut mb, 0x4200, &[(4, 38), (0, 62)]);
    run(&mut server, &mut mb, frames(1));
    assert!(server.paused());
    let note = server.take_stop_note().unwrap();
    assert!(note.starts_with("HSYNC 63 NOPs"), "{note}");

    // gone with the other breakpoints
    server.clear_breakpoints(&mut mb);
    assert!(!server.breaks_on_bad_hsync() && !mb.watches_syncs());
}

/// The calls of a routine counted by an expression are those it counts itself, with interrupts
/// taken at its first instruction too, and an LDIR there.
#[test]
fn an_expression_counts_the_calls_of_a_routine() {
    let (mut server, mut mb) = (server(), machine());
    let mut monitor = crate::monitor::Monitor::default();
    mb.write_buffer(0x0038, &[0xfb, 0xc9]);
    crtc_program(&mut mb, 0x4000, STANDARD_CRTC);
    mb.set_pc(0x4000);
    for _ in 0..4 {
        crate::frame::run_frame(&mut mb, &mut monitor, Some(&mut server), None, 4 * 40_000);
    }
    // IM 1; EI; loop: LD HL,&7000; LD DE,&7100; LD BC,3; CALL &5000; JR loop
    mb.write_buffer(
        0x4800,
        &[
            0xed, 0x56, 0xfb, 0x21, 0x00, 0x70, 0x11, 0x00, 0x71, 0x01, 0x03, 0x00, 0xcd, 0x00,
            0x50, 0x18, 0xf2,
        ],
    );
    // LDIR; LD HL,(&6000); INC HL; LD (&6000),HL; RET
    mb.write_buffer(
        0x5000,
        &[0xed, 0xb0, 0x2a, 0x00, 0x60, 0x23, 0x22, 0x00, 0x60, 0xc9],
    );
    mb.write_buffer(0x6000, &[0, 0]);
    mb.set_pc(0x4800);
    let said = server.monitor(
        "counter new calls on if PC = &5000\ncounter new ends on PC = &5009\n\
         counter new ints on if PC = &0038\ncounter new per on PC = &5000 reset if PC = &0038 backup PER_INT",
        &mut mb,
    );
    assert!(said.error.is_none(), "{:?}", said.error);
    server.set_paused(false);
    for _ in 0..50 {
        crate::frame::run_frame(&mut mb, &mut monitor, Some(&mut server), None, 4 * 40_000);
    }
    let bank = server.counter_bank();
    let value = |name: &str| bank.value(bank.counter(name).unwrap()).unwrap();
    let calls = u64::from(mb.read_byte(0x6000)) + 256 * u64::from(mb.read_byte(0x6001));
    assert!(
        calls > 10_000 && value("ints") > 200,
        "{calls} {}",
        value("ints")
    );
    // (a call begun counts, before the routine counts it)
    let begun = u64::from((0x5000..0x5009).contains(&mb.pc()));
    assert_eq!(
        (value("calls"), value("ends")),
        (calls + begun, calls),
        "PC {:04X}",
        mb.pc()
    );
}

/// The system's counters: a screen of 312 lines, then one of 304, their lengths traced; and a
/// stop on the first frame of another length. A counter defined as they are has their values.
#[test]
fn the_counters_measure_each_frame() {
    let (mut server, mut mb) = (server(), machine());
    let mut monitor = crate::monitor::Monitor::default();
    let mut run = |server: &mut DebugServer, mb: &mut Motherboard, count: usize| {
        for _ in 0..count {
            if server.paused() {
                break;
            }
            crate::frame::run_frame(mb, &mut monitor, Some(server), None, 4 * 40_000);
        }
    };
    let say = |server: &mut DebugServer, mb: &mut Motherboard, lines: &str| {
        let said = server.monitor(lines, mb);
        assert!(said.error.is_none(), "{lines}: {:?}", said.error);
        said.output
    };
    // (interrupts taken: IM 1, EI, and the handler at &0038: EI, RET)
    mb.write_buffer(0x0038, &[0xfb, 0xc9]);
    mb.write_buffer(0x3ffd, &[0xed, 0x56, 0xfb]);
    crtc_program(&mut mb, 0x4000, STANDARD_CRTC);
    mb.set_pc(0x3ffd);
    run(&mut server, &mut mb, 4);
    assert!(
        mb.watched_events().is_empty(),
        "nothing asks for them: they cost nothing"
    );
    say(
        &mut server,
        &mut mb,
        "trace vsync\nbreak vsync if VSYNC_LINES_LAST <> 312",
    );
    say(
        &mut server,
        &mut mb,
        "counter new mine on line reset vsync backup size\ncounter new nops reset vsync backup time\n\
         counter new fields on frame\ncounter new hsyncs on hsync reset vsync\ncounter new syncs on sync reset vsync\n\
         counter new ints on interrupt reset frame\ncounter new good on size=312",
    );
    server.set_paused(false);
    run(&mut server, &mut mb, 6);
    assert!(!server.paused(), "{:?}", server.take_stop_note());
    let history = |server: &DebugServer, name: &str| -> Vec<u64> {
        let bank = server.counter_bank();
        bank.resets(bank.counter(name).unwrap()).collect()
    };
    for (name, had) in [
        ("VSYNC_LINES_ELAPSED", 312),
        ("mine", 312),
        ("VSYNC_NOPS_ELAPSED", 312 * 64),
        ("nops", 312 * 64),
        ("hsyncs", 312),
        // (a pulse a line, and the VSYNC's own edge)
        ("syncs", 313),
        ("ints", 6),
    ] {
        let measured = history(&server, name);
        assert!(
            measured.len() >= 4 && measured.iter().all(|value| *value == had),
            "{name}: {measured:?}"
        );
    }
    let frames = history(&server, "mine").len() as u64;
    let bank = server.counter_bank();
    assert_eq!(bank.value(bank.counter("good").unwrap()), Some(frames));
    assert!(bank.value(bank.counter("fields").unwrap()).unwrap() >= frames);
    // 38 character rows
    crtc_program(&mut mb, 0x4100, &[(4, 37)]);
    run(&mut server, &mut mb, 4);
    assert!(server.paused());
    assert_eq!(history(&server, "mine").last(), Some(&304));
    assert_eq!(
        server.take_stop_note().unwrap(),
        "vsync: hsyncs 304, mine 304, nops 19456, syncs 305, VSYNC_LINES_ELAPSED 304, VSYNC_NOPS_ELAPSED 19456"
    );
    let said = say(
        &mut server,
        &mut mb,
        "p VSYNC_NOPS_LAST - time\np nops < 8\ncounter history mine\nvariable size",
    );
    assert!(
        said.starts_with("0 (0x0)\n-1 ")
            && said.contains("    1 x 304\n")
            && said.contains("304 (0x130)"),
        "{said}"
    );
    // a variable is written by hand too
    assert!(say(&mut server, &mut mb, "variable limit = size + 8").contains("312 (0x138)"));
    say(
        &mut server,
        &mut mb,
        "condition 1 if size = limit AND mine < 2",
    );
    assert!(server
        .monitor("condition 1 if nobody = 1", &mut mb)
        .error
        .unwrap()
        .contains("nobody"));

    // one breakpoint left still needs them, none does not
    say(&mut server, &mut mb, "counter delete ints");
    call(&mut server, &mut mb, "DELETE", "/api/counters", "");
    say(&mut server, &mut mb, "delete 1");
    assert!(!mb.watched_events().is_empty());
    say(&mut server, &mut mb, "delete 0");
    assert!(
        mb.watched_events().is_empty()
            && server.event_breakpoints().is_empty()
            && !server.is_active()
    );
}

/// The stop on an interrupt: on the handler's first instruction, in mode 1 and in mode 2, and not
/// on an `RST &38` of the program's own.
#[test]
fn the_stop_on_an_interrupt_is_on_its_handler_whatever_the_mode() {
    let (mut server, mut mb) = (server(), machine());
    // &4000: IM 1; EI; JR $      the handler at &0038: EI; RET
    mb.write_buffer(0x4000, &[0xed, 0x56, 0xfb, 0x18, 0xfe]);
    mb.write_buffer(0x0038, &[0xfb, 0xc9]);
    paused_at_4000(&mut server, &mut mb);
    server.set_paused(false);
    server.set_break_on_interrupt(true);
    assert!(server.has_breakpoints() && server.is_active());
    run(&mut server, &mut mb, frames(1));
    assert!(server.paused() && server.take_stop().is_some());
    assert_eq!(mb.pc(), 0x0038);
    let note = server.take_stop_note().unwrap();
    assert_eq!(
        note,
        "interrupt (the Gate Array's) taken before 0x4003, its handler at 0x0038"
    );

    // mode 2: the handler is where the table says (I = &41: the word at &41FF)
    mb.write_buffer(0x4100, &[0x3e, 0x41, 0xed, 0x47, 0xed, 0x5e, 0xfb, 0x18, 0xfe]);
    mb.write_buffer(0x41ff, &[0x00, 0x43]);
    mb.write_buffer(0x4300, &[0xfb, 0xc9]);
    mb.set_pc(0x4100);
    server.set_paused(false);
    run(&mut server, &mut mb, frames(1));
    assert!(server.paused());
    assert_eq!(mb.pc(), 0x4300);
    let note = server.take_stop_note().unwrap();
    assert!(note.ends_with("taken before 0x4107, its handler at 0x4300"), "{note}");

    // an RST &38 of the program is no interrupt: DI; RST &38 (which returns); JR $
    mb.write_buffer(0x4400, &[0xf3, 0xff, 0x18, 0xfe]);
    mb.write_buffer(0x0038, &[0xc9]);
    mb.set_pc(0x4400);
    server.set_paused(false);
    run(&mut server, &mut mb, frames(1));
    assert!(!server.paused(), "{:?}", server.take_stop_note());

    // gone with the other breakpoints
    server.clear_breakpoints(&mut mb);
    assert!(!server.breaks_on_interrupt() && !server.has_breakpoints());
}

/// `/api/command`: the commands of the menus listed and run, one or several a request; the ones
/// that are a host's are handed to it when there is one.
#[test]
fn the_commands_of_the_menus_are_listed_and_run() {
    let mut server = server().with_command_lister(crate::commands::list_for_debugger);
    let mut mb = machine();
    let (status, list) = call(&mut server, &mut mb, "GET", "/api/command?q=crtc", "");
    let ids: Vec<_> = list["commands"].as_array().unwrap().iter().map(|command| command["id"].as_str().unwrap()).collect();
    assert_eq!(status, 200);
    assert!(ids.contains(&"machine-crtc-1") && ids.contains(&"view-crtc") && !ids.contains(&"wav-start"), "{ids:?}");
    let crtc1 = &list["commands"][ids.iter().position(|id| *id == "machine-crtc-1").unwrap()];
    assert_eq!((&crtc1["kind"], &crtc1["menu"]), (&json!("radio"), &json!(["Machine", "CRTC", "CRTC 1A"])));
    assert_eq!(list["host"], json!(false));
    // what stops a recording is a command too
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/command?q=wav", "");
    let ids: Vec<_> = list["commands"].as_array().unwrap().iter().map(|command| command["id"].as_str().unwrap()).collect();
    assert!(ids.contains(&"wav-start") && ids.contains(&"wav-stop"), "{ids:?}");
    let (_, all) = call(&mut server, &mut mb, "GET", "/api/command", "");
    assert!(all["commands"].as_array().unwrap().len() > 400);

    // one command: what it says is answered
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/command", r#"{"id":"machine-crtc-1"}"#);
    assert_eq!((status, &reply["results"]), (200, &json!([{ "id": "machine-crtc-1", "message": "CRTC 1A", "handed": false }])));
    assert_eq!(mb.crtc_type().to_string(), "1A");
    // several, in order: a whole machine in a request
    let body = r#"{"commands":[{"id":"machine-crtc-0"},{"id":"machine-ram-256"},{"id":"debug-set-pc","arg":16384}]}"#;
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/command", body);
    assert_eq!((status, reply["results"].as_array().unwrap().len()), (200, 3), "{reply}");
    assert_eq!((mb.crtc_type().to_string().as_str(), mb.cpu().reg16(Reg16::Pc).value()), ("0", 0x4000));
    assert_eq!(reply["results"][1]["message"], json!("256K of RAM"));
    // the first that fails ends them: the ones before it stay done, and are told
    let body = r#"{"commands":[{"id":"machine-crtc-2"},{"id":"no-such-command"},{"id":"machine-crtc-1"}]}"#;
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/command", body);
    assert_eq!((status, reply["results"].as_array().unwrap().len()), (400, 1), "{reply}");
    assert!(reply["error"].as_str().unwrap().starts_with("no-such-command: "), "{reply}");
    assert_eq!(mb.crtc_type().to_string(), "2");
    for body in [r#"{}"#, r#"{"id":"machine-crtc-1","commands":[]}"#, r#"{"id":"machine-crtc-1","arg":[1]}"#, r#"{"id":"machine-crtc-1","args":1}"#] {
        assert_eq!(call(&mut server, &mut mb, "POST", "/api/command", body).0, 400, "{body}");
    }
    // a command that asks something, given nothing: the question is told
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/command", r#"{"id":"debug-set-pc"}"#);
    assert!(status == 400 && reply["error"].as_str().unwrap().ends_with(": missing"), "{reply}");

    // the speed is a host's: refused with none, handed to the one there is
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/command", r#"{"id":"speed-max"}"#);
    assert_eq!((status, &reply["error"]), (400, &json!("speed-max: not available here")));
    server.host_takes_commands(|id| id.starts_with("speed-"));
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/command", r#"{"id":"speed-max"}"#);
    assert_eq!((status, &reply["results"]), (200, &json!([{ "id": "speed-max", "message": null, "handed": true }])));
    assert!(matches!(&server.take_host_commands()[..], [(id, None)] if id == "speed-max"));
    // (not one this host takes)
    assert_eq!(call(&mut server, &mut mb, "POST", "/api/command", r#"{"id":"audio-mute-toggle"}"#).0, 400);
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/command?q=speed-max", "");
    assert_eq!(list["host"], json!(true));
}

/// `/api/machine` and `/api/expansions`: settings that go together read and set in one request,
/// checked before any is changed, by the commands of the menus.
#[test]
fn a_form_sets_what_goes_together_in_one_request() {
    let mut server = server().with_forms(crate::commands::form_for_debugger);
    let mut mb = machine();
    let (status, form) = call(&mut server, &mut mb, "GET", "/api/machine", "");
    assert_eq!(status, 200);
    assert_eq!((&form["model"], &form["crtc"], &form["ram"], &form["said"]), (&json!("cpc6128"), &json!("0"), &json!("128"), &json!([])));
    assert_eq!(form["choices"]["crtc"], json!(["0", "1", "1b", "2", "3", "4"]));

    let (status, form) = call(&mut server, &mut mb, "POST", "/api/machine", r#"{"ram":256,"crtc":"1","model":"cpc464","reset":"hard"}"#);
    assert_eq!(status, 200, "{form}");
    // the model first, whatever the order of the request
    assert_eq!(form["said"], json!(["464", "CRTC 1A", "256K of RAM"]));
    assert_eq!((&form["model"], &form["crtc"], &form["ram"]), (&json!("cpc464"), &json!("1"), &json!("256")));
    assert_eq!((mb.crtc_type().to_string().as_str(), mb.total_ram_kb()), ("1A", 256));
    // sent back as read, nothing is changed; the model's own memory is asked as `default`
    let mut back = form.clone();
    for field in ["choices", "said"] {
        back.as_object_mut().unwrap().remove(field);
    }
    let (_, form) = call(&mut server, &mut mb, "POST", "/api/machine", &back.to_string());
    assert_eq!(form["said"], json!([]));
    let (_, form) = call(&mut server, &mut mb, "POST", "/api/machine", r#"{"ram":"default"}"#);
    assert_eq!((&form["ram"], mb.total_ram_kb()), (&json!("64"), 64));
    // one field wrong: none is set
    for (body, field) in [
        (r#"{"model":"cpc6128","crtc":"9"}"#, "crtc"),
        (r#"{"model":"cpc6128","cpu":"z80"}"#, "cpu"),
        (r#"{"model":"cpc6128","reset":"warm"}"#, "reset"),
        (r#"{"model":["cpc6128"]}"#, "model"),
    ] {
        let (status, reply) = call(&mut server, &mut mb, "POST", "/api/machine", body);
        assert_eq!((status, reply["field"].as_str()), (400, Some(field)), "{body}: {reply}");
    }
    assert_eq!(call(&mut server, &mut mb, "GET", "/api/machine", "").1["model"], json!("cpc464"));

    // the cards: plugged and unplugged together
    let (_, cards) = call(&mut server, &mut mb, "GET", "/api/expansions", "");
    assert_eq!((&cards["cards"]["playcity"], &cards["cards"]["digiblaster"]), (&json!(false), &json!(false)));
    let (status, cards) = call(&mut server, &mut mb, "POST", "/api/expansions", r#"{"playcity":true,"digiblaster":true}"#);
    assert_eq!((status, &cards["cards"]["playcity"], &cards["cards"]["digiblaster"]), (200, &json!(true), &json!(true)), "{cards}");
    let (_, cards) = call(&mut server, &mut mb, "POST", "/api/expansions", r#"{"playcity":true,"digiblaster":false}"#);
    assert_eq!((&cards["cards"]["playcity"], &cards["cards"]["digiblaster"]), (&json!(true), &json!(false)));
    for (body, field) in [(r#"{"playcity":false,"nosuch":true}"#, "nosuch"), (r#"{"playcity":"yes"}"#, "playcity")] {
        let (status, reply) = call(&mut server, &mut mb, "POST", "/api/expansions", body);
        assert_eq!((status, reply["field"].as_str()), (400, Some(field)), "{body}: {reply}");
    }
    assert_eq!(call(&mut server, &mut mb, "GET", "/api/expansions", "").1["cards"]["playcity"], json!(true));

    // a card that keeps a file is a host's: refused with none; handed over to one, and what
    // follows it in the form goes after it, in order
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/expansions", r#"{"multiface":true}"#);
    assert_eq!((status, reply["field"].as_str()), (400, Some("multiface")), "{reply}");
    server.host_takes_commands(|id| id.starts_with("expansion-"));
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/expansions", r#"{"multiface":true,"reset":"hard"}"#);
    assert_eq!((status, reply["said"].as_array().unwrap().len()), (200, 2), "{reply}");
    let handed: Vec<_> = server.take_host_commands().into_iter().map(|(id, _)| id).collect();
    assert_eq!(handed, ["expansion-multiface-toggle", "machine-reset-hard"]);
}

/// `/api/keys`: keys and joystick switches held down until told otherwise, whatever lets them
/// go meanwhile (the host's keyboard, applied at each of its frames), or for some frames.
#[test]
fn keys_are_held_at_the_api_s_word() {
    use bemu_input::keyboard::{all_keys, CpcKey};
    let (mut server, mut mb) = (server(), machine());
    let is_down = |mb: &Motherboard, key: CpcKey| mb.keyboard().is_pressed(key);
    let (status, keys) = call(&mut server, &mut mb, "GET", "/api/keys", "");
    assert_eq!((status, keys["keys"].as_array().unwrap().len(), keys["matrix"].as_array().unwrap().len()), (200, all_keys().len(), 10));
    assert_eq!((&keys["held"], &keys["down"]), (&json!([]), &json!([])));

    let (status, keys) = call(&mut server, &mut mb, "POST", "/api/keys", r#"{"down":["A","joy0_fire1"]}"#);
    assert_eq!((status, &keys["held"]), (200, &json!([{ "key": "a", "frames": null }, { "key": "joy0_fire1", "frames": null }])), "{keys}");
    assert_eq!(keys["down"], json!(["a", "joy0_fire1"]));
    assert!(keys.get("keys").is_none(), "the names are GET's");
    assert!(is_down(&mb, CpcKey::A) && is_down(&mb, CpcKey::Joy0Fire1));
    // the host's keyboard lets every key go at its frame: they are down again at the turn
    mb.keyboard_mut().release_all();
    server.poll(&mut mb);
    assert!(is_down(&mb, CpcKey::A) && is_down(&mb, CpcKey::Joy0Fire1));

    // one let go, the other stays
    let (_, keys) = call(&mut server, &mut mb, "POST", "/api/keys", r#"{"up":["a"]}"#);
    assert_eq!(keys["held"], json!([{ "key": "joy0_fire1", "frames": null }]));
    assert!(!is_down(&mb, CpcKey::A) && is_down(&mb, CpcKey::Joy0Fire1));

    // for two frames: let go by itself
    let (_, keys) = call(&mut server, &mut mb, "POST", "/api/keys", r#"{"down":["space"],"frames":2}"#);
    assert_eq!(keys["held"][1], json!({ "key": "space", "frames": 2 }));
    const FRAME: usize = 312 * 64 * 4;
    let start = mb.t_state_counter().value();
    while mb.t_state_counter().value() < start + FRAME {
        mb.execute_next_opcode_no_video();
    }
    server.poll(&mut mb);
    assert!(is_down(&mb, CpcKey::Space));
    assert_eq!(call(&mut server, &mut mb, "GET", "/api/keys", "").1["held"][1]["frames"], json!(1));
    while mb.t_state_counter().value() < start + 2 * FRAME {
        mb.execute_next_opcode_no_video();
    }
    server.poll(&mut mb);
    assert!(!is_down(&mb, CpcKey::Space) && is_down(&mb, CpcKey::Joy0Fire1));
    assert_eq!(call(&mut server, &mut mb, "GET", "/api/keys", "").1["held"], json!([{ "key": "joy0_fire1", "frames": null }]));

    // a wrong name: nothing of the request is pressed
    for (body, field) in [
        (r#"{"down":["b","nosuch"]}"#, Some("down")),
        (r#"{"held":["b"],"up":["joy9"]}"#, Some("up")),
        (r#"{"frames":3}"#, None),
        (r#"{"up":["b"],"frames":3}"#, Some("frames")),
        (r#"{"down":["b"],"frames":0}"#, Some("frames")),
        (r#"{"down":"b"}"#, Some("down")),
        (r#"{}"#, None),
    ] {
        let (status, reply) = call(&mut server, &mut mb, "POST", "/api/keys", body);
        assert_eq!((status, reply["field"].as_str()), (400, field), "{body}: {reply}");
        assert!(!is_down(&mb, CpcKey::B) && is_down(&mb, CpcKey::Joy0Fire1), "{body}");
    }

    // all the keys held given at once, then none
    let (_, keys) = call(&mut server, &mut mb, "POST", "/api/keys", r#"{"held":["shift","2"]}"#);
    assert_eq!(keys["down"], json!(["digit2", "shift"]));
    assert!(!is_down(&mb, CpcKey::Joy0Fire1));
    let (_, keys) = call(&mut server, &mut mb, "POST", "/api/keys", r#"{"held":[]}"#);
    assert_eq!((&keys["held"], &keys["down"], &keys["matrix"][2]), (&json!([]), &json!([]), &json!("ff")));
    mb.keyboard_mut().release_all();
    server.poll(&mut mb);
    assert_eq!(mb.keyboard().lines(), [0xff; 10]);
}

/// `/api/disc`: a blank disc put in a drive, read back as a DSK, exchanged with the other
/// drive's, taken out.
#[test]
fn the_disc_of_a_drive_is_read_back_and_taken_out() {
    use bemu_chips::fdc::FdcDrive;
    let (mut server, mut mb) = (server(), machine());
    let image = |server: &mut DebugServer, mb: &mut Motherboard, drive: &str| {
        let request = ApiRequest { method: "GET".into(), path: "/api/disc".into(), query: vec![("drive".into(), drive.into())], body: Vec::new() };
        server.handle(&request, mb)
    };
    // an empty drive has no disc to give, nor to take out
    assert_eq!(image(&mut server, &mut mb, "0").status, 400);
    let (status, reply) = call(&mut server, &mut mb, "DELETE", "/api/disc?drive=0", "");
    assert_eq!((status, reply["field"].as_str()), (400, Some("drive")), "{reply}");

    let (status, fdc) = call(&mut server, &mut mb, "POST", "/api/disc?drive=1&new=data", "");
    assert_eq!((status, &fdc["drives"][0]["disc"], fdc["drives"][1]["disc"]["format"].as_str()), (200, &Value::Null, Some("Data")), "{fdc}");
    // the CPC's writes are in what is read back
    mb.fdc_mut().edit_image(FdcDrive::B, |disc| disc.write_sector_bytes(0, 0, 0, 0, 0, &[0x1a; 16])).expect("a disc").unwrap();
    let read = image(&mut server, &mut mb, "1");
    assert_eq!((read.status, read.content_type), (200, "application/octet-stream"));
    assert!(read.body.starts_with(b"EXTENDED") && read.headers.iter().any(|(name, value)| name == "Content-Disposition" && value.contains("disc-b.dsk")));
    let disc = bemu_media::disc_image::load_dsk(&read.body).unwrap();
    assert_eq!(disc.to_bytes(), mb.fdc().image(FdcDrive::B).unwrap().to_bytes());

    // exchanged with drive A's (none), then given back to the machine as any disc image
    let (status, fdc) = call(&mut server, &mut mb, "POST", "/api/disc?swap=1", "");
    assert_eq!((status, fdc["drives"][0]["disc"]["format"].as_str(), &fdc["drives"][1]["disc"]), (200, Some("Data"), &Value::Null), "{fdc}");
    let request = ApiRequest { method: "POST".into(), path: "/api/media".into(), query: vec![("drive".into(), "1".into())], body: read.body.clone() };
    assert_eq!(server.handle(&request, &mut mb).status, 200);
    assert_eq!(image(&mut server, &mut mb, "1").body, read.body);

    let (status, fdc) = call(&mut server, &mut mb, "DELETE", "/api/disc?drive=0", "");
    assert_eq!((status, &fdc["drives"][0]["disc"]), (200, &Value::Null), "{fdc}");
    assert!(!mb.fdc().has_disk(FdcDrive::A) && mb.fdc().has_disk(FdcDrive::B));

    for (method, path) in [
        ("POST", "/api/disc?drive=0"),
        ("POST", "/api/disc?drive=0&new=system"),
        ("POST", "/api/disc?drive=0&new=data&swap=1"),
        ("POST", "/api/disc?drive=2&new=data"),
        ("DELETE", "/api/disc?drive=1&swap=1"),
        ("GET", "/api/disc?drive=1&new=data"),
    ] {
        let (status, reply) = call(&mut server, &mut mb, method, path, "");
        assert_eq!(status, 400, "{method} {path}: {reply}");
    }
    assert!(!mb.fdc().has_disk(FdcDrive::A) && mb.fdc().has_disk(FdcDrive::B));
}

/// `/api/branch`: a branch that is not in the past kept is refused, not answered as done.
#[cfg(feature = "rewind")]
#[test]
fn a_branch_that_is_not_is_refused() {
    let (mut server, mut mb) = (server(), machine());
    call(&mut server, &mut mb, "POST", "/api/rewind", r#"{"on":true}"#);
    for method in ["POST", "DELETE"] {
        let (status, reply) = call(&mut server, &mut mb, method, "/api/branch?id=99", "");
        assert_eq!((status, reply["field"].as_str()), (400, Some("id")), "{method}: {reply}");
    }
}

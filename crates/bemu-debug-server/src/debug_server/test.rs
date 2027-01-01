//! The debug server's tests, through its routes as a client calls them.

use super::*;
use bemu_core::motherboard::MotherboardBuilder;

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
    DebugServer::with_requests(mpsc::channel().1)
}

#[test]
fn memmap_names_the_roms() {
    let (mut server, mut mb) = (server(), MotherboardBuilder::default().build());
    let (_, memmap) = call(&mut server, &mut mb, "GET", "/api/memmap", "");
    assert_eq!(memmap["regions"][0]["rom"], true);
    assert_eq!(memmap["regions"][0]["rom_bank"], 255);
    assert!(
        memmap["regions"][0].get("ram_bank").is_none(),
        "only for RAM, as in AMSpiriT"
    );
    assert_eq!(
        memmap["regions"][0]["write_bank"], 0,
        "writes go to the RAM below"
    );
    assert_eq!(memmap["regions"][1]["name"], "4000");
    assert_eq!(memmap["regions"][3]["rom"], true);
    assert_eq!(memmap["regions"][3]["rom_bank"], 0);
}

fn beam(x: usize, line: usize) -> Beam {
    Beam {
        x,
        line,
        crop_x: 126,
        crop_y: 33,
    }
}

#[test]
fn raster_breakpoints_fire_when_the_beam_passes() {
    let at = |line, nop| RasterBreakpoint {
        line,
        x: nop * BEAM_TICKS_PER_NOP,
        name: None,
    };
    // Line 100, NOP 10.
    assert!(at(Some(100), 10).passed(beam(150, 100), beam(170, 100)));
    assert!(at(Some(100), 10).passed(beam(150, 100), beam(160, 100)));
    assert!(
        !at(Some(100), 10).passed(beam(160, 100), beam(200, 100)),
        "already passed"
    );
    assert!(!at(Some(100), 10).passed(beam(150, 99), beam(170, 99)));
    // The start of a line, reached through the end of the previous.
    assert!(at(Some(100), 0).passed(beam(1000, 99), beam(30, 100)));
    // Through a new frame.
    assert!(at(Some(0), 1).passed(beam(1000, 311), beam(40, 0)));
    assert!(
        at(Some(311), 63).passed(beam(1000, 311), beam(40, 0)),
        "the end of the frame"
    );
    assert!(!at(Some(100), 0).passed(beam(1000, 311), beam(40, 0)));
    // Every line.
    assert!(at(None, 10).passed(beam(150, 7), beam(170, 7)));
    assert!(at(None, 10).passed(beam(150, 8), beam(170, 8)));
    assert!(at(None, 0).passed(beam(1010, 8), beam(10, 9)));
    assert!(!at(None, 10).passed(beam(170, 8), beam(200, 8)));
    // The monitor pulled the picture back a few ticks: not a new frame, not a new line.
    assert!(!at(Some(100), 10).passed(beam(170, 5), beam(160, 5)));
    assert!(!at(None, 10).passed(beam(170, 8), beam(160, 8)));
}

#[test]
fn raster_bp_positions_in_pixels_or_nops() {
    let (mut server, mut mb) = (server(), machine());
    let (status, set) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/raster_bp?x=200&y=50",
        "",
    );
    assert_eq!(status, 200);
    assert_eq!(set["breakpoints"][0]["frame_nop"], 50 * 64 + 12);
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/raster_bp?frame_nop=19967&add=1",
        "",
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/raster_bp?nop=5&add=1",
        "",
    );
    let (_, list) = call(&mut server, &mut mb, "GET", "/api/raster_bp", "");
    assert_eq!(list["breakpoints"][1]["line"], 311);
    assert_eq!(list["breakpoints"][1]["nop"], 63);
    assert!(list["breakpoints"][2].get("line").is_none(), "{list}");
    // Picture coordinates need the beam.
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "POST",
            "/api/raster_bp?x=0&y=0&crop=1",
            ""
        )
        .0,
        400
    );
    server.set_beam(beam(0, 0));
    let (_, set) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/raster_bp?x=2&y=0&crop=1",
        "",
    );
    assert_eq!(set["breakpoints"].as_array().unwrap().len(), 1, "replaces");
    assert_eq!(set["breakpoints"][0]["x"], 128);
    assert_eq!(set["breakpoints"][0]["line"], 33);
    assert_eq!(
        call(&mut server, &mut mb, "POST", "/api/raster_bp?nop=64", "").0,
        400
    );
    let (_, cleared) = call(&mut server, &mut mb, "POST", "/api/raster_bp?enable=0", "");
    assert_eq!(cleared["breakpoints"], json!([]));
    let (_, position) = call(&mut server, &mut mb, "GET", "/api/beam?crop=1", "");
    assert_eq!(
        (position["x"].clone(), position["y"].clone()),
        (json!(-126), json!(-33))
    );
    assert_eq!(position["nops_per_frame"], 19968);
}

#[test]
fn a_raster_breakpoint_stops_the_running_machine_on_its_line() {
    use bemu_core::monitor::Monitor;
    let (mut server, mut mb) = (server(), MotherboardBuilder::default().build());
    let mut monitor = Monitor::default();
    let events = server.events.subscribe(None).unwrap();
    let mut step = |server: &mut DebugServer, mb: &mut Motherboard| {
        mb.execute_next_opcode_with_video(|(rgb, sync)| monitor.receive(rgb, sync));
        let (x, line) = monitor.beam();
        let (crop_x, crop_y) = monitor.crop_origin();
        server.set_beam(Beam {
            x,
            line,
            crop_x,
            crop_y,
        });
        server.after_instruction(mb);
    };
    // Let the firmware set the CRTC up and the monitor lock.
    for _ in 0..4 * 19968 / 3 {
        step(&mut server, &mut mb);
    }
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/raster_bp?line=200&nop=20&name=split",
        "",
    );
    for _ in 0..19968 {
        step(&mut server, &mut mb);
        if server.paused() {
            break;
        }
    }
    assert!(server.paused());
    let (_, position) = call(&mut server, &mut mb, "GET", "/api/beam", "");
    assert_eq!(position["line"], 200, "{position}");
    let nop = position["nop"].as_u64().unwrap();
    assert!((20..20 + 7).contains(&nop), "{position}");
    let stop = events_of(&events)
        .into_iter()
        .find(|e| e.starts_with("event: z80_bp"))
        .unwrap();
    assert!(
        stop.contains(r#""kind":"raster""#) && stop.contains(r#""line":200"#),
        "{stop}"
    );
    // Which one, by its index and name, and why.
    assert!(
        stop.contains(r#""index":0"#)
            && stop.contains(r#""name":"split""#)
            && stop.contains(r#""reason":"raster""#),
        "{stop}"
    );

    // a run to a position of the beam, once and without a breakpoint there
    call(&mut server, &mut mb, "POST", "/api/raster_bp?enable=0", "");
    server.run_to_beam(100, 30);
    for _ in 0..2 * 19968 {
        step(&mut server, &mut mb);
        if server.paused() {
            break;
        }
    }
    assert!(server.paused(), "it stops there");
    let (_, position) = call(&mut server, &mut mb, "GET", "/api/beam", "");
    assert_eq!(position["line"], 100, "{position}");
}

/// A 6128 booted to BASIC's prompt.
fn booted() -> Motherboard {
    booted_model(bemu_core::motherboard::CpcModel::Cpc6128)
}

fn booted_model(model: bemu_core::motherboard::CpcModel) -> Motherboard {
    let mut builder = MotherboardBuilder::default();
    builder.set_model(model);
    let mut mb = builder.build();
    while mb.t_state_counter().value() < BASIC_BOOT_T_STATES {
        mb.execute_next_opcode_no_video();
    }
    mb
}

/// ACE's condition variables, read from a booted 6128.
#[test]
fn ace_condition_variables_read_the_machine() {
    let mut mb = booted();
    mb.cpu_mut().reg8_mut(Reg8::F).set(0b0100_0001); // Z and C
    let beam = Beam {
        x: 10 * BEAM_TICKS_PER_NOP + 3,
        line: 100,
        crop_x: 0,
        crop_y: 0,
    };
    let context = MachineContext {
        motherboard: &mb,
        access: None,
        beam: Some(beam),
        counters: None,
    };
    let holds = |source: &str| Condition::parse(source).unwrap().holds(&context);
    assert!(holds("FlagZ AND FlagC AND NOT FlagNZ AND FlagNC = 0"));
    assert!(holds("FlagP = 1 AND FlagM = 0 AND FlagPO = 1"));
    // The firmware's CRTC set-up.
    assert!(holds(
        "CrtcR0 = 63 AND CrtcR1 = 40 AND CrtcR2 = 46 AND CrtcR6 = 25 AND CrtcR7 = 30"
    ));
    assert!(holds("C0 <= CrtcR0 AND C4 <= CrtcR4 AND C9 <= CrtcR9"));
    assert!(holds("LineCount = 100 AND LineCycle = 10"));
    assert!(holds("MemBankMode = 0 AND MemPage = 0"));
    // BASIC running: the upper ROM (BASIC, ROM 0) paged in at times; the
    // number is read, whatever it is now.
    assert!(holds(&format!("UpperROMNum = {}", mb.upper_rom_number())));
    assert!(holds(
        "ASICPageOn = 0 AND ASICPageOff = 1 AND LowerROMNum = 0 AND LowerROMAdr = 0"
    ));
    // No monitor: no beam, the raster variables are 0.
    let headless = MachineContext {
        motherboard: &mb,
        access: None,
        beam: None,
        counters: None,
    };
    assert!(!Condition::parse("LineCount OR LineCycle")
        .unwrap()
        .holds(&headless));
}

/// A CPC+'s RMR2 in ACE's variables: the cartridge page the lower ROM is
/// and where, or the ASIC's registers paged in.
#[test]
fn ace_condition_variables_read_a_cpc_plus_rmr2() {
    let mut mb = MotherboardBuilder::default()
        .set_model(bemu_core::motherboard::CpcModel::Cpc6128Plus)
        .build();
    let holds = |mb: &Motherboard, source: &str| {
        Condition::parse(source).unwrap().holds(&MachineContext {
            motherboard: mb,
            access: None,
            beam: None,
            counters: None,
        })
    };
    assert!(holds(&mb, "LowerROMNum = 0 AND LowerROMAdr = 0 AND ASICPageOn = 0 AND ASICPageOff = 1"));
    // cartridge page 3 at &4000
    mb.ga_plus_mut().unwrap().rmr2 = 0b01_011;
    assert!(holds(&mb, "LowerROMNum = 3 AND LowerROMAdr = &4000 AND ASICPageOn = 0"));
    // page 5 at &8000
    mb.ga_plus_mut().unwrap().rmr2 = 0b10_101;
    assert!(holds(&mb, "LowerROMNum = 5 AND LowerROMAdr = &8000"));
    // the registers at &4000, the lower ROM (page 1) at &0000
    mb.ga_plus_mut().unwrap().rmr2 = 0b11_001;
    assert!(holds(&mb, "ASICPageOn = 1 AND ASICPageOff = 0 AND LowerROMNum = 1 AND LowerROMAdr = 0"));
}

#[test]
fn basic_programs_load_list_and_stop_on_lines_and_statements() {
    // (a CPC+ starts in its cartridge's menu, not in BASIC)
    for model in bemu_core::motherboard::CpcModel::ALL
        .into_iter()
        .filter(|model| !model.is_plus())
    {
        basic_program_on(model);
    }
}

fn basic_program_on(model: bemu_core::motherboard::CpcModel) {
    let (mut server, mut mb) = (server(), booted_model(model));
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/ping", "").1["emu"]["cpc_model"],
        model.name()
    );
    let events = server
        .events
        .subscribe(Some(vec!["basic_bp".to_owned()]))
        .unwrap();
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/basic_state", "");
    assert_eq!(state["prog_start"], 368, "{state}");
    assert_eq!(state["basic_ver"], model.basic_version());
    assert_eq!(state["prog_size"], 2, "an empty program: {state}");
    assert_eq!(state["cur_linenum"], 0xffff);

    let source = "10 A=1:B=2\n20 A=A+1:GOTO 20\n";
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "POST",
            "/api/basic?run=1",
            "10 GOTO GOTO"
        )
        .0,
        400
    );
    let (status, _) = call(&mut server, &mut mb, "POST", "/api/basic?run=1", source);
    assert_eq!(status, 200);
    let (_, listing) = call(&mut server, &mut mb, "GET", "/api/basic_listing", "");
    let line10 = &listing["lines"][0];
    assert_eq!(
        (line10["addr"].clone(), line10["num"].clone()),
        (json!(368), json!(10)),
        "{listing}"
    );
    assert_eq!(line10["stmts"][0]["addr"], 371);
    assert_eq!(line10["stmts"][0]["text"], "A=1");
    assert_eq!(line10["stmts"][0]["vars"], json!(["A"]));
    assert_eq!(line10["stmts"][1]["colon"], true);
    assert_eq!(line10["stmts"][0]["end"], line10["stmts"][1]["addr"]);
    let line20 = listing["lines"][1].clone();
    assert_eq!(line20["num"], 20);
    assert_eq!(line20["stmts"][1]["text"], "GOTO 20", "{listing}");
    let goto = line20["stmts"][1]["addr"].as_u64().unwrap();

    // Typed RUN reaches line 20.
    call(&mut server, &mut mb, "POST", "/api/basic_bp", "20");
    run(&mut server, &mut mb, 3_000_000);
    assert!(
        server.paused(),
        "{:?}",
        call(&mut server, &mut mb, "GET", "/api/basic_state", "")
    );
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/basic_state", "");
    assert_eq!(state["cur_linenum"], 20);
    assert_eq!(state["stmt_addr"], line20["stmts"][0]["addr"]);
    let hits = events_of(&events);
    assert!(
        hits[0].contains(r#""line":20"#) && hits[0].contains(r#""reason":"breakpoint""#),
        "{hits:?}"
    );

    // Statement by statement, then line by line (the same line again).
    call(&mut server, &mut mb, "POST", "/api/basic_bp", "");
    call(&mut server, &mut mb, "POST", "/api/basic_step", "");
    run(&mut server, &mut mb, 100_000);
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/basic_state", "");
    assert_eq!(state["stmt_addr"], goto, "{state}");
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/basic_step?mode=line",
        "",
    );
    run(&mut server, &mut mb, 100_000);
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/basic_state", "");
    assert_eq!(
        (state["cur_linenum"].clone(), state["stmt_addr"].clone()),
        (json!(20), line20["stmts"][0]["addr"].clone())
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        &format!("/api/basic_runto?addr={goto}"),
        "",
    );
    run(&mut server, &mut mb, 100_000);
    assert!(server.paused());
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/basic_state", "").1["stmt_addr"],
        goto
    );
    assert!(events_of(&events)
        .iter()
        .any(|e| e.contains(r#""reason":"runto""#)));

    // The variables are where the state says.
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/basic_state", "");
    assert!(state["var_size"].as_u64().unwrap() > 0, "{state}");
    let response = server.handle(
        &ApiRequest {
            method: "GET".into(),
            path: "/api/basic_export".into(),
            query: vec![],
            body: vec![],
        },
        &mut mb,
    );
    let text = String::from_utf8(response.body).unwrap();
    assert!(text.contains("GOTO 20"), "{text}");
}

#[test]
fn basic_sent_while_the_firmware_boots_waits_for_it() {
    // Sent the moment the machine is powered on, then RUN typed: the
    // program is loaded once BASIC is up, and RUN after it.
    let (mut server, mut mb) = (server(), MotherboardBuilder::default().build());
    call(&mut server, &mut mb, "POST", "/api/basic", "10 GOTO 10\n");
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/keytype",
        r#"{"text":"RUN\r"}"#,
    );
    call(&mut server, &mut mb, "POST", "/api/basic_bp", "10");
    run(&mut server, &mut mb, 4_000_000);
    assert!(server.paused(), "line 10 reached");
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/basic_state", "");
    assert_eq!(
        (state["prog_start"].clone(), state["cur_linenum"].clone()),
        (json!(368), json!(10)),
        "{state}"
    );
}

#[test]
fn basic_after_a_reset_loads_once_booted() {
    let (mut server, mut mb) = (server(), booted());
    let events = server
        .events
        .subscribe(Some(vec!["reset".to_owned()]))
        .unwrap();
    let (status, _) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/basic?reset=1&run=1",
        "10 DIM X(10)\n20 GOTO 20\n",
    );
    assert_eq!(status, 200);
    assert_eq!(events_of(&events).len(), 1);
    call(&mut server, &mut mb, "POST", "/api/basic_bp", "20");
    run(&mut server, &mut mb, 6_000_000);
    assert!(server.paused());
    let (_, state) = call(&mut server, &mut mb, "GET", "/api/basic_state", "");
    assert_eq!(state["cur_linenum"], 20, "{state}");
    let (txttop, vartop, arrend) = (
        state["txttop"].as_u64().unwrap(),
        state["vartop"].as_u64().unwrap(),
        state["arrend"].as_u64().unwrap(),
    );
    assert!(txttop > 368 + 2 && vartop >= txttop, "{state}");
    assert!(arrend >= vartop + 11 * 5, "the array of 11 reals: {state}");
}

/// cpclib-basic's tokenisation (what `POST /api/basic` loads) against
/// the ROM's own, the line typed on a booted 6128: a program loaded
/// through the debug server is the one the CPC would have stored.
#[test]
fn cpclib_tokenises_as_the_rom() {
    for line in [
        "10 ON ERROR GOTO 30",
        "20 ERROR 5",
        "30 GOTO 30",
        "40 A=1:PRINT A",
        "50 DATA 1,2,300",
        "60 X=RND*100",
        "70 DEF FNf(x)=x*2",
        "80 y=FNf(3)",
        "90 DIM m(2,3):m(1,2)=7",
        "100 a%=12:b!=1:c$=a$",
        "110 LET a%=1",
        "120 DIM k%(4):k%(4)=-2",
        "130 DEFINT i:i=4",
    ] {
        let (mut server, mut mb) = (self::server(), booted());
        call(
            &mut server,
            &mut mb,
            "POST",
            "/api/keytype",
            &format!(r#"{{"text":"{line}\r"}}"#),
        );
        run(&mut server, &mut mb, 1_500_000);
        let ours = cpclib::basic::BasicProgram::parse(format!("{line}\n"))
            .unwrap()
            .as_bytes();
        let length =
            u16::from_le_bytes([mb.read_video_ram_byte(0x170), mb.read_video_ram_byte(0x171)])
                as usize;
        let typed: Vec<u8> = (0x170..0x170 + length as u16 + 2)
            .map(|a| mb.read_video_ram_byte(a))
            .collect();
        assert_eq!(ours, typed, "{line}");
    }
}

/// Load `source`, RUN it, run until the BASIC breakpoint on `line` stops it.
fn run_basic_to_line(
    model: bemu_core::motherboard::CpcModel,
    source: &str,
    line: u16,
) -> (DebugServer, Motherboard) {
    let (mut server, mut mb) = (server(), booted_model(model));
    call(&mut server, &mut mb, "POST", "/api/basic_bp", &line.to_string());
    let (status, body) = call(&mut server, &mut mb, "POST", "/api/basic?run=1", source);
    assert_eq!(status, 200, "{body}");
    run(&mut server, &mut mb, 20_000_000);
    let ws = basic_program::BasicRom::of(model).workspace;
    assert!(
        server.paused(),
        "{}: not stopped at {line}; ERR {} in line {}",
        model.name(),
        mb.read_video_ram_byte(ws.err),
        u16::from_le_bytes([mb.read_video_ram_byte(ws.error_line), mb.read_video_ram_byte(ws.error_line + 1)])
    );
    assert_eq!(basic_program::state(&mb).line, Some(line), "{}", model.name());
    assert!(server.basic_stopped(&mb));
    (server, mb)
}

const MODELS: [bemu_core::motherboard::CpcModel; 2] = [
    bemu_core::motherboard::CpcModel::Cpc464,
    bemu_core::motherboard::CpcModel::Cpc6128,
];

/// The variables, DEF FNs and arrays, decoded on both BASICs (1.0 and 1.1 keep them at
/// different addresses), the first index of an array changing fastest.
#[test]
fn basic_variables_and_arrays_are_decoded_on_both_basics() {
    let source = "10 DEFINT i\n20 a%=12:b=1.5:c$=\"HELLO\":x2=-3:i=4\n\
                  30 DIM m(2,3):m(1,2)=7:m(2,0)=9:DIM n$(1):n$(1)=\"Z\":DIM k%(4):k%(4)=-2\n\
                  40 DEF FNf(x)=x*2\n50 END\n";
    for model in MODELS {
        let (mut server, mut mb) = run_basic_to_line(model, source, 50);
        let vars = bemu_basic::basic_vars::all(&mb, 1000);
        assert_eq!(vars.basic_ver, if model == MODELS[0] { 10 } else { 11 });
        let value = |name: &str| {
            vars.variables
                .iter()
                .find(|v| v.name == name)
                .unwrap_or_else(|| panic!("{}: no {name} in {:?}", model.name(), vars.variables))
                .value
                .clone()
        };
        assert_eq!(value("a%"), Some(BasicValue::Integer(12)));
        assert_eq!(value("b!"), Some(BasicValue::Real(1.5)));
        assert_eq!(value("c$"), Some(BasicValue::String("HELLO".into())));
        assert_eq!(value("x2!"), Some(BasicValue::Real(-3.0)));
        assert_eq!(value("i%"), Some(BasicValue::Integer(4)), "DEFINT i");
        assert!(vars.variables.iter().any(|v| v.name == "FNf!" && v.kind == BasicVarKind::DefFn));
        assert_eq!(&vars.defaults[8..9], "%");
        let array = |name: &str| {
            vars.arrays
                .iter()
                .find(|a| a.name == name)
                .unwrap_or_else(|| panic!("{}: no {name} in {:?}", model.name(), vars.arrays))
                .clone()
        };
        let m = array("m!");
        assert_eq!(m.dims, vec![2, 3]);
        assert_eq!(m.values.len(), 12);
        // m(1,2): 1 + 3 * 2; m(2,0): 2
        assert_eq!(m.values[7], BasicValue::Real(7.0), "{:?}", m.values);
        assert_eq!(m.values[2], BasicValue::Real(9.0), "{:?}", m.values);
        assert_eq!(bemu_basic::basic_vars::indices(&m.dims, 7), vec![1, 2]);
        let n = array("n$");
        assert_eq!(n.values, vec![BasicValue::String("".into()), BasicValue::String("Z".into())]);
        let k = array("k%");
        assert_eq!((k.dims.clone(), k.values[4].clone()), (vec![4], BasicValue::Integer(-2)));
        let (status, body) = call(&mut server, &mut mb, "GET", "/api/basic_vars?limit=3", "");
        assert_eq!(status, 200);
        assert_eq!(body["arrays"][0]["values"].as_array().unwrap().len(), 3, "{body}");
    }
}

/// The GOSUB / FOR / WHILE stack, innermost first, and the program's summary.
#[test]
fn basic_execution_stack_and_summary() {
    let source = "10 FOR i=1 TO 3:GOSUB 100:NEXT\n20 END\n\
                  100 WHILE i<10:GOSUB 200:i=i+10:WEND:RETURN\n200 RETURN\n";
    for model in MODELS {
        let (mut server, mut mb) = run_basic_to_line(model, source, 200);
        let stack = bemu_basic::basic_info::execution_stack(&mb);
        let kinds: Vec<_> = stack.iter().map(|e| (e.kind, e.line)).collect();
        assert_eq!(
            kinds,
            vec![
                (BasicStackKind::Gosub, Some(100)),
                (BasicStackKind::While, Some(100)),
                (BasicStackKind::Gosub, Some(10)),
                (BasicStackKind::For, Some(10)),
            ],
            "{}",
            model.name()
        );
        assert_eq!(bemu_basic::basic_info::gosub_depth(&mb), 2);
        let (_, info) = call(&mut server, &mut mb, "GET", "/api/basic_program", "");
        assert_eq!((info["lines"].clone(), info["hidden_lines"].clone()), (json!(4), json!(0)));
        assert_eq!(info["line"], 200);
        assert_eq!(info["stack"].as_array().unwrap().len(), 4);
        let names: Vec<&str> = info["areas"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| a["name"].as_str().unwrap())
            .collect();
        for name in ["Program", "Arrays", "HIMEM", "Execution stack (used)", "Input buffer"] {
            assert!(names.contains(&name), "{names:?}");
        }
    }
}

/// A line an enlarged length hides from LIST still runs, and is listed (hidden).
#[test]
fn basic_hidden_lines_are_listed_and_run() {
    let mut program =
        cpclib::basic::BasicProgram::parse("10 a=1\n20 a=a+5\n30 b=2\n40 END\n").unwrap();
    program.hide_lines(&[20]).unwrap();
    let bytes = program.as_bytes();
    for model in MODELS {
        let (mut server, mut mb) = (server(), booted_model(model));
        basic_program::load_tokenised(&mut mb, &bytes).unwrap();
        let lines = basic_program::listing(&mb).unwrap();
        let shown: Vec<_> = lines.iter().map(|l| (l.number, l.hidden)).collect();
        assert_eq!(
            shown,
            vec![
                (10, None),
                (20, Some(basic_program::Hidden::Length)),
                (30, None),
                (40, None)
            ]
        );
        assert_eq!(lines[1].statements[0].text, "a=a+5");
        let (_, listing) = call(&mut server, &mut mb, "GET", "/api/basic_listing", "");
        assert_eq!(listing["lines"][1]["hidden"], "length");
        assert!(listing["lines"][0].get("hidden").is_none());
        // it runs: the breakpoint on the hidden line stops there, a is 6 at the end
        call(&mut server, &mut mb, "POST", "/api/basic_bp", "20,40");
        call(&mut server, &mut mb, "POST", "/api/keytype", r#"{"text":"RUN\r"}"#);
        run(&mut server, &mut mb, 20_000_000);
        assert_eq!(basic_program::state(&mb).line, Some(20), "{}", model.name());
        server.set_paused(false);
        run(&mut server, &mut mb, 20_000_000);
        assert_eq!(basic_program::state(&mb).line, Some(40));
        let a = bemu_basic::basic_vars::variables(&mb);
        assert_eq!(a[0].value, Some(BasicValue::Real(6.0)), "{a:?}");
    }
}

/// What the firmware does while BASIC waits for a key: its interrupts, a routine they call and
/// its caller, the ports it reads the keyboard through, who wrote a byte.
#[test]
fn the_activity_of_the_program_is_followed() {
    use crate::activity::EventKind;
    let (mut server, mut mb) = (server(), booted_model(bemu_core::motherboard::CpcModel::Cpc6128));
    assert!(server.activity().is_none());
    server.watch_activity(&mut mb);
    // OUT (C),C to the border and a write, in a routine called once
    // (what the first two instructions were called from is not known)
    let code = [0, 0, 0xcd, 0x10, 0x40, 0x18, 0xfe];
    let routine = [0x01, 0x54, 0x7f, 0xed, 0x49, 0x32, 0x00, 0x50, 0xc9];
    mb.write_buffer(0x4000, &code);
    mb.write_buffer(0x4010, &routine);
    mb.set_pc(0x4000);
    let start = mb.t_state_counter().value();
    run(&mut server, &mut mb, 66_000);
    let ran = (mb.t_state_counter().value() - start) as u64 / 4;
    let activity = server.activity().unwrap();
    assert!(activity.nops().abs_diff(ran) < 20, "{} of {ran}", activity.nops());
    let called = &activity.routines()[&0x4010];
    assert_eq!((called.calls, called.callers.get(&Some(0x4002))), (1, Some(&1)));
    // LD BC (3), OUT (4), LD (nn),A (4), RET (3)
    assert_eq!((called.own, called.total), (14, 14));
    assert_eq!((activity.executed(0x4010), activity.written(0x5000)), (1, 1));
    assert_eq!(activity.writer(0x5000), Some(0x4015));
    assert!(activity.executed(0x4005) > 1000);
    let events = activity.events();
    let border = events.iter().find(|event| event.pc == 0x4013).unwrap();
    assert_eq!((border.kind, border.port, border.value), (EventKind::Write, 0x7f54, 0x54));
    let interrupts = events.iter().filter(|event| event.kind == EventKind::Interrupt).count();
    // 300 a second, for 0.2 s
    assert!((55..=65).contains(&interrupts), "{interrupts}");
    let handler = &activity.routines()[&0x38];
    assert_eq!((handler.calls as usize, handler.callers.len()), (interrupts, 1));
    // the lease over, it is no longer followed
    run(&mut server, &mut mb, 1_500_000);
    let nops = activity_nops(&server);
    run(&mut server, &mut mb, 400_000);
    assert_eq!(activity_nops(&server), nops);
    server.reset_activity();
    assert!(server.activity().is_none());
}

fn activity_nops(server: &DebugServer) -> u64 {
    server.activity().unwrap().nops()
}

/// Every assignment is told, with its line, the same value again too; what moves values
/// without assigning them (DIM clearing an array, a variable created moving the arrays) is
/// not.
#[test]
fn basic_assignments_are_followed() {
    let source = "10 a=1:a=2:b$=\"x\":c%=7\n\
                  20 DIM v%(3):v%(2)=5:READ d:FOR i=1 TO 2:NEXT\n\
                  30 b$=\"x\":e=3:DATA 9\n\
                  40 END\n";
    for model in MODELS {
        let (mut server, mut mb) = (server(), booted_model(model));
        basic_program::load(&mut mb, source).unwrap();
        server.watch_basic_assignments(&mut mb);
        call(&mut server, &mut mb, "POST", "/api/basic_bp", "40");
        call(&mut server, &mut mb, "POST", "/api/keytype", r#"{"text":"RUN\r"}"#);
        run(&mut server, &mut mb, 20_000_000);
        assert_eq!(basic_program::state(&mb).line, Some(40), "{}", model.name());
        let told: Vec<(Option<u16>, String, BasicValue)> = server
            .basic_assignments()
            .iter()
            .rev()
            .map(|a| (a.line, a.name.clone(), a.value.clone()))
            .collect();
        let int = BasicValue::Integer;
        let real = BasicValue::Real;
        let text = |t: &str| BasicValue::String(t.to_owned());
        let expected: Vec<(Option<u16>, String, BasicValue)> = [
            (10, "a!", real(1.0)),
            (10, "a!", real(2.0)),
            (10, "b$", text("x")),
            (10, "c%", int(7)),
            (20, "v%(2)", int(5)),
            (20, "d!", real(9.0)),
            (20, "i!", real(1.0)),
            (20, "i!", real(2.0)),
            (20, "i!", real(3.0)),
            (30, "b$", text("x")),
            (30, "e!", real(3.0)),
        ]
        .into_iter()
        .map(|(line, name, value)| (Some(line), name.to_owned(), value))
        .collect();
        assert_eq!(told, expected, "{}", model.name());
        // one statement, one number: a=1 and a=2 are two
        let statements: Vec<u64> = server.basic_assignments().iter().rev().map(|a| a.statement).collect();
        assert!(statements[0] < statements[1], "{statements:?}");
    }
}

/// Step over runs a GOSUB as a whole, step out leaves it; a statement breakpoint stops
/// in the middle of a line; a pause stops at the next statement.
#[test]
fn basic_step_over_out_statement_breakpoints_and_pause() {
    let source = "10 GOSUB 100:a=1\n20 GOTO 20\n100 b=2\n110 c=3:RETURN\n";
    let (mut server, mut mb) = run_basic_to_line(MODELS[1], source, 10);
    let lines = basic_program::listing(&mb).unwrap();
    let second = lines[0].statements[1].addr;
    let step = |server: &mut DebugServer, mb: &mut Motherboard, mode: &str| {
        call(server, mb, "POST", &format!("/api/basic_step?mode={mode}"), "");
        run(server, mb, 5_000_000);
        assert!(server.paused());
        basic_program::state(mb)
    };
    call(&mut server, &mut mb, "POST", "/api/basic_bp", "");
    let state = step(&mut server, &mut mb, "over");
    assert_eq!((state.line, state.stmt_addr), (Some(10), second), "over the GOSUB");
    // into the GOSUB, then out of it
    call(&mut server, &mut mb, "POST", "/api/basic_runto?line=10", "");
    call(&mut server, &mut mb, "POST", "/api/keytype", r#"{"text":"\u0003"}"#);
    let (mut server, mut mb) = run_basic_to_line(MODELS[1], source, 10);
    call(&mut server, &mut mb, "POST", "/api/basic_bp", "");
    assert_eq!(step(&mut server, &mut mb, "statement").line, Some(100));
    assert_eq!(step(&mut server, &mut mb, "line").line, Some(110));
    let state = step(&mut server, &mut mb, "out");
    assert_eq!((state.line, state.stmt_addr), (Some(10), second), "out of the GOSUB");
    // a statement breakpoint: the RETURN of line 110
    let ret = lines[3].statements[1].addr;
    let (_, set) = call(&mut server, &mut mb, "POST", "/api/basic_bp", &format!("&{ret:04X}"));
    assert_eq!(set["statements"], json!([ret]));
    let (mut server2, mut mb2) = run_basic_to_line(MODELS[1], source, 10);
    call(&mut server2, &mut mb2, "POST", "/api/basic_bp", &format!("&{ret:04X}"));
    server2.set_paused(false);
    run(&mut server2, &mut mb2, 5_000_000);
    assert_eq!(basic_program::state(&mb2).stmt_addr, ret);
    // a pause while it loops on line 20
    call(&mut server2, &mut mb2, "POST", "/api/basic_bp", "");
    server2.set_paused(false);
    run(&mut server2, &mut mb2, 200_000);
    assert!(!server2.paused());
    let events = server2.subscribe_events(None);
    call(&mut server2, &mut mb2, "POST", "/api/basic_pause", "");
    run(&mut server2, &mut mb2, 1_000_000);
    assert!(server2.basic_stopped(&mb2));
    assert_eq!(basic_program::state(&mb2).line, Some(20));
    let _ = events;
}

#[test]
fn basic_flags_are_where_each_rom_keeps_them() {
    use bemu_core::motherboard::CpcModel;
    for model in [CpcModel::Cpc464, CpcModel::Cpc6128] {
        let rom = basic_program::BasicRom::of(model);
        let (mut server, mut mb) = (server(), booted_model(model));
        let flag = |mb: &Motherboard, i: usize| mb.read_video_ram_byte(rom.flags[i]);
        // ERR: the last error's number.
        call(
            &mut server,
            &mut mb,
            "POST",
            "/api/basic?run=1",
            "10 ERROR 5\n",
        );
        run(&mut server, &mut mb, 3_000_000);
        assert_eq!(flag(&mb, 1), 5, "{}: ERR", model.name());
        // AUTO keeps its next line and step after its flag: typed on a
        // fresh machine, both 10.
        let (mut auto_server, mut auto_mb) = (self::server(), booted_model(model));
        call(
            &mut auto_server,
            &mut auto_mb,
            "POST",
            "/api/keytype",
            r#"{"text":"AUTO\r"}"#,
        );
        run(&mut auto_server, &mut auto_mb, 4_000_000);
        let auto = rom.flags[0];
        let fields = [auto + 1, auto + 3].map(|a| auto_mb.read_video_ram_byte(a));
        assert_eq!(
            fields,
            [10, 10],
            "{}: AUTO line and step after {auto:#06x}",
            model.name()
        );
    }
}

#[test]
fn ping_identifies_the_frontend() {
    let (mut server, mut mb) = (server(), machine());
    let (status, body) = call(&mut server, &mut mb, "GET", "/api/ping", "");
    assert_eq!(status, 200);
    assert_eq!(body["ok"], true);
    assert_eq!(body["frontend"], "bemu");
    assert_eq!(body["emu"]["paused"], false);
}

#[test]
fn unknown_paths_and_methods() {
    let (mut server, mut mb) = (server(), machine());
    assert_eq!(call(&mut server, &mut mb, "GET", "/api/nothing", "").0, 404);
    let request = ApiRequest {
        method: "PUT".into(),
        path: "/api/ram".into(),
        query: vec![],
        body: Vec::new(),
    };
    let response = server.handle(&request, &mut mb);
    assert_eq!(response.status, 405);
    assert_eq!(response.header("allow"), Some("GET, POST"));
}

#[test]
fn registers_round_trip_and_partial_update() {
    let (mut server, mut mb) = (server(), machine());
    let (status, body) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/z80",
        r#"{"PC":"0x4000","A":62,"IM":2}"#,
    );
    assert_eq!((status, body["ok"].clone()), (200, json!(true)));
    let (_, z80) = call(&mut server, &mut mb, "GET", "/api/z80", "");
    assert_eq!(
        (z80["PC"].clone(), z80["A"].clone(), z80["IM"].clone()),
        (json!(0x4000), json!(62), json!(2))
    );
    let (status, error) = call(&mut server, &mut mb, "POST", "/api/z80", r#"{"A":256}"#);
    assert_eq!((status, error["field"].clone()), (400, json!("A")));
    assert_eq!(
        call(&mut server, &mut mb, "POST", "/api/z80", r#"{}"#).0,
        400
    );
}

#[test]
fn ram_write_then_read_and_nested_keys() {
    let (mut server, mut mb) = (server(), machine());
    let (status, body) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/ram",
        r#"{"write":{"addr":4096,"data":"3e 01:c9"}}"#,
    );
    assert_eq!((status, body["seq"].clone()), (200, json!(1)));
    let (_, read) = call(
        &mut server,
        &mut mb,
        "GET",
        "/api/ram?addr=0x1000&len=3",
        "",
    );
    assert_eq!(read["hex"], "3e01c9");
    let (_, cpu) = call(
        &mut server,
        &mut mb,
        "GET",
        "/api/ram?addr=4096&len=3&view=cpu",
        "",
    );
    assert_eq!(
        (cpu["hex"].clone(), cpu["view"].clone()),
        (json!("3e01c9"), json!("cpu"))
    );
    let (status, error) = call(&mut server, &mut mb, "GET", "/api/ram?len=0", "");
    assert_eq!((status, error["field"].clone()), (400, json!("len")));
    assert_eq!(call(&mut server, &mut mb, "POST", "/api/ram", "RUN").0, 400);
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

fn events_of(queue: &Arc<(Mutex<SseQueue>, Condvar)>) -> Vec<String> {
    queue.0.lock().unwrap().events.drain(..).collect()
}

/// The hex `/api/ram` answers for `query`.
fn ram_hex(server: &mut DebugServer, mb: &mut Motherboard, query: &str) -> (u16, Value) {
    call(server, mb, "GET", &format!("/api/ram?{query}"), "")
}

#[test]
fn memory_is_read_in_a_ram_bank_a_rom_or_through_a_paging() {
    let mut server = server();
    let mut mb = Motherboard::default();
    mb.write_bank_byte(4, 0x10, 0xaa);
    mb.write_bank_byte(1, 0x10, 0x55);
    mb.write_bank_byte(5, 0x3fff, 0x11);
    mb.write_bank_byte(6, 0, 0x22);
    // a RAM bank, whatever is paged; running on into the next one
    let (_, read) = ram_hex(&mut server, &mut mb, "at=B04:0010&len=1");
    assert_eq!(read["hex"], "aa", "{read}");
    assert_eq!(read["at"], "B04:0010");
    assert_eq!(ram_hex(&mut server, &mut mb, "at=P0B1:3fff&len=2").1["hex"], "1122");
    // the CPU's paging (C0: bank 1 at &4000), or another (C4: bank 4 there)
    assert_eq!(ram_hex(&mut server, &mut mb, "at=0x4010&len=1").1["hex"], "55");
    let (_, through) = ram_hex(&mut server, &mut mb, "at=0x4010&len=1&paging=C4");
    assert_eq!(through["hex"], "aa", "{through}");
    assert_eq!(through["paging"], "C4");
    // the older view=cpu takes a paging too
    assert_eq!(ram_hex(&mut server, &mut mb, "addr=0x4010&len=1&view=cpu&paging=C4").1["hex"], "aa");
    // the ROMs: the lower one at &0000, an upper one (an empty slot reads as BASIC's)
    let lower = mb.read_lower_rom_byte(0);
    assert_eq!(ram_hex(&mut server, &mut mb, "at=LOWER:0000&len=1").1["hex"], format!("{lower:02x}"));
    let basic = mb.upper_rom(0).unwrap()[0x10];
    assert_eq!(ram_hex(&mut server, &mut mb, "at=UPPER00:0010&len=1").1["hex"], format!("{basic:02x}"));
    assert_eq!(ram_hex(&mut server, &mut mb, "at=0xc010&len=1&paging=U0").1["hex"], format!("{basic:02x}"));
    // the RAM under the lower ROM: ROM off, or what a write reaches
    mb.write_bank_byte(0, 0, 0x42);
    assert_eq!(ram_hex(&mut server, &mut mb, "at=0&len=1&paging=-L").1["hex"], "42");
    assert_eq!(ram_hex(&mut server, &mut mb, "at=0&len=1&paging=W").1["hex"], "42");
    // refused: what is not there, a paging for a space, at with the older parameters
    for query in [
        "at=CART00:0000",
        "at=ASIC:0000",
        "at=B40:0000",
        "at=B04:0000&paging=C4",
        "at=0x4000&bank=1",
        "addr=0x4000&paging=C4",
        "at=0x4000&paging=C9",
    ] {
        let (status, refused) = ram_hex(&mut server, &mut mb, query);
        assert_eq!(status, 400, "{query}: {refused}");
    }
}

#[test]
fn memory_is_written_where_a_write_goes() {
    let (mut server, mut mb) = (server(), machine());
    let (status, body) = call(&mut server, &mut mb, "POST", "/api/ram", r#"{"at":"B04:0010","data":"AB CD"}"#);
    assert_eq!(status, 200, "{body}");
    assert_eq!(mb.read_bank_byte(4, 0x10), Some(0xab));
    assert_eq!(mb.read_bank_byte(4, 0x11), Some(0xcd));
    // a CPU address through a paging: C4 puts bank 4 at &4000
    call(&mut server, &mut mb, "POST", "/api/ram", r#"{"at":"0x4020","paging":"C4","data":"77"}"#);
    assert_eq!(mb.read_bank_byte(4, 0x20), Some(0x77));
    assert_eq!(mb.read_bank_byte(1, 0x20), Some(0));
    // and jumps there
    call(&mut server, &mut mb, "POST", "/api/ram", r#"{"at":"0x4020","exec":true}"#);
    assert_eq!(mb.pc(), 0x4020);
    // a ROM is not written; exec at a bank's offset needs its PC
    let (status, refused) =
        call(&mut server, &mut mb, "POST", "/api/ram", r#"{"at":"UPPER07:0000","data":"00"}"#);
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["field"], "at");
    let (status, _) = call(&mut server, &mut mb, "POST", "/api/ram", r#"{"at":"B04:0000","exec":true}"#);
    assert_eq!(status, 400);
    let (status, _) = call(&mut server, &mut mb, "POST", "/api/ram", r#"{"at":"B04:0000","addr":0,"data":"00"}"#);
    assert_eq!(status, 400);
}

#[test]
fn the_memory_map_of_another_paging() {
    let (mut server, mut mb) = (server(), Motherboard::default());
    let (_, now) = call(&mut server, &mut mb, "GET", "/api/memmap", "");
    assert_eq!(now["regions"][0]["source"], "LOWER", "{now}");
    assert_eq!(now["regions"][1]["source"], "B01");
    let (_, other) = call(&mut server, &mut mb, "GET", "/api/memmap?paging=C4,-L", "");
    assert_eq!(other["regions"][0]["source"], "B00", "{other}");
    assert_eq!(other["regions"][1]["source"], "B04");
    assert_eq!(other["regions"][1]["ram_bank"], 4);
    assert_eq!(other["mmr"], 0xc4);
    assert_eq!(other["rmr"].as_u64().unwrap() & 4, 4, "the lower ROM's bit set: disabled");
}

#[test]
fn media_cartridge_goes_in_a_cpc_plus() {
    let mut server = server();
    let cpr = bemu_base::roms::PLUS_SYSTEM_UK.get();
    let mut cpc = machine();
    assert_eq!(upload(&mut server, &mut cpc, "", cpr).0, 400, "a CPC takes no cartridge");
    let mut plus = MotherboardBuilder::default()
        .set_model(bemu_core::motherboard::CpcModel::Cpc6128Plus)
        .build();
    let (status, reply) = upload(&mut server, &mut plus, "", cpr);
    assert_eq!((status, reply["media"].clone()), (200, json!("cpr")));
    assert!(plus.cartridge().is_some());
    let (status, reply) = upload(&mut server, &mut plus, "name=game.cpr", cpr);
    assert_eq!((status, reply["media"].clone()), (200, json!("cpr")));
    // taken for a cartridge by its name, alone or in an archive
    for name in ["name=game.CPR", "name=game.xpr", "name=games.zip%23game.xpr"] {
        let error = upload(&mut server, &mut plus, name, b"PK").1["error"].to_string();
        assert!(error.contains("not a cartridge"), "{name}: {error}");
    }
}

#[test]
fn a_cpc_plus_cartridge_page_and_its_registers_are_read() {
    let mut server = server();
    let mut mb = MotherboardBuilder::default()
        .set_model(bemu_core::motherboard::CpcModel::Cpc6128Plus)
        .build();
    let page1 = mb.read_cartridge_byte(1, 0x20).unwrap();
    assert_eq!(ram_hex(&mut server, &mut mb, "at=CART01:0020&len=1").1["hex"], format!("{page1:02x}"));
    // the lower ROM is the cartridge page RMR2 selects (0 after the reset)
    let page0 = mb.read_cartridge_byte(0, 0x10).unwrap();
    assert_eq!(ram_hex(&mut server, &mut mb, "at=LOWER:0010&len=1").1["hex"], format!("{page0:02x}"));
    // a paging with page 1 as the lower ROM
    assert_eq!(ram_hex(&mut server, &mut mb, "at=0x20&len=1&paging=LP1").1["hex"], format!("{page1:02x}"));
    let (status, _) = ram_hex(&mut server, &mut mb, "at=ASIC:0000&len=16");
    assert_eq!(status, 200);
    let (status, _) = ram_hex(&mut server, &mut mb, "at=CART40:0000&len=1");
    assert_eq!(status, 400, "past the cartridge's pages");
}

#[test]
fn an_empty_name_or_index_does_not_delete_everything() {
    let (mut server, mut mb) = (server(), machine());
    call(&mut server, &mut mb, "POST", "/api/counters", r#"{"name":"loop"}"#);
    call(&mut server, &mut mb, "POST", "/api/breakpoints", r#"{"addr":"0x4000"}"#);
    let (status, refused) = call(&mut server, &mut mb, "DELETE", "/api/counters?name=", "");
    assert_eq!(status, 400, "{refused}");
    assert_eq!(refused["field"], "name");
    let (status, _) = call(&mut server, &mut mb, "DELETE", "/api/breakpoints?index=", "");
    assert_eq!(status, 400);
    let (_, counters) = call(&mut server, &mut mb, "GET", "/api/counters", "");
    assert_eq!(counters["counters"].as_array().unwrap().len(), 1, "{counters}");
    let (_, breakpoints) = call(&mut server, &mut mb, "GET", "/api/breakpoints", "");
    assert_eq!(breakpoints["advanced"].as_array().unwrap().len(), 1, "{breakpoints}");
    // Left out, it is all of them.
    let (status, _) = call(&mut server, &mut mb, "DELETE", "/api/counters", "");
    assert_eq!(status, 200);
}

#[test]
fn exec_breakpoints_are_added_and_removed_one_by_one() {
    let (mut server, mut mb) = (server(), machine());
    let list = |server: &mut DebugServer, mb: &mut Motherboard| {
        call(server, mb, "GET", "/api/breakpoints", "").1["z80_bp"].clone()
    };
    call(&mut server, &mut mb, "POST", "/api/z80_bp", "0x4000");
    call(&mut server, &mut mb, "POST", "/api/z80_bp?add=1", "0x4010, 0x4020");
    assert_eq!(list(&mut server, &mut mb).as_array().unwrap().len(), 3);
    let (status, _) = call(&mut server, &mut mb, "DELETE", "/api/z80_bp", "0x4010");
    assert_eq!(status, 200);
    assert_eq!(list(&mut server, &mut mb).as_array().unwrap().len(), 2);
    // Replacing still replaces.
    call(&mut server, &mut mb, "POST", "/api/z80_bp", "0x4030");
    assert_eq!(list(&mut server, &mut mb).as_array().unwrap().len(), 1);
    call(&mut server, &mut mb, "DELETE", "/api/z80_bp", "");
    assert_eq!(list(&mut server, &mut mb).as_array().unwrap().len(), 0);
}

#[test]
fn register_pairs_are_set_by_their_halves() {
    let (mut server, mut mb) = (server(), machine());
    let (status, body) = call(&mut server, &mut mb, "POST", "/api/z80", r#"{"HL":"0x1234","BC2":48879}"#);
    assert_eq!(status, 200, "{body}");
    assert_eq!(mb.cpu().reg8(Reg8::H).get(), 0x12);
    assert_eq!(mb.cpu().reg8(Reg8::L).get(), 0x34);
    assert_eq!(mb.cpu().reg8(Reg8::B2).get(), 0xbe);
    assert_eq!(mb.cpu().reg8(Reg8::C2).get(), 0xef);
    let (status, _) = call(&mut server, &mut mb, "POST", "/api/z80", r#"{"DE":65536}"#);
    assert_eq!(status, 400, "too wide");
}

#[test]
fn cpu_addresses_resolve_to_what_is_mapped() {
    let mut server = server();
    let mut mb = MotherboardBuilder::default().disable_upper_rom().build(); // lower ROM on
    let (_, body) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/z80_bp",
        "0x38,0x4002,B04:4001",
    );
    let names: Vec<_> = body["resolved"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["location"].clone())
        .collect();
    // B04 + 0x4001 carries into B05.
    assert_eq!(
        names,
        vec![json!("LOWER:0038"), json!("B01:0002"), json!("B05:0001")]
    );
    // what a location is named, names it
    let (_, body) = call(
        &mut server,
        &mut mb,
        "POST",
        "/api/z80_bp?add=1",
        "UPPER07:0006",
    );
    assert_eq!(body["resolved"][0]["location"], "UPPER07:0006");
    let left = |server: &DebugServer| {
        server
            .exec_breakpoints()
            .map(location_name)
            .collect::<Vec<_>>()
    };
    call(
        &mut server,
        &mut mb,
        "DELETE",
        "/api/z80_bp",
        "LOWER:0038, B01:0002, UPPER07:0006",
    );
    assert_eq!(left(&server), ["B05:0001"]);
    let (_, deprecated) = call(&mut server, &mut mb, "POST", "/api/z80_bp", "C4:0200");
    assert_eq!(deprecated["resolved"][0]["location"], "B04:0200");
    assert!(deprecated["warnings"].is_array());
}

#[test]
fn ram_banks_beyond_the_base_64k() {
    let (mut server, mut mb) = (server(), machine());
    assert!(mb.physical_bank_count() >= 8, "a 6128 has 64K of extra RAM");
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/ram",
        r#"{"bank":4,"addr":0,"data":"a5"}"#,
    );
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "GET",
            "/api/ram?bank=4&addr=0&len=1",
            ""
        )
        .1["hex"],
        "a5"
    );
    assert_ne!(
        call(&mut server, &mut mb, "GET", "/api/ram?addr=0&len=1", "").1["hex"],
        "a5"
    );
    // addr past 0x3FFF carries into the next bank.
    assert_eq!(
        call(
            &mut server,
            &mut mb,
            "GET",
            "/api/ram?bank=3&addr=0x4000&len=1",
            ""
        )
        .1["hex"],
        "a5"
    );
    let beyond = format!("/api/ram?bank={}", mb.physical_bank_count());
    assert_eq!(call(&mut server, &mut mb, "GET", &beyond, "").0, 400);
}

/// `POST /api/autorun`: the disc in drive A started as `--autorun` does,
/// refused when there is nothing to run.
#[test]
fn autorun_starts_the_disc_inserted() {
    use cpclib_amsdos::{
        AmsdosAddBehavior, AmsdosFile, AmsdosFileName, AmsdosManagerMut,
    };
    let (mut server, mut mb) = (server(), machine());
    let (status, refused) = call(&mut server, &mut mb, "POST", "/api/autorun", "");
    assert_eq!(status, 400, "{refused}");

    let mut disc = cpclib_disc::builder::single_head_data_dsk();
    let name = AmsdosFileName::try_from("GAME.BIN").unwrap();
    let file =
        AmsdosFile::binary_file_from_buffer(&name, 0x4000, 0x4000, &[0x18, 0xfe]).unwrap();
    AmsdosManagerMut::new_from_disc(&mut disc, cpclib_disc::edsk::Head::A)
        .add_file(&file, None, false, false, AmsdosAddBehavior::FailIfPresent)
        .unwrap();
    let mut bytes = Vec::new();
    disc.to_buffer(&mut bytes);
    mb.insert_disc(
        bemu_chips::fdc::FdcDrive::A,
        Some(bemu_media::disc_image::DiscImage::from_bytes(&bytes).unwrap()),
    );
    let (status, started) = call(&mut server, &mut mb, "POST", "/api/autorun", "");
    assert_eq!(status, 200, "{started}");
    assert_eq!(started["typed"], "RUN\"GAME.BIN\\(RET)");
    assert!(server.autostart.is_some(), "typed once BASIC waits for a key");
}

#[test]
fn screenshots_whole_live_and_composite() {
    use bemu_core::monitor::{AnyMonitor, ExactMonitor, Monitor, FULL_FRAME_HEIGHT, FULL_FRAME_WIDTH};
    let (mut server, mut mb) = (server(), MotherboardBuilder::default().build());
    let cropped = Monitor::default();
    let shot = |server: &mut DebugServer,
                mb: &mut Motherboard,
                monitor: Option<&dyn AnyMonitor>,
                query: &str| {
        let query = query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap();
                (k.to_owned(), v.to_owned())
            })
            .collect();
        let request = ApiRequest {
            method: "GET".into(),
            path: "/api/screenshot".into(),
            query,
            body: Vec::new(),
        };
        let response = server.handle_with(&request, mb, monitor);
        let picture = (response.status == 200)
            .then(|| image::load_from_memory(&response.body).unwrap().to_rgb8());
        (
            response.status,
            picture,
            response.header("X-Crop-X").map(str::to_owned),
        )
    };
    assert_eq!(
        shot(&mut server, &mut mb, Some(&cropped), "crop=0").0,
        503,
        "whole frames not kept"
    );
    let mut monitor = ExactMonitor::default();
    // Three frames, the firmware's border drawn, then half of one.
    let mut frames = 0;
    let step = |server: &mut DebugServer, mb: &mut Motherboard, monitor: &mut ExactMonitor| {
        let mut done = None;
        mb.execute_next_opcode_with_video(|(rgb, sync)| {
            monitor.receive(rgb, sync);
            if done.is_none() {
                done = monitor.take_frame();
            }
        });
        let (x, line) = monitor.beam();
        let (crop_x, crop_y) = monitor.crop_origin();
        server.set_beam(Beam {
            x,
            line,
            crop_x,
            crop_y,
        });
        if let Some(frame) = done {
            server.set_frame(&frame);
            return true;
        }
        false
    };
    while frames < 3 {
        if step(&mut server, &mut mb, &mut monitor) {
            frames += 1;
        }
    }
    while monitor.beam().1 < 170 {
        step(&mut server, &mut mb, &mut monitor);
    }

    let (status, whole, origin) = shot(&mut server, &mut mb, Some(&monitor), "crop=0&live=0");
    let whole = whole.unwrap();
    assert_eq!(
        (status, whole.dimensions()),
        (200, (FULL_FRAME_WIDTH, FULL_FRAME_HEIGHT))
    );
    assert_eq!(origin.as_deref(), Some("0"));
    let visible = shot(&mut server, &mut mb, Some(&monitor), "").1.unwrap();
    assert_eq!(visible.dimensions(), (768, 272));
    // The visible area is inside the whole frame, where the crop says.
    let (cx, cy) = monitor.crop_origin();
    assert_eq!(
        *whole.get_pixel(cx as u32 + 10, cy as u32 + 100),
        *visible.get_pixel(10, 100)
    );

    // Live: the half drawn, black below the beam; over the previous frame
    // with full=0.
    let below = 250;
    let live = shot(&mut server, &mut mb, Some(&monitor), "crop=0&live=1")
        .1
        .unwrap();
    assert_eq!(
        *live.get_pixel(500, below),
        image::Rgb([0, 0, 0]),
        "not drawn yet"
    );
    let composite = shot(&mut server, &mut mb, Some(&monitor), "crop=0&live=1&full=0")
        .1
        .unwrap();
    assert_eq!(
        *composite.get_pixel(500, below),
        *whole.get_pixel(500, below),
        "the previous frame"
    );
    assert_eq!(
        *composite.get_pixel(500, 100),
        *live.get_pixel(500, 100),
        "what is drawn"
    );
    assert_ne!(
        *whole.get_pixel(500, below),
        image::Rgb([0, 0, 0]),
        "a border is drawn there"
    );

    // Without the monitor: the last frame, and no whole frame.
    assert_eq!(shot(&mut server, &mut mb, None, "crop=0").0, 503);
    assert_eq!(shot(&mut server, &mut mb, None, "live=1").0, 200);
    assert_eq!(shot(&mut server, &mut mb, None, "crop=2").0, 400);
}

#[test]
fn screenshot_is_a_png_of_the_last_frame() {
    let (mut server, mut mb) = (server(), machine());
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/screenshot", "").0,
        503
    );
    server.set_frame(&image::RgbImage::from_pixel(
        768,
        272,
        image::Rgb([0, 0, 128]),
    ));
    let request = ApiRequest {
        method: "GET".into(),
        path: "/api/screenshot".into(),
        query: vec![],
        body: Vec::new(),
    };
    let response = server.handle(&request, &mut mb);
    assert_eq!((response.status, response.content_type), (200, "image/png"));
    assert_eq!(response.header("X-Crop-W"), Some("768"));
    let png = image::load_from_memory(&response.body).unwrap().to_rgb8();
    assert_eq!(*png.get_pixel(10, 10), image::Rgb([0, 0, 128]));
}

fn upload(
    server: &mut DebugServer,
    mb: &mut Motherboard,
    query: &str,
    body: &[u8],
) -> (u16, Value) {
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap();
            (k.to_owned(), v.to_owned())
        })
        .collect();
    let request = ApiRequest {
        method: "POST".into(),
        path: "/api/media".into(),
        query,
        body: body.to_vec(),
    };
    let response = server.handle(&request, mb);
    (
        response.status,
        serde_json::from_slice(&response.body).unwrap(),
    )
}

#[test]
fn media_binaries_with_and_without_header() {
    let (mut server, mut mb) = (server(), machine());
    let (status, reply) = upload(
        &mut server,
        &mut mb,
        "name=game@4000@4001.bin",
        &[0xc9, 0x00],
    );
    assert_eq!(
        (status, reply["load"].clone(), reply["len"].clone()),
        (200, json!(0x4000), json!(2))
    );
    assert_eq!((mb.read_byte(0x4000), mb.pc()), (0xc9, 0x4001));

    let mut amsdos = vec![0u8; 128];
    amsdos[21..23].copy_from_slice(&0x8000u16.to_le_bytes());
    amsdos[24..26].copy_from_slice(&3u16.to_le_bytes());
    amsdos[26..28].copy_from_slice(&0x8001u16.to_le_bytes());
    let sum: u16 = amsdos[..67].iter().map(|&b| b as u16).sum();
    amsdos[67..69].copy_from_slice(&sum.to_le_bytes());
    amsdos.extend_from_slice(&[1, 2, 3, 4]);
    let (status, reply) = upload(&mut server, &mut mb, "name=prog.bin", &amsdos);
    assert_eq!((status, reply["entry"].clone()), (200, json!(0x8001)));
    assert_eq!(
        (
            mb.read_byte(0x8000),
            mb.read_byte(0x8002),
            mb.read_byte(0x8003)
        ),
        (1, 3, 0)
    );
    assert_eq!(mb.pc(), 0x4001, "no @ENTRY in the name: no jump");

    assert_eq!(upload(&mut server, &mut mb, "name=raw.bin", &[0]).0, 400);
    assert_eq!(upload(&mut server, &mut mb, "name=x.cdt", &[0]).0, 400);
    let cdt = bemu_media::tape::cdt_of_binary("x", 0x4000, 0x4000, &[0xc9], 2000);
    assert_eq!(
        upload(&mut server, &mut mb, "name=x.cdt", &cdt).1["media"],
        json!("cdt")
    );
    assert!(mb.tape_deck().is_some_and(|deck| deck.playing()));
    assert_eq!(upload(&mut server, &mut mb, "", &[]).0, 400);
}

#[test]
fn media_snapshot_sets_its_breakpoints() {
    use cpclib::sna::*;
    let (mut server, mut mb) = (server(), machine());
    let mut snapshot = Snapshot::default();
    snapshot.set_value(SnapshotFlag::Z80_PC, 0x1234).unwrap();
    let mut remu = RemuChunk::empty();
    remu.add_entry(&RemuEntry::new_breakpoint(0x4000, 0));
    snapshot.add_chunk(remu);
    let mut bytes = Vec::new();
    snapshot.write_all(&mut bytes, SnapshotVersion::V3).unwrap();
    let (status, reply) = upload(&mut server, &mut mb, "name=save.sna", &bytes);
    assert_eq!(
        (status, reply["media"].clone(), reply["breakpoints"].clone()),
        (200, json!("sna"), json!(1))
    );
    assert_eq!(mb.pc(), 0x1234);
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/breakpoints", "").1["z80_bp"],
        json!(["B01:0000"])
    );
}

#[test]
fn a_snapshot_names_the_breakpoints_and_the_history() {
    use cpclib::sna::*;
    let (mut server, mut mb) = (server(), machine());
    let mut snapshot = Snapshot::default();
    let mut remu = RemuChunk::empty();
    remu.add_entry(&RemuEntry::new_label("main".to_owned(), 0x4000, 0));
    snapshot.add_chunk(remu);
    let mut symb = AceSymbolChunk::empty();
    symb.add_symbol(AceSymbol::new(
        "loop",
        0x4002,
        AceMemMapType::Undefined,
        AceSymbolType::Absolute,
    ));
    snapshot.add_chunk(symb);
    let mut bytes = Vec::new();
    snapshot.write_all(&mut bytes, SnapshotVersion::V3).unwrap();
    let (status, reply) = upload(&mut server, &mut mb, "name=labels.sna", &bytes);
    assert_eq!((status, reply["symbols"].clone()), (200, json!(2)));
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/symbols", "").1,
        json!([{ "name": "main", "address": 0x4000 }, { "name": "loop", "address": 0x4002 }])
    );

    // nop : nop : loop: jr loop
    mb.write_buffer(0x4000, &[0x00, 0x00, 0x18, 0xfe]);
    mb.cpu_mut().set_pc(0x4000);
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/z80_bp", "loop, main+1");
    assert_eq!(status, 200, "{reply}");
    assert_eq!(
        call(&mut server, &mut mb, "GET", "/api/breakpoints", "").1["z80_bp"],
        json!(["B01:0001", "B01:0002"])
    );
    assert_eq!(
        call(&mut server, &mut mb, "POST", "/api/z80_bp", "nowhere").0,
        400
    );

    call(&mut server, &mut mb, "POST", "/api/z80_bp", "");
    server.after_instruction(&mut mb);
    run(&mut server, &mut mb, 3);
    let history = call(&mut server, &mut mb, "GET", "/api/history", "").1;
    let labels: Vec<Value> = history
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["label"].clone())
        .collect();
    assert_eq!(labels, vec![json!("main"), json!("main+1"), json!("loop")]);
}

#[test]
fn a_saved_snapshot_goes_back_through_media() {
    let (mut server, mut mb) = (server(), machine());
    mb.cpu_mut().set_pc(0x4321);
    let request = ApiRequest {
        method: "GET".into(),
        path: "/api/snapshot".into(),
        query: vec![],
        body: Vec::new(),
    };
    let response = server.handle(&request, &mut mb);
    assert_eq!(
        (response.status, response.content_type),
        (200, "application/octet-stream")
    );
    let mut other = machine();
    let (status, reply) = upload(&mut server, &mut other, "name=saved.sna", &response.body);
    assert_eq!((status, reply["media"].clone()), (200, json!("sna")));
    assert_eq!(other.pc(), 0x4321);
}

#[test]
fn media_disc_image_goes_to_the_drive() {
    let (mut server, mut mb) = (server(), machine());
    let dsk = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/fixtures/disctest_data_errors.dsk")).unwrap();
    let (status, reply) = upload(&mut server, &mut mb, "name=a.dsk&drive=1", &dsk);
    assert_eq!((status, reply["media"].clone()), (200, json!("dsk")));
    assert!(mb.fdc().image(bemu_chips::fdc::FdcDrive::B).is_some());
    assert_eq!(upload(&mut server, &mut mb, "drive=2", &dsk).0, 400);
}

#[test]
fn query_values_are_percent_decoded() {
    assert_eq!(percent_decode("game%40%34000.bin"), "game@4000.bin");
    assert_eq!(percent_decode("a+b%2"), "a b%2");
    assert_eq!(percent_decode("%é9"), "%é9");
}

/// A text with a character the keyboard has not is refused whole; a reset forgets what was being
/// typed.
#[test]
fn a_text_is_typed_whole_or_not() {
    let (mut server, mut mb) = (server(), machine());
    let (code, _) = call(&mut server, &mut mb, "POST", "/api/keytype", r#"{"text":"AB\u4e00"}"#);
    assert_eq!((code, server.typing.len()), (400, 0));
    call(&mut server, &mut mb, "POST", "/api/keytype", r#"{"text":"AB"}"#);
    assert_eq!(server.typing.len(), 2);
    call(&mut server, &mut mb, "POST", "/api/basic?reset=1", "10 PRINT 1");
    assert_eq!(server.typing.len(), 0);
}

/// Zeros are a binary without a header, not one of a header whose sum is right.
#[test]
fn zeros_are_no_amsdos_header() {
    assert!(parse_binary("a.bin", &[0; 256]).is_err());
    assert_eq!(parse_binary("a@4000.bin", &[0; 256]).unwrap().data.len(), 256);
}

#[test]
fn keytype_reports_autotyping() {
    let (mut server, mut mb) = (server(), machine());
    assert_eq!(
        call(&mut server, &mut mb, "POST", "/api/keytype", r#"{}"#).0,
        400
    );
    call(
        &mut server,
        &mut mb,
        "POST",
        "/api/keytype",
        r#"{"text":"RUN\r"}"#,
    );
    let (_, ping) = call(&mut server, &mut mb, "GET", "/api/ping", "");
    assert_eq!(
        (
            ping["emu"]["autotyping"].clone(),
            ping["emu"]["autotype_remaining"].clone()
        ),
        (json!(true), json!(4))
    );
}

#[test]
fn requests_reach_the_machine_through_poll() {
    let (sender, receiver) = mpsc::channel();
    let mut server = DebugServer::with_requests(receiver);
    let mut mb = machine();
    let (reply_sender, reply) = mpsc::channel();
    let request = ApiRequest {
        method: "GET".into(),
        path: "/api/state".into(),
        query: vec![],
        body: Vec::new(),
    };
    sender.send((request, reply_sender)).unwrap();
    server.poll(&mut mb);
    let state: Value = serde_json::from_slice(&reply.recv().unwrap().body).unwrap();
    assert_eq!(state["crtc"]["regs"].as_array().unwrap().len(), 14);
    assert_eq!(state["ga"]["ink_rgb"].as_array().unwrap().len(), 16);
}

/// The way from a place to another timed each time it is taken, the program never stopped.
#[test]
fn a_counter_times_each_way_between_two_breakpoints() {
    let (mut server, mut mb) = (server(), machine());
    // &4000: ld b,a: inc a: &4002: nop: djnz $: &4005: jr &4000: B is 1, then 2, 3
    mb.write_buffer(0x4000, &[0x47, 0x3c, 0x00, 0x10, 0xfe, 0x18, 0xf9]);
    mb.cpu_mut().reg8_mut(Reg8::A).set(1);
    mb.set_pc(0x4000);
    for body in [
        r#"{"addr":"0x4002","run":"count","reset":"wait","start":"wait"}"#,
        r#"{"addr":"0x4005","run":"count","stop":"wait"}"#,
    ] {
        let (status, reply) = call(&mut server, &mut mb, "POST", "/api/breakpoints", body);
        assert_eq!(status, 200, "{reply}");
    }
    assert_eq!(server.laps("wait"), Laps::default());
    // (three times: ld, inc, nop, one to three djnz, jr)
    run(&mut server, &mut mb, 5 + 6 + 7);
    assert!(!server.paused());
    // NOP: 1; DJNZ: 4 when it jumps, 3 when it does not
    assert_eq!(server.laps("wait"), Laps { count: 3, last: 12, least: 4, most: 12, total: 24 });
    assert_eq!(server.laps("wait").mean(), 8.0);
    // reset by hand, it forgets them
    call(&mut server, &mut mb, "POST", "/api/counters", r#"{"name":"wait","action":"reset"}"#);
    assert_eq!(server.laps("wait"), Laps::default());
}

/// A recording is the host's: the route hands it the command of the menus, lists what was asked
/// as pending, and tells what runs once the host has said so.
#[test]
fn a_recording_is_asked_of_the_host() {
    let (mut server, mut mb) = (server(), machine());
    // no host that records: nothing can be asked
    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/record", r#"{"kind":"wav","on":true,"path":"a.wav"}"#);
    assert_eq!((status, reply["field"].as_str()), (400, Some("kind")), "{reply}");
    server.host_records(&[RecordKind::Wav, RecordKind::Screenshots]);
    let (_, reply) = call(&mut server, &mut mb, "GET", "/api/record", "");
    assert_eq!(reply, json!({ "can": ["wav", "screenshots"], "recording": [], "notes": [] }));
    for (body, field) in [
        (r#"{"kind":"video","on":true,"path":"a.mp4"}"#, "kind"),
        (r#"{"kind":"wav","on":true}"#, "path"),
        (r#"{"kind":"wav","on":false}"#, "on"),
        (r#"{"kind":"wav","on":true,"path":"a.wav","every":"2"}"#, "every"),
        (r#"{"kind":"screenshots","on":true,"path":"my shots"}"#, "path"),
        (r#"{"kind":"screenshots","on":true,"path":"shots","every":"often"}"#, "every"),
    ] {
        let (status, reply) = call(&mut server, &mut mb, "POST", "/api/record", body);
        assert_eq!((status, reply["field"].as_str()), (400, Some(field)), "{body}: {reply}");
    }
    assert!(server.take_host_commands().is_empty());

    let (status, reply) = call(&mut server, &mut mb, "POST", "/api/record", r#"{"kind":"wav","on":true,"path":"a.wav"}"#);
    assert_eq!((status, &reply["recording"]), (200, &json!([{ "kind": "wav", "path": "a.wav", "pending": true }])));
    call(&mut server, &mut mb, "POST", "/api/record", r#"{"kind":"screenshots","on":true,"path":"shots","every":"25f"}"#);
    // (asked twice: refused while the first is pending too)
    let (status, _) = call(&mut server, &mut mb, "POST", "/api/record", r#"{"kind":"wav","on":true,"path":"b.wav"}"#);
    assert_eq!(status, 400);
    let asked = server.take_host_commands();
    assert!(matches!(&asked[..], [(wav, Some(CommandArg::Text(file))), (shots, Some(CommandArg::Text(folder)))]
        if wav == "wav-start" && file == "a.wav" && shots == "screenshot-series-start" && folder == "shots every 25f"));
    assert_eq!(RecordKind::of_command("screenshot-series-start"), Some((RecordKind::Screenshots, true)));
    assert_eq!((RecordKind::of_command("video-stop"), RecordKind::of_command("video-record-live-toggle")), (Some((RecordKind::Video, false)), None));

    // the host: the sound is recorded, the folder of the screenshots could not be made
    server.set_recording(&[RecordKind::Wav]);
    server.record_note("shots: read-only".to_owned());
    let (_, reply) = call(&mut server, &mut mb, "GET", "/api/record", "");
    assert_eq!(reply["recording"], json!([{ "kind": "wav", "path": "a.wav", "pending": false }]));
    assert_eq!(reply["notes"], json!(["shots: read-only"]));

    let (_, reply) = call(&mut server, &mut mb, "POST", "/api/record", r#"{"kind":"wav","on":false}"#);
    assert_eq!(reply["recording"][0]["pending"], json!(true));
    assert!(matches!(&server.take_host_commands()[..], [(stop, None)] if stop == "wav-stop"));
    // one started from the menus is told too, its file unknown
    server.set_recording(&[RecordKind::Ym]);
    let (_, reply) = call(&mut server, &mut mb, "GET", "/api/record", "");
    assert_eq!(reply["recording"], json!([{ "kind": "ym", "path": null, "pending": false }]));
    // the notes kept are the last ones
    (0..40).for_each(|n| server.record_note(n.to_string()));
    let (_, reply) = call(&mut server, &mut mb, "GET", "/api/record", "");
    assert_eq!((reply["notes"].as_array().unwrap().len(), &reply["notes"][15]), (16, &json!("39")));
}

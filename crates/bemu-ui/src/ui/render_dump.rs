//! For looking at the debugger's windows without a GPU: a window of the system laid out by
//! egui, its meshes and textures written to a directory (`BEMU_UI_DUMP`), drawn by a script.
//! `BEMU_UI_DUMP=/tmp/ui cargo test -p bemu-ui --lib render_dump -- --ignored`, then
//! `python3 tools/render_ui_dump.py /tmp/ui/disassembly out.png` (`BEMU_UI_SIZE=900x760`).

use super::*;
use bemu_commands::commands::{CommandBus, CommandTarget, HostSettings};
use bemu_core::motherboard::Motherboard;
use bemu_debug_server::debug_server::DebugServer;
use std::io::Write;

struct Target(Motherboard, DebugServer, HostSettings);

impl CommandTarget for Target {
    fn motherboard(&self) -> &Motherboard {
        &self.0
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        &mut self.0
    }
    fn debugger(&self) -> Option<&DebugServer> {
        Some(&self.1)
    }
    fn settings(&self) -> Option<&HostSettings> {
        Some(&self.2)
    }
}

fn dump(dir: &std::path::Path, name: &str, gui: &mut Gui, view: View, target: &Target, size: [f32; 2]) {
    dump_after(dir, name, gui, view, target, size, std::time::Duration::ZERO);
}

/// As [`dump`], `wait` given to the window's work in the background (a CatArt picture) after
/// its first frames.
fn dump_after(dir: &std::path::Path, name: &str, gui: &mut Gui, view: View, target: &Target, size: [f32; 2], wait: std::time::Duration) {
    gui.set_native_views(true);
    gui.handle(&HostRequest::Open(view));
    dump_window(dir, name, gui, Some(ViewKey::of(view)), target, size, wait);
}

/// The window of `key`, or the main one: its bars, its docked windows (the picture is the host's).
fn dump_window(
    dir: &std::path::Path,
    name: &str,
    gui: &mut Gui,
    key: Option<ViewKey>,
    target: &Target,
    size: [f32; 2],
    wait: std::time::Duration,
) {
    let mut bus = CommandBus::default();
    let mut textures = Textures::new();
    let mut last = None;
    for frame in 0..4 {
        if frame == 2 {
            std::thread::sleep(wait);
        }
        // what the frame after the wait asked
        if frame == 3 {
            std::thread::sleep(wait.min(std::time::Duration::from_millis(500)));
        }
        let _ = gui.native_views();
        let raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]))),
            time: Some(0.3 * f64::from(frame)),
            focused: true,
            ..Default::default()
        };
        let mut output = match key {
            Some(key) => gui.run_view(key.0, raw, target, &mut bus).expect("open").0,
            None => gui.run(raw, target, &mut bus),
        };
        keep_textures(&mut textures, &mut output);
        last = Some(output);
    }
    let output = last.unwrap();
    let ctx = key.map_or(&gui.ctx, |key| &gui.view_contexts[&key]).clone();
    write(dir, name, &ctx, output, &textures, size, gui.surround());
}

type Textures = BTreeMap<u64, (usize, usize, Vec<u8>)>;

/// The textures `output` sets or changes, kept as whole pictures (and taken off `output`).
fn keep_textures(textures: &mut Textures, output: &mut egui::FullOutput) {
    for (id, deltas) in &output.textures_delta.set {
        let egui::TextureId::Managed(id) = id else { continue };
        for delta in deltas.iter() {
        let egui::ImageData::Color(image) = &delta.image;
        let [w, h] = image.resolution();
        let entry = textures.entry(*id).or_insert_with(|| (w, h, vec![0; w * h * 4]));
        let [x0, y0] = delta.pos.unwrap_or([0, 0]);
        if delta.pos.is_none() {
            *entry = (w, h, vec![0; w * h * 4]);
        }
        for y in 0..h {
            for x in 0..w {
                let c = image.pixels()[y * w + x];
                let at = ((y0 + y) * entry.0 + x0 + x) * 4;
                entry.2[at..at + 4].copy_from_slice(&c.to_array());
            }
        }
        }
    }
    output.textures_delta.clear();
}

/// The meshes of `output` and the textures they use, in `dir/name`.
fn write(dir: &std::path::Path, name: &str, ctx: &egui::Context, output: egui::FullOutput, textures: &Textures, size: [f32; 2], surround: [u8; 3]) {
    let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
    let mut meshes = Vec::new();
    for primitive in primitives {
        let egui::epaint::Primitive::Mesh(mesh) = primitive.primitive else { continue };
        let egui::TextureId::Managed(texture) = mesh.texture_id else { continue };
        let r = primitive.clip_rect;
        meshes.push(serde_json::json!({
            "clip": [r.min.x, r.min.y, r.max.x, r.max.y],
            "texture": texture,
            "indices": mesh.indices,
            "vertices": mesh.vertices.iter().map(|v| [v.pos.x, v.pos.y, v.uv.x, v.uv.y,
                f32::from(v.color.r()), f32::from(v.color.g()), f32::from(v.color.b()), f32::from(v.color.a())]).collect::<Vec<_>>(),
        }));
    }
    let out = dir.join(name);
    std::fs::create_dir_all(&out).unwrap();
    for (id, (w, h, rgba)) in textures {
        let mut file = std::fs::File::create(out.join(format!("tex{id}_{w}x{h}.rgba"))).unwrap();
        file.write_all(rgba).unwrap();
    }
    std::fs::write(
        out.join("meshes.json"),
        serde_json::json!({"size": size, "surround": surround, "meshes": meshes}).to_string(),
    )
    .unwrap();
}

/// The status bar alone, for a machine as `prepare` leaves it: `BEMU_UI_DUMP=/tmp/ui cargo test
/// -p bemu-ui --lib status_bar_dump -- --ignored`, then `tools/render_ui_dump.py`.
#[test]
#[ignore]
fn status_bar_dump() {
    std::thread::Builder::new().stack_size(64 << 20).spawn(status_bar_dump_on).unwrap().join().unwrap();
}

fn status_bar_dump_on() {
    use bemu_core::motherboard::{Fallback, MotherboardBuilder, Precision};
    let Ok(dir) = std::env::var("BEMU_UI_DUMP") else { return };
    let dir = std::path::PathBuf::from(dir);
    let size = [1700.0, 40.0];
    let machines: [(&str, fn(&mut MotherboardBuilder), Precision, Fallback); 5] = [
        ("status_auto", |_| {}, Precision::Auto, Fallback::None),
        ("status_auto_too_slow", |_| {}, Precision::Auto, Fallback::TooSlow),
        ("status_ga", |_| {}, Precision::Ga, Fallback::None),
        ("status_nop", |_| {}, Precision::Nop, Fallback::None),
        ("status_card", |builder| drop(builder.plug_kempston_mouse()), Precision::Auto, Fallback::None),
    ];
    for (name, configure, precision, fallback) in machines {
        let mut builder = MotherboardBuilder::default();
        configure(&mut builder);
        let mut mb = builder.build();
        mb.set_precision(precision);
        mb.set_fallback(fallback);
        let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
        let ctx = new_context();
        let mut bus = CommandBus::default();
        let mut textures = Textures::new();
        let mut last = None;
        for frame in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]))),
                time: Some(0.3 * f64::from(frame)),
                focused: true,
                ..Default::default()
            };
            let mut output = ctx.run_ui(raw, |ui| {
                egui::Panel::bottom("status").show(ui, |ui| chips::status_bar(ui, &target, &mut bus));
            });
            keep_textures(&mut textures, &mut output);
            last = Some(output);
        }
        write(&dir, name, &ctx, last.unwrap(), &textures, size, [0; 3]);
    }
}

#[test]
#[ignore]
fn render_dump() {
    // the machines are big values: more than a test thread's 2 MB stack
    std::thread::Builder::new().stack_size(64 << 20).spawn(render_dump_on).unwrap().join().unwrap();
}

fn render_dump_on() {
    let Ok(dir) = std::env::var("BEMU_UI_DUMP") else { return };
    let dir = std::path::PathBuf::from(dir);
    let mut mb = Motherboard::default();
    while mb.t_state_counter().value() < bemu_debug_server::debug_server::BASIC_BOOT_T_STATES {
        mb.execute_next_opcode_no_video();
    }
    // a program with labels: a long one, one inside an instruction (label+*)
    let code: &[u8] = &[
        0x3e, 0x05, // ld a,5          (start; value = &4001)
        0x21, 0x00, 0xc0, // ld hl,&c000
        0x77, // ld (hl),a
        0x32, 0x01, 0x40, // ld (value),a
        0x10, 0xf5, // djnz start
        0xcd, 0x00, 0x41, // call a_routine_with_a_very_long_name
        0xc9, // ret
    ];
    for (i, b) in code.iter().enumerate() {
        mb.write_byte(0x4000 + i as u16, *b);
    }
    let mut symbols = bemu_base::symbols::SymbolTable::default();
    symbols.insert("start", 0x4000);
    symbols.insert("value", 0x4001);
    symbols.insert("a_routine_with_a_very_long_name", 0x4100);
    symbols.insert("main_loop_of_the_demo_part_two", 0x4005);
    let mut debugger = bemu_commands::commands::debugger();
    debugger.add_symbols(&symbols);
    mb.set_pc(0x4005);
    debugger.set_paused(true);
    let mut target = Target(mb, debugger, HostSettings::default());
    let size = std::env::var("BEMU_UI_SIZE")
        .ok()
        .and_then(|s| s.split_once('x').map(|(w, h)| [w.parse().unwrap(), h.parse().unwrap()]))
        .unwrap_or([900.0, 760.0]);
    let mut gui = Gui::new();
    dump(&dir, "disassembly", &mut gui, View::Disassembly, &target, size);
    // the memory looked at: a search, the picture with some of it chosen, a source assembled
    gui.windows.get(ViewKey::of(View::Find)).load(&serde_json::json!({
        "pattern": "\"basic\"", "options": { "any_case": true, "any_bit7": true },
    }));
    gui.handle(&HostRequest::OpenAt(View::Find, "\"basic\"".into()));
    dump(&dir, "find", &mut gui, View::Find, &target, [760.0, 520.0]);
    gui.windows.get(ViewKey::of(View::Screen)).load(&serde_json::json!({ "grid": true }));
    dump(&dir, "screen", &mut gui, View::Screen, &target, [700.0, 640.0]);
    #[cfg(feature = "assembler")]
    {
        gui.handle(&HostRequest::OpenSource { view: View::Assembler, line: None,
            file: "hello.asm".into(),
            text: "\torg &4000\nstart\n\tld a,'!'\n\tcall &BB5A\n\tret\n\n\tjp nowhere\n".into(),
        });
        gui.windows.assembler().assemble_now(&gui.ctx.clone());
        dump_after(&dir, "assembler", &mut gui, View::Assembler, &target, [760.0, 620.0], std::time::Duration::from_secs(3));
        // a project, one of its targets built
        let folder = dir.join("project");
        std::fs::create_dir_all(&folder).unwrap();
        let project = "{# the demo #}\n{% set name = \"hello\" %}\n- tgt: {{ name }}.o\n  dep: {{ name }}.asm\n  help: The program, isn't it\n  cmd: basm $< --header -o $@ # an AMSDOS file\n- tgt: wrong.o\n  dep: wrong.asm\n  phony: false\n  cmd:\n    - echo \"building\" $@\n    - basm $< -DDEBUG=1 -o $@\n";
        std::fs::write(folder.join("bndbuild.yml"), project).unwrap();
        std::fs::write(folder.join("wrong.asm"), " org &4000\n ld a,\n").unwrap();
        gui.handle(&HostRequest::OpenSource {
            view: View::Build, line: None, file: folder.join("bndbuild.yml"), text: project.into(),
        });
        gui.handle(&HostRequest::Build { target: "wrong.o".into(), open: false });
        dump_after(&dir, "build", &mut gui, View::Build, &target, [760.0, 620.0], std::time::Duration::from_secs(3));
        // with cpclib-lsp on the PATH: coloured, its errors underlined
        for theme in [commands::Theme::Dark, commands::Theme::Light] {
            target.2.theme = theme;
            let mut gui = Gui::new();
            gui.handle(&HostRequest::OpenSource { view: View::Assembler, line: None,
                file: "typed.asm".into(),
                text: "; prints a text\n\torg &4000\nTXT_OUTPUT equ &BB5A\n\nstart\n\tld hl,message\n.loop\n\tld a,(hl)\n\tor a : ret z\n\tcall TXT_OUTPUT\n\tinc hl\n\tjr .loop\n\tld a,\nmessage db \"Hello\",0\n".into(),
            });
            dump_after(&dir, &format!("typed-{theme:?}"), &mut gui, View::Assembler, &target, [560.0, 480.0], std::time::Duration::from_secs(2));
        }
        target.2.theme = commands::Theme::Dark;
    }
    // windows docked: two groups of tabs, one above the other, beside the picture
    for theme in [commands::Theme::Dark, commands::Theme::Light] {
        target.2.theme = theme;
        let mut gui = Gui::new();
        for view in [View::Z80, View::Crtc, View::Memory, View::Disassembly] {
            gui.handle(&HostRequest::Open(view));
        }
        gui.handle(&HostRequest::Arrange(Arrange::DockAll));
        dump_window(&dir, &format!("docked-{theme:?}"), &mut gui, None, &target, [1400.0, 860.0], std::time::Duration::ZERO);
    }
    target.2.theme = commands::Theme::Dark;

    // a BASIC program, its line 20 hidden by line 10's length
    let Target(mut mb, mut debugger, settings) = target;
    debugger.set_paused(false);
    let listing = "10 a=1:b$=\"hello\"\n20 PRINT \"hidden\":c=3\n30 FOR i=1 TO 10:PRINT i;b$;a:NEXT i:GOSUB 100\n100 RETURN\n";
    debugger
        .api("POST", "/api/basic", &[], listing, &mut mb)
        .unwrap();
    let start = 0x170u16;
    let len10 = u16::from_le_bytes([mb.read_video_ram_byte(start), mb.read_video_ram_byte(start + 1)]);
    let at20 = start + len10;
    let len20 = u16::from_le_bytes([mb.read_video_ram_byte(at20), mb.read_video_ram_byte(at20 + 1)]);
    let hidden = (len10 + len20).to_le_bytes();
    mb.write_byte(start, hidden[0]);
    mb.write_byte(start + 1, hidden[1]);
    let target = Target(mb, debugger, settings);
    dump(&dir, "basic", &mut gui, View::Basic, &target, size);

    // a disc with files in drive A: the File system tab, then the Sector editor tab
    let Target(mut mb, debugger, mut settings) = target;
    let mut disc = bemu_media::disc_image::DiscImage::new(40, 1);
    for track in 0..40 {
        let sectors = [0xc1, 0xc6, 0xc2, 0xc7, 0xc3, 0xc8, 0xc4, 0xc9, 0xc5]
            .iter()
            .map(|&r| bemu_media::disc_image::Sector::new(track, 0, r, 2, 0xe5))
            .collect();
        let t = bemu_media::disc_image::Track { track, head: 0, gap3: 0x4e, filler: 0xe5, sectors };
        disc.set_track(0, track, t).unwrap();
    }
    use bemu_media::amsdos;
    amsdos::add_file(&mut disc, "ALINKA.BAS", b"10 PRINT", false).unwrap();
    amsdos::add_file(&mut disc, "ALINKA-1.BIN", &[0x3e; 8000], true).unwrap();
    amsdos::set_header(&mut disc, "ALINKA-1.BIN", 2, 0x4000, 0x4000).unwrap();
    amsdos::add_file(&mut disc, "SCREEN.SCR", &[0; 16384], true).unwrap();
    amsdos::set_header(&mut disc, "SCREEN.SCR", 5, 0xc000, 0).unwrap();
    amsdos::add_file(&mut disc, "VERIFIER", b"x", true).unwrap();
    amsdos::set_attributes(&mut disc, "VERIFIER", true, false).unwrap();
    amsdos::add_file(&mut disc, "HIDDEN.SYS", b"x", true).unwrap();
    amsdos::set_attributes(&mut disc, "HIDDEN.SYS", false, true).unwrap();
    // an entry of CatArt: LOCATE 30,12, then pen 3 (&0F 3) and a name, drawn where it says
    let mut entry = [0u8; 32];
    entry[1..12].copy_from_slice(&[0x1f, 30, 12, 0x0f, 3, 0xe7, b'C', b'A', b'T', 0xe7, b' ']);
    disc.write_sector_bytes(0, 0, 0, 0, 32 * 6, &entry).unwrap();
    mb.fdc_mut().insert_image(bemu_chips::fdc::FdcDrive::A, Some(disc));
    settings.media.discs[0] = Some("alinka (f) (1991).dsk".into());
    let target = Target(mb, debugger, settings);
    dump(&dir, "disc", &mut gui, View::Disc, &target, size);
    // in an interface of its own (its font atlas complete in its first frames)
    let mut gui = Gui::new();
    gui.set_native_views(true);
    gui.handle(&HostRequest::Open(View::Disc));
    gui.windows
        .get(ViewKey::of(View::Disc))
        .load(&serde_json::json!({ "sectors": true }));
    dump(&dir, "sectors", &mut gui, View::Disc, &target, size);
    let mut gui = Gui::new();
    gui.set_native_views(true);
    gui.handle(&HostRequest::Open(View::Disc));
    gui.windows
        .get(ViewKey::of(View::Disc))
        .load(&serde_json::json!({ "catart": true, "mode": 1 }));
    dump_after(&dir, "catart", &mut gui, View::Disc, &target, size, std::time::Duration::from_secs(20));

    // Compare states: a snapshot as A, the machine changed since as B (now)
    let Target(mut mb, debugger, settings) = target;
    let sna = bemu_snapshot::snapshot::save_sna_bytes(&mb).unwrap();
    for at in 0..200u16 {
        mb.write_byte(0xc000 + at * 37, at as u8);
    }
    mb.write_byte(0x4321, 0x55);
    let pc = mb.pc();
    mb.set_pc(pc.wrapping_add(7));
    let target = Target(mb, debugger, settings);
    let mut gui = Gui::new();
    gui.set_native_views(true);
    gui.handle(&HostRequest::Compare { side: 0, name: "before.sna".into(), sna });
    dump(&dir, "compare", &mut gui, View::Compare, &target, size);

    // a 464's deck: a tape wound a third of the way, PLAY down, the motor off
    let Target(_, debugger, settings) = target;
    let mut mb = bemu_core::motherboard::MotherboardBuilder::default()
        .set_model(bemu_core::motherboard::CpcModel::Cpc464)
        .build();
    let mut cdt = b"ZXTape!\x1a\x01\x14\x12".to_vec();
    cdt.extend_from_slice(&1750u16.to_le_bytes());
    cdt.extend_from_slice(&60000u16.to_le_bytes());
    mb.insert_tape(Some(bemu_media::tape::Tape::from_cdt(&cdt).unwrap()));
    mb.tape_deck_mut().unwrap().seek_seconds(10.0);
    let target = Target(mb, debugger, settings);
    let mut gui = Gui::new();
    dump(&dir, "tape", &mut gui, View::Tape, &target, [520.0, 260.0]);
    #[cfg(feature = "rewind")]
    dump_past(&dir, size);
}

/// The past kept, under the Z80 window's controls: the stops marked, a bookmark, a branch left
/// by a change in the past, a byte followed.
#[cfg(feature = "rewind")]
fn dump_past(dir: &std::path::Path, size: [f32; 2]) {
    use bemu_commands::debugger::Back;
    use bemu_commands::frame::{run_frame, step_back};
    use bemu_core::monitor::Monitor;
    let mut mb = Motherboard::default();
    // DI; LD HL,&4000; then a wait, INC (HL) (&800C), again
    let program = [0xf3, 0x21, 0x00, 0x40, 0x11, 0x00, 0x10, 0x1b, 0x7a, 0xb3, 0x20, 0xfb, 0x34, 0x18, 0xf5];
    for (at, byte) in program.into_iter().enumerate() {
        mb.write_byte(0x8000 + at as u16, byte);
    }
    mb.set_pc(0x8000);
    let mut monitor = Monitor::default();
    let mut debugger = DebugServer::offline();
    debugger.set_rewind(true);
    debugger.add_exec_breakpoint(0x800d, &mb);
    let mut frames = 0;
    while frames < 150 {
        debugger.set_paused(false);
        run_frame(&mut mb, &mut monitor, Some(&mut debugger), None, bemu_commands::frame::FRAME_T_STATES * 2);
        frames += 1;
        if frames == 40 {
            let at = mb.t_state_counter().value();
            debugger.rewind_mut().unwrap().add_bookmark(Some("intro".into()), at).unwrap();
        }
        if frames == 60 {
            debugger.remove_exec_breakpoint(0x800d, &mb);
        }
    }
    // back 50 frames, a poke there: the future left is a branch
    let back_to = mb.t_state_counter().value() - 50 * bemu_commands::frame::FRAME_T_STATES;
    debugger.go_back(Back::To(back_to)).unwrap();
    while step_back(&mut debugger, &mut mb, &mut monitor) && debugger.has_step_back() {}
    mb.write_byte(0x4000, 0);
    debugger.set_recording_history(true);
    debugger.set_history_size(30_000);
    for _ in 0..20 {
        debugger.set_paused(false);
        run_frame(&mut mb, &mut monitor, Some(&mut debugger), None, bemu_commands::frame::FRAME_T_STATES * 2);
    }
    debugger.set_paused(true);
    let target = Target(mb, debugger, HostSettings::default());
    let mut gui = Gui::new();
    gui.set_native_views(true);
    gui.handle(&HostRequest::Open(View::Z80));
    for view in gui.native_views() {
        view.ctx.data_mut(|data| {
            data.insert_temp(
                egui::Id::unique("past-values"),
                super::views::Followed { text: "&4000".into(), ..Default::default() },
            )
        });
    }
    dump(dir, "past", &mut gui, View::Z80, &target, size);

    // the history after a step back: the instructions of the future left, greyed
    let Target(mut mb, mut debugger, settings) = target;
    let entries: Vec<_> = debugger.history_entries().collect();
    debugger.go_back(Back::To(entries[entries.len() - 12].start)).unwrap();
    while step_back(&mut debugger, &mut mb, &mut monitor) && debugger.has_step_back() {}
    let target = Target(mb, debugger, settings);
    let mut gui = Gui::new();
    gui.set_native_views(true);
    dump(dir, "history", &mut gui, View::History, &target, [size[0], 520.0]);
}

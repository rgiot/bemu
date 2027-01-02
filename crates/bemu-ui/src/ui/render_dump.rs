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
    fn debugger_mut(&mut self) -> Option<&mut DebugServer> {
        Some(&mut self.1)
    }
    fn settings(&self) -> Option<&HostSettings> {
        Some(&self.2)
    }
    fn debugger_and_motherboard(&mut self) -> Option<(&mut DebugServer, &mut Motherboard)> {
        Some((&mut self.1, &mut self.0))
    }
    fn settings_mut(&mut self) -> Option<&mut HostSettings> {
        Some(&mut self.2)
    }
    fn can(&self, request: &HostRequest) -> bool {
        matches!(request, HostRequest::Open(_))
    }
}

/// A [`Target`] that played a script.
struct Scripted(Target, bemu_commands::csl_runner::CslLog);

impl CommandTarget for Scripted {
    fn motherboard(&self) -> &Motherboard {
        &self.0 .0
    }
    fn motherboard_mut(&mut self) -> &mut Motherboard {
        &mut self.0 .0
    }
    fn settings(&self) -> Option<&HostSettings> {
        Some(&self.0 .2)
    }
    fn csl_log(&self) -> Option<bemu_commands::csl_runner::CslLog> {
        Some(self.1.clone())
    }
    fn can(&self, request: &HostRequest) -> bool {
        Gui::can(request)
    }
}

fn dump(dir: &std::path::Path, name: &str, gui: &mut Gui, view: View, target: &dyn CommandTarget, size: [f32; 2]) {
    dump_after(dir, name, gui, view, target, size, std::time::Duration::ZERO);
}

/// As [`dump`], `wait` given to the window's work in the background (a CatArt picture) after
/// its first frames.
fn dump_after(dir: &std::path::Path, name: &str, gui: &mut Gui, view: View, target: &dyn CommandTarget, size: [f32; 2], wait: std::time::Duration) {
    gui.set_native_views(true);
    gui.handle(&HostRequest::Open(view));
    let key = ViewKey::of(view);
    dump_window(dir, name, gui, Some(key), target, size, wait);
    // drawn again, in a context of its own again: its textures are then whole in its first frames
    gui.windows.get(key).forget_textures();
    gui.contexts.remove(&key.into());
}

/// The pixels of a point (`BEMU_UI_SCALE`, 1): 2 for a picture people look at.
fn scale() -> f32 {
    std::env::var("BEMU_UI_SCALE").ok().and_then(|scale| scale.parse().ok()).unwrap_or(1.0)
}

/// The window of `key`, or the main one: its bars, its docked windows (the picture is the host's).
fn dump_window(
    dir: &std::path::Path,
    name: &str,
    gui: &mut Gui,
    key: Option<ViewKey>,
    target: &dyn CommandTarget,
    size: [f32; 2],
    wait: std::time::Duration,
) {
    let mut bus = CommandBus::default();
    let mut textures = Textures::new();
    let mut last = None;
    for frame in 0..5 {
        if frame == 2 {
            std::thread::sleep(wait);
        }
        // what the frame after the wait asked
        if frame == 3 {
            std::thread::sleep(wait.min(std::time::Duration::from_millis(500)));
        }
        let _ = gui.native_views();
        let mut raw = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]))),
            time: Some(0.3 * f64::from(frame)),
            focused: true,
            ..Default::default()
        };
        raw.viewports.values_mut().for_each(|viewport| viewport.native_pixels_per_point = Some(scale()));
        let mut output = match key {
            Some(key) => gui.run_view(key.into(), raw, target, &mut bus).expect("open").0,
            None => gui.run(raw, target, &mut bus),
        };
        keep_textures(&mut textures, &mut output);
        last = Some(output);
    }
    let output = last.unwrap();
    let ctx = key.map_or(&gui.ctx, |key| &gui.contexts[&key.into()]).clone();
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
        serde_json::json!({"size": size, "scale": output.pixels_per_point, "surround": surround, "meshes": meshes}).to_string(),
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
    let machines: [(&str, fn(&mut MotherboardBuilder), Precision, Fallback); 10] = [
        ("status_media_800", |_| {}, Precision::Auto, Fallback::None),
        ("status_media_1100", |_| {}, Precision::Auto, Fallback::None),
        ("status_media_1400", |_| {}, Precision::Auto, Fallback::None),
        (
            "status_media_1900",
            |builder| drop(builder.set_model(bemu_core::motherboard::CpcModel::Cpc6128Plus)),
            Precision::Auto,
            Fallback::None,
        ),
        ("status_auto", |_| {}, Precision::Auto, Fallback::None),
        ("status_auto_plus", |builder| drop(builder.set_model(bemu_core::motherboard::CpcModel::Cpc6128Plus)), Precision::Auto, Fallback::None),
        ("status_auto_too_slow", |_| {}, Precision::Auto, Fallback::TooSlow),
        ("status_ga", |_| {}, Precision::Ga, Fallback::None),
        ("status_nop", |_| {}, Precision::Nop, Fallback::None),
        ("status_card", |builder| drop(builder.plug::<bemu_core::mice::KempstonMouse>()), Precision::Auto, Fallback::None),
    ];
    for (name, configure, precision, fallback) in machines {
        let wide = name
            .strip_prefix("status_media_")
            .map(|width| width.parse().unwrap());
        let size = [wide.unwrap_or(1700.0), 40.0];
        let mut builder = MotherboardBuilder::default();
        configure(&mut builder);
        let mut mb = builder.build();
        mb.set_precision(precision);
        mb.set_fallback(fallback);
        let mut settings = HostSettings::default();
        if wide.is_some() {
            mb.insert_disc(
                bemu_chips::fdc::FdcDrive::A,
                Some(bemu_media::disc_image::DiscImage::blank_data()),
            );
            settings.media.discs[0] = Some("/discs/Onescreen Colonies 1 (Vanity).dsk".to_owned());
            if mb.model().is_plus() {
                settings.media.cartridge =
                    Some("/cartridges/CRTC 3 v1.1 (UK) (128K) (2022).cpr".to_owned());
            }
        }
        let mut target = Target(mb, bemu_commands::commands::debugger(), settings);
        let ctx = new_context();
        let mut bus = CommandBus::default();
        let mut textures = Textures::new();
        let mut last = None;
        for frame in 0..100 {
            // (the machine boots meanwhile: the precision part shows how it is stepped)
            let until = target.0.t_state_counter().value() + 80_000;
            while target.0.t_state_counter().value() < until {
                target.0.execute_next_opcode_no_video();
            }
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(size[0], size[1]))),
                time: Some(0.02 * f64::from(frame)),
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

/// The Screen memory window: the characters of the firmware as tiles, then a CPC+'s sprites.
#[test]
#[ignore = "writes files: BEMU_UI_DUMP"]
fn screen_dump() {
    let Some(dir) = std::env::var_os("BEMU_UI_DUMP").map(std::path::PathBuf::from) else { return };
    let mut mb = Motherboard::default();
    for (at, byte) in (0..0x800u16).map(|at| (at, (at % 16 + at / 16 % 16) as u8 / 2)) {
        mb.write_bank_byte(1, at, byte);
    }
    let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
    // (the machine has not started: inks of the window's)
    let inks = [1, 24, 20, 6, 26, 0, 2, 8, 10, 12, 14, 16, 18, 22, 3, 15].map(Some);
    for (name, state) in [
        ("screen_tiles", serde_json::json!({
            "address": "&3800", "width": "16", "tile": "1", "row_height": "8", "rows": "16", "mode": 2,
            "order": "Tiles", "grid": true, "own_paging": true, "paging": { "follow": false },
            "overrides": inks,
        })),
        ("screen_sprites", serde_json::json!({
            "address": "&4000", "width": "64", "tile": "16", "row_height": "16", "rows": "2",
            "order": "Tiles", "pixels": "Sprite", "grid": true, "overrides": inks,
        })),
    ] {
        let mut gui = Gui::new();
        gui.windows.get(ViewKey::of(View::Screen)).load(&state);
        dump(&dir, name, &mut gui, View::Screen, &target, [900.0, 760.0]);
    }
}

/// The disc editor with a disc of its own.
#[test]
#[ignore]
fn disc_image_dump() {
    let Ok(dir) = std::env::var("BEMU_UI_DUMP") else { return };
    let target = Target(Default::default(), bemu_commands::commands::debugger(), HostSettings::default());
    let mut gui = Gui::new();
    gui.set_native_views(true);
    let mut image = bemu_media::disc_image::DiscImage::formatted_data();
    bemu_media::amsdos::add_file(&mut image, "0:MINE.BIN", &[1; 300], true).unwrap();
    gui.handle(&HostRequest::EditDisc { file: "/discs/mine.dsk".into(), image: Box::new(image) });
    dump(dir.as_ref(), "disc-image", &mut gui, View::Disc, &target, [900.0, 560.0]);
}

/// The bars in a phone's window.
#[test]
#[ignore]
fn narrow_dump() {
    let Ok(dir) = std::env::var("BEMU_UI_DUMP") else { return };
    let draw = move || {
        let target = Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
        let mut gui = Gui::new();
        dump_window(dir.as_ref(), "narrow", &mut gui, None, &target, [360.0, 640.0], std::time::Duration::ZERO);
    };
    std::thread::Builder::new().stack_size(64 << 20).spawn(draw).unwrap().join().unwrap();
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
    // BASIC followed for some frames; the windows of who plays
    {
        use bemu_commands::commands::{Arg, Command};
        let mut mb = Motherboard::default();
        let mut monitor = bemu_core::monitor::Monitor::default();
        let mut debugger = bemu_commands::commands::debugger();
        let mut frames = |mb: &mut Motherboard, debugger: &mut _, count: usize| {
            for _ in 0..count {
                bemu_commands::frame::run_frame(mb, &mut monitor, Some(debugger), None, 160_000);
            }
        };
        frames(&mut mb, &mut debugger, 130);
        debugger.watch_activity(&mut mb);
        frames(&mut mb, &mut debugger, 60);
        let mut target = Target(mb, debugger, HostSettings::default());
        let rom = Arg::Text("5=inner://amsdos".into());
        Command::with_arg(id!("rom-load"), rom).unwrap().execute(&mut target).unwrap();
        let poke = bemu_commands::pokes::Poke::parse("&4000 9 Infinite lives").unwrap();
        target.2.pokes.push(poke);
        target.2.chosen_keys.push((bemu_core::input::HostKey::Q, bemu_input::keyboard::CpcKey::Joy0Up));
        for line in ["registers", "break TXT_OUTPUT", "mem c000 c01f", "disass bb5a bb62", "nosuch"] {
            let typed = Command::with_arg(id!("monitor-run"), Arg::Text(line.into())).unwrap();
            typed.execute(&mut target).unwrap();
        }
        let play = |gui: &mut Gui, name: &str, view, size| dump(&dir, name, gui, view, &target, size);
        play(&mut gui, "monitor", View::Monitor, [760.0, 440.0]);
        play(&mut gui, "profile-map", View::Profile, [640.0, 660.0]);
        gui.windows.get(ViewKey::of(View::Profile)).load(&serde_json::json!({ "tab": "Routines" }));
        play(&mut gui, "profile-routines", View::Profile, [800.0, 660.0]);
        gui.windows.get(ViewKey::of(View::Profile)).load(&serde_json::json!({ "tab": "Instructions" }));
        play(&mut gui, "profile-instructions", View::Profile, [640.0, 660.0]);
        play(&mut gui, "events", View::Events, [960.0, 460.0]);
        play(&mut gui, "pokes", View::Pokes, [520.0, 520.0]);
        for page in 0..5 {
            gui.windows.get(ViewKey::of(View::Machine)).load(&serde_json::json!({ "page": page }));
            play(&mut gui, &format!("machine-{page}"), View::Machine, [720.0, 520.0]);
        }
        gui.notify("poke-add: &4000: held", false);
        gui.notify("rom-load: no such file", true);
        play(&mut gui, "log", View::Log, [640.0, 360.0]);
        play(&mut gui, "states", View::States, [660.0, 480.0]);
        play(&mut gui, "media", View::Media, [760.0, 480.0]);
    }
    if std::env::var_os("BEMU_UI_DUMP_PLAY").is_some() {
        return;
    }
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
        gui.windows.assembler(ViewKey::of(View::Assembler)).assemble_now(&gui.ctx.clone());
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
        gui.handle(&HostRequest::Build { target: "wrong.o".into(), command: None, open: false });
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
    gui.handle(&HostRequest::OpenAt(View::Disc, "a".into()));
    dump(&dir, "disc", &mut gui, View::Disc, &target, size);
    // in an interface of its own (its font atlas complete in its first frames)
    let mut gui = Gui::new();
    gui.set_native_views(true);
    gui.handle(&HostRequest::OpenAt(View::Disc, "a".into()));
    gui.windows
        .get(ViewKey::of(View::Disc))
        .load(&serde_json::json!({ "sectors": true }));
    dump(&dir, "sectors", &mut gui, View::Disc, &target, size);
    let mut gui = Gui::new();
    gui.set_native_views(true);
    gui.handle(&HostRequest::OpenAt(View::Disc, "a".into()));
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
    // (with what each instruction did on the bus)
    debugger.set_tracing_bus(true, &mut mb);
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

/// What CPCRulez answered to a search one day, for the days it does not answer.
#[cfg(feature = "databases")]
struct Recorded;

#[cfg(feature = "databases")]
mod recorded {
    use cpclib_amstrad_database::catalogue::{Catalogue, Entry, Link, Page, Query, Resolved, Sheet};
    use cpclib_amstrad_database::rulez::{api_download_url, parse_api, DskRecord};

    fn records() -> Vec<DskRecord> {
        parse_api(include_str!("cpcrulez_answer.txt"))
    }

    fn title(record: &DskRecord) -> String {
        record.file.trim_end_matches(".zip").to_owned()
    }

    impl Catalogue for super::Recorded {
        fn name(&self) -> &'static str {
            "CPCRulez"
        }

        fn search(&self, _: &Query, _: usize) -> Result<Page, String> {
            let entry = |r: DskRecord| Entry {
                id: r.code.clone(),
                title: title(&r),
                kind: r.info,
                date: r.stamp,
                ..Default::default()
            };
            let entries: Vec<_> = records().into_iter().map(entry).collect();
            Ok(Page { total: Some(entries.len()), entries, ..Default::default() })
        }

        fn sheet(&self, id: &str) -> Result<Sheet, String> {
            let r = records().into_iter().find(|r| r.code == id).ok_or("no such file")?;
            Ok(Sheet {
                title: title(&r),
                date: r.stamp,
                description: format!("{}\n\n{} downloads", r.info, r.downloads),
                platforms: vec!["Amstrad CPC".to_owned()],
                links: vec![Link { url: api_download_url(&r.code), label: r.file }],
                ..Default::default()
            })
        }

        fn resolve(&self, link: &Link) -> Result<Resolved, String> {
            Ok(Resolved::Page { url: link.url.clone() })
        }

        fn image(&self, _: &str) -> Result<Vec<u8>, String> {
            Err("no picture".into())
        }
    }
}

/// The windows of the sites' catalogues for the README's gallery, as [`gallery`] with the feature
/// `databases`: it asks the four sites (Demozoo with the key of `DEMOZOO_API_KEY`).
#[test]
#[ignore]
#[cfg(feature = "databases")]
fn online_gallery() {
    use bemu_core::motherboard::{CpcModel, MotherboardBuilder};
    let Some(dir) = std::env::var_os("BEMU_UI_DUMP") else { return };
    let dir = std::path::PathBuf::from(dir);
    let target = Target(
        MotherboardBuilder::default().set_model(CpcModel::Cpc6128).build(),
        bemu_commands::commands::debugger(),
        HostSettings::default(),
    );
    let mut gui = Gui::new();
    for (name, text, title) in [
        ("online", "gryzor", "Gryzor"),
        ("online-demos", "batman", "Batman Forever"),
    ] {
        let window: &mut dyn std::any::Any = gui.windows.get(ViewKey::of(View::Online));
        let window: &mut crate::catalogue_view::CatalogueView =
            window.downcast_mut().expect("the catalogues");
        let mut done = window.prepare(text, title);
        if let Some(error) = done
            .as_ref()
            .ok()
            .and_then(|errors| errors.iter().find(|error| error.contains("cpcrulez")))
        {
            println!("{name}: {error}: its recorded answer is shown");
            window.set_catalogue(std::sync::Arc::new(Recorded));
            done = window.prepare(text, title);
        }
        match done {
            Ok(errors) => {
                errors.iter().for_each(|error| println!("{name}: {error}"));
                dump(&dir, name, &mut gui, View::Online, &target, [1000.0, 700.0]);
            }
            Err(error) => println!("{name}: {error}"),
        }
    }
}

/// The BASIC program window with the line that stopped the program.
#[test]
#[ignore = "draws a window for a person to look at"]
fn basic_error_dump() {
    let Ok(dir) = std::env::var("BEMU_UI_DUMP") else {
        return;
    };
    let mut mb = Motherboard::default();
    mb.set_precision(bemu_core::motherboard::Precision::Nop);
    let mut monitor = bemu_core::monitor::Monitor::default();
    let mut debugger = bemu_commands::commands::debugger();
    let mut frames = |mb: &mut Motherboard, debugger: &mut DebugServer, count: usize| {
        for _ in 0..count {
            let most = 2 * bemu_commands::frame::FRAME_T_STATES;
            bemu_commands::frame::run_frame(mb, &mut monitor, Some(debugger), None, most);
        }
    };
    frames(&mut mb, &mut debugger, 130);
    let listing =
        "10 MODE 1\n20 FOR y=8 TO 0 STEP -1\n30 LOCATE 5,y:PRINT \"bemu\"\n40 NEXT\n50 GOTO 10\n";
    bemu_basic::basic_program::load(&mut mb, listing).unwrap();
    let _ = debugger.type_text("RUN\r", mb.keyboard_layout());
    frames(&mut mb, &mut debugger, 150);
    let target = super::tests::Target(mb, debugger, HostSettings::default());
    dump(
        std::path::Path::new(&dir),
        "basic-error",
        &mut Gui::new(),
        View::BasicEditor,
        &target,
        [620.0, 420.0],
    );
}

/// Every window for the README's gallery, on a machine at work: `BEMU_UI_SCALE=2
/// BEMU_UI_DUMP=/tmp/ui cargo test -p bemu-ui --lib --all-features gallery -- --ignored`,
/// then `tools/render_ui_dump.py` for each.
#[test]
#[ignore]
fn gallery() {
    std::thread::Builder::new().stack_size(64 << 20).spawn(gallery_on).unwrap().join().unwrap();
}

/// A page printed, a picture, then a tune, for ever.
const GALLERY_BASIC: &str = "10 REM bemu's gallery\n\
20 MODE 1:INK 0,1:INK 1,24:INK 2,20:INK 3,6:BORDER 1\n\
30 PRINT #8,CHR$(14);\"bemu on a DMP2000\"\n\
40 PRINT #8,\"\"\n\
50 FOR i=1 TO 8:PRINT #8,i;\"squared is\";i*i;\"and cubed\";i*i*i:NEXT i\n\
60 p=1\n\
70 FOR i=0 TO 390 STEP 10\n\
80 PLOT 0,i,p:DRAW i*1.6,0:PLOT 639,399-i:DRAW 639-i*1.6,399\n\
90 p=p+1:IF p>3 THEN p=1\n\
100 NEXT i\n\
110 LOCATE 13,12:PEN 1:PRINT \" bemu gallery \"\n\
120 SOUND 1,239,30,12:SOUND 2,478,30,10:SOUND 4,119,30,8\n\
130 SOUND 1,190,30,12:SOUND 2,379,30,10:SOUND 4,95,30,8\n\
140 SOUND 1,159,30,12:SOUND 2,319,30,10:SOUND 4,80,30,8\n\
150 GOTO 120\n";

fn gallery_disc() -> bemu_media::disc_image::DiscImage {
    use bemu_media::{amsdos, disc_image};
    let mut disc = disc_image::DiscImage::new(40, 1);
    for track in 0..40 {
        let sectors = [0xc1, 0xc6, 0xc2, 0xc7, 0xc3, 0xc8, 0xc4, 0xc9, 0xc5]
            .iter()
            .map(|&r| disc_image::Sector::new(track, 0, r, 2, 0xe5))
            .collect();
        disc.set_track(0, track, disc_image::Track { track, head: 0, gap3: 0x4e, filler: 0xe5, sectors }).unwrap();
    }
    for (name, size, load) in [("GALLERY.BAS", 700, 0x170), ("DEMO.BIN", 9000, 0x4000), ("MUSIC.BIN", 3200, 0x8000), ("TITLE.SCR", 16384, 0xc000)] {
        amsdos::add_file(&mut disc, name, &vec![0x3e; size], true).unwrap();
        let kind = if load == 0x170 { 0 } else { 2 };
        amsdos::set_header(&mut disc, name, kind, load, if kind == 2 { load } else { 0 }).unwrap();
    }
    disc
}

fn gallery_on() {
    use bemu_commands::commands::{Arg, Command};
    use bemu_core::motherboard::{CpcModel, MotherboardBuilder};
    use serde_json::json;
    let Ok(dir) = std::env::var("BEMU_UI_DUMP") else { return };
    let dir = std::path::PathBuf::from(dir);
    let monitor = std::cell::RefCell::new(bemu_core::monitor::Monitor::default());
    let frames = |mb: &mut Motherboard, debugger: &mut DebugServer, count: usize| {
        let mut picture = None;
        for _ in 0..count {
            picture = bemu_commands::frame::run_frame(mb, &mut *monitor.borrow_mut(), Some(debugger), None, 2 * bemu_commands::frame::FRAME_T_STATES).or(picture);
        }
        picture.map(|picture| image::DynamicImage::ImageRgb8(picture).resize_exact(768, 544, image::imageops::FilterType::Nearest))
    };
    let mut mb = MotherboardBuilder::default().plug_dmp2000().build();
    let mut debugger = bemu_commands::commands::debugger();
    let mut symbols = bemu_base::symbols::SymbolTable::default();
    for (name, at) in [("TXT_OUTPUT", 0xbb5au16), ("KM_WAIT_KEY", 0xbb18), ("SCR_SET_MODE", 0xbc0e),
        ("SOUND_QUEUE", 0xbcaa), ("MC_WAIT_FLYBACK", 0xbd19), ("INTERRUPT", 0x0038)] {
        symbols.insert(name, at);
    }
    debugger.add_symbols(&symbols);
    // (the fast one: nobody looks at the picture)
    mb.set_precision(bemu_core::motherboard::Precision::Nop);
    let ready = frames(&mut mb, &mut debugger, 130);
    mb.fdc_mut().insert_image(bemu_chips::fdc::FdcDrive::A, Some(gallery_disc()));
    let before = bemu_snapshot::snapshot::save_sna_bytes(&mb).unwrap();
    bemu_basic::basic_program::load(&mut mb, GALLERY_BASIC).unwrap();
    let _ = debugger.type_text("LIST #8\r", mb.keyboard_layout());
    frames(&mut mb, &mut debugger, 150);
    let _ = debugger.type_text("RUN\r", mb.keyboard_layout());
    let drawn = frames(&mut mb, &mut debugger, 750);
    debugger.set_recording_history(true);
    debugger.set_history_size(30_000);
    debugger.set_rewind(true);
    let mut settings = HostSettings::default();
    settings.media.discs[0] = Some("gallery.dsk".into());
    // two states kept, with their pictures
    if let Some(folder) = bemu_commands::states::folder() {
        for (name, sna) in [("Ready", &before), ("The gallery", &bemu_snapshot::snapshot::save_sna_bytes(&mb).unwrap())] {
            let file = bemu_commands::states::keep(&folder, name, sna).unwrap();
            let picture = if name == "Ready" { &ready } else { &drawn };
            picture.as_ref().unwrap().save(file.with_extension("png")).unwrap();
        }
    }
    let mut target = Target(mb, debugger, settings);
    // (a build with the card)
    let _ = Command::new(id!("expansion-playcity-toggle"))
        .unwrap()
        .execute(&mut target);
    for (id, arg) in [
        (name!("breakpoint-add"), "TXT_OUTPUT"),
        (name!("breakpoint-add"), "&4000"),
        (
            name!("counter-new"),
            "frame_length on line reset vsync backup LENGTH",
        ),
        (name!("counter-new"), "music"),
        (name!("counter-toggle"), "music"),
        (name!("breakpoint-add-basic"), "120"),
    ] {
        if let Err(e) = Command::with_arg(id, Arg::Text(arg.into()))
            .unwrap()
            .execute(&mut target)
        {
            eprintln!("{id} {arg}: {e:?}");
        }
    }
    {
        let Target(mb, debugger, settings) = &mut target;
        debugger.remove_exec_breakpoint(0x4000, mb);
        for (poke, held) in [("&4000 9 Infinite lives", true), ("&4123 &C9 No collision", false)] {
            let mut poke = bemu_commands::pokes::Poke::parse(poke).unwrap();
            poke.held = held;
            settings.pokes.push(poke);
        }
        mb.write_base_ram(0x4000, 9);
        // (a database of a game known by the byte held at 0x4000, its poke and a value to choose)
        let games = b"WPOK\x01\x04Game\x01\0\0\x40\x09\x02\x0fUnlimited Lives\0\0\0\xc0\x01\x01\0\0\x50\xa7\0\
            \x05Score\x080 - 9999\x02\0\xc0\x01\x02\0\0\x60\xff\xff\xff\xff";
        settings.poke_games = bemu_commands::poke_games::PokeGames::new(bemu_commands::poke_games::parse(games).unwrap());
        settings.chosen_keys.push((bemu_core::input::HostKey::Q, bemu_input::keyboard::CpcKey::Joy0Up));
        for frame in 0..bemu_commands::commands::FrameTimes::KEPT {
            let emulation_ms = 6.0 + (frame as f32 * 0.7).sin() + if frame % 47 == 0 { 9.0 } else { 0.0 };
            settings.frame_times.push(bemu_commands::commands::FrameTime { emulation_ms, turn_ms: 19.97, seen: true });
        }
        // followed for the profile, while it plays
        debugger.watch_activity(mb);
        for _ in 0..30 {
            debugger.set_paused(false);
            frames(mb, debugger, 1);
        }
        debugger.set_paused(true);
    }

    let mut gui = Gui::new();
    for (text, error) in [("bemu 6128, CRTC 0", false), ("gallery.dsk in drive A", false), ("missing.rom: no such file", true)] {
        gui.notify(text, error);
    }
    gui.handle(&HostRequest::Compare { side: 0, name: "before.sna".into(), sna: before });
    std::fs::create_dir_all(&dir).unwrap();
    // (the paths shown are short ones)
    std::env::set_current_dir(&dir).unwrap();
    let folder = std::path::PathBuf::from("demo");
    std::fs::create_dir_all(&folder).unwrap();
    let source = "; a line of text, by the firmware\nTXT_OUTPUT equ &BB5A\n\n\torg &4000\nstart\n\tld hl, message\nloop\n\tld a, (hl)\n\tor a\n\tret z\n\tcall TXT_OUTPUT\n\tinc hl\n\tjr loop\n\nmessage\n\tdefb \"Hello from bemu\", 13, 10, 0\n";
    std::fs::write(folder.join("hello.asm"), source).unwrap();
    let project = "{# the demo #}\n{% set name = \"hello\" %}\n- tgt: {{ name }}.bin\n  dep: {{ name }}.asm\n  help: The program\n  cmd: basm $< --header -o $@ # an AMSDOS file\n\n- tgt: {{ name }}.dsk\n  dep: {{ name }}.bin\n  help: The disc\n  cmd:\n    - disc $@ format --format data42\n    - disc $@ add $<\n\n- tgt: clean\n  phony: true\n  cmd: -rm {{ name }}.bin\n";
    std::fs::write(folder.join("bndbuild.yml"), project).unwrap();
    for name in ["Megademo.dsk", "Game (1987).cdt", "Title.sna", "Cartridge.cpr"] {
        std::fs::write(folder.join(name), b"").unwrap();
    }
    std::fs::write(folder.join("gallery.dsk"), gallery_disc().to_bytes()).unwrap();
    #[cfg(feature = "assembler")]
    {
        gui.handle(&HostRequest::OpenSource { view: View::Assembler, line: None, file: folder.join("hello.asm"), text: source.into() });
        gui.windows.assembler(ViewKey::of(View::Assembler)).assemble_now(&gui.ctx.clone());
        gui.handle(&HostRequest::OpenSource { view: View::Build, line: None, file: folder.join("bndbuild.yml"), text: project.into() });
        gui.handle(&HostRequest::Build { target: "hello.bin".into(), command: None, open: false });
    }
    for (view, saved) in [
        (View::Watch, json!([{ "text": "TXT_OUTPUT" }, { "text": "&AE68" }, { "text": "hl" }, { "text": "peek(sp)" }])),
        (View::Find, json!({ "pattern": "CD ?? 07" })),
        (View::Media, json!({ "folder": folder, "chosen": folder.join("gallery.dsk") })),
        (View::Screen, json!({ "grid": true })),
    ] {
        gui.windows.get(ViewKey::of(view)).load(&saved);
    }
    gui.handle(&HostRequest::OpenAt(View::Find, "CD ?? 07".into()));
    gui.set_native_views(true);
    let wanted = std::env::var("BEMU_UI_VIEWS").ok();
    let shoot = |gui: &mut Gui, view: View, name: &str, target: &dyn CommandTarget| {
        if wanted.as_ref().is_some_and(|wanted| !wanted.split(',').any(|wanted| name.starts_with(wanted))) {
            return;
        }
        let slow = matches!(view, View::Assembler | View::Build | View::Script | View::Basic | View::BasicEditor | View::Disc | View::Printer);
        let wait = std::time::Duration::from_secs(if slow { 4 } else { 0 });
        let info = view.info();
        gui.handle(&HostRequest::Open(view));
        let size = match info.resizable {
            Some(size) => size.into(),
            // as big as its contents, as the host makes it
            None => {
                dump(&dir, name, gui, view, target, [1000.0, 900.0]);
                let fitted = gui.fitted.get(&ViewKey::of(view)).copied();
                fitted.map_or([900.0, 700.0], |size| [size[0] as f32, size[1] as f32])
            }
        };
        dump_after(&dir, name, gui, view, target, size, wait);
    };
    // the windows of another machine, and the sites' catalogues (they ask the network)
    let apart = [
        View::Script,
        View::Palette,
        View::Asic,
        View::Tape,
        View::Multiface,
        View::MirageImager,
        View::C4Cpc,
        View::PicoGx,
        View::CslLog,
        View::Online,
    ];
    for view in View::ALL {
        if !apart.contains(&view) {
            shoot(&mut gui, view, &view.info().command.replace("-open", "").replace("view-", ""), &target);
        }
    }
    gui.windows.get(ViewKey::of(View::Printer)).load(&json!({ "paper": true, "fit_width": true, "cpc_font": true }));
    shoot(&mut gui, View::Printer, "printer-paper", &target);
    gui.windows.get(ViewKey::of(View::Profile)).load(&json!({ "tab": "Routines" }));
    shoot(&mut gui, View::Profile, "profile-routines", &target);
    gui.windows.get(ViewKey::of(View::Machine)).load(&json!({ "page": 2 }));
    shoot(&mut gui, View::Machine, "machine-roms", &target);

    // the past kept, its timeline, a branch left, a byte followed
    #[cfg(feature = "rewind")]
    if std::env::var_os("BEMU_UI_VIEWS").is_none() {
        dump_past(&dir, [900.0, 560.0]);
    }

    // the tape deck of a 464, a tape of three files, wound
    let mut mb = MotherboardBuilder::default().set_model(CpcModel::Cpc464).build();
    let mut cdt = b"ZXTape!\x1a\x01\x14".to_vec();
    for (name, size) in [("LOADER", 700), ("SCREEN", 16384), ("GAME", 9000)] {
        cdt.extend_from_slice(&bemu_media::tape::cdt_of_binary(name, 0x4000, 0x4000, &vec![0x3e; size], 2000)[10..]);
    }
    mb.insert_tape(Some(bemu_media::tape::Tape::from_cdt(&cdt).unwrap()));
    mb.tape_deck_mut().unwrap().seek_seconds(40.0);
    let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
    shoot(&mut gui, View::Tape, "tape", &target);

    // the ASIC of a 6128+
    let mut mb = MotherboardBuilder::default().set_model(CpcModel::Cpc6128Plus).build();
    let mut debugger = bemu_commands::commands::debugger();
    frames(&mut mb, &mut debugger, 200);
    let target = Target(mb, debugger, HostSettings::default());
    shoot(&mut gui, View::Asic, "asic", &target);

    // a script played, with the picture it took
    let log = bemu_commands::csl_runner::CslLog::default();
    let picture = drawn.map(|picture| picture.resize_exact(384, 272, image::imageops::FilterType::Triangle).to_rgb8());
    for (at_us, text, picture) in [
        (0, "csl_version 1.6", None),
        (0, "crtc_select 0", None),
        (0, "reset", None),
        (0, "disk_insert A 'gallery.dsk'", None),
        (0, "wait 3000000", None),
        (3_000_000, "key_output 'RUN\"GALLERY'", None),
        (4_840_000, "wait_vsyncoffon", None),
        (4_853_000, "wait 15000000", None),
        (19_853_000, "screenshot 'gallery'", picture),
        (19_853_000, "snapshot 'gallery'", None),
    ] {
        log.entries().push(bemu_commands::csl_runner::CslLogEntry {
            at_us,
            text: text.into(),
            picture: picture.map(|picture| ("gallery.png".into(), std::sync::Arc::new(picture))),
        });
    }
    let target = Scripted(Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default()), log);
    let window: &mut dyn std::any::Any = gui.windows.get(ViewKey::of(View::CslLog));
    window.downcast_mut::<super::csl_log::CslLogWindow>().expect("the log").select(&target.1, 8);
    shoot(&mut gui, View::CslLog, "csl-log", &target);
    // the script, a line of it being typed
    #[cfg(feature = "assembler")]
    {
        let script = "; the gallery, from its disc\ncsl_version 1.6\ncrtc_select 0\nreset\ndisk_insert A 'gallery.dsk'\nwait 3000000\n\nkey_output 'RUN\"GALLERY\\(RET)'\nwait_vsyncoffon\nwait 15000000 ; the pictures are unpacked\nscreenshot vsync 440px\n";
        gui.handle(&HostRequest::OpenSource { view: View::Script, line: None, file: folder.join("gallery.csl"), text: script.into() });
        gui.windows.get(ViewKey::of(View::Script)).source().expect("a source").propose();
        shoot(&mut gui, View::Script, "csl-script", &target);
    }

    // the cards that have a window of their own
    #[cfg(feature = "ext-multiface")]
    {
        let mut mb = Motherboard::default();
        use bemu_ext_multiface::StopCard;
        mb.plug_expansion(Box::new(bemu_ext_multiface::multiface::Multiface2::with_bundled_rom()));
        mb.plug_expansion(Box::new(bemu_ext_multiface::mirage::MirageImager::with_bundled_rom()));
        let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
        shoot(&mut gui, View::Multiface, "multiface", &target);
        shoot(&mut gui, View::MirageImager, "imager", &target);
    }
    #[cfg(any(feature = "ext-c4cpc", feature = "ext-picogx"))]
    {
        let card = std::path::PathBuf::from("card");
        // one page of 16K
        let mut cartridge = b"RIFF\x0c\x40\0\0AMS!cb00\0\x40\0\0".to_vec();
        cartridge.resize(cartridge.len() + 0x4000, 0);
        for (file, folder) in [("Burnin' Rubber.cpr", "Games"), ("Switchblade.cpr", "Games"), ("CRTC3 demo.cpr", "Demos"),
            ("Burnin' Rubber.cpr", "_C4CPC/0"), ("CRTC3 demo.cpr", "_C4CPC/1"), ("Menu.cpr", "_C4CPC/F")] {
            std::fs::create_dir_all(card.join(folder)).unwrap();
            std::fs::write(card.join(folder).join(file), &cartridge).unwrap();
        }
        let plus = || MotherboardBuilder::default().set_model(CpcModel::Cpc6128Plus).build();
        #[cfg(feature = "ext-c4cpc")]
        {
            let mut mb = plus();
            mb.plug_cartridge_device(Box::new(bemu_ext_c4cpc::c4cpc::C4Cpc::open(&card).unwrap())).unwrap();
            let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
            shoot(&mut gui, View::C4Cpc, "c4cpc", &target);
        }
        #[cfg(feature = "ext-picogx")]
        {
            let mut mb = plus();
            mb.plug_cartridge_device(Box::new(bemu_ext_picogx::picogx::PicoGx::open(&card).unwrap())).unwrap();
            let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
            shoot(&mut gui, View::PicoGx, "picogx", &target);
        }
    }

    // the palette, a word typed
    if wanted.as_ref().is_none_or(|wanted| wanted.contains("palette")) {
        let mut own = Gui::new();
        own.was_paused = true;
        own.palette = Some(super::palette::Palette::searching("tape"));
        let target = Target(Motherboard::default(), bemu_commands::commands::debugger(), HostSettings::default());
        dump_window(&dir, "palette", &mut own, None, &target, [700.0, 560.0], std::time::Duration::ZERO);
    }
}

/// The C4CPC's window, with the card `BEMU_C4CPC_CARD` (a folder with `_C4CPC/0` to `F`).
#[cfg(feature = "ext-c4cpc")]
#[test]
#[ignore]
fn c4cpc_dump() {
    let (Ok(dir), Ok(card)) = (std::env::var("BEMU_UI_DUMP"), std::env::var("BEMU_C4CPC_CARD")) else {
        return;
    };
    let mut mb = Motherboard::default();
    mb.change_model("6128plus".parse().unwrap());
    let c4cpc = bemu_ext_c4cpc::c4cpc::C4Cpc::open(std::path::Path::new(&card)).unwrap();
    mb.plug_cartridge_device(Box::new(c4cpc)).unwrap();
    let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
    dump(dir.as_ref(), "c4cpc", &mut Gui::new(), View::C4Cpc, &target, [400.0, 460.0]);
}

/// The PicoGX's window, with the card `BEMU_PICOGX_CARD` (a folder).
#[cfg(feature = "ext-picogx")]
#[test]
#[ignore = "writes files: BEMU_UI_DUMP and BEMU_PICOGX_CARD"]
fn picogx_dump() {
    let (Ok(dir), Ok(card)) = (std::env::var("BEMU_UI_DUMP"), std::env::var("BEMU_PICOGX_CARD")) else {
        return;
    };
    let mut mb = Motherboard::default();
    mb.change_model("6128plus".parse().unwrap());
    let picogx = bemu_ext_picogx::picogx::PicoGx::open(std::path::Path::new(&card)).unwrap();
    mb.plug_cartridge_device(Box::new(picogx)).unwrap();
    let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
    dump(dir.as_ref(), "picogx", &mut Gui::new(), View::PicoGx, &target, [400.0, 460.0]);
}

/// The Gotek's window, with the key `BEMU_GOTEK_KEY` (a folder).
#[cfg(feature = "ext-gotek")]
#[test]
#[ignore = "writes files: BEMU_UI_DUMP and BEMU_GOTEK_KEY"]
fn gotek_dump() {
    let (Ok(dir), Ok(key)) = (std::env::var("BEMU_UI_DUMP"), std::env::var("BEMU_GOTEK_KEY")) else {
        return;
    };
    let mut mb = Motherboard::default();
    let drive = bemu_chips::fdc::FdcDrive::A;
    bemu_ext_gotek::gotek::plug(mb.fdc_mut(), drive, std::path::Path::new(&key)).unwrap();
    let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
    dump(dir.as_ref(), "gotek", &mut Gui::new(), View::GotekA, &target, [400.0, 480.0]);
}

/// The X-MEM's window, with the flash `BEMU_XMEM` (a file).
#[cfg(feature = "ext-xmem")]
#[test]
#[ignore = "writes files: BEMU_UI_DUMP and BEMU_XMEM"]
fn xmem_dump() {
    let (Ok(dir), Ok(flash)) = (std::env::var("BEMU_UI_DUMP"), std::env::var("BEMU_XMEM")) else {
        return;
    };
    let mut mb = Motherboard::default();
    let xmem = bemu_ext_xmem::xmem::XMem::new(Some(flash.into()), Default::default()).unwrap();
    mb.plug_expansion(Box::new(xmem));
    let target = Target(mb, bemu_commands::commands::debugger(), HostSettings::default());
    dump(dir.as_ref(), "xmem", &mut Gui::new(), View::XMem, &target, [400.0, 460.0]);
}

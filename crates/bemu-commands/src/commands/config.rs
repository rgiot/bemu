//! File > Machine > Load / Save configuration: the machine (and the display) as JSON, applied
//! through the commands, so a configuration loaded changes the running machine as the menus do.

use serde_json::{json, Value};

use super::execute::slot_holds;
use super::{
    state, Arg, ArgKind, Command, CommandError, CommandTarget, ConfigGroup, Outcome, Scope, Shortcuts,
    CONFIG_GROUPS, CONFIG_TOGGLES, CONFIG_TOGGLES_ON, CONFIG_VALUES,
};

/// What a configuration is of: the machine (kept with the session, as its media are), the
/// host's preferences (kept whatever the start), or a file of File > Machine (the machine and
/// the preferences of the display and the keyboard: not the host's own, as the sound's).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    All,
    Preferences,
    Machine,
}

impl Part {
    /// Whether a key of `scope` is of this part.
    fn holds(self, scope: Scope) -> bool {
        match self {
            Part::All => scope != Scope::Host,
            Part::Preferences => scope != Scope::Machine,
            Part::Machine => scope == Scope::Machine,
        }
    }
}

/// The configuration of `target`, as JSON.
pub fn save(target: &mut dyn CommandTarget) -> String {
    serde_json::to_string_pretty(&save_part(target, Part::All)).unwrap()
}

/// The `part` of the configuration of `target`.
pub fn save_part(target: &mut dyn CommandTarget, part: Part) -> Value {
    let mut config = serde_json::Map::new();
    for group in CONFIG_GROUPS.iter().filter(|group| part.holds(group.scope)) {
        if let Some(id) = group.items.iter().find(|id| state(id, target).checked) {
            config.insert(group.key.to_owned(), json!(id));
        }
    }
    for value in CONFIG_VALUES.iter().filter(|value| part.holds(value.scope)) {
        if let Some(current) = current_value(target, value.id) {
            config.insert(value.key.to_owned(), current);
        }
    }
    for toggle in CONFIG_TOGGLES.iter().filter(|toggle| part.holds(toggle.scope)) {
        config.insert(toggle.key.to_owned(), json!(state(toggle.id, target).checked));
    }
    if part.holds(Scope::Machine) {
        let devices = save_devices(target);
        if !devices.is_empty() {
            config.insert(DEVICES.to_owned(), Value::Object(devices));
        }
    }
    // no configuration file has the host's own
    if part == Part::Preferences {
        if let Some(settings) = target.settings() {
            config.insert(SHORTCUTS.to_owned(), settings.shortcuts.save());
            if let Some(delays) = settings.typing {
                config.insert(TYPING.to_owned(), json!(delays.to_string()));
            }
            if !settings.chosen_keys.is_empty() {
                let keys: Vec<String> = settings.chosen_keys.iter().map(super::key_choice).collect();
                config.insert(KEYS.to_owned(), json!(keys));
            }
        }
    }
    Value::Object(config)
}

/// The key of the shortcuts changed, in the preferences.
const SHORTCUTS: &str = "shortcuts";

/// The key of the CPC keys chosen for the host's, in the preferences.
const KEYS: &str = "chosenKeys";

/// The key of the typing speed set (as `autotype-delays` takes it), in the preferences.
const TYPING: &str = "typingDelays";

/// The key of the cards' files in the machine's part.
const DEVICES: &str = "devices";

const PRINTER_CHARSET: &str = "printer-charset-";

/// The drives as `devices.gotek` names them, and the commands of their Goteks' USB keys.
const GOTEKS: [(&str, &str, &str); 2] = [
    ("driveA", "drive-a-gotek-key", "drive-a-gotek-key-remove"),
    ("driveB", "drive-b-gotek-key", "drive-b-gotek-key-remove"),
];

/// What the cards that need a file are plugged with, and the upper ROMs fitted by name: the
/// files' paths, the jumpers. A card that is not plugged is left out.
fn save_devices(target: &dyn CommandTarget) -> serde_json::Map<String, Value> {
    let mut devices = serde_json::Map::new();
    let Some(files) = target.settings().map(|s| s.devices.clone()) else {
        return devices;
    };
    let host_files = target.has_file_system();
    let plugged = |id: &str| state(id, target).checked;
    let path = |path: &std::path::Path| path.display().to_string();
    // a slot is kept while it holds the ROM noted for it (another model, a card, a snapshot
    // may have changed it since); in a page, the embedded ones only
    let roms: serde_json::Map<String, Value> = files
        .roms
        .iter()
        .filter(|(_, name)| host_files || name.starts_with("inner://"))
        .filter(|(slot, name)| slot_holds(target.motherboard(), **slot, name))
        .map(|(slot, name)| (slot.to_string(), json!(name)))
        .collect();
    if !roms.is_empty() {
        devices.insert("roms".to_owned(), Value::Object(roms));
    }
    if let Some((opl3, s2p)) = files.willy_bases() {
        let defaults = super::DeviceFiles::default().willy_bases();
        let mut willy = serde_json::Map::new();
        if Some(opl3) != defaults.map(|(opl3, _)| opl3) {
            willy.insert("opl3Base".to_owned(), json!(format!("&{opl3:04X}")));
        }
        if Some(s2p) != defaults.map(|(_, s2p)| s2p) {
            willy.insert("s2pBase".to_owned(), json!(format!("&{s2p:04X}")));
        }
        if let (true, true, Some(soundfont)) =
            (host_files, plugged("willy-s2p-toggle"), files.willy_soundfont())
        {
            willy.insert("s2pSoundfont".to_owned(), json!(soundfont));
        }
        if !willy.is_empty() {
            devices.insert("willy".to_owned(), Value::Object(willy));
        }
    }
    // the files of a page are uploads: nothing a next visit finds again
    if !host_files {
        return devices;
    }
    if let (true, Some(usb)) = (plugged("expansion-albireo-toggle"), &files.albireo) {
        devices.insert("albireo".to_owned(), json!(path(usb)));
    }
    if let (true, Some(sd)) = (plugged("expansion-m4-toggle"), &files.m4_sd) {
        devices.insert(
            "m4".to_owned(),
            json!({
                "folder": path(sd), "rom": files.m4_rom, "slot": files.m4_slot,
                "wifi": files.m4_wifi,
            }),
        );
    }
    if let (true, Some(nvram)) = (plugged("expansion-nova-toggle"), &files.nova) {
        devices.insert("nova".to_owned(), json!(path(nvram)));
    }
    if let (true, Some(prefix)) = (plugged("expansion-dmp2000-toggle"), &files.dmp2000_prefix) {
        let charset = super::COMMANDS
            .iter()
            .filter_map(|spec| spec.id.strip_prefix(PRINTER_CHARSET).map(|name| (spec.id, name)))
            .find(|(id, _)| plugged(id))
            .map(|(_, name)| name);
        devices.insert(
            "dmp2000".to_owned(),
            json!({
                "prefix": prefix, "charset": charset,
                "realtime": plugged("printer-realtime-toggle"),
            }),
        );
    }
    if let (true, Some((romset, _))) = (plugged("expansion-dandanator-toggle"), &files.dandanator) {
        devices.insert(
            "dandanator".to_owned(),
            json!({ "romset": romset, "writable": files.dandanator_writable }),
        );
    }
    if let (true, Some((rom, _))) = (plugged("expansion-hackit-toggle"), &files.hackit) {
        devices.insert("hackit".to_owned(), json!({ "rom": rom, "on": plugged("hackit-switch-toggle") }));
    }
    if let (true, Some(card)) = (plugged("expansion-c4cpc-toggle"), &files.c4cpc) {
        devices.insert(
            "c4cpc".to_owned(),
            json!({ "folder": path(card), "switches": files.c4cpc_switches }),
        );
    }
    if let (true, Some(card)) = (plugged("expansion-picogx-toggle"), &files.picogx) {
        devices.insert("picogx".to_owned(), json!(path(card)));
    }
    if let (true, Some(flash)) = (plugged("expansion-xmem-toggle"), &files.xmem) {
        devices.insert(
            "xmem".to_owned(),
            json!({
                "flash": path(flash),
                "boot": plugged("xmem-boot-toggle"),
                "free": plugged("xmem-free-toggle"),
                "hidden": plugged("xmem-hidden-toggle"),
            }),
        );
    }
    if let (true, Some(disc)) = (plugged("expansion-xmass-toggle"), &files.xmass) {
        devices.insert("xmass".to_owned(), json!(path(disc)));
    }
    let keys: serde_json::Map<String, Value> = GOTEKS
        .iter()
        .zip(&files.gotek)
        .filter(|((_, _, remove), _)| state(remove, target).enabled)
        .filter_map(|((drive, ..), key)| Some(((*drive).to_owned(), json!(path(key.as_ref()?)))))
        .collect();
    if !keys.is_empty() {
        devices.insert("gotek".to_owned(), Value::Object(keys));
    }
    for card in &STOP_CARDS {
        if let (true, Some((rom, _))) = (plugged(card.toggle), (card.rom_ref)(&files)) {
            devices.insert(card.key.to_owned(), json!(rom));
        }
    }
    if let (true, Some(cartridge)) = (plugged("expansion-play2cpc-toggle"), &files.play2cpc) {
        devices.insert("play2cpcCartridge".to_owned(), json!(cartridge));
    }
    if !plugged("booster-none") {
        let mut booster = serde_json::Map::new();
        if let Some(uart) = &files.booster_uart {
            booster.insert("uart".to_owned(), json!(uart));
        }
        for (key, file) in [
            ("eeprom", &files.booster_eeprom),
            ("flash", &files.booster_flash),
            ("adc", &files.booster_adc),
        ] {
            if let Some(file) = file {
                booster.insert(key.to_owned(), json!(path(file)));
            }
        }
        if !booster.is_empty() {
            devices.insert("booster".to_owned(), Value::Object(booster));
        }
    }
    devices
}

/// The jumpers and the files of the cards that `devices` names, before the cards are plugged
/// by their radio items and switches (which plug them with what the settings say): the
/// Booster's link and files, Willy's bases, the M4's ROM, slot and WiFi, the Dandanator
/// writable or not, the C4CPC's switches. Left out: as by default.
fn load_device_settings(target: &mut dyn CommandTarget, devices: &Value, notes: &mut Vec<String>) {
    let Some(now) = target.settings().map(|s| s.devices.clone()) else {
        return;
    };
    let defaults = super::DeviceFiles::default();
    let text = |value: &Value| value.as_str().map(str::to_owned);
    let file = |value: &Value| value.as_str().map(std::path::PathBuf::from);
    let (m4, booster) = (&devices["m4"], &devices["booster"]);
    let wanted = super::DeviceFiles {
        m4_rom: text(&m4["rom"]),
        m4_slot: m4["slot"].as_u64().and_then(|slot| u8::try_from(slot).ok()).unwrap_or(defaults.m4_slot),
        m4_wifi: m4["wifi"].as_bool().unwrap_or(defaults.m4_wifi),
        dandanator_writable: devices["dandanator"]["writable"].as_bool().unwrap_or(false),
        c4cpc_switches: devices["c4cpc"]["switches"].as_u64().and_then(|slot| u8::try_from(slot).ok()),
        booster_uart: text(&booster["uart"]),
        booster_eeprom: file(&booster["eeprom"]),
        booster_flash: file(&booster["flash"]),
        booster_adc: file(&booster["adc"]),
        ..now.clone()
    };
    if let Some(settings) = target.settings_mut() {
        settings.devices = wanted;
    }
    // Willy's jumpers through their commands: the card plugged moves with them
    let bases = [("willy-opl3-set-address", "opl3Base"), ("willy-s2p-set-address", "s2pBase")];
    for (at, (id, key)) in bases.into_iter().enumerate() {
        let base = |files: &super::DeviceFiles| {
            files.willy_bases().map(|(opl3, s2p)| if at == 0 { opl3 } else { s2p })
        };
        let (Some(current), Some(default)) = (base(&now), base(&defaults)) else {
            continue;
        };
        let wanted = devices["willy"][key].as_str().map_or(format!("&{default:04X}"), str::to_owned);
        if wanted != format!("&{current:04X}") {
            run(target, id, Some(Arg::Text(wanted)), key, notes);
        }
    }
}

type Rom = Option<(String, std::sync::Arc<[u8]>)>;

/// A card with a stop button, and a ROM of its own maybe: its commands, its key in the configuration, its
/// place in the files.
struct StopCard {
    toggle: &'static str,
    select: &'static str,
    key: &'static str,
    rom_ref: fn(&super::DeviceFiles) -> &Rom,
    rom_mut: fn(&mut super::DeviceFiles) -> &mut Rom,
}

const STOP_CARDS: [StopCard; 2] = [
    StopCard {
        toggle: "expansion-multiface-toggle",
        select: "multiface-select-rom",
        key: "multifaceRom",
        rom_ref: |files| &files.multiface,
        rom_mut: |files| &mut files.multiface,
    },
    StopCard {
        toggle: "expansion-imager-toggle",
        select: "imager-select-rom",
        key: "imagerRom",
        rom_ref: |files| &files.mirage_imager,
        rom_mut: |files| &mut files.mirage_imager,
    },
];

/// Run the command `id` for the configuration: what it refuses is a note about `what`.
fn run(
    target: &mut dyn CommandTarget,
    id: &str,
    arg: Option<Arg>,
    what: &str,
    notes: &mut Vec<String>,
) {
    let command = match arg {
        Some(arg) => Command::with_arg(id, arg),
        None => Command::new(id),
    };
    match command.and_then(|command| command.execute(target)) {
        Ok(_) | Err(CommandError::Unsupported) => {}
        Err(error) => notes.push(format!("{what}: {error}")),
    }
}

/// Plug the cards `devices` names with their files and fit its ROMs, through their commands;
/// unplug the cards with a file that it leaves out. A file that is gone is a note, and its card
/// is left out.
fn load_devices(target: &mut dyn CommandTarget, devices: &Value, notes: &mut Vec<String>) {
    let plugged = |target: &dyn CommandTarget, id: &str| state(id, target).checked;
    // a file of the host that is still there
    let found = |file: &str, notes: &mut Vec<String>| {
        let found = std::path::Path::new(file).exists();
        if !found {
            notes.push(format!("{file}: not found"));
        }
        found
    };
    // the ROMs first: the M4 is plugged beside UniDOS where UniDOS starts it
    let wanted: std::collections::BTreeMap<u8, &str> = devices["roms"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(slot, name)| Some((slot.parse().ok()?, name.as_str()?)))
        .collect();
    let noted = target.settings().map(|s| s.devices.roms.clone()).unwrap_or_default();
    let mut amsdos_gone = false;
    for (slot, name) in noted {
        if wanted.get(&slot) != Some(&name.as_str()) && slot_holds(target.motherboard(), slot, &name) {
            run(target, "rom-remove", Some(Arg::Number(slot.into())), "roms", notes);
            amsdos_gone |= slot == 7 && !wanted.contains_key(&7);
        }
    }
    if amsdos_gone {
        // slot 7 was another DOS: AMSDOS again (when the machine has a disc interface)
        let mb = target.motherboard_mut();
        let fitted = mb.has_disc_interface();
        mb.set_disc_interface(fitted);
    }
    for (slot, name) in wanted {
        if slot_holds(target.motherboard(), slot, name) {
            continue;
        }
        if name.starts_with("inner://") || found(name, notes) {
            run(target, "rom-load", Some(Arg::Text(format!("{slot}={name}"))), name, notes);
        }
    }
    // the files of a page are uploads: its cards stay as they are
    if !target.has_file_system() {
        return;
    }
    let file = |key: &str| devices[key].as_str().filter(|file| !file.is_empty());
    let (albireo, m4, nova) = (file("albireo"), devices["m4"]["folder"].as_str(), file("nova"));
    let printer = devices["dmp2000"]["prefix"].as_str();
    let romset = devices["dandanator"]["romset"].as_str();
    let hackit = devices["hackit"]["rom"].as_str();
    let (c4cpc, picogx) = (devices["c4cpc"]["folder"].as_str(), file("picogx"));
    let (xmem, xmass) = (devices["xmem"]["flash"].as_str(), file("xmass"));
    let soundfont = devices["willy"]["s2pSoundfont"].as_str();
    let printer_now = target.settings().and_then(|s| s.devices.dmp2000_prefix.clone());
    // what is left out is unplugged first: the M4 and the Albireo decode the same ports
    let unplugged = [
        ("expansion-albireo-toggle", "expansion-albireo-toggle", albireo.is_none()),
        ("expansion-m4-toggle", "m4-eject", m4.is_none()),
        ("expansion-nova-toggle", "expansion-nova-toggle", nova.is_none()),
        // another prefix: the printer is plugged again with it
        ("expansion-dmp2000-toggle", "expansion-dmp2000-toggle", printer != printer_now.as_deref()),
        ("expansion-dandanator-toggle", "dandanator-eject", romset.is_none()),
        ("expansion-hackit-toggle", "expansion-hackit-toggle", hackit.is_none()),
        ("expansion-c4cpc-toggle", "c4cpc-remove", c4cpc.is_none()),
        ("expansion-picogx-toggle", "picogx-remove", picogx.is_none()),
        ("expansion-xmem-toggle", "expansion-xmem-toggle", xmem.is_none()),
        ("expansion-xmass-toggle", "expansion-xmass-toggle", xmass.is_none()),
        ("willy-s2p-toggle", "willy-s2p-toggle", soundfont.is_none()),
    ];
    // (the board stays for its mouse)
    let mouse = plugged(target, "albireo-mouse-toggle");
    // (a card takes out with it the RAM it brought, but that is the file's by now)
    let ram = target.motherboard().total_ram_kb();
    for (card, unplug, left_out) in unplugged {
        let unplug = if mouse && unplug == "expansion-albireo-toggle" { "albireo-eject" } else { unplug };
        if left_out && plugged(target, card) {
            run(target, unplug, None, card, notes);
        }
    }
    let mb = target.motherboard_mut();
    if mb.total_ram_kb() != ram {
        if let Err(error) = mb.set_total_ram_kb(Some(ram)) {
            notes.push(error);
        }
    }
    if let Some(usb) = albireo.filter(|usb| found(usb, notes)) {
        run(target, "albireo-select-path", Some(Arg::Path(usb.into())), usb, notes);
    }
    if let Some(sd) = m4.filter(|sd| found(sd, notes)) {
        run(target, "m4-select-folder", Some(Arg::Path(sd.into())), sd, notes);
    }
    if let Some(nvram) = nova {
        run(target, "nova-select-file", Some(Arg::Path(nvram.into())), nvram, notes);
    }
    if let Some(prefix) = printer {
        let (what, card) = ("dmp2000", "expansion-dmp2000-toggle");
        if !plugged(target, card) {
            run(target, card, Some(Arg::Text(prefix.to_owned())), what, notes);
        }
        // only one of the printer's character sets: a configuration runs no other command
        let charset = devices["dmp2000"]["charset"].as_str().unwrap_or("usa");
        let charset = format!("{PRINTER_CHARSET}{charset}");
        if super::COMMANDS.iter().any(|spec| spec.id == charset) && !plugged(target, &charset) {
            run(target, &charset, None, what, notes);
        }
        let realtime = devices["dmp2000"]["realtime"].as_bool().unwrap_or(false);
        if plugged(target, "printer-realtime-toggle") != realtime {
            run(target, "printer-realtime-toggle", None, what, notes);
        }
    }
    if let Some(romset) = romset.filter(|romset| found(romset, notes)) {
        run(target, "dandanator-select-romset", Some(Arg::Path(romset.into())), romset, notes);
    }
    if let Some(rom) = hackit.filter(|rom| found(rom, notes)) {
        run(target, "hackit-select-rom", Some(Arg::Path(rom.into())), rom, notes);
        let on = devices["hackit"]["on"].as_bool().unwrap_or(false);
        if plugged(target, "expansion-hackit-toggle") && plugged(target, "hackit-switch-toggle") != on {
            run(target, "hackit-switch-toggle", None, rom, notes);
        }
    }
    for (id, card) in [("c4cpc-select-folder", c4cpc), ("picogx-select-folder", picogx)] {
        if let Some(card) = card.filter(|card| found(card, notes)) {
            run(target, id, Some(Arg::Path(card.into())), card, notes);
        }
    }
    if let Some(flash) = xmem {
        if let Some(settings) = target.settings_mut() {
            let on = |switch: &str| devices["xmem"][switch].as_bool().unwrap_or(false);
            let files = &mut settings.devices;
            (files.xmem_boot, files.xmem_free, files.xmem_hidden) = (on("boot"), on("free"), on("hidden"));
        }
        run(target, "xmem-select-file", Some(Arg::Path(flash.into())), flash, notes);
    }
    if let Some(disc) = xmass {
        run(target, "xmass-select-file", Some(Arg::Path(disc.into())), disc, notes);
    }
    // (both keys out first: the two may have changed places)
    for (drive, _, remove) in GOTEKS {
        if state(remove, target).enabled {
            run(target, remove, None, drive, notes);
        }
    }
    for (drive, select, _) in GOTEKS {
        if let Some(key) = devices["gotek"][drive].as_str().filter(|key| found(key, notes)) {
            run(target, select, Some(Arg::Path(key.into())), key, notes);
        }
    }
    if let Some(soundfont) = soundfont.filter(|soundfont| found(soundfont, notes)) {
        let arg = Some(Arg::Path(soundfont.into()));
        run(target, "willy-s2p-select-soundfont", arg, soundfont, notes);
    }
    // the Play2CPC is plugged by its switch: its cartridge
    if plugged(target, "expansion-play2cpc-toggle") {
        match file("play2cpcCartridge").filter(|cartridge| found(cartridge, notes)) {
            Some(cartridge) => {
                run(target, "play2cpc-select-cartridge", Some(Arg::Path(cartridge.into())), cartridge, notes);
            }
            None if target.settings().is_some_and(|s| s.devices.play2cpc.is_some()) => {
                run(target, "play2cpc-eject", None, "play2cpc-eject", notes);
            }
            None => {}
        }
    }
    // the cards with a stop button are plugged by their switch, with the ROM bemu comes with: their own
    // ROM
    for card in &STOP_CARDS {
        let own = target.settings().is_some_and(|s| (card.rom_ref)(&s.devices).is_some());
        match file(card.key) {
            Some(rom) if plugged(target, card.toggle) => {
                if found(rom, notes) {
                    run(target, card.select, Some(Arg::Path(rom.into())), rom, notes);
                }
            }
            _ if own => {
                if let Some(settings) = target.settings_mut() {
                    *(card.rom_mut)(&mut settings.devices) = None;
                }
                if plugged(target, card.toggle) {
                    run(target, card.toggle, None, card.toggle, notes);
                    run(target, card.toggle, None, card.toggle, notes);
                }
            }
            _ => {}
        }
    }
}

/// Apply the configuration `text` (what it leaves out goes back to the defaults). Only the
/// items of each group are run (a configuration cannot run any other command); a value that is
/// not one of them is reported and left out.
pub fn load(target: &mut dyn CommandTarget, text: &str) -> Result<Vec<String>, CommandError> {
    let config: Value = serde_json::from_str(text)
        .map_err(|e| CommandError::Invalid(format!("configuration: {e}")))?;
    load_part(target, &config, Part::All)
}

/// Apply the `part` of `config`, as [`load`] does: the keys of the other part are left as they
/// are.
pub fn load_part(
    target: &mut dyn CommandTarget,
    config: &Value,
    part: Part,
) -> Result<Vec<String>, CommandError> {
    let mut notes = Vec::new();
    let devices = part.holds(Scope::Machine).then(|| &config[DEVICES]);
    if let Some(devices) = devices {
        load_device_settings(target, devices, &mut notes);
    }
    // in the order of the specification's `Config` column: the platform first, it sets the CRTC
    // of a CPC+ and the language back
    for ConfigGroup { key, items, default, .. } in
        CONFIG_GROUPS.iter().filter(|group| part.holds(group.scope))
    {
        let id = match config.get(*key).and_then(Value::as_str) {
            Some(id) if items.contains(&id) => id,
            Some(other) => {
                notes.push(format!("{key}: {other} is not one of its values"));
                default
            }
            None => default,
        };
        let state = state(id, target);
        if !state.enabled || state.checked {
            continue;
        }
        match Command::new(id)?.execute(target) {
            Ok(_) | Err(CommandError::Unsupported) => {}
            Err(error) => notes.push(format!("{key}: {error}")),
        }
    }
    for value in CONFIG_VALUES.iter().filter(|value| part.holds(value.scope)) {
        let Some(number) = config.get(value.key).and_then(Value::as_f64) else {
            continue;
        };
        // the input's own range applies: a value out of it is clamped there
        let Some(arg) = (match current_kind(target, value.id) {
            Some(ArgKind::Number { .. }) => Some(Arg::Number(number.round() as i64)),
            Some(ArgKind::Decimal { .. }) => Some(Arg::Text(number.to_string())),
            _ => None,
        }) else {
            continue;
        };
        match Command::with_arg(value.id, arg)?.execute(target) {
            Ok(_) | Err(CommandError::Unsupported) => {}
            Err(error) => notes.push(format!("{}: {error}", value.key)),
        }
    }
    // the switches: left out, as they are by default; flipped when they are not as the file says
    for toggle in CONFIG_TOGGLES.iter().filter(|toggle| part.holds(toggle.scope)) {
        let wanted = config
            .get(toggle.key)
            .and_then(Value::as_bool)
            .unwrap_or(CONFIG_TOGGLES_ON.contains(&toggle.id));
        let now = state(toggle.id, target);
        if !now.enabled || now.checked == wanted {
            continue;
        }
        match Command::new(toggle.id)?.execute(target) {
            Ok(_) | Err(CommandError::Unsupported) => {}
            Err(error) => notes.push(format!("{}: {error}", toggle.key)),
        }
    }
    if let Some(devices) = devices {
        load_devices(target, devices, &mut notes);
    }
    if part == Part::Preferences {
        let shortcuts = Shortcuts::load(config.get(SHORTCUTS).unwrap_or(&Value::Null), &mut notes);
        if let Some(settings) = target.settings_mut() {
            settings.shortcuts = shortcuts;
            settings.chosen_keys.clear();
        }
        if let Some(delays) = config.get(TYPING).and_then(Value::as_str) {
            match Command::with_arg("autotype-delays", Arg::Text(delays.to_owned()))?.execute(target) {
                Ok(_) | Err(CommandError::Unsupported) => {}
                Err(error) => notes.push(format!("{TYPING}: {error}")),
            }
        }
        for choice in config.get(KEYS).and_then(Value::as_array).into_iter().flatten() {
            let choice = Arg::Text(choice.as_str().unwrap_or_default().to_owned());
            match Command::with_arg("keyboard-key-choose", choice)?.execute(target) {
                Ok(_) | Err(CommandError::Unsupported) => {}
                Err(error) => notes.push(format!("{KEYS}: {error}")),
            }
        }
    }
    Ok(notes)
}

/// The preferences the command line or the page set for this run: the key, its value at the
/// start, the one kept before. An option is for its run: while the run leaves it as it was set,
/// the one kept stays.
pub struct Given(Vec<(String, Value, Value)>);

impl Given {
    /// `keys` as `target` starts, `before` being the preferences kept.
    pub fn new(target: &mut dyn CommandTarget, keys: &[&str], before: &Value) -> Self {
        let now = save_part(target, Part::Preferences);
        Self(keys.iter().map(|key| ((*key).to_owned(), now[*key].clone(), before[*key].clone())).collect())
    }

    /// The preferences of `target` to keep.
    pub fn preferences(&self, target: &mut dyn CommandTarget) -> Value {
        let mut preferences = save_part(target, Part::Preferences);
        for (key, at_start, before) in &self.0 {
            if preferences[key] != *at_start {
                continue;
            }
            match (before, preferences.as_object_mut()) {
                (Value::Null, Some(preferences)) => drop(preferences.remove(key)),
                _ => preferences[key] = before.clone(),
            }
        }
        preferences
    }
}

/// Apply the preferences kept (`saved`), but those whose key is in `given`: the command line or
/// the page set them for this run.
pub fn load_preferences(target: &mut dyn CommandTarget, saved: &Value, given: &[&str]) -> Vec<String> {
    let mut preferences = saved.clone();
    if !preferences.is_object() {
        return Vec::new();
    }
    let now = save_part(target, Part::Preferences);
    for key in given {
        preferences[*key] = now[*key].clone();
    }
    load_part(target, &preferences, Part::Preferences).unwrap_or_else(|e| vec![e.to_string()])
}

/// What the input `id` asks for: run without its argument, it only describes the question, its
/// default being the value now (nothing is changed).
fn current_kind(target: &mut dyn CommandTarget, id: &str) -> Option<ArgKind> {
    match Command::new(id).ok()?.execute(target) {
        Ok(Outcome::NeedsArg(prompt)) => Some(prompt.kind),
        _ => None,
    }
}

/// The value the input `id` has now, as JSON.
fn current_value(target: &mut dyn CommandTarget, id: &str) -> Option<Value> {
    match current_kind(target, id)? {
        ArgKind::Number { default, .. } => Some(json!(default)),
        ArgKind::Decimal { default, .. } => Some(json!(default)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::HostSettings;
    use bemu_core::motherboard::Motherboard;

    struct Target(Motherboard, HostSettings);

    impl CommandTarget for Target {
        fn motherboard(&self) -> &Motherboard {
            &self.0
        }
        fn motherboard_mut(&mut self) -> &mut Motherboard {
            &mut self.0
        }
        fn settings(&self) -> Option<&HostSettings> {
            Some(&self.1)
        }
        fn settings_mut(&mut self) -> Option<&mut HostSettings> {
            Some(&mut self.1)
        }
        fn has_file_system(&self) -> bool {
            false
        }
    }

    fn target() -> Target {
        Target(Motherboard::default(), HostSettings::default())
    }

    #[test]
    fn the_464_speaker_switch_is_saved_and_loaded() {
        let mut target = target();
        load(&mut target, r#"{"platform": "machine-platform-cpc464", "tapeSpeaker": false}"#)
            .unwrap();
        assert!(!target.0.tape_speaker());
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["tapeSpeaker"], false);
        // left out: on, as on the real machine
        load(&mut target, r#"{"platform": "machine-platform-cpc464"}"#).unwrap();
        assert!(target.0.tape_speaker());
    }

    #[test]
    fn the_tape_is_wound_to_a_position() {
        let mut target = target();
        assert!(Command::with_arg("tape-seek", Arg::Text("1".into()))
            .unwrap()
            .execute(&mut target)
            .is_err());
        // a 1 kHz tone of two seconds
        let mut cdt = b"ZXTape!\x1a\x01\x14\x12".to_vec();
        cdt.extend_from_slice(&1750u16.to_le_bytes());
        cdt.extend_from_slice(&4000u16.to_le_bytes());
        let tape = bemu_media::tape::Tape::from_cdt(&cdt).unwrap();
        target.0.insert_tape(Some(tape));
        Command::with_arg("tape-seek", Arg::Text("1.5".into()))
            .unwrap()
            .execute(&mut target)
            .unwrap();
        let deck = target.0.tape_deck().unwrap();
        assert!((deck.position_seconds() - 1.5).abs() < 1e-3 && deck.playing());
        // past the end: there
        Command::with_arg("tape-seek", Arg::Text("10".into()))
            .unwrap()
            .execute(&mut target)
            .unwrap();
        assert!(target.0.tape_deck().unwrap().at_end());
    }

    #[test]
    fn the_values_go_through_their_commands_and_back() {
        let mut target = target();
        let json = load(&mut target, r#"{"brightness": 40, "hHold": -30, "curvature": 2.5}"#);
        assert_eq!(json.unwrap(), Vec::<String>::new());
        assert_eq!(target.1.brightness, 40);
        assert_eq!(target.1.hhold, -30);
        assert_eq!(target.1.curvature, 2.5);
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["brightness"], 40);
        assert_eq!(saved["hHold"], -30);
        assert_eq!(saved["curvature"], 2.5);
    }

    #[test]
    fn a_value_out_of_range_is_clamped_by_its_command() {
        let mut target = target();
        load(&mut target, r#"{"brightness": 900, "vHold": -900, "curvature": 99}"#).unwrap();
        assert_eq!(target.1.brightness, 100);
        assert_eq!(target.1.vhold, -100);
        assert_eq!(target.1.curvature, 4.0);
    }

    #[test]
    fn the_zoom_switches_are_saved_and_loaded() {
        let mut target = target();
        load(&mut target, r#"{"maximalIntegerSize": true}"#).unwrap();
        assert!(target.1.native_zoom && !target.1.free_zoom);
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["maximalIntegerSize"], true);
        assert_eq!(saved["maximalSize"], false);
        // left out: off
        load(&mut target, "{}").unwrap();
        assert!(!target.1.native_zoom);
    }

    #[test]
    fn every_group_and_value_of_the_specification_is_saved() {
        let mut host = Host::new();
        let preferences = save_part(&mut host, Part::Preferences);
        let machine = save_part(&mut host, Part::Machine);
        for value in CONFIG_VALUES {
            let saved = if value.scope == Scope::Machine { &machine } else { &preferences };
            assert!(saved.get(value.key).is_some(), "{} is not saved", value.key);
        }
        for group in CONFIG_GROUPS {
            assert!(group.items.contains(&group.default), "{}", group.key);
        }
    }

    /// Video > Skip frames when too slow: a switch of the configuration, off by default (a video
    /// recording wants every picture). The window and a page apply it.
    #[test]
    fn the_frame_skip_switch_is_saved_and_off_by_default() {
        let mut target = target();
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["frameSkip"], false);
        Command::new("video-frame-skip-toggle").unwrap().execute(&mut target).unwrap();
        assert!(target.1.frame_skip);
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["frameSkip"], true);
        assert!(state("video-frame-skip-toggle", &target).enabled);
    }

    /// Video > Encode while recording: a switch of the configuration, off by default (the video
    /// encoded once the recording ends).
    #[test]
    fn the_live_recording_switch_is_saved_and_off_by_default() {
        let mut target = target();
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["recordLive"], false);
        Command::new("video-record-live-toggle").unwrap().execute(&mut target).unwrap();
        assert!(target.1.record_live);
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["recordLive"], true);
        assert!(state("video-record-live-toggle", &target).checked);
    }

    /// A host with a debugger, as the window is.
    struct Host {
        motherboard: Motherboard,
        settings: HostSettings,
        debugger: crate::debugger::DebugServer,
    }

    impl Host {
        fn new() -> Self {
            Self {
                motherboard: Motherboard::default(),
                settings: HostSettings::default(),
                debugger: crate::commands::debugger(),
            }
        }
    }

    impl CommandTarget for Host {
        fn motherboard(&self) -> &Motherboard {
            &self.motherboard
        }
        fn motherboard_mut(&mut self) -> &mut Motherboard {
            &mut self.motherboard
        }
        fn debugger(&self) -> Option<&crate::debugger::DebugServer> {
            Some(&self.debugger)
        }
        fn debugger_mut(&mut self) -> Option<&mut crate::debugger::DebugServer> {
            Some(&mut self.debugger)
        }
        fn debugger_and_motherboard(
            &mut self,
        ) -> Option<(&mut crate::debugger::DebugServer, &mut Motherboard)> {
            Some((&mut self.debugger, &mut self.motherboard))
        }
        fn settings(&self) -> Option<&HostSettings> {
            Some(&self.settings)
        }
        fn settings_mut(&mut self) -> Option<&mut HostSettings> {
            Some(&mut self.settings)
        }
        fn has_file_system(&self) -> bool {
            true
        }
    }

    /// An input's question proposes the value now: that is what a configuration keeps.
    #[test]
    fn the_inputs_kept_propose_their_value() {
        let mut host = Host::new();
        for (id, value) in [("debug-server-set-port", 7001), ("history-set-size", 500), ("ui-zoom-set", 150)] {
            Command::with_arg(id, Arg::Number(value)).unwrap().execute(&mut host).unwrap();
            assert_eq!(current_value(&mut host, id), Some(json!(value)), "{id}");
        }
        assert_eq!(host.settings.debug_port, 7001);
        assert_eq!(host.debugger.history_size(), 500);
        assert_eq!(host.settings.ui_zoom, 1.5);
    }

    /// Machine settings asks the file of a slot: the answer goes in it, and a question left
    /// without an answer does not move the ROM of another command.
    #[test]
    fn a_rom_goes_in_the_slot_asked() {
        let mut host = Host::new();
        let run = |host: &mut Host, arg: Arg| Command::with_arg("rom-load", arg).unwrap().execute(host).unwrap();
        let rom = |name: &str| Arg::Bytes { name: name.to_owned(), data: vec![1; 0x4000] };
        let asked = run(&mut host, Arg::Text("5=".into()));
        assert!(matches!(asked, crate::commands::Outcome::NeedsArg(_)));
        run(&mut host, rom("tool.rom"));
        assert_eq!(host.motherboard.upper_rom(5).map(|rom| rom[0]), Some(1));

        run(&mut host, Arg::Text("6=".into()));
        run(&mut host, rom("9=tool.rom"));
        assert_eq!(host.motherboard.upper_rom(9).map(|rom| rom[0]), Some(1));
        assert!(host.motherboard.upper_rom(6).is_none());

        run(&mut host, Arg::Text("3=inner://amsdos".into()));
        assert!(host.motherboard.upper_rom(3).is_some());
        assert_eq!(host.settings.devices.roms.get(&3).map(String::as_str), Some("inner://amsdos"));
    }

    /// Both parts of `host`, loaded in a new host: its notes and it.
    fn round_trip(host: &mut Host) -> (Vec<String>, Host) {
        let preferences = save_part(host, Part::Preferences);
        let machine = save_part(host, Part::Machine);
        let mut fresh = Host::new();
        let mut notes = load_part(&mut fresh, &preferences, Part::Preferences).unwrap();
        notes.extend(load_part(&mut fresh, &machine, Part::Machine).unwrap());
        assert_eq!(save_part(&mut fresh, Part::Preferences), preferences);
        assert_eq!(save_part(&mut fresh, Part::Machine), machine);
        (notes, fresh)
    }

    /// Some of each kind, by name: what the new host is like, not only what it saves.
    #[test]
    fn the_choices_of_a_session_come_back() {
        let dir = std::env::temp_dir().join(format!("bemu-config-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let rom = dir.join("some.rom");
        std::fs::write(&rom, [0x5a; 0x4000]).unwrap();
        let prefix = dir.join("printout").display().to_string();
        let mut host = Host::new();
        for id in [
            "machine-platform-cpc464",
            "machine-crtc-1",
            "speed-200",
            "keyboard-mapping-positional",
            "keyboard-host-layout-azerty",
            "joystick-1-none",
            "joystick-2-simulated",
            "snapshot-version-2",
            "audio-mono",
            "audio-mute-toggle",
            "overlay-toggle",
            "overlay-interrupts-toggle",
            "keys-shown-toggle",
            #[cfg(feature = "keyboard-sounds")]
            "audio-keyboard-toggle",
            #[cfg(feature = "ext-digiblaster")]
            "expansion-amdrum-toggle",
            #[cfg(feature = "ext-speech")]
            "expansion-ssa1-toggle",
            "expansion-multiplay-toggle",
            "multiplay-mouse-b-toggle",
            "ui-menu-toggle",
            "discs-save-automatically-toggle",
            "files-watch-toggle",
            "cpclib-tools-automatically-toggle",
            "joystick-2-autofire-toggle",
            "joystick-gunstick-toggle",
            "expansion-kempston-mouse-toggle",
            #[cfg(feature = "ext-albireo")]
            "albireo-mouse-toggle",
            "breakpoint-bad-vsync-toggle",
            "history-record-toggle",
        ] {
            Command::new(id).unwrap().execute(&mut host).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        for (id, arg) in [
            ("audio-volume-set", Arg::Number(40)),
            ("ui-zoom-set", Arg::Number(150)),
            ("joystick-autofire-set-rate", Arg::Number(5)),
            ("keyboard-key-choose", Arg::Text("Q=Joy0Up".into())),
            ("autotype-delays", Arg::Text("20000 30000".into())),
            ("debug-server-set-port", Arg::Number(7001)),
            ("history-set-size", Arg::Number(500)),
            ("rom-load", Arg::Text(format!("9={}", rom.display()))),
            ("expansion-dmp2000-toggle", Arg::Text(prefix.clone())),
        ] {
            Command::with_arg(id, arg).unwrap().execute(&mut host).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        Command::new("printer-charset-france").unwrap().execute(&mut host).unwrap();
        Command::new("printer-realtime-toggle").unwrap().execute(&mut host).unwrap();
        let (notes, mut fresh) = round_trip(&mut host);
        assert_eq!(notes, Vec::<String>::new());
        let settings = &fresh.settings;
        assert_eq!(fresh.motherboard.model(), bemu_core::motherboard::CpcModel::Cpc464);
        assert_eq!(settings.speed, crate::commands::Speed::Factor(2.0));
        assert_eq!(settings.host_layout, Some(bemu_core::input::HostLayout::Azerty));
        assert_eq!(settings.joystick_1, bemu_input::joystick::JoystickSource::None);
        assert_eq!(settings.joystick_2, bemu_input::joystick::JoystickSource::Simulated);
        assert_eq!((settings.snapshot_version, settings.stereo, settings.muted), (2, false, true));
        assert!(settings.overlay && settings.overlay_interrupts && !settings.menu_visible && settings.save_discs && settings.watch_files);
        assert_eq!((settings.autofire, settings.autofire_frames), ([false, true], 5));
        let chosen = (bemu_core::input::HostKey::Q, bemu_input::keyboard::CpcKey::Joy0Up);
        assert_eq!(settings.chosen_keys, [chosen]);
        assert_eq!(settings.typing.map(|delays| delays.to_string()).as_deref(), Some("20000 30000 20000"));
        assert_eq!((settings.volume, settings.ui_zoom, settings.debug_port), (40, 1.5, 7001));
        assert!(fresh.motherboard.has_joystick_port::<bemu_core::mice::Gunstick>());
        assert!(fresh.motherboard.has_expansion::<bemu_core::mice::KempstonMouse>());
        assert_eq!(state("albireo-mouse-toggle", &fresh).checked, cfg!(feature = "ext-albireo"));
        assert!(fresh.debugger.breaks_on_bad_vsync() && fresh.debugger.records_history());
        assert_eq!(fresh.debugger.history_size(), 500);
        assert_eq!(fresh.motherboard.upper_rom(9).map(|rom| rom[0]), Some(0x5a));
        assert_eq!(settings.devices.dmp2000_prefix, Some(prefix));
        assert!(state("printer-charset-france", &fresh).checked);
        assert!(state("printer-realtime-toggle", &fresh).checked);
        // the defaults again: the printer unplugged, the slot emptied
        load_part(&mut fresh, &json!({}), Part::Machine).unwrap();
        assert!(!state("expansion-dmp2000-toggle", &fresh).checked);
        assert!(fresh.motherboard.upper_rom(9).is_none());
        assert!(fresh.settings.muted, "the preferences are not the machine's");
        // a file gone since: a note, the rest as kept
        let machine = save_part(&mut host, Part::Machine);
        std::fs::remove_file(&rom).unwrap();
        let mut later = Host::new();
        let notes = load_part(&mut later, &machine, Part::Machine).unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(notes[0].contains("some.rom") && notes[0].contains("not found"), "{notes:?}");
        assert!(state("printer-charset-france", &later).checked);
    }

    /// The cards plugged with a file come back with it, through their commands.
    #[cfg(all(
        feature = "ext-m4",
        feature = "ext-nova",
        feature = "ext-booster",
        feature = "ext-multiface",
        feature = "ext-playcity",
        feature = "ext-willy"
    ))]
    #[test]
    fn the_cards_come_back_with_their_files() {
        let dir = std::env::temp_dir().join(format!("bemu-cards-{}", std::process::id()));
        let sd = dir.join("sd");
        std::fs::create_dir_all(&sd).unwrap();
        let mut host = Host::new();
        for (id, arg) in [
            ("m4-select-folder", Arg::Path(sd.clone())),
            ("m4-set-slot", Arg::Number(9)),
            ("nova-select-file", Arg::Path(dir.join("nova.nvram"))),
            ("willy-opl3-set-address", Arg::Text("&FEA4".into())),
        ] {
            Command::with_arg(id, arg).unwrap().execute(&mut host).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        for id in ["booster-mini", "expansion-playcity-toggle", "expansion-multiface-toggle", "expansion-imager-toggle", "willy-opl3-toggle"] {
            Command::new(id).unwrap().execute(&mut host).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        let eeprom = Arg::Path(dir.join("eeprom.bin"));
        Command::with_arg("booster-select-eeprom", eeprom).unwrap().execute(&mut host).unwrap();
        // Hackit, with its ROM and its switch on
        std::fs::write(dir.join("hackit.rom"), [0u8; 0x4000]).unwrap();
        let rom = Arg::Path(dir.join("hackit.rom"));
        Command::with_arg("hackit-select-rom", rom).unwrap().execute(&mut host).unwrap();
        Command::new("hackit-switch-toggle").unwrap().execute(&mut host).unwrap();
        let (notes, mut fresh) = round_trip(&mut host);
        assert_eq!(notes, Vec::<String>::new());
        assert!(state("expansion-hackit-toggle", &fresh).checked && state("hackit-switch-toggle", &fresh).checked);
        for id in [
            "expansion-m4-toggle",
            "expansion-nova-toggle",
            "booster-mini",
            "expansion-playcity-toggle",
            "expansion-multiface-toggle",
            "expansion-imager-toggle",
            "willy-opl3-toggle",
        ] {
            assert!(state(id, &fresh).checked, "{id}");
        }
        let devices = &fresh.settings.devices;
        assert_eq!((devices.m4_sd.as_ref(), devices.m4_slot), (Some(&sd), 9));
        assert_eq!(devices.booster_eeprom, Some(dir.join("eeprom.bin")));
        assert_eq!(devices.willy_bases().map(|(opl3, _)| opl3), Some(0xfea4));
        // the SD card's folder gone: a note, the M4 left out, the others plugged
        let machine = save_part(&mut host, Part::Machine);
        std::fs::remove_dir_all(&sd).unwrap();
        let mut later = Host::new();
        let notes = load_part(&mut later, &machine, Part::Machine).unwrap();
        assert_eq!(notes.len(), 1, "{notes:?}");
        assert!(!state("expansion-m4-toggle", &later).checked);
        assert!(state("expansion-nova-toggle", &later).checked);
        // the defaults: the cards with a file unplugged as the others are
        load_part(&mut fresh, &json!({}), Part::Machine).unwrap();
        for id in ["expansion-m4-toggle", "expansion-nova-toggle", "expansion-playcity-toggle"] {
            assert!(!state(id, &fresh).checked, "{id}");
        }
        assert!(state("booster-none", &fresh).checked);
    }

    /// The cartridges with an SD card come back in the slot, with their folder and switches.
    #[cfg(all(feature = "ext-c4cpc", feature = "ext-picogx"))]
    #[test]
    fn the_cartridges_with_a_card_come_back() {
        let card = std::env::temp_dir().join(format!("bemu-cartridge-cards-{}", std::process::id()));
        for slot in ["0", "3"] {
            let folder = card.join("_C4CPC").join(slot);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("top.bin"), [0x18, 0xfe]).unwrap();
        }
        // (a firmware there: none is downloaded)
        std::fs::write(card.join("firmware.uf2"), b"").unwrap();
        let mut host = Host::new();
        let insert = |host: &mut Host, id| {
            Command::with_arg(id, Arg::Path(card.clone())).unwrap().execute(host).unwrap_or_else(|e| panic!("{id}: {e}"))
        };
        insert(&mut host, "c4cpc-select-folder");
        Command::with_arg("c4cpc-set-switches", Arg::Text("3".into())).unwrap().execute(&mut host).unwrap();
        let (notes, mut fresh) = round_trip(&mut host);
        assert_eq!(notes, Vec::<String>::new());
        let c4cpc = fresh.motherboard().cartridge_device::<bemu_ext_c4cpc::c4cpc::C4Cpc>().unwrap();
        assert_eq!((c4cpc.card(), c4cpc.switches()), (card.as_path(), 3));
        // the other one, in its place
        insert(&mut host, "picogx-select-folder");
        let (notes, picogx) = round_trip(&mut host);
        assert_eq!(notes, Vec::<String>::new());
        assert!(state("expansion-picogx-toggle", &picogx).checked);
        assert!(!state("expansion-c4cpc-toggle", &picogx).checked);
        // the defaults: taken out
        load_part(&mut fresh, &json!({}), Part::Machine).unwrap();
        assert!(!state("expansion-c4cpc-toggle", &fresh).checked);
        std::fs::remove_dir_all(&card).unwrap();
    }

    /// The X-MEM comes back with its flash and its switches, the X-MASS with its disc.
    #[cfg(feature = "ext-xmem")]
    #[test]
    fn the_xmem_and_the_xmass_come_back() {
        use bemu_ext_xmem::{xmass::XMass, xmem::XMem};
        let dir = std::env::temp_dir().join(format!("bemu-xmem-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut host = Host::new();
        let run = |host: &mut Host, id: &str, arg: Option<Arg>| {
            let command = arg.map_or_else(|| Command::new(id), |arg| Command::with_arg(id, arg)).unwrap();
            command.execute(host).unwrap_or_else(|e| panic!("{id}: {e}"))
        };
        run(&mut host, "xmem-select-file", Some(Arg::Path(dir.join("xmem.rom"))));
        assert_eq!(host.motherboard().total_ram_kb(), 576);
        run(&mut host, "xmem-set-rom", Some(Arg::Text("5=inner://amsdos".into())));
        run(&mut host, "xmem-free-toggle", None);
        run(&mut host, "xmass-select-file", Some(Arg::Path(dir.join("disc.img"))));
        let (notes, mut fresh) = round_trip(&mut host);
        assert_eq!(notes, Vec::<String>::new());
        let port = fresh.motherboard().expansion_port().unwrap();
        assert!(port.device::<XMem>().unwrap().switches().writable && port.device::<XMass>().is_some());
        assert!(state("xmem-free-toggle", &fresh).checked && !state("xmem-boot-toggle", &fresh).checked);
        // its flash is in the file once it is out
        run(&mut host, "expansion-xmem-toggle", None);
        assert_eq!(host.motherboard().total_ram_kb(), 128, "the machine's own RAM is back");
        assert_eq!(std::fs::read(dir.join("xmem.rom")).unwrap()[5 * 0x4000], 1);
        load_part(&mut fresh, &json!({}), Part::Machine).unwrap();
        for id in ["expansion-xmem-toggle", "expansion-xmass-toggle"] {
            assert!(!state(id, &fresh).checked, "{id}");
        }
        assert_eq!(fresh.motherboard().total_ram_kb(), 128);
        // a machine with as much RAM and no X-MEM
        let mut machine = Host::new();
        run(&mut machine, "machine-ram-576", None);
        let machine = save_part(&mut machine, Part::Machine);
        run(&mut fresh, "xmem-select-file", Some(Arg::Path(dir.join("xmem.rom"))));
        load_part(&mut fresh, &machine, Part::Machine).unwrap();
        assert!(!state("expansion-xmem-toggle", &fresh).checked);
        assert_eq!(fresh.motherboard().total_ram_kb(), 576);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The Goteks come back in their drives, each with its key.
    #[cfg(feature = "ext-gotek")]
    #[test]
    fn the_goteks_come_back() {
        use bemu_chips::fdc::FdcDrive;
        use bemu_ext_gotek::gotek::Gotek;
        let dir = std::env::temp_dir().join(format!("bemu-gotek-keys-{}", std::process::id()));
        let keys = ["one", "two"].map(|name| dir.join(name));
        for key in &keys {
            std::fs::create_dir_all(key).unwrap();
            std::fs::write(key.join("a.dsk"), bemu_media::disc_image::DiscImage::formatted_data().to_bytes()).unwrap();
        }
        let key_of = |host: &Host, drive| host.motherboard().fdc().device::<Gotek>(drive).map(|g| g.key().to_owned());
        let select = |host: &mut Host, id: &str, key: &std::path::Path| {
            Command::with_arg(id, Arg::Path(key.to_owned())).unwrap().execute(host).unwrap();
        };
        let mut host = Host::new();
        select(&mut host, "drive-a-gotek-key", &keys[0]);
        select(&mut host, "drive-b-gotek-key", &keys[1]);
        let (notes, mut fresh) = round_trip(&mut host);
        assert_eq!(notes, Vec::<String>::new());
        assert_eq!([FdcDrive::A, FdcDrive::B].map(|drive| key_of(&fresh, drive)), keys.clone().map(Some));
        // the keys the other way round
        let saved = save_part(&mut fresh, Part::Machine);
        for id in ["drive-a-gotek-key-remove", "drive-b-gotek-key-remove"] {
            Command::new(id).unwrap().execute(&mut fresh).unwrap();
        }
        select(&mut fresh, "drive-a-gotek-key", &keys[1]);
        select(&mut fresh, "drive-b-gotek-key", &keys[0]);
        assert_eq!(load_part(&mut fresh, &saved, Part::Machine).unwrap(), Vec::<String>::new());
        assert_eq!([FdcDrive::A, FdcDrive::B].map(|drive| key_of(&fresh, drive)), keys.clone().map(Some));
        // a machine whose Gotek has no key
        let mut machine = Host::new();
        Command::new("drive-a-gotek").unwrap().execute(&mut machine).unwrap();
        let machine = save_part(&mut machine, Part::Machine);
        load_part(&mut fresh, &machine, Part::Machine).unwrap();
        assert!(state("drive-a-gotek", &fresh).checked && key_of(&fresh, FdcDrive::A).is_none());
        // the defaults: 3" drives, empty
        load_part(&mut fresh, &json!({}), Part::Machine).unwrap();
        assert!(state("drive-a-original", &fresh).checked && state("drive-b-original", &fresh).checked);
        assert!(!fresh.motherboard().fdc().has_disk(FdcDrive::B));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A configuration file is the machine and the display: it leaves the host's own
    /// preferences as they are (the sound, the interface, the debug server).
    #[test]
    fn a_configuration_file_leaves_the_host_alone() {
        let mut host = Host::new();
        Command::new("audio-mute-toggle").unwrap().execute(&mut host).unwrap();
        Command::new("ui-menu-toggle").unwrap().execute(&mut host).unwrap();
        let saved: Value = serde_json::from_str(&save(&mut host)).unwrap();
        assert!(saved.get("mute").is_none() && saved.get("menuBar").is_none(), "{saved:#}");
        assert!(saved.get("platform").is_some() && saved.get("rendering").is_some());
        load(&mut host, "{}").unwrap();
        assert!(host.settings.muted && !host.settings.menu_visible);
    }

    /// The cards' own radio items and switches kept in `devices`, with the card (they have no
    /// `Config` key of their own: without the card they mean nothing).
    const DEVICE_ITEMS: &[&str] = &[
        "expansion-albireo-toggle",
        "expansion-m4-toggle",
        "m4-wifi-toggle",
        "expansion-nova-toggle",
        "expansion-dmp2000-toggle",
        "printer-charset-usa",
        "printer-charset-france",
        "printer-charset-germany",
        "printer-charset-uk",
        "printer-charset-denmark",
        "printer-charset-sweden",
        "printer-charset-italy",
        "printer-charset-spain",
        "printer-charset-japan",
        "printer-realtime-toggle",
        "expansion-dandanator-toggle",
        "dandanator-writable-toggle",
        "expansion-hackit-toggle",
        "hackit-switch-toggle",
        "expansion-c4cpc-toggle",
        "expansion-picogx-toggle",
        "expansion-xmem-toggle",
        "xmem-boot-toggle",
        "xmem-free-toggle",
        "xmem-hidden-toggle",
        "expansion-xmass-toggle",
        "willy-s2p-toggle",
        "rom-set-orgams",
        "rom-set-unidos",
        "rom-set-symbos",
        "rom-set-rulezcharge",
        "rom-set-hxc",
        "rom-set-futureos",
        "rom-set-impdos",
    ];

    /// The radio items and switches that no session keeps, and why.
    const NOT_KEPT: &[(&str, &str)] = &[
        ("speed-max-toggle", "F10: between two items of Machine > Speed, which `speed` keeps"),
        ("debug-pause-toggle", "where the run is, not a choice"),
        ("video-fullscreen-toggle", "the window's state: a start in fullscreen is asked, not kept"),
        ("snapshot-save-on-exit-toggle", "names the file of this run's end"),
        ("audio-channel-a-toggle", "to listen to a part of a tune: every start plays all of it"),
        ("audio-channel-b-toggle", "as channel A"),
        ("audio-channel-c-toggle", "as channel A"),
        ("audio-extra-toggle", "as channel A"),
    ];

    /// Whether a configuration keeps the command `id` by a `Config` key.
    fn has_key(id: &str) -> bool {
        CONFIG_GROUPS.iter().any(|group| group.items.contains(&id))
            || CONFIG_TOGGLES.iter().any(|toggle| toggle.id == id)
    }

    /// The guard of "every parameter of the menus is kept": a radio item or a switch added to
    /// `doc/menu-ui.csv` has a `Config` key, is kept with its card, or is listed as not kept
    /// with the reason why.
    #[test]
    fn every_choice_of_the_menus_is_kept_or_said_not_to_be() {
        use crate::commands::{Kind, COMMANDS};
        for spec in COMMANDS.iter().filter(|spec| matches!(spec.kind, Kind::Toggle | Kind::Radio)) {
            let listed = DEVICE_ITEMS.contains(&spec.id) || NOT_KEPT.iter().any(|(id, _)| *id == spec.id);
            assert!(
                has_key(spec.id) || listed,
                "{}: no Config in doc/menu-ui.csv (and neither a card's item nor in NOT_KEPT)",
                spec.id
            );
            assert!(!(has_key(spec.id) && listed), "{}: kept, and listed as not", spec.id);
        }
        for (id, why) in NOT_KEPT {
            assert!(!why.is_empty(), "{id}");
        }
        // an order is one group's (the build checks it too), each group has its default
        for group in CONFIG_GROUPS {
            assert!(group.items.contains(&group.default), "{}", group.key);
        }
        // and no key twice, whatever its kind
        let mut keys: Vec<&str> = CONFIG_GROUPS
            .iter()
            .map(|group| group.key)
            .chain(CONFIG_VALUES.iter().chain(CONFIG_TOGGLES).map(|value| value.key))
            .collect();
        keys.push(DEVICES);
        let count = keys.len();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), count);
    }

    /// Every group on another item than its default, every value at an end of its range, every
    /// switch flipped: all of it comes back in a new host.
    #[test]
    fn everything_set_away_from_its_default_comes_back() {
        let mut host = Host::new();
        let defaults = (save_part(&mut host, Part::Preferences), save_part(&mut host, Part::Machine));
        let mut changed = 0;
        for group in CONFIG_GROUPS {
            let other = group.items.iter().rev().find(|id| {
                let state = state(id, &host);
                **id != group.default && state.enabled && !state.checked
            });
            if let Some(id) = other {
                changed += usize::from(Command::new(id).unwrap().execute(&mut host).is_ok());
            }
        }
        for value in CONFIG_VALUES {
            let arg = match current_kind(&mut host, value.id) {
                Some(ArgKind::Number { min, max, default }) => {
                    Arg::Number(if default == max { min } else { max })
                }
                Some(ArgKind::Decimal { min, max, default }) => {
                    Arg::Text(if default == max { min } else { max }.to_string())
                }
                other => panic!("{}: {other:?}", value.id),
            };
            Command::with_arg(value.id, arg).unwrap().execute(&mut host).unwrap();
            changed += 1;
        }
        for toggle in CONFIG_TOGGLES {
            if state(toggle.id, &host).enabled {
                let flipped = Command::new(toggle.id).unwrap().execute(&mut host);
                changed += usize::from(matches!(flipped, Ok(Outcome::Done(_))));
            }
        }
        assert!(changed > 30, "{changed}");
        let saved = (save_part(&mut host, Part::Preferences), save_part(&mut host, Part::Machine));
        let differ = |a: &Value, b: &Value| {
            let b = b.as_object().unwrap();
            a.as_object().unwrap().iter().filter(|(key, value)| b.get(*key) != Some(value)).count()
        };
        assert!(differ(&saved.0, &defaults.0) > 20, "{:#}", saved.0);
        assert!(differ(&saved.1, &defaults.1) > 5, "{:#}", saved.1);
        let (notes, _) = round_trip(&mut host);
        assert_eq!(notes, Vec::<String>::new());
    }

    /// File > Autorun is on by default, in a configuration that leaves it out too.
    #[test]
    fn autorun_is_saved_and_on_without_its_key() {
        let mut target = target();
        assert!(target.1.autorun);
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["autorun"], true);
        Command::new("autorun-toggle").unwrap().execute(&mut target).unwrap();
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        assert_eq!(saved["autorun"], false);
        load(&mut target, "{}").unwrap();
        assert!(target.1.autorun, "left out: on");
        load(&mut target, r#"{"autorun": false}"#).unwrap();
        assert!(!target.1.autorun);
    }
}

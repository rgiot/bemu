//! The breakpoint manager of the Breakpoints window, after cpclib's VS Code one (ACE's): a tab
//! for each kind (execution, memory, I/O port, raster), a list of predefined ones, and the form
//! cpclib-dap's `ManagerBreakpoint` reads. What it makes is added through the commands.

use serde_json::{json, Value};

use bemu_commands::commands::{Arg, Command, CommandBus, CommandTarget};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Tab {
    #[default]
    Exec,
    Memory,
    Io,
    Raster,
}

impl Tab {
    const ALL: [(Tab, &'static str); 4] = [
        (Tab::Exec, "Execution"),
        (Tab::Memory, "Memory"),
        (Tab::Io, "Ports"),
        (Tab::Raster, "Raster"),
    ];

    fn kind(self) -> &'static str {
        match self {
            Tab::Exec => "exec",
            Tab::Memory => "mem",
            Tab::Io => "io",
            Tab::Raster => "raster",
        }
    }
}

/// A predefined breakpoint: its name and the form fields it fills.
type Preset = (&'static str, &'static [(&'static str, &'static str)]);

/// The VS Code manager's presets.
const EXEC: &[Preset] = &[
    ("Interrupt (IM 1 handler, 0x0038)", &[("address", "0x0038")]),
    ("Firmware: TXT OUTPUT (0xBB5A)", &[("address", "0xBB5A")]),
    ("Firmware: KM WAIT KEY (0xBB18)", &[("address", "0xBB18")]),
    ("Firmware: SCR SET MODE (0xBC0E)", &[("address", "0xBC0E")]),
    ("Firmware: MC WAIT FLYBACK (0xBD19)", &[("address", "0xBD19")]),
    ("Firmware: CAS IN OPEN (0xBC77)", &[("address", "0xBC77")]),
    (
        "AMSDOS: BIOS READ SECTOR (0xC03C, ROM 7)",
        &[
            ("address", "0xC03C"),
            ("condition", "UpperROMOn AND UpperROMNum = 7"),
            ("name", "BIOS READ SECTOR"),
        ],
    ),
];
const MEMORY: &[Preset] = &[
    (
        "Screen memory written (0xC000-0xFFFF)",
        &[("address", "0xC000"), ("size", "16384"), ("access", "w")],
    ),
    (
        "Firmware jumpblock written (0xBB00-0xBDFF)",
        &[("address", "0xBB00"), ("size", "768"), ("access", "w")],
    ),
    (
        "Restarts written (0x0000-0x003F)",
        &[("address", "0x0000"), ("size", "64"), ("access", "w")],
    ),
];
const IO: &[Preset] = &[
    (
        "Gate Array: any write",
        &[("address", "0x4000"), ("mask", "0xC000"), ("access", "w")],
    ),
    (
        "Gate Array: pen select",
        &[
            ("address", "0x4000"),
            ("mask", "0xC000"),
            ("access", "w"),
            ("value", "0x00"),
            ("valmask", "0xC0"),
        ],
    ),
    (
        "Gate Array: ink (colour)",
        &[
            ("address", "0x4000"),
            ("mask", "0xC000"),
            ("access", "w"),
            ("value", "0x40"),
            ("valmask", "0xC0"),
        ],
    ),
    (
        "Gate Array: mode and ROMs (RMR)",
        &[
            ("address", "0x4000"),
            ("mask", "0xC000"),
            ("access", "w"),
            ("value", "0x80"),
            ("valmask", "0xC0"),
        ],
    ),
    (
        "RAM banking (MMR)",
        &[
            ("address", "0x4000"),
            ("mask", "0xC000"),
            ("access", "w"),
            ("value", "0xC0"),
            ("valmask", "0xC0"),
        ],
    ),
    (
        "CRTC: register select",
        &[("address", "0x0000"), ("mask", "0x4300"), ("access", "w")],
    ),
    (
        "CRTC: register write",
        &[("address", "0x0100"), ("mask", "0x4300"), ("access", "w")],
    ),
    (
        "Upper ROM select",
        &[("address", "0x0000"), ("mask", "0x2000"), ("access", "w")],
    ),
    (
        "PPI port A (PSG data)",
        &[("address", "0x0000"), ("mask", "0x0B00")],
    ),
    (
        "PPI port C (PSG control, keyboard line)",
        &[("address", "0x0200"), ("mask", "0x0B00"), ("access", "w")],
    ),
    (
        "PPI control",
        &[("address", "0x0300"), ("mask", "0x0B00"), ("access", "w")],
    ),
    (
        "FDC: data register",
        &[("address", "0x0101"), ("mask", "0x0581")],
    ),
    (
        "FDC: status read",
        &[("address", "0x0100"), ("mask", "0x0581"), ("access", "r")],
    ),
    (
        "FDC: motor",
        &[("address", "0x0000"), ("mask", "0x0581"), ("access", "w")],
    ),
];
const RASTER: &[Preset] = &[
    (
        "Frame start (line 0, NOP 0)",
        &[("line", "0"), ("nop", "0")],
    ),
    (
        "Middle of the frame (line 156)",
        &[("line", "156"), ("nop", "0")],
    ),
];

/// The manager's form.
pub(crate) struct Manager {
    tab: Tab,
    address: String,
    mask: String,
    access: usize,
    size: String,
    value: String,
    valmask: String,
    condition: String,
    watch: bool,
    step: String,
    name: String,
    line: String,
    nop: String,
    message: Option<(bool, String)>,
}

impl Default for Manager {
    fn default() -> Self {
        Self {
            tab: Tab::Exec,
            address: String::new(),
            mask: String::new(),
            access: 0,
            size: String::new(),
            value: String::new(),
            valmask: String::new(),
            condition: String::new(),
            watch: false,
            step: String::new(),
            name: String::new(),
            line: String::new(),
            nop: String::new(),
            message: None,
        }
    }
}

const ACCESSES: [(&str, &str); 3] = [
    ("rw", "Read and write"),
    ("r", "Read only"),
    ("w", "Write only"),
];

impl Manager {
    fn clear(&mut self) {
        *self = Manager {
            tab: self.tab,
            ..Manager::default()
        };
    }

    fn apply(&mut self, preset: &Preset) {
        self.clear();
        for (key, value) in preset.1 {
            self.set(key, value);
        }
    }

    /// The form being filled, for a workspace: what [`Manager::form`] gives the manager.
    pub(crate) fn save(&self) -> Value {
        self.form()
    }

    /// The form from a workspace.
    pub(crate) fn load(&mut self, saved: &Value) {
        let Some(fields) = saved.as_object() else { return };
        let kind = saved["kind"].as_str();
        let Some((tab, _)) = Tab::ALL.into_iter().find(|(tab, _)| Some(tab.kind()) == kind) else {
            return;
        };
        self.tab = tab;
        self.clear();
        for (key, value) in fields {
            if let Some(value) = value.as_str() {
                self.set(key, value);
            }
        }
    }

    /// A field of the form by its name in [`Manager::form`].
    fn set(&mut self, key: &str, value: &str) {
        let value = value.to_owned();
        match key {
            "address" => self.address = value,
            "mask" => self.mask = value,
            "size" => self.size = value,
            "value" => self.value = value,
            "valmask" => self.valmask = value,
            "condition" => self.condition = value,
            "name" => self.name = value,
            "line" => self.line = value,
            "nop" => self.nop = value,
            "access" => {
                self.access = ACCESSES.iter().position(|(a, _)| *a == value).unwrap_or(0)
            }
            "step" => self.step = value,
            "mode" => self.watch = value == "watch",
            _ => {}
        }
    }

    /// The form as cpclib-dap's manager reads it.
    fn form(&self) -> Value {
        let mut form = json!({ "kind": self.tab.kind() });
        let mut put = |key: &str, text: &str| {
            if !text.trim().is_empty() {
                form[key] = json!(text.trim());
            }
        };
        put("address", &self.address);
        put("mask", &self.mask);
        put("size", &self.size);
        put("value", &self.value);
        put("valmask", &self.valmask);
        put("condition", &self.condition);
        put("step", &self.step);
        put("name", &self.name);
        put("line", &self.line);
        put("nop", &self.nop);
        form["access"] = json!(ACCESSES[self.access].0);
        form["mode"] = json!(if self.watch { "watch" } else { "stop" });
        form
    }

    /// The command adding the breakpoint of the form, or why it cannot.
    fn command(&self, resolve: &dyn Fn(&str) -> Option<u16>) -> Result<Command, String> {
        let breakpoint = cpclib_dap::breakpoint_manager::ManagerBreakpoint::from_form(
            &self.form(),
            0,
            |name| resolve(name).map(u32::from),
        )?;
        let command = match self.tab {
            Tab::Raster if breakpoint.every_line() => {
                return Err("a raster breakpoint here needs its line".to_owned())
            }
            Tab::Raster => Command::with_arg(id!("breakpoint-add-raster"),
                Arg::Text(format!("{},{}", breakpoint.address, breakpoint.nop)),
            ),
            // a plain execution one: the PC breakpoint (which holds no name)
            Tab::Exec if breakpoint.is_plain_exec() && self.name.trim().is_empty() => {
                Command::with_arg(id!("breakpoint-add"), Arg::Number(i64::from(breakpoint.address)))
            }
            _ => {
                let label = self.name.trim();
                let mut body = breakpoint.body(label);
                if !label.is_empty() {
                    body["name"] = json!(label);
                }
                Command::with_arg(id!("breakpoint-add-advanced"), Arg::Text(body.to_string()))
            }
        };
        command.map_err(|e| e.to_string())
    }
}

/// A memory / I/O breakpoint as `/api/breakpoints` lists it, in a line: `io w &4000/&C000 =&40/&C0
/// stop ×3 "ink"`.
pub fn summary(breakpoint: &Value) -> String {
    let number = |key: &str| breakpoint[key].as_u64().unwrap_or(0);
    let mut text = format!(
        "{} {} 0x{:04X}",
        breakpoint["kind"].as_str().unwrap_or("?"),
        breakpoint["access"].as_str().unwrap_or(""),
        number("addr")
    );
    if number("mask") != 0xffff {
        text.push_str(&format!("/0x{:04X}", number("mask")));
    }
    if number("size") > 1 {
        text.push_str(&format!(" +{}", number("size")));
    }
    if number("valmask") != 0 {
        text.push_str(&format!(
            " =0x{:02X}/0x{:02X}",
            number("value"),
            number("valmask")
        ));
    }
    if let Some(condition) = breakpoint["condition"].as_str() {
        text.push_str(&format!(" if {condition}"));
    }
    text.push_str(&format!(
        " {}",
        breakpoint["run"].as_str().unwrap_or("stop")
    ));
    if number("hits") > 0 {
        text.push_str(&format!(" hit {}", number("hits")));
    }
    if let Some(name) = breakpoint["name"].as_str() {
        text.push_str(&format!(" \"{name}\""));
    }
    text
}

/// A field of the form, on its row. Whether Enter was typed in it.
fn field(ui: &mut egui::Ui, label: &str, text: &mut String, hint: &str) -> bool {
    ui.label(label);
    let response = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(150.0),
    );
    ui.end_row();
    super::widgets::submitted(&response)
}

/// The manager: the kind's tab, its predefined ones, the form, Add.
pub fn show(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    manager: &mut Manager,
    bus: &mut CommandBus,
    resolve: &dyn Fn(&str) -> Option<u16>,
) {
    ui.horizontal(|ui| {
        let items = Tab::ALL.map(|(tab, label)| (tab, label, ""));
        if super::widgets::tabs(ui, &mut manager.tab, &items) {
            manager.clear();
        }
    });
    let presets = match manager.tab {
        Tab::Exec => EXEC,
        Tab::Memory => MEMORY,
        Tab::Io => IO,
        Tab::Raster => RASTER,
    };
    // Enter in a field of the form adds it, as the button does
    let mut entered = false;
    egui::Grid::new("manager")
        .num_columns(2)
        .spacing([8.0, 4.0])
        .show(ui, |ui| {
            ui.label("Predefined");
            egui::ComboBox::from_id_salt("preset")
                .selected_text("choose…")
                .width(260.0)
                .show_ui(ui, |ui| {
                    for preset in presets {
                        if ui.selectable_label(false, preset.0).clicked() {
                            manager.apply(preset);
                        }
                    }
                });
            ui.end_row();
            if manager.tab == Tab::Raster {
                entered |= field(ui, "Line", &mut manager.line, "0-311");
                entered |= field(ui, "NOP", &mut manager.nop, "0-63");
            } else {
                let address = if manager.tab == Tab::Io {
                    "Port"
                } else {
                    "Address"
                };
                entered |= field(ui, address, &mut manager.address, "0xC03C or a label");
                if manager.tab != Tab::Exec {
                    entered |= field(ui, "Mask", &mut manager.mask, "0xFFFF");
                    ui.label("Access");
                    egui::ComboBox::from_id_salt("access").show_index(
                        ui,
                        &mut manager.access,
                        ACCESSES.len(),
                        |i| ACCESSES[i].1.to_owned(),
                    );
                    ui.end_row();
                }
                if manager.tab == Tab::Memory {
                    entered |= field(ui, "Size", &mut manager.size, "1");
                }
                if manager.tab != Tab::Exec {
                    entered |= field(ui, "Value", &mut manager.value, "0x00");
                    entered |= field(ui, "Value mask", &mut manager.valmask, "0x00 (any)");
                }
                ui.label("Condition");
                let condition = super::expressions::Field {
                    target,
                    hint: "BC=7 AND FlagC",
                    about: "Empty: always. The registers, the CRTC, the beam, the counters and the variables, by their names",
                    width: 150.0,
                    access: manager.tab != Tab::Exec,
                    labels: None,
                }
                .show(ui, "condition", &mut manager.condition);
                entered |= super::widgets::submitted(&condition);
                ui.end_row();
                ui.label("Mode");
                ui.horizontal(|ui| {
                    ui.radio_value(&mut manager.watch, false, "Stop");
                    ui.radio_value(&mut manager.watch, true, "Watch (report, go on)");
                });
                ui.end_row();
                entered |= field(ui, "Pass", &mut manager.step, "0: at once");
                // (a raster breakpoint has no name: its command takes a line and a NOP)
                entered |= field(ui, "Name", &mut manager.name, "");
            }
        });
    ui.horizontal(|ui| {
        if ui.button("Add").clicked() || entered {
            manager.message = Some(match manager.command(resolve) {
                Ok(command) => {
                    bus.push(command);
                    (false, "added".to_owned())
                }
                Err(error) => (true, error),
            });
        }
        if ui.button("New").clicked() {
            manager.clear();
        }
        if let Some((error, text)) = &manager.message {
            if *error {
                super::widgets::error(ui, text);
            } else {
                ui.weak(text);
            }
        }
    });
}

#[cfg(test)]
mod test {
    use super::*;

    fn resolve(name: &str) -> Option<u16> {
        (name == "main").then_some(0x4000)
    }

    #[test]
    fn the_form_makes_the_command_of_its_kind() {
        let mut manager = Manager::default();
        manager.address = "main".into();
        let command = manager.command(&resolve).unwrap();
        assert_eq!(
            (command.id.as_str(), command.arg),
            (name!("breakpoint-add"), Some(Arg::Number(0x4000)))
        );

        // named, it is one of those that hold a name
        manager.name = "start".into();
        let command = manager.command(&resolve).unwrap();
        assert_eq!(command.id, name!("breakpoint-add-advanced"));
        let Some(Arg::Text(body)) = command.arg else {
            panic!()
        };
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!((&body["kind"], &body["name"]), (&json!("exec"), &json!("start")));
        manager.name.clear();

        manager.tab = Tab::Io;
        manager.apply(&IO[2]);
        let command = manager.command(&resolve).unwrap();
        assert_eq!(command.id, name!("breakpoint-add-advanced"));
        let Some(Arg::Text(body)) = command.arg else {
            panic!()
        };
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            (
                &body["kind"],
                &body["mask"],
                &body["value"],
                &body["valmask"],
                &body["access"]
            ),
            (
                &json!("io"),
                &json!(0xc000),
                &json!(0x40),
                &json!(0xc0),
                &json!("w")
            )
        );

        // the form filled comes back from a workspace as it was
        let mut restored = Manager::default();
        restored.load(&manager.save());
        assert!(restored.tab == Tab::Io);
        assert_eq!(restored.form(), manager.form());
        restored.load(&json!("not a form"));
        assert_eq!(restored.form(), manager.form());

        manager.tab = Tab::Raster;
        manager.apply(&RASTER[1]);
        let command = manager.command(&resolve).unwrap();
        assert_eq!(command.arg, Some(Arg::Text("156,0".into())));

        manager.tab = Tab::Memory;
        manager.clear();
        manager.address = "nowhere".into();
        assert!(manager.command(&resolve).is_err());
    }
}

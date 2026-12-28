//! The forms of the debug API: settings that go together, read and set in one request
//! (`/api/machine`, `/api/expansions`). A form is made of commands of the menus, so it does what
//! their items do: a field is a submenu of exclusive choices (its value is the choice checked),
//! or an item that is on or off.

use serde_json::{json, Map, Value};

use super::*;
use crate::debugger::{DebugServer, FormRefusal};

/// The machine's fields, in the order they are set (the model first: it brings its own chips
/// and memory), each with the prefix of its submenu's commands.
const MACHINE: &[(&str, &str)] = &[
    ("model", "machine-platform-"),
    ("ga", "machine-ga-"),
    ("crtc", "machine-crtc-"),
    ("ram", RAM),
    ("disc_interface", "machine-disc-interface-"),
    ("language", "machine-language-"),
    ("brand", "machine-brand-"),
    ("precision", "machine-precision-"),
];

const RAM: &str = "machine-ram-";

/// What a form's `reset` runs once its fields are set.
const RESETS: &[(&str, &str)] = &[("soft", "machine-reset-soft"), ("hard", "machine-reset-hard")];

fn refusal(field: &str, error: impl Into<String>) -> FormRefusal {
    FormRefusal { field: Some(field.to_owned()), error: error.into() }
}

/// The choices of a submenu: the ends of its commands' names.
fn choices(prefix: &str) -> Vec<&'static str> {
    COMMANDS.iter().filter_map(|spec| spec.id.strip_prefix(prefix)).collect()
}

/// The value of a field: the choice of its submenu that is checked. The memory is told by its
/// size, whether it is the model's own (`default` in the menu) or not.
fn chosen(prefix: &str, target: &dyn CommandTarget) -> Option<String> {
    if prefix == RAM {
        return Some(target.motherboard().total_ram_kb().to_string());
    }
    choices(prefix).into_iter().find(|choice| state(format!("{prefix}{choice}"), target).checked).map(str::to_owned)
}

/// Whether a field is as asked already.
fn is_chosen(prefix: &str, asked: &str, target: &dyn CommandTarget) -> bool {
    match (prefix, asked) {
        (RAM, "default") => state(format!("{RAM}default"), target).checked,
        _ => chosen(prefix, target).as_deref() == Some(asked),
    }
}

/// The expansion cards: their names in the form, and the commands that plug and unplug them.
fn cards() -> Vec<(String, &'static str)> {
    COMMANDS
        .iter()
        .filter_map(|spec| Some((spec.id.strip_prefix("expansion-")?.strip_suffix("-toggle")?.replace('-', "_"), spec.id)))
        .collect()
}

/// A command of a form run: what it said. One that is a host's (a card that keeps a file is in
/// its settings) is handed to it, when it takes it: done at its next turn.
fn run(field: &str, id: &str, target: &mut ServerTarget, said: &mut Vec<String>) -> Result<(), FormRefusal> {
    // (once the host has something of the form to do, the rest follows it there: in order)
    if target.server.hand_to_host_after(id, None) {
        said.push(format!("{field}: handed to the host, after what it has to do"));
        return Ok(());
    }
    match Command::new(id).and_then(|command| command.execute(target)) {
        Ok(Outcome::Done(message)) => said.extend(message),
        Ok(Outcome::NeedsArg(prompt)) => return Err(refusal(field, format!("{}: missing", prompt.title))),
        Err(CommandError::Unsupported) if target.server.hand_to_host(id, None) => {
            said.push(format!("{field}: handed to the host, done within a frame"));
        }
        Err(e) => return Err(refusal(field, e.to_string())),
    }
    Ok(())
}

/// A field's value as the text of a choice (`"ram": 128` is `"128"`).
fn text(field: &str, value: &Value) -> Result<String, FormRefusal> {
    match value {
        Value::String(text) => Ok(text.to_lowercase()),
        Value::Number(number) => Ok(number.to_string()),
        _ => Err(refusal(field, "a text or a number")),
    }
}

/// The forms for the debugger's API ([`crate::debugger::DebugServer::with_forms`]): `form` read,
/// or with `set` its fields set first, on the debugger and the machine.
pub fn form_for_debugger(
    server: &mut DebugServer,
    motherboard: &mut Motherboard,
    form: &str,
    set: Option<&Value>,
) -> Result<Value, FormRefusal> {
    let mut target = ServerTarget { server, motherboard };
    let none = Map::new();
    let set = set.and_then(Value::as_object).unwrap_or(&none);
    let mut said = Vec::new();
    // what the request names is checked before anything is changed
    let reset = match set.get("reset") {
        None | Some(Value::Null | Value::Bool(false)) => None,
        Some(value) => {
            let asked = text("reset", value)?;
            let reset = RESETS.iter().find(|(name, _)| *name == asked).ok_or_else(|| refusal("reset", "soft or hard"))?;
            Some(reset.1)
        }
    };
    match form {
        "machine" => {
            let mut changes = Vec::new();
            for (field, value) in set.iter().filter(|(field, _)| *field != "reset") {
                let (name, prefix) = MACHINE
                    .iter()
                    .find(|(name, _)| name == field)
                    .ok_or_else(|| refusal(field, format!("no such field: {}, reset", MACHINE.iter().map(|(name, _)| *name).collect::<Vec<_>>().join(", "))))?;
                let asked = text(field, value)?;
                if !choices(prefix).contains(&asked.as_str()) {
                    return Err(refusal(field, format!("{asked}: one of {}", choices(prefix).join(", "))));
                }
                changes.push((*name, *prefix, asked));
            }
            for (name, prefix) in MACHINE {
                if let Some((_, _, asked)) = changes.iter().find(|(field, ..)| field == name) {
                    // (as it is already: left alone, the form read and sent back changes nothing)
                    if !is_chosen(prefix, asked, &target) {
                        run(name, &format!("{prefix}{asked}"), &mut target, &mut said)?;
                    }
                }
            }
            if let Some(reset) = reset {
                run("reset", reset, &mut target, &mut said)?;
            }
            let mut state = Map::new();
            let mut all = Map::new();
            for (name, prefix) in MACHINE {
                state.insert((*name).to_owned(), json!(chosen(prefix, &target)));
                all.insert((*name).to_owned(), json!(choices(prefix)));
            }
            state.insert("choices".to_owned(), Value::Object(all));
            state.insert("said".to_owned(), json!(said));
            Ok(Value::Object(state))
        }
        "expansions" => {
            let cards = cards();
            let mut changes = Vec::new();
            for (field, value) in set.iter().filter(|(field, _)| *field != "reset") {
                let (_, id) = cards
                    .iter()
                    .find(|(name, _)| name == field)
                    .ok_or_else(|| refusal(field, format!("no such card: {}", cards.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", "))))?;
                let plugged = value.as_bool().ok_or_else(|| refusal(field, "true (plugged) or false"))?;
                changes.push((field.as_str(), *id, plugged));
            }
            for (field, id, plugged) in changes {
                if state(id, &target).checked != plugged {
                    run(field, id, &mut target, &mut said)?;
                }
            }
            if let Some(reset) = reset {
                run("reset", reset, &mut target, &mut said)?;
            }
            let plugged: Map<String, Value> = cards.iter().map(|(name, id)| (name.clone(), json!(state(id, &target).checked))).collect();
            Ok(json!({ "cards": plugged, "said": said }))
        }
        other => Err(FormRefusal { field: None, error: format!("{other}: no such form") }),
    }
}

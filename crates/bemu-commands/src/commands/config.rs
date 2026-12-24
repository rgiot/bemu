//! File > Machine > Load / Save configuration: the machine (and the display) as JSON, applied
//! through the commands, so a configuration loaded changes the running machine as the menus do.

use serde_json::{json, Value};

use super::{
    state, Arg, ArgKind, Command, CommandError, CommandTarget, ConfigGroup, Outcome, CONFIG_GROUPS,
    CONFIG_TOGGLES, CONFIG_TOGGLES_ON, CONFIG_VALUES,
};

/// What a configuration is of: the machine (kept with the session, as its media are), the
/// host's preferences (kept whatever the start), or both (a file of File > Machine).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    All,
    Preferences,
    Machine,
}

impl Part {
    /// Whether a key of the machine (or of the host) is of this part.
    fn holds(self, machine: bool) -> bool {
        match self {
            Part::All => true,
            Part::Preferences => !machine,
            Part::Machine => machine,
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
    for group in CONFIG_GROUPS.iter().filter(|group| part.holds(group.machine)) {
        if let Some(id) = group.items.iter().find(|id| state(id, target).checked) {
            config.insert(group.key.to_owned(), json!(id));
        }
    }
    for value in CONFIG_VALUES.iter().filter(|value| part.holds(value.machine)) {
        if let Some(current) = current_value(target, value.id) {
            config.insert(value.key.to_owned(), current);
        }
    }
    for toggle in CONFIG_TOGGLES.iter().filter(|toggle| part.holds(toggle.machine)) {
        config.insert(toggle.key.to_owned(), json!(state(toggle.id, target).checked));
    }
    Value::Object(config)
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
    // in the order of the specification's `Config` column: the platform first, it sets the CRTC
    // of a CPC+ and the language back
    for ConfigGroup { key, items, default, .. } in
        CONFIG_GROUPS.iter().filter(|group| part.holds(group.machine))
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
    for value in CONFIG_VALUES.iter().filter(|value| part.holds(value.machine)) {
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
    for toggle in CONFIG_TOGGLES.iter().filter(|toggle| part.holds(toggle.machine)) {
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
    Ok(notes)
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
        let mut target = target();
        let saved: Value = serde_json::from_str(&save(&mut target)).unwrap();
        for value in CONFIG_VALUES {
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

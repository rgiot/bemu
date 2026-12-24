//! The workspace: the windows open, where they are, and each one's own settings (a Memory
//! window's address, a Disassembly window's bookmarks...), kept between two sessions in
//! `workspace.json` of the user's configuration folder.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Where a window of the system is: its position (physical pixels) and its size (logical
/// pixels), only when the user sized it (else it is fitted to its content).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Geometry {
    pub position: [i32; 2],
    #[serde(default)]
    pub size: Option<[f32; 2]>,
}

/// One window of the workspace.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SavedWindow {
    /// The command that opens its view (`view-memory`): stable from a version to the next.
    pub view: String,
    /// Which of its view's windows (Memory 2: 1).
    #[serde(default)]
    pub copy: u8,
    /// Open when the session ended (else its settings only, for when it opens again).
    #[serde(default)]
    pub open: bool,
    #[serde(default)]
    pub geometry: Option<Geometry>,
    /// The size its content wanted (points): it opens at it.
    #[serde(default)]
    pub fitted: Option<[f32; 2]>,
    #[serde(default)]
    pub settings: serde_json::Value,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Workspace {
    pub windows: Vec<SavedWindow>,
    /// How the docked windows are arranged (null: none is docked).
    pub dock: serde_json::Value,
    /// Where the emulator's own window is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub main: Option<Geometry>,
    /// The folder last browsed to open or save a file.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<PathBuf>,
}

pub(crate) use bemu_commands::session_store::config_dir;

const FILE: &str = "workspace.json";

fn path() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(FILE))
}

/// The workspace of the last session (`None`: none, or unreadable).
pub fn load() -> Option<Workspace> {
    let text = std::fs::read_to_string(path()?).ok()?;
    serde_json::from_str(&text).ok()
}

/// Keep `workspace` for the next session.
pub fn save(workspace: &Workspace) -> Result<(), String> {
    let dir = config_dir().ok_or("no configuration folder")?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let text = serde_json::to_string_pretty(workspace).map_err(|e| e.to_string())?;
    // written aside and renamed, as the session is: a crash never leaves it half written
    bemu_commands::session_store::write(&dir, FILE, text.as_bytes())
}

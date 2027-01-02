//! The online catalogues (Demozoo, Pouet, NVG, CPCRulez, CPC Power): one window for all, see the
//! `catalogue_view` module of bemu-ui.

use super::*;

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        id!("online-open") => host(target, HostRequest::Open(View::Online)),
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
#[allow(unused_variables)]
pub(super) fn state(id: Id, _cx: &StateCx) -> Option<CommandState> {
    // the window is there when the catalogues are compiled in (not on the web)
    let compiled = cfg!(all(
        feature = "databases",
        feature = "gui",
        not(target_arch = "wasm32")
    ));
    match id {
        id!("online-open") => Some(CommandState::enabled(compiled)),
        _ => None,
    }
}

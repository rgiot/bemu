//! The Demozoo / Pouet / CPC-Power / CPC-Rulez catalogues: `Tools` menu entries for each
//! datasource (one window for the four: see the `catalogue_view` module).

use super::*;

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        "demozoo-open" => host(target, HostRequest::Open(View::Demozoo)),
        "pouet-open" => host(target, HostRequest::Open(View::Pouet)),
        "cpc-power-open" => host(target, HostRequest::Open(View::CpcPower)),
        "cpc-rulez-open" => host(target, HostRequest::Open(View::CpcRulez)),
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
#[allow(unused_variables)]
pub(super) fn state(id: &str, _cx: &StateCx) -> Option<CommandState> {
    // the windows are there when the catalogues are compiled in (not on the web)
    let compiled = cfg!(all(feature = "databases", feature = "gui", not(target_arch = "wasm32")));
    match id {
        "demozoo-open" | "pouet-open" | "cpc-power-open" | "cpc-rulez-open" => {
            Some(CommandState::enabled(compiled))
        }
        _ => None,
    }
}

//! The Demozoo / Pouet / CPC-Power / CPC-Rulez / NVG catalogues: `Tools` menu entries for each
//! datasource (one window for the five: see the `catalogue_view` module).

use super::*;

/// Run `command` if it is one of this area's ([`elsewhere`] otherwise).
pub(super) fn run(command: &Command, target: &mut dyn CommandTarget) -> CommandResult {
    let id = command.id;
    match id {
        id!("demozoo-open") => host(target, HostRequest::Open(View::Demozoo)),
        id!("pouet-open") => host(target, HostRequest::Open(View::Pouet)),
        id!("cpc-power-open") => host(target, HostRequest::Open(View::CpcPower)),
        id!("cpc-rulez-open") => host(target, HostRequest::Open(View::CpcRulez)),
        id!("nvg-open") => host(target, HostRequest::Open(View::Nvg)),
        _ => Err(elsewhere()),
    }
}

/// How `id` shows, if it is one of this area's.
#[allow(unused_variables)]
pub(super) fn state(id: Id, _cx: &StateCx) -> Option<CommandState> {
    // the windows are there when the catalogues are compiled in (not on the web)
    let compiled = cfg!(all(feature = "databases", feature = "gui", not(target_arch = "wasm32")));
    match id {
        id!("demozoo-open") | id!("pouet-open") | id!("cpc-power-open") | id!("cpc-rulez-open") | id!("nvg-open") => {
            Some(CommandState::enabled(compiled))
        }
        _ => None,
    }
}

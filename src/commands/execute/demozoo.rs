//! The Demozoo / Pouet / CPC-Power / CPC-Rulez catalogues: `Tools` menu entries for each
//! datasource (see [`crate::demozoo_view`], [`crate::pouet_view`], [`crate::cpc_power_view`],
//! [`crate::cpc_rulez_view`]).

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
    match id {
        "demozoo-open" => Some(CommandState::enabled(true)),
        "pouet-open" => Some(CommandState::enabled(true)),
        "cpc-power-open" => Some(CommandState::enabled(true)),
        "cpc-rulez-open" => Some(CommandState::enabled(true)),
        _ => None,
    }
}

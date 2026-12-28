//! The examples of the API's documentation, run with the commands of the menus behind the
//! server (several examples run one): it was `api_doc.rs`'s test.

use crate::debug_server::{ApiRequest, DebugServer, BASIC_BOOT_T_STATES};
use crate::motherboard::{Motherboard, MotherboardBuilder};

fn request(method: &str, path: &str, query: &str, body: &str) -> ApiRequest {
    let query = query
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap();
            (k.to_owned(), v.to_owned())
        })
        .collect();
    ApiRequest {
        method: method.to_owned(),
        path: path.to_owned(),
        query,
        body: body.as_bytes().to_vec(),
    }
}

fn booted() -> Motherboard {
    let mut mb = MotherboardBuilder::default().build();
    while mb.t_state_counter().value() < BASIC_BOOT_T_STATES {
        mb.execute_next_opcode_no_video();
    }
    mb
}

/// Each example is accepted, run in order on one machine (the counter
/// created before it is deleted, the program loaded before it runs).
#[test]
fn the_examples_are_accepted() {
    let mut server = crate::commands::debugger();
    // (a host that records, for the examples of /api/record: nothing here does what they ask)
    server.host_records(&crate::debug_server::RecordKind::ALL);
    let mut mb = booted();
    server.handle(
        &request("POST", "/api/basic", "", "10 PRINT 1\n20 GOTO 10\n"),
        &mut mb,
    );
    let mut order = DebugServer::api_examples();
    // Create before delete.
    order.sort_by_key(|(method, ..)| *method == "DELETE");
    for (method, path, query, body) in order {
        let response = server.handle(&request(method, path, query, body), &mut mb);
        let accepted = response.status == 200
            // The beam is known only when a monitor drives the emulation.
            || path == "/api/beam" && response.status == 400
            || path == "/api/screenshot" && response.status == 503
            // A step back needs a past: checkpoints, taken as frames run. So do going to a
            // branch of it and a bookmark in it.
            || matches!(path, "/api/step_back" | "/api/branch" | "/api/bookmark")
                && response.status == 400;
        assert!(
            accepted,
            "{method} {path}?{query}: {} {}",
            response.status,
            String::from_utf8_lossy(&response.body)
        );
    }
}

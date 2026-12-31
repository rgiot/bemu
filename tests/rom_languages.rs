//! The ROMs of each language: a machine fitted with them starts and its keyboard types the
//! language's own letters.

use crate::common;

use bemu::keyboard::KeyboardLayout;

use bemu::motherboard::{CpcModel, Motherboard, MotherboardBuilder};
use bemu::typist::T_STATES_PER_SECOND;

/// The screen of a `model` in `layout`, some seconds after power on and `text` typed.
fn screen(model: CpcModel, layout: KeyboardLayout, text: &str) -> Vec<String> {
    let mut builder = MotherboardBuilder::default();
    builder.set_model(model).set_keyboard_layout(layout);
    let mut motherboard = builder.build();
    assert_eq!(motherboard.keyboard_layout(), layout, "{model:?}");
    let run = |motherboard: &mut Motherboard, seconds: usize| {
        let until = motherboard.t_state_counter().value() + seconds * T_STATES_PER_SECOND;
        while motherboard.t_state_counter().value() < until {
            motherboard.execute_next_opcode_no_video();
        }
    };
    run(&mut motherboard, 6);
    let mut debugger = bemu::debug_server::DebugServer::offline();
    debugger.type_keys(bemu::typist::keys_of_text(text, layout).unwrap());
    while debugger.is_typing() {
        motherboard.execute_next_opcode_no_video();
        debugger.after_instruction(&mut motherboard);
    }
    run(&mut motherboard, 1);
    common::screen_lines(&motherboard)
}

#[test]
fn every_language_starts_on_the_models_it_has_roms_for() {
    let models = [CpcModel::Cpc464, CpcModel::Cpc664, CpcModel::Cpc6128, CpcModel::Cpc6128Plus];
    let mut started = 0;
    for model in models {
        for layout in KeyboardLayout::ALL {
            if !layout.fits(model) {
                continue;
            }
            let lines = screen(model, layout, "print 6*7\n");
            let text = lines.join("\n");
            assert!(text.contains(" 42"), "{model:?} {layout:?}:\n{text}");
            // the 6128's and the 464's ROMs say which country they are of
            let tag = match (model, layout) {
                (CpcModel::Cpc6128, KeyboardLayout::French) => "(f3)",
                (CpcModel::Cpc6128, KeyboardLayout::Spanish) => "(s3)",
                (CpcModel::Cpc6128, _) => "(v3)",
                (CpcModel::Cpc6128Plus, KeyboardLayout::French) => "(f3)",
                (CpcModel::Cpc6128Plus, KeyboardLayout::Spanish) => "(s3)",
                (CpcModel::Cpc6128Plus, _) => "(v3)",
                (CpcModel::Cpc464, KeyboardLayout::French) => "(f1)",
                (CpcModel::Cpc464, KeyboardLayout::Spanish) => "(s1)",
                (CpcModel::Cpc464, KeyboardLayout::Danish) => "(d1)",
                (CpcModel::Cpc464, _) => "(v1)",
                _ => "(v2)",
            };
            assert!(text.contains(tag), "{model:?} {layout:?}:\n{text}");
            started += 1;
        }
    }
    assert_eq!(started, 12);
}

#[test]
fn each_keyboard_types_its_own_letters() {
    for (layout, letters) in [
        (KeyboardLayout::French, "éèàçù"),
        (KeyboardLayout::Spanish, "ñÑ"),
        (KeyboardLayout::Danish, "æøåÆØÅ"),
    ] {
        for letter in letters.chars() {
            assert!(layout.keys_of_char(letter).is_some(), "{layout:?} {letter}");
        }
    }
    assert!(KeyboardLayout::Uk.keys_of_char('ñ').is_none());
}

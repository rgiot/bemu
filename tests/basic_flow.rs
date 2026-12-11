//! The BASIC debugger's reading of a running program: where its loops and GOSUB go back to,
//! from the interpreter's own stack, on the three BASIC ROMs.

use bemu::basic_program;
use bemu::motherboard::{CpcModel, MotherboardBuilder};
use bemu_basic::basic_flow::{returns, BasicStackKind, StatementRef};
use bemu_basic::basic_info::{execution_stack, for_bounds};
use bemu_basic::basic_flow::BasicValue;

const PROGRAM: &str = "10 FOR i%=3 TO 200 STEP 7:FOR r=1.5 TO 9 STEP 0.5:GOSUB 30\n\
                       20 NEXT:NEXT:END\n\
                       30 WHILE 1:WEND\n";

#[test]
fn the_stack_says_where_next_wend_and_return_go_back() {
    for model in [CpcModel::Cpc464, CpcModel::Cpc664, CpcModel::Cpc6128] {
        let mut builder = MotherboardBuilder::default();
        builder.set_model(model);
        let mut mb = builder.build();
        while mb.t_state_counter().value() < 4_000_000 {
            mb.execute_next_opcode_no_video();
        }
        basic_program::load(&mut mb, PROGRAM).unwrap();
        let mut typist = bemu::autorun::typist("RUN\\(RET)", &mb);
        let start = mb.t_state_counter().value();
        while execution_stack(&mb).len() < 4 {
            assert!(mb.t_state_counter().value() - start < 16_000_000, "{model:?}: the program never looped");
            typist.update(&mut mb);
            for _ in 0..100 {
                mb.execute_next_opcode_no_video();
            }
        }
        let lines = basic_program::listing(&mb).unwrap();
        let stack = execution_stack(&mb);
        // the FORs' limits and steps, an integer one and a real one
        let bounds: Vec<_> = stack.iter().filter_map(|e| for_bounds(&mb, e)).collect();
        assert_eq!(
            bounds,
            vec![
                (BasicValue::Real(9.0), BasicValue::Real(0.5)),
                (BasicValue::Integer(200), BasicValue::Integer(7)),
            ],
            "{model:?}"
        );
        let at = |line, statement| Some(StatementRef { line, statement });
        let found: Vec<_> = returns(&lines, &stack)
            .into_iter()
            .map(|r| (r.kind, r.opened_at, r.resumes_at))
            .collect();
        assert_eq!(
            found,
            vec![
                // WHILE 1 at line 30, leaving to after its WEND
                (BasicStackKind::While, at(2, 0), at(2, 1)),
                // GOSUB 30 returns to line 20
                (BasicStackKind::Gosub, at(0, 2), at(1, 0)),
                // each NEXT loops back to the statement after its FOR
                (BasicStackKind::For, at(0, 1), at(0, 2)),
                (BasicStackKind::For, at(0, 0), at(0, 1)),
            ],
            "{model:?}"
        );
    }
}

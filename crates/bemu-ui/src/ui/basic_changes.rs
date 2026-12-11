//! What the BASIC program changed in its variables: the values compared from one look at them
//! to the next (each frame while it runs, each step when stepped), for the BASIC debugger's
//! recent assignments and the variables window's heatmap. A variable created counts as
//! assigned; one gone (`CLEAR`, `RUN`) is forgotten. The heat fades as in the other windows
//! ([`super::heat`]): over the machine's last moves or the last second.

use std::collections::{HashMap, VecDeque};

use bemu_api::{BasicValue, BasicVariables};
use bemu_core::motherboard::Motherboard;

use super::heat::{LIT_S, MOVES};

/// The assignments kept.
const LOG_SIZE: usize = 200;

/// A value assigned.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Assignment {
    /// The move of the machine it was seen at.
    pub at: u64,
    /// `n!`, `v!(4,14)`.
    pub name: String,
    pub value: BasicValue,
}

#[derive(Default)]
pub(super) struct Changes {
    values: HashMap<String, BasicValue>,
    /// Each name's last change: the move and the time.
    changed: HashMap<String, (u64, f64)>,
    log: VecDeque<Assignment>,
    /// The machine's clock at the last look (none yet).
    clock: Option<u64>,
    /// The moves of the machine seen.
    moves: u64,
    now: f64,
    /// The move of the last change seen.
    last_change: Option<u64>,
}

/// An array element's name: `v!(4,14)`.
pub(super) fn element_name(array: &str, dims: &[u16], n: usize) -> String {
    let indices: Vec<String> = bemu_basic::basic_vars::indices(dims, n)
        .iter()
        .map(|i| i.to_string())
        .collect();
    format!("{array}({})", indices.join(","))
}

impl Changes {
    /// [`Changes::observe`] with the machine's clock and the window's time; a change fading
    /// out asks for the next frame.
    pub fn watch(&mut self, ui: &egui::Ui, mb: &Motherboard, vars: &BasicVariables) {
        let now = ui.input(|i| i.time);
        self.observe(mb.t_state_counter().value() as u64, now, vars);
        if self.fading() {
            ui.ctx().request_repaint();
        }
    }

    /// Compare the variables `vars` with those seen last, at the machine's `clock` and the
    /// time `now` (seconds): nothing new while the machine has not moved since.
    pub fn observe(&mut self, clock: u64, now: f64, vars: &BasicVariables) {
        self.now = now;
        let first = match self.clock {
            Some(seen) if seen == clock => return,
            // a reset restarts the clock: everything seen again
            Some(seen) => clock < seen,
            None => true,
        };
        self.clock = Some(clock);
        self.moves += 1;
        let mut current = HashMap::with_capacity(self.values.len());
        for variable in &vars.variables {
            if let Some(value) = &variable.value {
                current.insert(variable.name.clone(), value.clone());
            }
        }
        for array in &vars.arrays {
            for (n, value) in array.values.iter().enumerate() {
                current.insert(element_name(&array.name, &array.dims, n), value.clone());
            }
        }
        if first {
            // what is there already is not a change
            self.values = current;
            self.changed.clear();
            self.log.clear();
            self.last_change = None;
            return;
        }
        let mut changed: Vec<&String> = current
            .iter()
            .filter(|(name, value)| self.values.get(*name) != Some(value))
            .map(|(name, _)| name)
            .collect();
        // the first of the names first in the log
        changed.sort_by(|a, b| b.cmp(a));
        if !changed.is_empty() {
            self.last_change = Some(self.moves);
        }
        for name in changed {
            self.changed.insert(name.clone(), (self.moves, now));
            self.log.push_front(Assignment {
                at: self.moves,
                name: name.clone(),
                value: current[name].clone(),
            });
        }
        self.log.truncate(LOG_SIZE);
        self.changed.retain(|name, _| current.contains_key(name));
        self.values = current;
    }

    /// The assignments seen, the latest first.
    pub fn log(&self) -> impl Iterator<Item = &Assignment> {
        self.log.iter()
    }

    /// Whether an assignment is of the latest change seen.
    pub fn is_latest(&self, assignment: &Assignment) -> bool {
        self.last_change == Some(assignment.at)
    }

    /// A name's heat by the machine's moves and by the time since its change.
    fn parts(&self, &(moves, time): &(u64, f64)) -> (f32, f32) {
        let by_moves = 1.0 - (self.moves - moves) as f32 / MOVES as f32;
        let by_time = (1.0 - (self.now - time) / LIT_S) as f32;
        (by_moves, by_time)
    }

    /// `name` (`n!`, `v!(4,14)`): 1.0 just changed, less for an older change, 0.0 none lately.
    pub fn heat(&self, name: &str) -> f32 {
        self.changed.get(name).map_or(0.0, |change| {
            let (by_moves, by_time) = self.parts(change);
            by_moves.max(by_time).max(0.0)
        })
    }

    /// The hottest of an array's elements.
    pub fn array_heat(&self, array: &str) -> f32 {
        let prefix = format!("{array}(");
        self.changed
            .keys()
            .filter(|name| name.starts_with(&prefix))
            .map(|name| self.heat(name))
            .fold(0.0, f32::max)
    }

    /// The time still dims a colour (the window is to be drawn again to show it).
    fn fading(&self) -> bool {
        self.changed.values().any(|change| {
            let (by_moves, by_time) = self.parts(change);
            by_time > 0.0 && by_time > by_moves
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bemu_api::{BasicArray, BasicVarKind, BasicVariable};

    fn vars(n: i16, element: i16) -> BasicVariables {
        BasicVariables {
            basic_ver: 11,
            variables: vec![BasicVariable {
                name: "n%".into(),
                kind: BasicVarKind::Integer,
                addr: 0,
                value: Some(BasicValue::Integer(n)),
            }],
            arrays: vec![BasicArray {
                name: "v%".into(),
                kind: BasicVarKind::Integer,
                addr: 0,
                dims: vec![1, 1],
                values: [0, element, 0, 0].map(BasicValue::Integer).to_vec(),
            }],
            defaults: String::new(),
        }
    }

    /// Changes are logged the latest first and cool down over the machine's moves; a reset
    /// starts again.
    #[test]
    fn changes_are_logged_and_cool_down() {
        let mut changes = Changes::default();
        // the time here passing too slowly to keep a change lit
        let later = 100.0;
        changes.observe(100, 0.0, &vars(1, 0));
        assert_eq!(changes.log().count(), 0, "what is there at first is not a change");
        changes.observe(200, later, &vars(2, 0));
        changes.observe(200, 2.0 * later, &vars(3, 0)); // the machine did not move: not looked at
        changes.observe(300, 3.0 * later, &vars(2, 9));
        let log: Vec<(&str, &BasicValue)> = changes.log().map(|a| (a.name.as_str(), &a.value)).collect();
        assert_eq!(log, [("v%(1,0)", &BasicValue::Integer(9)), ("n%", &BasicValue::Integer(2))]);
        assert!(changes.is_latest(changes.log().next().unwrap()));
        assert!(!changes.is_latest(changes.log().nth(1).unwrap()));
        assert_eq!(changes.heat("v%(1,0)"), 1.0);
        assert_eq!(changes.array_heat("v%"), 1.0);
        assert!(changes.heat("n%") > 0.0 && changes.heat("n%") < 1.0);
        assert_eq!(changes.heat("v%(0,0)"), 0.0);
        for clock in 1..=MOVES {
            changes.observe(300 + clock, (3 + clock) as f64 * later, &vars(2, 9));
        }
        assert_eq!(changes.heat("v%(1,0)"), 0.0, "cooled down");
        // a reset: seen again from scratch
        changes.observe(50, 100.0 * later, &vars(7, 7));
        assert_eq!((changes.log().count(), changes.heat("n%")), (0, 0.0));
    }
}

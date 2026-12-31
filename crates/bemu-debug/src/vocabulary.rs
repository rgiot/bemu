//! The names an expression holds (a breakpoint's condition, a counter's trigger, a watch): what
//! may be typed at a place of it, and what each name is: where it comes from, and its role.

use std::ops::Range;

use bemu_base::symbols::SymbolTable;

use crate::condition::{is_label_char, is_taken, label_address, Constant, OPERATORS};
use crate::counters::{is_system, CounterBank, CounterId, VariableId};

/// What may be typed at a place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Word {
    pub text: String,
    /// What it is, in a line.
    pub role: String,
}

/// What may be typed at the end of a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposals {
    /// Where the word being typed starts, the end of the text without one.
    pub start: usize,
    pub words: Vec<Word>,
    /// A value ends before that word: an operator is expected, or the end.
    pub after_value: bool,
}

/// The most labels proposed at once.
const LABELS: usize = 200;

const FUNCTIONS: [(&str, &str); 2] = [
    (
        "PEEK(",
        "Function: the byte at an address, as the Z80 sees the memory",
    ),
    (
        "DEEK(",
        "Function: the word at an address, its low byte first",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Name,
    /// `AND`, `MOD`...
    Operator,
    Number,
    Sign,
}

struct Token {
    at: Range<usize>,
    kind: Kind,
    /// A value ends just before it.
    after_value: bool,
}

/// The words and the signs of `text`, and whether a value ends it.
fn tokens(text: &str) -> (Vec<Token>, bool) {
    let mut tokens = Vec::new();
    let mut after_value = false;
    let mut at = 0;
    let run = |from: usize| {
        text[from..]
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .map_or(text.len(), |end| from + end)
    };
    while let Some(c) = text[at..].chars().next() {
        let next = at + c.len_utf8();
        let (kind, end) = match c {
            _ if c.is_whitespace() => {
                at = next;
                continue;
            }
            '0'..='9' => (Kind::Number, run(at)),
            // (after a value, `&` and `%` are operators)
            '&' | '#' | '$' | '%' if !after_value => (Kind::Number, run(next)),
            _ if c.is_ascii_alphabetic() || matches!(c, '_' | '.' | '@') => {
                let mut end = text[at..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || is_label_char(c)))
                    .map_or(text.len(), |end| at + end);
                // the other set: AF'
                if text[end..].starts_with('\'') && Constant::role_of(&text[at..=end]).is_some() {
                    end += 1;
                }
                let operator = OPERATORS
                    .iter()
                    .any(|(word, _)| word.eq_ignore_ascii_case(&text[at..end]));
                (if operator { Kind::Operator } else { Kind::Name }, end)
            }
            _ => (Kind::Sign, next),
        };
        tokens.push(Token {
            at: at..end,
            kind,
            after_value,
        });
        after_value = matches!(kind, Kind::Name | Kind::Number) || c == ')';
        at = end;
    }
    (tokens, after_value)
}

/// What may be typed after `before`, the start of an expression: the operators after a value, the
/// names else, the counters and the variables first, and the labels that start as the word does.
/// Nothing in a number. The names of an `access`
/// (`VALUE`...) are only those of a memory or I/O breakpoint.
pub fn proposals(before: &str, bank: &CounterBank, access: bool) -> Proposals {
    let (tokens, ended) = tokens(before);
    let (start, after_value) = match tokens.last() {
        Some(last) if last.at.end == before.len() && last.kind != Kind::Sign => {
            if last.kind == Kind::Number {
                return Proposals {
                    start: before.len(),
                    words: Vec::new(),
                    after_value: ended,
                };
            }
            (last.at.start, last.after_value)
        }
        _ => (before.len(), ended),
    };
    let word = |(text, role): (&str, &str)| Word {
        text: text.to_owned(),
        role: role.to_owned(),
    };
    let words = if after_value {
        OPERATORS
            .into_iter()
            .filter(|(text, _)| *text != "NOT")
            .map(word)
            .collect()
    } else {
        let counters = bank.counters().into_iter().map(|id| Word {
            text: bank.name(id).to_owned(),
            role: counter_role(bank, id),
        });
        let variables = bank.variables().into_iter().map(|id| Word {
            text: bank.variable_name(id).to_owned(),
            role: variable_role(bank, id),
        });
        let not = OPERATORS.into_iter().filter(|(text, _)| *text == "NOT");
        counters
            .chain(variables)
            .chain(FUNCTIONS.into_iter().chain(not).map(word))
            .chain(
                Constant::roles()
                    .filter(|(name, _)| access || !is_of_access(name))
                    .map(word),
            )
            .chain(labels(&before[start..], bank))
            .collect()
    };
    Proposals {
        start,
        words,
        after_value,
    }
}

/// The labels that start as `typed` does, whatever the case; none before a letter is typed.
fn labels(typed: &str, bank: &CounterBank) -> Vec<Word> {
    let (dot, typed) = match typed.strip_prefix('.') {
        Some(typed) => (".", typed),
        None => ("", typed),
    };
    if typed.is_empty() {
        return Vec::new();
    }
    let labels = bank.labels();
    let of = |table: &SymbolTable| {
        let mut words: Vec<_> = table
            .iter()
            .filter(|(name, _)| {
                name.get(..typed.len())
                    .is_some_and(|start| start.eq_ignore_ascii_case(typed))
            })
            .filter_map(|(name, _)| {
                let other =
                    is_taken(name) || bank.counter(name).is_some() || bank.variable(name).is_some();
                let text = format!("{}{name}", if other { "." } else { dot });
                let role = label_role(&text, labels)?;
                Some(Word { text, role })
            })
            .collect();
        words.sort_by(|a, b| a.text.cmp(&b.text));
        words
    };
    let mut words = of(labels);
    words.extend(labels.firmware().map(of).unwrap_or_default());
    words.truncate(LABELS);
    words
}

fn label_role(name: &str, labels: &SymbolTable) -> Option<String> {
    let address = label_address(name, labels)?;
    let own = labels.own_name_at(address).is_some();
    let what = if own { "Label" } else { "Firmware" };
    Some(format!("{what}: the address 0x{address:04X}"))
}

fn is_of_access(name: &str) -> bool {
    matches!(name, "ADDRESS" | "VALUE" | "OLDVALUE")
}

/// What `name` is, `None` when nothing has it: a value of the machine, a counter, a variable, a
/// function, an operator, a label.
pub fn role(name: &str, bank: &CounterBank) -> Option<String> {
    if let Some(id) = bank.counter(name) {
        return Some(counter_role(bank, id));
    }
    if let Some(id) = bank.variable(name) {
        return Some(variable_role(bank, id));
    }
    let word = OPERATORS
        .into_iter()
        .chain(FUNCTIONS)
        .find(|(word, _)| word.trim_end_matches('(').eq_ignore_ascii_case(name));
    word.map(|(_, role)| role)
        .or_else(|| Constant::role_of(name))
        .map(str::to_owned)
        .or_else(|| label_role(name, bank.labels()))
}

fn counter_role(bank: &CounterBank, id: CounterId) -> String {
    let whose = if is_system(id) {
        "Counter of the debugger"
    } else {
        "Your counter"
    };
    let Some(definition) = bank.definition(id) else {
        return whose.to_owned();
    };
    let mut role = format!("{whose}: up at {}", bank.told(&definition.counts));
    if let Some(reset) = &definition.reset {
        role.push_str(&format!(", back to 0 at {}", bank.told(reset)));
    }
    if let Some(backup) = definition.backup {
        role.push_str(&format!(", kept then in {}", bank.variable_name(backup)));
    }
    role
}

fn variable_role(bank: &CounterBank, id: VariableId) -> String {
    let writers: Vec<_> = bank
        .counters()
        .into_iter()
        .filter(|counter| {
            bank.definition(*counter)
                .is_some_and(|d| d.backup == Some(id))
        })
        .collect();
    let mut role = match writers.as_slice() {
        [] => "Variable, written by hand".to_owned(),
        writers => {
            let whose = if writers.iter().all(|id| is_system(*id)) {
                "Variable of the debugger"
            } else {
                "Variable"
            };
            let names: Vec<_> = writers.iter().map(|id| bank.name(*id)).collect();
            format!("{whose}: what {} had at its last reset", names.join(" or "))
        }
    };
    if bank.variable_value(id).is_none() {
        role.push_str(" (nothing yet)");
    }
    role
}

/// The name at the byte `at` of the expression `text` (or that ends there).
pub fn name_at(text: &str, at: usize) -> Option<&str> {
    let (tokens, _) = tokens(text);
    let token = tokens.into_iter().find(|token| {
        matches!(token.kind, Kind::Name | Kind::Operator)
            && (token.at.start..=token.at.end).contains(&at)
    })?;
    Some(&text[token.at])
}

/// Each name of the expression `text` with what it is, a line each.
pub fn explained(text: &str, bank: &CounterBank) -> String {
    let (tokens, _) = tokens(text);
    let mut lines: Vec<String> = Vec::new();
    for token in tokens.into_iter().filter(|token| token.kind == Kind::Name) {
        let name = &text[token.at];
        if let Some(role) = role(name, bank) {
            let line = format!("{name}: {role}");
            if !lines.contains(&line) {
                lines.push(line);
            }
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::condition::Condition;

    fn texts(before: &str, access: bool) -> (usize, Vec<String>) {
        let mut bank = CounterBank::default();
        bank.define_as("lines on line reset vsync backup size")
            .unwrap();
        let found = proposals(before, &bank, access);
        let typed = before[found.start..].to_ascii_uppercase();
        let words = found.words.into_iter().map(|word| word.text);
        let mut words: Vec<_> = words
            .filter(|word| word.to_ascii_uppercase().starts_with(&typed))
            .collect();
        words.sort();
        (found.start, words)
    }

    #[test]
    fn what_may_come_next_is_proposed() {
        let list = |words: &[&str]| {
            words
                .iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            texts("li", false),
            (0, list(&["LINECOUNT", "LINECYCLE", "lines"]))
        );
        assert_eq!(texts("A = 1 AND siz", false), (10, list(&["size"])));
        assert_eq!(texts("peek(h", false), (5, list(&["H", "H'", "HL", "HL'"])));
        assert_eq!(texts("NOT pe", false), (4, list(&["PEEK("])));
        // after a value, what goes on
        assert_eq!(texts("A ", false), (2, list(&["AND", "MOD", "OR", "XOR"])));
        assert_eq!(texts("(A + 1) a", false), (8, list(&["AND"])));
        assert_eq!(texts("AF' x", false), (4, list(&["XOR"])));
        // a number is not a name, an operator is not a number
        for number in ["PC = &", "PC = &C", "PC = &AD", "PC = 0xC", "12", "A = #B"] {
            assert!(texts(number, false).1.is_empty(), "{number}");
        }
        assert_eq!(texts("A & crtcs", false), (4, list(&["CRTCSEL"])));
        // what only an access has
        assert_eq!(texts("ol", false).1, list(&[]));
        assert_eq!(texts("ol", true).1, list(&["OLDVALUE"]));
        assert_eq!(texts("é", false), (2, texts("", false).1));
    }

    /// Whatever is proposed for a value is one that can be read, and has a role.
    #[test]
    fn what_is_proposed_is_read() {
        let mut bank = CounterBank::default();
        bank.define_as("lines on line reset vsync backup size")
            .unwrap();
        for word in proposals("", &bank, true).words {
            let text = match word.text.as_str() {
                "NOT" => "NOT 1".to_owned(),
                call if call.ends_with('(') => format!("{call}0)"),
                name => name.to_owned(),
            };
            Condition::parse_with(&text, &bank).unwrap();
            let name = word.text.trim_end_matches('(');
            assert_eq!(role(name, &bank).as_ref(), Some(&word.role), "{name}");
            assert!(!word.role.is_empty() && !word.role.contains('\n'), "{name}");
        }
        for word in proposals("A ", &bank, true).words {
            Condition::parse_with(&format!("A {} 1", word.text), &bank).unwrap();
        }
    }

    #[test]
    fn labels_are_proposed_and_told() {
        let mut table = SymbolTable::default();
        for (name, address) in [("routine", 0x4000), ("Main.loop", 0x4010), ("a", 1)] {
            table.insert(name, address);
        }
        table.set_firmware(bemu_base::symbols::firmware_names(
            bemu_base::model::CpcModel::Cpc6128,
        ));
        let mut bank = CounterBank::default();
        bank.set_labels(std::sync::Arc::new(table));
        let named = |before: &str, name: &str| {
            let found = proposals(before, &bank, false);
            found
                .words
                .iter()
                .any(|word| word.text == name)
                .then_some(found.start)
        };
        assert_eq!(named("PC = ro", "routine"), Some(5));
        assert_eq!(named("PC = .ro", ".routine"), Some(5));
        assert_eq!(named("PC = main.l", "Main.loop"), Some(5));
        assert_eq!(named("PC = txt_o", "TXT_OUTPUT"), Some(5));
        assert_eq!(named("HL = a", ".a"), Some(5), "A is the register");
        assert_eq!(named("PC = ", "routine"), None, "a letter is typed first");
        assert_eq!(named("PC ", "routine"), None);
        for word in proposals("PC = t", &bank, false).words {
            let name = word.text.trim_end_matches('(');
            assert_eq!(role(name, &bank).as_deref(), Some(&*word.role), "{name}");
        }
        let role = |name| role(name, &bank).unwrap();
        assert_eq!(role("ROUTINE"), "Label: the address 0x4000");
        assert_eq!(role("txt_output"), "Firmware: the address 0xBB5A");
        assert!(role("a").starts_with("Z80") && role(".a").starts_with("Label"));
        assert_eq!(name_at("PC = main.loop + 1", 7), Some("main.loop"));
    }

    #[test]
    fn a_name_tells_its_origin_and_its_role() {
        let mut bank = CounterBank::default();
        bank.define_as("lines on line reset vsync backup size")
            .unwrap();
        bank.set("limit", 3).unwrap();
        let role = |name| role(name, &bank);
        assert_eq!(
            role("LINES").unwrap(),
            "Your counter: up at line, back to 0 at vsync, kept then in size"
        );
        assert_eq!(
            role("size").unwrap(),
            "Variable: what lines had at its last reset (nothing yet)"
        );
        assert_eq!(role("limit").unwrap(), "Variable, written by hand");
        assert!(role("vsync_lines_last")
            .unwrap()
            .starts_with("Variable of the debugger: what VSYNC_LINES_ELAPSED"));
        assert!(role("CrtcR9").unwrap().starts_with("CRTC"));
        assert_eq!(role("nothing"), None);
        let text = "AF' = 1 AND limit > PC";
        assert_eq!(name_at(text, 1), Some("AF'"));
        assert_eq!(name_at(text, 3), Some("AF'"));
        assert_eq!((name_at(text, 5), name_at(text, 14)), (None, Some("limit")));
        assert_eq!(name_at("PC = &AF", 7), None);
        let told = explained("PC = 1 OR PC = limit", &bank);
        assert_eq!(told.lines().count(), 2, "{told}");
    }
}

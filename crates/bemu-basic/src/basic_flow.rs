//! Where a BASIC program goes: the jumps written in it (`GOTO`, `GOSUB`, a `THEN` / `ELSE`
//! line, `ON ... GOTO`, `RESUME`), the `FOR` each `NEXT` loops back to and the `WHILE` each
//! `WEND` does, for the BASIC debugger's arrows; and, while it runs, where its `NEXT`s, `WEND`s
//! and `RETURN`s will go back to (the interpreter's stack).
//!
//! The pairs are read as written, in the program's order: the interpreter pairs them as it runs
//! (a `NEXT` reached through a `GOTO` may close another `FOR`), the stack tells which it did.

pub use bemu_api::{BasicStackEntry, BasicStackKind, BasicValue};

use crate::basic_program::ListedLine;

/// A statement of a listing: its line's index and its own in the line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct StatementRef {
    pub line: usize,
    pub statement: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FlowKind {
    /// `GOTO`, a `THEN` / `ELSE` line, `ON ... GOTO`, `RESUME`, `ON ERROR GOTO`.
    Goto,
    /// `GOSUB`, `ON ... GOSUB`, an event's (`EVERY`, `AFTER`, `ON BREAK GOSUB`).
    Gosub,
    /// From a `NEXT` back to its `FOR`.
    ForNext,
    /// From a `WEND` back to its `WHILE`.
    WhileWend,
}

/// A link from a statement to another.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlowLink {
    pub kind: FlowKind,
    pub from: StatementRef,
    pub to: StatementRef,
}

/// A word, number or sign of a statement, strings and remarks left out.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// A keyword or variable name, upper-cased.
    Word(String),
    Number(u32),
    Sign(char),
}

/// The tokens of a statement's text, up to a `REM` or `'`.
fn tokens(text: &str) -> Vec<Token> {
    let chars: Vec<char> = text.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            // a string, up to its quote or the end
            i += 1;
            while i < chars.len() && chars[i] != '"' {
                i += 1;
            }
            i += 1;
        } else if c == '\'' {
            break;
        } else if c.is_ascii_digit() {
            let start = i;
            while i < chars.len() && chars[i].is_ascii_digit() {
                i += 1;
            }
            let digits: String = chars[start..i].iter().collect();
            // a real (1.5, 1E3): not a line number
            if i < chars.len() && matches!(chars[i], '.' | 'E' | 'e') {
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '.') {
                    i += 1;
                }
                tokens.push(Token::Sign('#'));
            } else {
                tokens.push(digits.parse().map_or(Token::Sign('#'), Token::Number));
            }
        } else if c == '&' {
            // a hexadecimal or binary number
            i += 1;
            while i < chars.len() && chars[i].is_ascii_alphanumeric() {
                i += 1;
            }
            tokens.push(Token::Sign('#'));
        } else if c.is_ascii_alphabetic() {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '.') {
                i += 1;
            }
            if i < chars.len() && matches!(chars[i], '$' | '%' | '!') {
                i += 1;
            }
            let word = chars[start..i].iter().collect::<String>().to_ascii_uppercase();
            if word == "REM" {
                break;
            }
            tokens.push(Token::Word(word));
        } else {
            if !c.is_whitespace() {
                tokens.push(Token::Sign(c));
            }
            i += 1;
        }
    }
    tokens
}

/// The line numbers a statement jumps to, each with how.
fn jumps(tokens: &[Token]) -> Vec<(FlowKind, u32)> {
    let mut jumps = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let Token::Word(word) = token else { continue };
        let kind = match word.as_str() {
            "GOSUB" => FlowKind::Gosub,
            "GOTO" | "THEN" | "ELSE" | "RESUME" => FlowKind::Goto,
            _ => continue,
        };
        // a number, or numbers separated by commas (ON ... GOTO)
        let mut rest = tokens[i + 1..].iter();
        while let Some(Token::Number(number)) = rest.next() {
            jumps.push((kind, *number));
            if rest.next() != Some(&Token::Sign(',')) {
                break;
            }
        }
    }
    jumps
}

/// The links of the program `lines` (see the module's documentation).
pub fn links(lines: &[ListedLine]) -> Vec<FlowLink> {
    let index_of = |number: u32| lines.iter().position(|line| u32::from(line.number) == number);
    let mut links = Vec::new();
    // the FORs (with their variable) and WHILEs opened, innermost last
    let mut fors: Vec<(Option<String>, StatementRef)> = Vec::new();
    let mut whiles: Vec<StatementRef> = Vec::new();
    for (line_index, line) in lines.iter().enumerate() {
        for (statement_index, statement) in line.statements.iter().enumerate() {
            let here = StatementRef {
                line: line_index,
                statement: statement_index,
            };
            let tokens = tokens(&statement.text);
            for (kind, number) in jumps(&tokens) {
                if let Some(target) = index_of(number) {
                    links.push(FlowLink {
                        kind,
                        from: here,
                        to: StatementRef {
                            line: target,
                            statement: 0,
                        },
                    });
                }
            }
            for (i, token) in tokens.iter().enumerate() {
                let Token::Word(word) = token else { continue };
                match word.as_str() {
                    "FOR" => {
                        let variable = match tokens.get(i + 1) {
                            Some(Token::Word(name)) => Some(base_name(name)),
                            _ => None,
                        };
                        fors.push((variable, here));
                    }
                    "NEXT" => {
                        // NEXT, or NEXT a, b, ...: each closes its FOR (and those opened inside)
                        let mut variables = Vec::new();
                        let mut rest = tokens[i + 1..].iter();
                        while let Some(Token::Word(name)) = rest.next() {
                            variables.push(base_name(name));
                            if rest.next() != Some(&Token::Sign(',')) {
                                break;
                            }
                        }
                        if variables.is_empty() {
                            if let Some((_, start)) = fors.pop() {
                                links.push(FlowLink { kind: FlowKind::ForNext, from: here, to: start });
                            }
                        }
                        for variable in variables {
                            let Some(at) = fors
                                .iter()
                                .rposition(|(name, _)| name.as_deref() == Some(variable.as_str()))
                            else {
                                continue;
                            };
                            let start = fors[at].1;
                            fors.truncate(at);
                            links.push(FlowLink { kind: FlowKind::ForNext, from: here, to: start });
                        }
                    }
                    "WHILE" => whiles.push(here),
                    "WEND" => {
                        if let Some(start) = whiles.pop() {
                            links.push(FlowLink { kind: FlowKind::WhileWend, from: here, to: start });
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    links
}

/// A variable's name without its type mark: `I%` and `I` name the same FOR variable as far as
/// a NEXT written without the mark goes.
fn base_name(name: &str) -> String {
    name.trim_end_matches(['$', '%', '!']).to_owned()
}

/// The statement holding the address `addr`: from its `:` (or the line number before it) to
/// the `:` or end after it, the later statement when it is both one's end and the next one's
/// start.
pub fn locate(lines: &[ListedLine], addr: u16) -> Option<StatementRef> {
    let mut found = None;
    for (line_index, line) in lines.iter().enumerate() {
        for (statement_index, statement) in line.statements.iter().enumerate() {
            if (statement.addr..=statement.end).contains(&addr) {
                found = Some(StatementRef {
                    line: line_index,
                    statement: statement_index,
                });
            }
        }
    }
    found
}

/// What a `NEXT`, `WEND` or `RETURN` of the running program will do: an entry of the
/// interpreter's stack, where it was opened and where it goes back to.
#[derive(Debug, Clone, PartialEq)]
pub struct Return {
    pub kind: BasicStackKind,
    /// The statement of its `FOR`, `WHILE` or `GOSUB` (none in direct mode or when not found).
    pub opened_at: Option<StatementRef>,
    /// Where the interpreter goes on: the statement after the `FOR` (a `NEXT` looping), after
    /// the `GOSUB` (`RETURN`); for a `WHILE`, its `WEND`, where the loop ends.
    pub resumes_at: Option<StatementRef>,
    pub entry: BasicStackEntry,
}

/// The returns of the stack `stack` (innermost first), in the program `lines`.
pub fn returns(lines: &[ListedLine], stack: &[BasicStackEntry]) -> Vec<Return> {
    stack
        .iter()
        .map(|entry| {
            // a FOR or GOSUB keeps the end of its statement: the next one is where it goes on
            let ending = ending_at(lines, entry.resume);
            let resumes_at = match entry.kind {
                BasicStackKind::For | BasicStackKind::Gosub => {
                    ending.and_then(|at| next(lines, at)).or_else(|| locate(lines, entry.resume))
                }
                BasicStackKind::While => locate(lines, entry.resume),
            };
            // a WHILE: the first statement of its line naming it
            let opened_at = match entry.kind {
                BasicStackKind::For | BasicStackKind::Gosub => {
                    ending.or_else(|| resumes_at.and_then(|at| previous(lines, at)))
                }
                BasicStackKind::While => entry.line.and_then(|number| {
                    let line = lines.iter().position(|l| l.number == number)?;
                    let statement = lines[line]
                        .statements
                        .iter()
                        .position(|s| tokens(&s.text).contains(&Token::Word("WHILE".into())))?;
                    Some(StatementRef { line, statement })
                }),
            };
            Return {
                kind: entry.kind,
                opened_at,
                resumes_at,
                entry: entry.clone(),
            }
        })
        .collect()
}

/// The statement ending at `addr` (its `:` or the 0 ending its line).
fn ending_at(lines: &[ListedLine], addr: u16) -> Option<StatementRef> {
    lines.iter().enumerate().find_map(|(line, l)| {
        let statement = l.statements.iter().position(|s| s.end == addr)?;
        Some(StatementRef { line, statement })
    })
}

/// The statement after `at` in the program.
fn next(lines: &[ListedLine], at: StatementRef) -> Option<StatementRef> {
    if at.statement + 1 < lines[at.line].statements.len() {
        return Some(StatementRef {
            statement: at.statement + 1,
            ..at
        });
    }
    let line = (at.line + 1..lines.len()).find(|&l| !lines[l].statements.is_empty())?;
    Some(StatementRef { line, statement: 0 })
}

/// The statement before `at` in the program.
fn previous(lines: &[ListedLine], at: StatementRef) -> Option<StatementRef> {
    if at.statement > 0 {
        return Some(StatementRef {
            statement: at.statement - 1,
            ..at
        });
    }
    let line = at.line.checked_sub(1)?;
    let statement = lines[line].statements.len().checked_sub(1)?;
    Some(StatementRef { line, statement })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::basic_program::ListedStatement;

    /// Lines of statements (`:` between them), at made-up addresses.
    fn program(source: &[(u16, &str)]) -> Vec<ListedLine> {
        let mut addr = 0x170;
        source
            .iter()
            .map(|(number, text)| {
                let statements = text
                    .split(':')
                    .enumerate()
                    .map(|(i, text)| {
                        let start = addr;
                        addr += text.len() as u16 + 1;
                        ListedStatement {
                            addr: start,
                            end: addr,
                            colon: i > 0,
                            text: text.trim().to_owned(),
                            vars: Vec::new(),
                        }
                    })
                    .collect();
                addr += 4;
                ListedLine {
                    addr: addr - 4,
                    number: *number,
                    length: 0,
                    tokens: Vec::new(),
                    statements,
                    hidden: None,
                }
            })
            .collect()
    }

    fn at(line: usize, statement: usize) -> StatementRef {
        StatementRef { line, statement }
    }

    fn link(kind: FlowKind, from: StatementRef, to: StatementRef) -> FlowLink {
        FlowLink { kind, from, to }
    }

    #[test]
    fn jumps_and_loops_are_linked() {
        let lines = program(&[
            (10, "CLEAR:FOR d=0 TO 12:FOR n=0 TO 63:READ v1(d,n):NEXT n,d"),
            (20, "IF a THEN 40 ELSE GOSUB 50"),
            (30, "ON x GOTO 10,40, 99:PRINT \"GOTO 10\":REM GOTO 20"),
            (40, "WHILE a:a=a-1:WEND:GOTO 30"),
            (50, "FOR i%=1 TO 2:NEXT:RETURN"),
        ]);
        assert_eq!(
            links(&lines),
            vec![
                link(FlowKind::ForNext, at(0, 4), at(0, 2)),
                link(FlowKind::ForNext, at(0, 4), at(0, 1)),
                link(FlowKind::Goto, at(1, 0), at(3, 0)),
                link(FlowKind::Gosub, at(1, 0), at(4, 0)),
                // 99 is not a line of the program; strings and remarks are not read
                link(FlowKind::Goto, at(2, 0), at(0, 0)),
                link(FlowKind::Goto, at(2, 0), at(3, 0)),
                link(FlowKind::WhileWend, at(3, 2), at(3, 0)),
                link(FlowKind::Goto, at(3, 3), at(2, 0)),
                link(FlowKind::ForNext, at(4, 1), at(4, 0)),
            ]
        );
    }

    #[test]
    fn a_next_naming_an_outer_loop_closes_the_inner_ones() {
        let lines = program(&[(10, "FOR i=1 TO 2:FOR j=1 TO 3:NEXT i:NEXT")]);
        // NEXT i closes both; the last NEXT has no FOR left
        assert_eq!(links(&lines), vec![link(FlowKind::ForNext, at(0, 2), at(0, 0))]);
    }

    #[test]
    fn numbers_that_are_not_lines_are_not_jumps() {
        let lines = program(&[(10, "GOTO 1.5"), (20, "x=&10:GOTO 10")]);
        assert_eq!(links(&lines), vec![link(FlowKind::Goto, at(1, 1), at(0, 0))]);
    }

    #[test]
    fn the_stack_tells_where_the_loops_go_back() {
        let lines = program(&[(10, "CLEAR:FOR d=0 TO 12:READ a:NEXT"), (20, "GOSUB 30:END"), (30, "RETURN")]);
        let for_entry = BasicStackEntry {
            kind: BasicStackKind::For,
            addr: 0,
            line: Some(10),
            // the end of FOR d=0 TO 12
            resume: lines[0].statements[1].end,
            detail: Some(0x1234),
        };
        let gosub = BasicStackEntry {
            kind: BasicStackKind::Gosub,
            resume: lines[1].statements[0].end,
            line: Some(20),
            detail: Some(0),
            ..for_entry.clone()
        };
        let returns = returns(&lines, &[gosub, for_entry]);
        assert_eq!(
            returns.iter().map(|r| (r.opened_at, r.resumes_at)).collect::<Vec<_>>(),
            vec![(Some(at(1, 0)), Some(at(1, 1))), (Some(at(0, 1)), Some(at(0, 2)))]
        );
    }
}

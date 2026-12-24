//! What cpclib-bndbuild's tools print, kept.

use std::sync::Mutex;

use cpclib_bndbuild::event::{BndBuilderEvent, BndBuilderObserver};

/// The lines a tool printed so far.
#[derive(Debug, Default)]
pub(crate) struct Output(Mutex<Vec<String>>);

impl Output {
    pub(crate) fn lines(&self) -> Vec<String> {
        self.0.lock().map(|lines| lines.clone()).unwrap_or_default()
    }

    pub(crate) fn push(&self, text: &str) {
        if let Ok(mut lines) = self.0.lock() {
            lines.extend(
                plain(text)
                    .lines()
                    .filter(|l| !l.trim().is_empty())
                    .map(str::to_owned),
            );
        }
    }
}

/// `text` without the terminal's colours (`ESC [ ... letter`).
pub(crate) fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
        } else if chars.next() == Some('[') {
            chars.by_ref().find(|c| ('@'..='~').contains(c));
        }
    }
    out
}

impl cpclib_bndbuild::cpclib_common::event::EventObserver for Output {
    fn emit_stdout(&self, s: &str) {
        self.push(s);
    }

    fn emit_stderr(&self, s: &str) {
        self.push(s);
    }
}

impl BndBuilderObserver for Output {
    fn update(&self, _event: BndBuilderEvent) {}
}

#[cfg(test)]
mod test {
    #[test]
    fn colours_are_removed() {
        assert_eq!(super::plain("\x1b[1;31merror\x1b[0m: x"), "error: x");
    }
}

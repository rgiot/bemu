//! What may be typed where the cursor is, whoever proposes it: the language server, the names of
//! the expressions.

/// Something that may be typed at a place of a text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub label: String,
    /// What it is, in a few words.
    pub detail: String,
    /// What is typed, its lines but the first to be indented as the line it goes in.
    pub insert: String,
    /// Where the cursor goes, in bytes of `insert`.
    pub cursor: usize,
}

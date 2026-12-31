//! The conditions of the breakpoints: read once by a parser made with winnow, into a short code
//! that a stack runs, with no name nor text left in it.

use crate::counters::{CounterBank, CounterId, VariableId, SYSTEM_COUNTERS, SYSTEM_VARIABLES};
use bemu_base::symbols::SymbolTable;
use cpclib_common::winnow::ascii::multispace0;
use cpclib_common::winnow::combinator::{alt, delimited, expression, opt, preceded, Infix, Prefix};
use cpclib_common::winnow::error::{ContextError, ErrMode};
use cpclib_common::winnow::stream::Stream;
use cpclib_common::winnow::token::{one_of, take_while};
use cpclib_common::winnow::{Parser, Stateful};

/// What the emulator gives a condition to read: the machine's own values, which nothing else
/// writes (constants, as the counters and the variables of a [`CounterBank`] are not).
macro_rules! constants {
    ($($constant:ident $name:literal $role:literal,)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum Constant {
            $($constant,)*
            /// A register of the CRTC, `CRTCR0` to `CRTCR17`.
            CrtcR(u8),
        }

        impl Constant {
            const ROLES: &'static [(&'static str, &'static str)] = &[$(($name, $role),)*];

            /// The one named `name`, in upper case.
            fn named(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Constant::$constant),)*
                    "ADDR" => Some(Constant::Address),
                    // As ACE's own documentation spells it.
                    "LOWERRROMON" => Some(Constant::LowerRomOn),
                    _ => {
                        let number = name.strip_prefix("CRTCR")?;
                        let register = number.parse::<u8>().ok().filter(|register| *register < 18)?;
                        // (`CRTCR01` is not a name)
                        (number == register.to_string()).then_some(Constant::CrtcR(register))
                    }
                }
            }
        }
    };
}

constants! {
    A "A" "Z80: the accumulator, A",
    F "F" "Z80: the flags, F",
    B "B" "Z80: the register B",
    C "C" "Z80: the register C",
    D "D" "Z80: the register D",
    E "E" "Z80: the register E",
    H "H" "Z80: the register H",
    L "L" "Z80: the register L",
    I "I" "Z80: I, the high byte of the interrupt table's address (IM 2)",
    R "R" "Z80: R, the refresh counter",
    Ixh "IXH" "Z80: the high byte of IX",
    Ixl "IXL" "Z80: the low byte of IX",
    Iyh "IYH" "Z80: the high byte of IY",
    Iyl "IYL" "Z80: the low byte of IY",
    Af "AF" "Z80: A and the flags, a word",
    Bc "BC" "Z80: B and C, a word",
    De "DE" "Z80: D and E, a word",
    Hl "HL" "Z80: H and L, a word",
    Ix "IX" "Z80: the index register IX",
    Iy "IY" "Z80: the index register IY",
    Sp "SP" "Z80: the stack pointer",
    Pc "PC" "Z80: the address of the instruction about to run",
    A2 "A'" "Z80: the other set's A (EXX, EX AF,AF')",
    F2 "F'" "Z80: the other set's F (EXX, EX AF,AF')",
    B2 "B'" "Z80: the other set's B (EXX, EX AF,AF')",
    C2 "C'" "Z80: the other set's C (EXX, EX AF,AF')",
    D2 "D'" "Z80: the other set's D (EXX, EX AF,AF')",
    E2 "E'" "Z80: the other set's E (EXX, EX AF,AF')",
    H2 "H'" "Z80: the other set's H (EXX, EX AF,AF')",
    L2 "L'" "Z80: the other set's L (EXX, EX AF,AF')",
    Af2 "AF'" "Z80: the other set's AF (EXX, EX AF,AF')",
    Bc2 "BC'" "Z80: the other set's BC (EXX, EX AF,AF')",
    De2 "DE'" "Z80: the other set's DE (EXX, EX AF,AF')",
    Hl2 "HL'" "Z80: the other set's HL (EXX, EX AF,AF')",
    Iff1 "IFF1" "Z80: 1 when interrupts are enabled",
    Iff2 "IFF2" "Z80: IFF1 as it was before an NMI",
    Im "IM" "Z80: the interrupt mode, 0 to 2",
    Address "ADDRESS" "Access of a memory or I/O breakpoint: the address read or written",
    Value "VALUE" "Access of a memory or I/O breakpoint: the byte read or written",
    OldValue "OLDVALUE" "Access of a memory or I/O breakpoint: the byte of RAM a write replaced",
    FlagZ "FLAGZ" "Z80: 1 when the zero flag is set",
    FlagNz "FLAGNZ" "Z80: 1 when the zero flag is not set",
    FlagC "FLAGC" "Z80: 1 when the carry is set",
    FlagNc "FLAGNC" "Z80: 1 when the carry is not set",
    FlagP "FLAGP" "Z80: 1 when positive (the sign flag is not set)",
    FlagM "FLAGM" "Z80: 1 when negative (the sign flag is set)",
    FlagPo "FLAGPO" "Z80: 1 when the parity is odd, or without overflow",
    FlagPe "FLAGPE" "Z80: 1 when the parity is even, or with overflow",
    C0 "C0" "CRTC: C0, the character in the line",
    C3h "C3H" "CRTC: C3h, how far the HSYNC is, in characters",
    C3v "C3V" "CRTC: C3v, how far the VSYNC is, in lines",
    C4 "C4" "CRTC: C4, the character row in the frame",
    C5 "C5" "CRTC: C5, the line in the vertical adjustment",
    C9 "C9" "CRTC: C9, the line in the character row",
    CrtcSel "CRTCSEL" "CRTC: the register selected",
    LineCount "LINECOUNT" "Beam: the line the monitor draws",
    LineCycle "LINECYCLE" "Beam: the NOP in that line, 0 to 63",
    MemPage "MEMPAGE" "Memory: the 64K page of the expansion chosen",
    MemBankMode "MEMBANKMODE" "Memory: how the 16K banks are mapped, 0 to 7",
    LowerRomOn "LOWERROMON" "Memory: 1 when the lower ROM is read",
    UpperRomOn "UPPERROMON" "Memory: 1 when the upper ROM is read",
    LowerRomNum "LOWERROMNUM" "Memory: the cartridge page the lower ROM is (CPC+)",
    UpperRomNum "UPPERROMNUM" "Memory: the number of the upper ROM selected",
    LowerRomAdr "LOWERROMADR" "Memory: where the lower ROM is read (CPC+)",
    AsicPageOn "ASICPAGEON" "Memory: 1 when the ASIC's registers are at &4000 (CPC+)",
    AsicPageOff "ASICPAGEOFF" "Memory: 1 when the ASIC's registers are not at &4000",
}

/// What each register of the CRTC is for.
const CRTC_REGISTERS: [(&str, &str); 18] = [
    ("CRTCR0", "CRTC: R0, the characters in a line, less 1"),
    ("CRTCR1", "CRTC: R1, the characters shown in a line"),
    ("CRTCR2", "CRTC: R2, the character where the HSYNC starts"),
    (
        "CRTCR3",
        "CRTC: R3, how long the HSYNC (and the VSYNC on some) lasts",
    ),
    ("CRTCR4", "CRTC: R4, the character rows in a frame, less 1"),
    ("CRTCR5", "CRTC: R5, the lines of the vertical adjustment"),
    ("CRTCR6", "CRTC: R6, the character rows shown"),
    (
        "CRTCR7",
        "CRTC: R7, the character row where the VSYNC starts",
    ),
    ("CRTCR8", "CRTC: R8, the interlace, and the skews on some"),
    ("CRTCR9", "CRTC: R9, the lines in a character row, less 1"),
    ("CRTCR10", "CRTC: R10, the line where the cursor starts"),
    ("CRTCR11", "CRTC: R11, the line where the cursor ends"),
    (
        "CRTCR12",
        "CRTC: R12, the high byte of the screen's address",
    ),
    ("CRTCR13", "CRTC: R13, the low byte of the screen's address"),
    (
        "CRTCR14",
        "CRTC: R14, the high byte of the cursor's address",
    ),
    ("CRTCR15", "CRTC: R15, the low byte of the cursor's address"),
    (
        "CRTCR16",
        "CRTC: R16, the high byte of the light pen's address",
    ),
    (
        "CRTCR17",
        "CRTC: R17, the low byte of the light pen's address",
    ),
];

impl Constant {
    /// The names, each with what it is: where it comes from, its role.
    pub fn roles() -> impl Iterator<Item = (&'static str, &'static str)> {
        Self::ROLES.iter().chain(&CRTC_REGISTERS).copied()
    }

    /// What `name` is (its case aside), if a constant has it.
    pub fn role_of(name: &str) -> Option<&'static str> {
        let name = match name.to_ascii_uppercase().as_str() {
            "ADDR" => "ADDRESS".to_owned(),
            "LOWERRROMON" => "LOWERROMON".to_owned(),
            name => name.to_owned(),
        };
        Self::roles()
            .find(|(known, _)| *known == name)
            .map(|(_, role)| role)
    }
}

/// A breakpoint condition: an expression on the machine state, true when
/// not 0.
///
/// The language is ACE's (see <https://roudoudou.com/ACE-DL/breakpoints.html>),
/// which basm, rasm and ACE write in snapshots, written like BASIC; the C
/// spellings of the same operators are accepted too. Case-insensitive.
///
/// - numbers: decimal, hexadecimal with `&`, `#`, `$`, `0x` or a trailing
///   `h`, binary with `%` or `&x`;
/// - the registers (`A`..`L`, `F`, `I`, `R`, `IXh`/`IXl`/`IYh`/`IYl`, `AF`,
///   `BC`, `DE`, `HL`, `IX`, `IY`, `SP`, `PC`, the alternate set `A'`..`HL'`),
///   `IFF1`, `IFF2`, `IM`, the flags `FlagZ`, `FlagNZ`, `FlagC`, `FlagNC`,
///   `FlagP`, `FlagM`, `FlagPO`, `FlagPE` (1 or 0);
/// - the CRTC: its counters `C0` (character), `C3H` (HSYNC width), `C3V`
///   (VSYNC height), `C4` (character row), `C5` (adjust), `C9` (raster line
///   in the row), its registers `CrtcR0`..`CrtcR17` and `CrtcSel`;
/// - the beam: `LineCount` (the raster line) and `LineCycle` (the
///   microsecond in it, 0-63);
/// - the debugger's counters and variables (bemu's extension), by their names: the user's, and the
///   system's, `VSYNC_NOPS_ELAPSED` and `VSYNC_LINES_ELAPSED` (the NOPs run and the lines the beam
///   started since the CRTC's last VSYNC), `VSYNC_NOPS_LAST` and `VSYNC_LINES_LAST` (what they had when it
///   reset them: the length of the frame before). A condition that reads a variable
///   nothing was written in yet does not hold;
/// - the memory: `MemPage` (the 64K expansion page), `MemBankMode` (the 16K
///   bank mapping mode, 0-7), `LowerROMOn`, `UpperROMOn`, `UpperROMNum`,
///   and for the Plus `LowerROMNum`, `LowerROMAdr`, `ASICPageOn` (0 here)
///   and `ASICPageOff` (1: no ASIC page is ever mapped);
/// - for memory/IO breakpoints the access's `ADDRESS` (`ADDR`) and `VALUE`, and, for a memory
///   write, `OLDVALUE` (the byte of RAM it replaced: `VALUE <> OLDVALUE` is a change; bemu's
///   extension);
/// - a label: its address (`PC = my_routine`), the firmware's names too (`PC = TXT_OUTPUT`). What
///   is above goes first; a dot before makes it a label whatever else has its name (`.a`);
/// - `peek(x)` / `deek(x)`: the byte / little-endian word at `x`, as the CPU
///   sees memory.
///
/// Operators, loosest first (BASIC's order, the C ones slotted in):
/// `||`; `&&`; `XOR`; `OR`; `AND`; `NOT`; `|`; `&`; `=` `==` `<>` `!=`;
/// `<` `<=` `>` `>=`; `<<` `>>`; `+` `-`; `MOD` `%`; `\` (integer
/// division); `*` `/`; the unary `-` `+` `!` `~`; `^` (power); parentheses.
///
/// As in BASIC, a comparison is -1 when true and 0 when false, and `AND`,
/// `OR`, `XOR` and `NOT` work on the bits - so `NOT (A = 1)` and
/// `A = 1 AND B = 2` mean what they say. `NOT` binds looser than the
/// comparisons (`NOT A = 1` is `NOT (A = 1)`); `^` is a power, not an
/// exclusive or (that is `XOR`). As in C, `&` and `|` bind looser than the
/// comparisons: `value & 0xC0 == 0x80` is `value & (0xC0 == 0x80)`, write
/// `(value & 0xC0) == 0x80`.
///
/// Arithmetic is on 64-bit integers; a division by 0 gives 0.
#[derive(Debug, Clone, PartialEq)]
pub struct Condition {
    source: String,
    code: Box<[Op]>,
    /// The most values its code has at once.
    depth: usize,
}

/// A step of the code of a condition: it takes its operands from the top of the stack, and puts
/// its result there.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Op {
    Number(i64),
    Constant(Constant),
    Counter(CounterId),
    Variable(VariableId),
    /// The address of a label, written at these bytes of the source.
    Label {
        from: u32,
        to: u32,
        address: u16,
    },
    Unary(Unary),
    Binary(Binary),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Unary {
    /// `!`: whether it is 0.
    IsZero,
    /// `~`, `NOT`: its bits inverted.
    Not,
    Negate,
    Peek,
    Deek,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Binary {
    Either,
    Both,
    Or,
    Xor,
    And,
    Power,
    Equal,
    Different,
    Less,
    LessOrEqual,
    Greater,
    GreaterOrEqual,
    ShiftLeft,
    ShiftRight,
    Add,
    Subtract,
    Multiply,
    Divide,
    Modulo,
}

/// What a condition reads.
pub trait ConditionContext {
    /// `None` when it has no value here (`VALUE` outside a memory/IO access): it is then 0.
    fn constant(&self, constant: Constant) -> Option<i64>;
    /// `None`: the counter was deleted, it is then 0.
    fn counter(&self, _: CounterId) -> Option<i64> {
        None
    }
    /// `None`: nothing was written in it yet, a condition that reads it does not hold.
    fn variable(&self, _: VariableId) -> Option<i64> {
        None
    }
    fn peek(&self, address: u16) -> u8;
}

impl Condition {
    /// A condition on the machine's values and the system's counters and variables.
    pub fn parse(source: &str) -> Result<Self, String> {
        Self::read(source, None)
    }

    /// A condition that may read the counters and variables of `bank` too, and name its labels.
    /// They are looked for here, once: a counter deleted later, then defined again under its name,
    /// is found again; [`Self::relabel`] looks for the labels again.
    pub fn parse_with(source: &str, bank: &CounterBank) -> Result<Self, String> {
        Self::read(source, Some(bank))
    }

    fn read(source: &str, bank: Option<&CounterBank>) -> Result<Self, String> {
        let wrong = |why: String| format!("condition {source:?}: {why}");
        let state = Reading {
            bank,
            nested: 0,
            outside: 0,
            words: 0,
            length: source.len(),
            left: source.len(),
            wrong: None,
        };
        let mut input = Stateful {
            input: source,
            state,
        };
        let read = condition.parse_next(&mut input);
        if let Some(why) = input.state.wrong.take() {
            return Err(wrong(why));
        }
        let Ok(code) = read else {
            let from = &source[source.len() - input.state.left..];
            return Err(wrong(match from {
                "" => "a value is expected at its end".to_owned(),
                from => format!("a value is expected before {from:?}"),
            }));
        };
        if !input.input.is_empty() {
            return Err(wrong(format!("unexpected {:?}", input.input)));
        }
        let depth = depth(&code);
        if depth > DEEP_STACK {
            return Err(wrong("too deep".to_owned()));
        }
        Ok(Self {
            source: source.to_owned(),
            code: code.into(),
            depth,
        })
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    /// The labels are now those of `labels` (the program was assembled again): the condition
    /// follows them. One that is not there any more keeps its address.
    pub fn relabel(&mut self, labels: &SymbolTable) {
        for op in &mut self.code {
            if let Op::Label { from, to, address } = op {
                let name = &self.source[*from as usize..*to as usize];
                *address = label_address(name, labels).unwrap_or(*address);
            }
        }
    }

    /// Whether the condition holds.
    pub fn holds(&self, context: &(impl ConditionContext + ?Sized)) -> bool {
        self.run(context, false).is_some_and(|value| value != 0)
    }

    /// Its value (a watch window shows an expression's): what has no value is 0.
    pub fn value(&self, context: &(impl ConditionContext + ?Sized)) -> i64 {
        self.run(context, true).unwrap_or(0)
    }

    /// Whether it reads what only a memory or I/O access has: 0 anywhere else.
    pub fn reads_access(&self) -> bool {
        self.constants().any(|constant| {
            matches!(
                constant,
                Constant::Address | Constant::Value | Constant::OldValue
            )
        })
    }

    /// Whether it reads nothing: a number, a label.
    pub fn is_constant(&self) -> bool {
        let mut code = self.code.iter();
        !code.any(|op| {
            matches!(
                op,
                Op::Constant(_)
                    | Op::Counter(_)
                    | Op::Variable(_)
                    | Op::Unary(Unary::Peek | Unary::Deek)
            )
        })
    }

    /// The machine's values it reads.
    pub fn constants(&self) -> impl Iterator<Item = Constant> + '_ {
        self.code.iter().filter_map(|op| match op {
            Op::Constant(constant) => Some(*constant),
            _ => None,
        })
    }

    /// The counters it reads.
    pub fn counters(&self) -> impl Iterator<Item = CounterId> + '_ {
        self.code.iter().filter_map(|op| match op {
            Op::Counter(id) => Some(*id),
            _ => None,
        })
    }

    /// The variables it reads.
    pub fn variables(&self) -> impl Iterator<Item = VariableId> + '_ {
        self.code.iter().filter_map(|op| match op {
            Op::Variable(id) => Some(*id),
            _ => None,
        })
    }

    #[inline]
    fn run(&self, context: &(impl ConditionContext + ?Sized), unwritten_is_0: bool) -> Option<i64> {
        if self.depth <= SMALL_STACK {
            run::<SMALL_STACK>(&self.code, context, unwritten_is_0)
        } else {
            run::<DEEP_STACK>(&self.code, context, unwritten_is_0)
        }
    }
}

/// The values at once most conditions need, and the most one may.
const SMALL_STACK: usize = 8;
const DEEP_STACK: usize = 256;

/// The most values `code` has at once.
fn depth(code: &[Op]) -> usize {
    let (mut now, mut most) = (0, 0);
    for op in code {
        match op {
            Op::Unary(_) => {}
            Op::Binary(_) => now -= 1,
            _ => now += 1,
        }
        most = most.max(now);
    }
    most
}

/// Run `code`, which never has more than `N` values at once. `None`: it read a variable nothing
/// was written in.
fn run<const N: usize>(
    code: &[Op],
    context: &(impl ConditionContext + ?Sized),
    unwritten_is_0: bool,
) -> Option<i64> {
    let mut stack = [0i64; N];
    let mut top = 0;
    for op in code {
        let value = match *op {
            Op::Number(value) => value,
            Op::Label { address, .. } => i64::from(address),
            Op::Constant(constant) => context.constant(constant).unwrap_or(0),
            Op::Counter(id) => context.counter(id).unwrap_or(0),
            Op::Variable(id) => match context.variable(id) {
                Some(value) => value,
                None if unwritten_is_0 => 0,
                None => return None,
            },
            Op::Unary(op) => {
                top -= 1;
                unary(op, stack[top], context)
            }
            Op::Binary(op) => {
                top -= 2;
                binary(op, stack[top], stack[top + 1])
            }
        };
        stack[top] = value;
        top += 1;
    }
    Some(stack[0])
}

/// BASIC's truth: -1, every bit set, so that `AND`, `OR` and `NOT` on bits
/// are also the logical ones.
fn truth(holds: bool) -> i64 {
    -i64::from(holds)
}

fn unary(op: Unary, value: i64, context: &(impl ConditionContext + ?Sized)) -> i64 {
    match op {
        Unary::IsZero => truth(value == 0),
        Unary::Not => !value,
        Unary::Negate => value.wrapping_neg(),
        Unary::Peek => i64::from(context.peek(value as u16)),
        Unary::Deek => {
            let address = value as u16;
            i64::from(u16::from_le_bytes([
                context.peek(address),
                context.peek(address.wrapping_add(1)),
            ]))
        }
    }
}

fn binary(op: Binary, l: i64, r: i64) -> i64 {
    match op {
        Binary::Either => truth(l != 0 || r != 0),
        Binary::Both => truth(l != 0 && r != 0),
        Binary::Or => l | r,
        Binary::Xor => l ^ r,
        Binary::And => l & r,
        Binary::Power => power(l, r),
        Binary::Equal => truth(l == r),
        Binary::Different => truth(l != r),
        Binary::Less => truth(l < r),
        Binary::LessOrEqual => truth(l <= r),
        Binary::Greater => truth(l > r),
        Binary::GreaterOrEqual => truth(l >= r),
        Binary::ShiftLeft => l.wrapping_shl(r as u32),
        Binary::ShiftRight => l.wrapping_shr(r as u32),
        Binary::Add => l.wrapping_add(r),
        Binary::Subtract => l.wrapping_sub(r),
        Binary::Multiply => l.wrapping_mul(r),
        Binary::Divide if r == 0 => 0,
        Binary::Divide => l.wrapping_div(r),
        Binary::Modulo if r == 0 => 0,
        Binary::Modulo => l.wrapping_rem(r),
    }
}

/// `l ^ r` on integers; a negative power is 0 (or 1 / -1 for a base of 1 / -1).
fn power(l: i64, r: i64) -> i64 {
    match (l, r) {
        (1, _) => 1,
        (-1, _) if r % 2 == 0 => 1,
        (-1, _) => -1,
        (_, r) if r < 0 => 0,
        _ => l.wrapping_pow(r.min(u32::MAX as i64) as u32),
    }
}

/// Whether `name` cannot be a counter's or a variable's: a condition reads something else there.
pub(crate) fn is_taken(name: &str) -> bool {
    let name = name.to_ascii_uppercase();
    Constant::named(&name).is_some()
        || OPERATORS.iter().any(|(word, _)| *word == name)
        || matches!(name.as_str(), "PEEK" | "DEEK")
}

/// The operators in letters.
pub(crate) const OPERATORS: [(&str, &str); 5] = [
    ("AND", "Operator: both, bit by bit"),
    ("OR", "Operator: either, bit by bit"),
    ("XOR", "Operator: one or the other, bit by bit"),
    ("NOT", "Operator: the opposite, bit by bit"),
    ("MOD", "Operator: what is left of a division"),
];

/// The address of the label `name`, which a dot may precede: it is then a label whatever else has
/// its name (`.a`).
pub(crate) fn label_address(name: &str, labels: &SymbolTable) -> Option<u16> {
    labels
        .address_of(name)
        .or_else(|| labels.address_of(name.strip_prefix('.')?))
}

/// What only a label has in its name (`main.loop`, `@again`).
pub(crate) fn is_label_char(c: char) -> bool {
    matches!(c, '.' | '@' | '$')
}

// ------------------------------------------------------------ the parser

/// The most a condition is made of, and the most it is nested (each level is on the stack).
const MAX_WORDS: usize = 1000;
const MAX_NESTED: usize = 50;

/// What is known while a condition is read.
#[derive(Debug, Clone)]
struct Reading<'a> {
    bank: Option<&'a CounterBank>,
    /// The parentheses and the operators before a value that are open here, and those of them
    /// that are before the last parenthesis.
    nested: usize,
    outside: usize,
    words: usize,
    /// The length of the source.
    length: usize,
    /// How much is left where a value was last looked for.
    left: usize,
    /// What is wrong, when it is better said than by where the reading stopped.
    wrong: Option<String>,
}

type Input<'a> = Stateful<&'a str, Reading<'a>>;
type Read<T> = Result<T, ErrMode<ContextError>>;
type Code = Vec<Op>;

impl<'a> Reading<'a> {
    fn stop<T>(&mut self, why: String) -> Read<T> {
        self.wrong.get_or_insert(why);
        Err(ErrMode::Cut(ContextError::new()))
    }

    fn deeper(&mut self) -> Read<()> {
        self.nested += 1;
        if self.nested > MAX_NESTED {
            return self.stop(format!("nested more than {MAX_NESTED} times"));
        }
        Ok(())
    }

    fn word(&mut self) -> Read<()> {
        self.words += 1;
        if self.words > MAX_WORDS {
            return self.stop(format!("too long: {MAX_WORDS} words at most"));
        }
        Ok(())
    }
}

/// How tightly the operators bind, the loosest first; two apart, for what goes between.
mod binds {
    pub const EITHER: i64 = 2;
    pub const BOTH: i64 = 4;
    pub const XOR: i64 = 6;
    pub const OR: i64 = 8;
    pub const AND: i64 = 10;
    /// BASIC's `NOT`: looser than the comparisons, tighter than `AND`.
    pub const NOT: i64 = 12;
    pub const BITS_OR: i64 = 14;
    pub const BITS_AND: i64 = 16;
    pub const EQUAL: i64 = 18;
    pub const LESS: i64 = 20;
    pub const SHIFT: i64 = 22;
    pub const ADD: i64 = 24;
    pub const MODULO: i64 = 26;
    pub const WHOLE_DIVIDE: i64 = 28;
    pub const MULTIPLY: i64 = 30;
    /// `-`, `!`...: looser than the power, as in BASIC (`-2^2` is -4).
    pub const SIGN: i64 = 32;
    pub const POWER: i64 = 34;
}

fn condition<'a>(input: &mut Input<'a>) -> Read<Code> {
    delimited(
        multispace0,
        expression(operand).prefix(prefix).infix(infix),
        multispace0,
    )
    .parse_next(input)
}

/// A name or an operator in letters, in upper case.
fn word<'a>(input: &mut Input<'a>) -> Read<String> {
    let letters = (
        one_of(|c: char| c.is_ascii_alphabetic() || c == '_'),
        take_while(0.., is_name_char),
    );
    letters
        .take()
        .map(str::to_ascii_uppercase)
        .parse_next(input)
}

fn is_name_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn backtrack<T>() -> Read<T> {
    Err(ErrMode::Backtrack(ContextError::new()))
}

fn folded(mut code: Code, op: Unary) -> Code {
    match (op, code.as_mut_slice()) {
        (Unary::Peek | Unary::Deek, _) => code.push(Op::Unary(op)),
        (_, [Op::Number(value)]) => *value = unary(op, *value, &Nowhere),
        _ => code.push(Op::Unary(op)),
    }
    code
}

/// What an operator on known values reads: nothing.
pub(crate) struct Nowhere;

impl ConditionContext for Nowhere {
    fn constant(&self, _: Constant) -> Option<i64> {
        None
    }
    fn peek(&self, _: u16) -> u8 {
        0
    }
}

type Before<'a> = Prefix<Input<'a>, Code, ErrMode<ContextError>>;

fn prefix<'a>(input: &mut Input<'a>) -> Read<Before<'a>> {
    multispace0.parse_next(input)?;
    let sign = opt(one_of(['!', '~', '-', '+'])).parse_next(input)?;
    let read = match sign {
        Some('!') => Prefix(binds::SIGN, |_: &mut Input<'a>, code| {
            Ok(folded(code, Unary::IsZero))
        }),
        Some('~') => Prefix(binds::SIGN, |_: &mut Input<'a>, code| {
            Ok(folded(code, Unary::Not))
        }),
        Some('-') => Prefix(binds::SIGN, |_: &mut Input<'a>, code| {
            Ok(folded(code, Unary::Negate))
        }),
        Some(_) => Prefix(binds::SIGN, |_: &mut Input<'a>, code| Ok(code)),
        None if word.parse_next(input)? == "NOT" => {
            Prefix(binds::NOT, |_: &mut Input<'a>, code| {
                Ok(folded(code, Unary::Not))
            })
        }
        None => return backtrack(),
    };
    input.state.word()?;
    input.state.deeper()?;
    Ok(read)
}

type Between<'a> = Infix<Input<'a>, Code, ErrMode<ContextError>>;

/// The code of two operands, then of `OP`, a [`Binary`].
macro_rules! left {
    ($binds:expr, $op:expr) => {
        Infix::Left($binds, |_: &mut Input<'a>, mut left: Code, right: Code| {
            match (left.as_mut_slice(), right.as_slice()) {
                ([Op::Number(l)], [Op::Number(r)]) => *l = binary($op, *l, *r),
                _ => {
                    left.extend(right);
                    left.push(Op::Binary($op));
                }
            }
            Ok(left)
        })
    };
}

fn infix<'a>(input: &mut Input<'a>) -> Read<Between<'a>> {
    multispace0.parse_next(input)?;
    // (the longest first: `<=` before `<`)
    let sign = opt(alt((
        alt(("||", "&&", "==", "!=", "<>", "<=", ">=", "<<", ">>")),
        one_of(['|', '&', '=', '<', '>', '+', '-', '*', '/', '\\', '%', '^']).take(),
    )))
    .parse_next(input)?;
    let word = match sign {
        Some(_) => String::new(),
        None => word.parse_next(input)?,
    };
    let read = match sign.unwrap_or(&word) {
        "||" => left!(binds::EITHER, Binary::Either),
        "&&" => left!(binds::BOTH, Binary::Both),
        "XOR" => left!(binds::XOR, Binary::Xor),
        "OR" => left!(binds::OR, Binary::Or),
        "AND" => left!(binds::AND, Binary::And),
        "|" => left!(binds::BITS_OR, Binary::Or),
        "&" => left!(binds::BITS_AND, Binary::And),
        "==" | "=" => left!(binds::EQUAL, Binary::Equal),
        "!=" | "<>" => left!(binds::EQUAL, Binary::Different),
        "<" => left!(binds::LESS, Binary::Less),
        "<=" => left!(binds::LESS, Binary::LessOrEqual),
        ">" => left!(binds::LESS, Binary::Greater),
        ">=" => left!(binds::LESS, Binary::GreaterOrEqual),
        "<<" => left!(binds::SHIFT, Binary::ShiftLeft),
        ">>" => left!(binds::SHIFT, Binary::ShiftRight),
        "+" => left!(binds::ADD, Binary::Add),
        "-" => left!(binds::ADD, Binary::Subtract),
        "MOD" | "%" => left!(binds::MODULO, Binary::Modulo),
        "\\" => left!(binds::WHOLE_DIVIDE, Binary::Divide),
        "*" => left!(binds::MULTIPLY, Binary::Multiply),
        "/" => left!(binds::MULTIPLY, Binary::Divide),
        "^" => left!(binds::POWER, Binary::Power),
        _ => return backtrack(),
    };
    input.state.word()?;
    Ok(read)
}

/// A number, a name, `PEEK(...)`, `DEEK(...)` or what is in parentheses.
fn operand<'a>(input: &mut Input<'a>) -> Read<Code> {
    multispace0.parse_next(input)?;
    input.state.left = input.input.len();
    let code = alt((parentheses, number, named)).parse_next(input)?;
    input.state.word()?;
    // the operators before it have what they wanted
    input.state.nested = input.state.outside;
    Ok(code)
}

fn parentheses<'a>(input: &mut Input<'a>) -> Read<Code> {
    '('.parse_next(input)?;
    input.state.deeper()?;
    let outside = std::mem::replace(&mut input.state.outside, input.state.nested);
    // (not a value inside: no other reading of the parenthesis is worth trying)
    let code = condition(input).map_err(ErrMode::cut)?;
    input.state.outside = outside;
    if opt(')').parse_next(input)?.is_none() {
        let why = match input.input {
            "" => "missing ')'".to_owned(),
            rest => format!("missing ')' before {rest:?}"),
        };
        return input.state.stop(why);
    }
    Ok(code)
}

fn number<'a>(input: &mut Input<'a>) -> Read<Code> {
    let binary = preceded(('&', one_of(['x', 'X'])), take_while(1.., ['0', '1']))
        .map(|digits: &str| format!("%{digits}"));
    let marked = (
        one_of(['#', '&', '$', '%']),
        take_while(1.., |c: char| c.is_ascii_hexdigit()),
    );
    let plain = (
        one_of(|c: char| c.is_ascii_digit()),
        take_while(0.., is_name_char),
    );
    let text = alt((
        binary,
        marked.take().map(str::to_owned),
        plain.take().map(str::to_ascii_lowercase),
    ))
    .parse_next(input)?;
    match bemu_base::numbers::parse(&text) {
        Some(number) => Ok(vec![Op::Number(i64::from(number))]),
        None => input.state.stop(format!("bad number {text}")),
    }
}

/// The label `name`, whose reading left `input`.
fn label<'a>(input: &Input<'a>, name: &str) -> Option<Op> {
    let address = label_address(name, input.state.bank?.labels())?;
    let to = input.state.length - input.input.len();
    Some(Op::Label {
        from: (to - name.len()) as u32,
        to: to as u32,
        address,
    })
}

fn named<'a>(input: &mut Input<'a>) -> Read<Code> {
    let start = input.checkpoint();
    let spelled = (
        one_of(|c: char| c.is_ascii_alphabetic() || matches!(c, '_' | '.' | '@')),
        take_while(0.., |c: char| is_name_char(c) || is_label_char(c)),
    )
        .take()
        .parse_next(input)?;
    if spelled.contains(is_label_char) {
        return match label(input, spelled) {
            Some(op) => Ok(vec![op]),
            None => input.state.stop(format!("unknown label {spelled}")),
        };
    }
    input.reset(&start);
    let mut name = word.parse_next(input)?;
    if OPERATORS.iter().any(|(word, _)| *word == name) {
        input.reset(&start);
        return backtrack();
    }
    if name == "PEEK" || name == "DEEK" {
        multispace0.parse_next(input)?;
        if !input.input.starts_with('(') {
            return input.state.stop(format!("{name} needs '('"));
        }
        let address = parentheses(input)?;
        return Ok(folded(
            address,
            if name == "PEEK" {
                Unary::Peek
            } else {
                Unary::Deek
            },
        ));
    }
    if opt('\'').parse_next(input)?.is_some() {
        name.push('\'');
    }
    let op = match (Constant::named(&name), input.state.bank) {
        (Some(constant), _) => Some(Op::Constant(constant)),
        (None, Some(bank)) => bank
            .counter(&name)
            .map(Op::Counter)
            .or_else(|| bank.variable(&name).map(Op::Variable)),
        (None, None) => {
            let counter = SYSTEM_COUNTERS
                .iter()
                .find(|(_, known)| *known == name)
                .map(|(id, _)| Op::Counter(*id));
            counter.or_else(|| {
                SYSTEM_VARIABLES
                    .iter()
                    .find(|(_, known)| *known == name)
                    .map(|(id, _)| Op::Variable(*id))
            })
        }
    };
    match op.or_else(|| label(input, spelled)) {
        Some(op) => Ok(vec![op]),
        None => input.state.stop(format!(
            "unknown name {name} (registers, flags, CRTC, LineCount, MemPage..., ADDRESS, VALUE, peek, deek, the counters, the variables and the labels)"
        )),
    }
}

#[cfg(test)]
mod test {
    use super::*;
    use crate::counters::{VSYNC_LINES_ELAPSED, VSYNC_LINES_LAST, VSYNC_NOPS_LAST};

    struct Fake;

    impl ConditionContext for Fake {
        fn constant(&self, constant: Constant) -> Option<i64> {
            match constant {
                Constant::A => Some(0x12),
                Constant::Hl => Some(0xc000),
                Constant::A2 => Some(7),
                Constant::Value => Some(0x80),
                _ => None,
            }
        }

        fn counter(&self, id: CounterId) -> Option<i64> {
            (id == VSYNC_LINES_ELAPSED).then_some(12)
        }

        fn variable(&self, id: VariableId) -> Option<i64> {
            (id == VSYNC_LINES_LAST).then_some(314)
        }

        fn peek(&self, address: u16) -> u8 {
            (address & 0xff) as u8
        }
    }

    fn holds(source: &str) -> bool {
        Condition::parse(source)
            .unwrap_or_else(|e| panic!("{e}"))
            .holds(&Fake)
    }

    #[test]
    fn syntaxes_and_precedence() {
        assert!(holds("A == #12"));
        assert!(holds("a=&12 && hl >= 0xC000"));
        assert!(holds("HL = 0C000h"));
        assert!(holds("A' = 7"));
        assert!(holds("1 + 2 * 3 == 7"));
        assert!(holds("(1 + 2) * 3 == 9"));
        assert!(holds("value & %10000000"));
        assert!(holds("peek(HL + 5) == 5 && deek(0x0102) == 0x0302"));
        assert!(holds("!(A <> $12)"));
        assert!(holds("A > 1 || 1 / 0"));
        assert!(!holds("~0 == 0"));
        assert!(holds("-1 < 0 && 7 % 4 == 3 && 1 << 4 == 16"));
    }

    fn value(source: &str) -> i64 {
        Condition::parse(source)
            .unwrap_or_else(|e| panic!("{e}"))
            .value(&Fake)
    }

    /// ACE's language (roudoudou.com/ACE-DL/breakpoints.html): BASIC-like.
    #[test]
    fn ace_conditions() {
        // Numbers: &, #, 0x hexadecimal; %, &x binary.
        assert_eq!(value("&x101 + %11 + &10 + #10 + 0x10"), 5 + 3 + 48);
        // BASIC truth and word operators, on the bits.
        assert_eq!(value("A = &12"), -1);
        assert_eq!(value("A = 1"), 0);
        assert!(holds("A = &12 AND HL = &C000"));
        assert!(holds("A = 1 OR HL = &C000"));
        assert!(holds("NOT A = 1"), "NOT is looser than the comparison");
        assert!(holds("NOT (A = 1) AND NOT (HL <> &C000)"));
        assert!(!holds("A = &12 XOR HL = &C000"));
        assert_eq!(value("NOT 0"), -1);
        assert_eq!(value("6 AND 3"), 2);
        assert_eq!(value("6 OR 3"), 7);
        assert_eq!(value("6 XOR 3"), 5);
        // Arithmetic: ^ is a power, \ integer division, MOD.
        assert_eq!(value("2 ^ 3 ^ 2"), 64, "left to right, as in BASIC");
        assert_eq!(value("-2 ^ 2"), -4, "^ before the unary minus");
        assert_eq!(value("2 * 3 ^ 2"), 18);
        assert_eq!(value("7 \\ 2 + 7 MOD 4"), 6);
        assert_eq!(value("17 MOD 5 * 2"), 7, "MOD looser than *: 17 MOD 10");
        assert_eq!(value("1 + 2 = 3 AND 2 < 3"), -1);
        // The C spellings still work, with C's ^ gone to XOR.
        assert!(holds("a == #12 && !(hl != 0xc000)"));
        // Names are case-insensitive, ACE's misspelling included.
        for name in [
            "FlagZ",
            "flagnz",
            "C0",
            "c3h",
            "C3V",
            "CrtcR12",
            "CRTCSEL",
            "LineCount",
            "linecycle",
            "MemPage",
            "MemBankMode",
            "LowerROMOn",
            "LowerrROMOn",
            "UpperROMNum",
            "ASICPageOn",
            "ASICPageOff",
            "IXl",
            "iyh",
        ] {
            assert!(Condition::parse(&format!("{name} >= 0")).is_ok(), "{name}");
        }
    }

    #[test]
    fn errors() {
        assert!(Condition::parse("A ==").is_err());
        assert!(Condition::parse("BOGUS == 1").is_err());
        assert!(Condition::parse("(A == 1").is_err());
        assert!(Condition::parse("A == 1 )").is_err());
        assert!(Condition::parse("A @ 1").is_err());
        // (nested, or long, beyond what the stack takes)
        for (before, after) in [("(", ")"), ("-", ""), ("NOT ", ""), ("PEEK(", ")")] {
            let nested = |times| {
                Condition::parse(&[&before.repeat(times), "1", &after.repeat(times)].concat())
            };
            assert!(nested(20).is_ok(), "{before}");
            assert!(nested(100_000).is_err(), "{before}");
            assert!(nested(400).is_err(), "{before}");
        }
        assert!(Condition::parse(&format!("1{}", "+1".repeat(100_000))).is_err());
    }

    /// The counters and the variables of a bank, by their names; those of the system without one.
    #[test]
    fn counters_and_variables() {
        assert!(holds(
            "VSYNC_LINES_LAST <> 312 AND vsync_lines_elapsed = 12"
        ));
        assert_eq!(value("VSYNC_LINES_LAST - VSYNC_LINES_ELAPSED"), 302);
        // (nothing written in it yet)
        assert!(!holds("VSYNC_NOPS_LAST <> 19968"));
        assert!(!holds("NOT VSYNC_NOPS_LAST"));

        let mut bank = CounterBank::default();
        assert!(Condition::parse_with("mine > 1", &bank).is_err());
        let id = bank.define("Mine", Default::default(), true).unwrap();
        let left = bank.variable_of("left");
        let condition = Condition::parse_with("mine > left + VSYNC_NOPS_LAST", &bank).unwrap();
        assert_eq!(condition.counters().collect::<Vec<_>>(), [id]);
        assert_eq!(
            condition.variables().collect::<Vec<_>>(),
            [left, VSYNC_NOPS_LAST]
        );
    }

    fn with_labels(labels: &[(&str, u16)]) -> CounterBank {
        let mut table = SymbolTable::default();
        for (name, address) in labels {
            table.insert(name, *address);
        }
        table.set_firmware(bemu_base::symbols::firmware_names(
            bemu_base::model::CpcModel::Cpc6128,
        ));
        let mut bank = CounterBank::default();
        bank.set_labels(std::sync::Arc::new(table));
        bank
    }

    /// A label is its address; the machine's values, the counters and the variables go first.
    #[test]
    fn labels() {
        let mut bank = with_labels(&[
            ("table", 0xc000),
            ("Main.loop", 0x4010),
            (".local", 7),
            ("a", 0x1234),
            ("mine", 0x5000),
        ]);
        bank.set("mine", 3).unwrap();
        let value = |source: &str| {
            Condition::parse_with(source, &bank)
                .unwrap_or_else(|e| panic!("{e}"))
                .value(&Fake)
        };
        assert_eq!(value("HL = table"), -1);
        assert_eq!(value("(TABLE+2) - 1"), 0xc001);
        assert_eq!(value("peek(table + 5)"), 5);
        assert_eq!(value("main.loop"), 0x4010);
        assert_eq!((value(".local"), value(".table")), (7, 0xc000));
        assert_eq!((value("a"), value(".a")), (0x12, 0x1234));
        // (nothing is written in the variable, here)
        assert_eq!((value("mine"), value(".mine")), (0, 0x5000));
        assert_eq!(value("txt_output"), 0xbb5a);
        for wrong in ["tabl", ".nothing", "main.", "table table", "table.x = 1"] {
            assert!(Condition::parse_with(wrong, &bank).is_err(), "{wrong}");
        }
        assert!(Condition::parse("table").is_err());
    }

    /// A program assembled again: its labels moved.
    #[test]
    fn a_condition_follows_its_labels() {
        let source = " HL = table + 1 AND .other = table";
        let read = |labels| Condition::parse_with(source, &with_labels(labels)).unwrap();
        let mut condition = read(&[("table", 1), ("other", 2)]);
        let bank = with_labels(&[("other", 0x3000), ("table", 0x2000)]);
        condition.relabel(bank.labels());
        assert_eq!(condition, read(&[("table", 0x2000), ("other", 0x3000)]));
        // gone: it stays where it was
        condition.relabel(with_labels(&[("other", 5)]).labels());
        assert_eq!(condition, read(&[("table", 0x2000), ("other", 5)]));
    }

    /// What does not depend on the machine is worked out once, when it is read.
    #[test]
    fn what_is_known_is_folded() {
        assert_eq!(
            Condition::parse("(1 + 2) * 3 = 9 AND NOT 0")
                .unwrap()
                .code
                .len(),
            1
        );
        assert_eq!(Condition::parse("A = &10 + 2").unwrap().code.len(), 3);
        // (deep on its right: more than the small stack)
        let deep = format!("{}A{}", "A + (".repeat(30), ")".repeat(30));
        assert_eq!(value(&deep), 31 * 0x12);
    }

    #[test]
    fn what_is_wrong_is_told() {
        let wrong = |source: &str| Condition::parse(source).unwrap_err();
        assert!(
            wrong("BOGUS = 1").contains("BOGUS"),
            "{}",
            wrong("BOGUS = 1")
        );
        assert!(wrong("A = 1 )").contains("\")\""), "{}", wrong("A = 1 )"));
        assert!(
            wrong("A = ").contains("a value is expected"),
            "{}",
            wrong("A = ")
        );
        assert!(
            wrong("(A = 1").contains("missing ')'"),
            "{}",
            wrong("(A = 1")
        );
        assert!(wrong("A = 12zz").contains("12zz"), "{}", wrong("A = 12zz"));
    }
}

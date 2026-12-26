// license: BSD-3-Clause, copyright Joseph Zbiciak and Tim Lindner (see sp0256.rs).
//! The SP0256's tables: its coefficients, and what each instruction's data is made of.

/// The filter's coefficients, quantised on 7 bits.
pub(super) const COEFFICIENTS: [i16; 128] = [
    0, 9, 17, 25, 33, 41, 49, 57, 65, 73, 81, 89, 97, 105, 113, 121,
    129, 137, 145, 153, 161, 169, 177, 185, 193, 201, 209, 217, 225, 233, 241, 249,
    257, 265, 273, 281, 289, 297, 301, 305, 309, 313, 317, 321, 325, 329, 333, 337,
    341, 345, 349, 353, 357, 361, 365, 369, 373, 377, 381, 385, 389, 393, 397, 401,
    405, 409, 413, 417, 421, 425, 427, 429, 431, 433, 435, 437, 439, 441, 443, 445,
    447, 449, 451, 453, 455, 457, 459, 461, 463, 465, 467, 469, 471, 473, 475, 477,
    479, 481, 482, 483, 484, 485, 486, 487, 488, 489, 490, 491, 492, 493, 494, 495,
    496, 497, 498, 499, 500, 501, 502, 503, 504, 505, 506, 507, 508, 509, 510, 511,
];

/// A field of an instruction's data.
#[derive(Clone, Copy)]
pub(super) struct Field {
    /// Its bits; 0: none, it only clears.
    pub bits: u8,
    pub shift: u8,
    /// The register it goes to.
    pub register: u8,
    pub kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Load,
    /// After every register was cleared.
    ClearLoad,
    /// Added to the register, signed.
    Delta,
    /// The register's high bits only.
    High,
    /// The last stage's two registers cleared.
    ClearLast,
}

const fn field(bits: u8, shift: u8, register: u8, kind: Kind) -> Field {
    Field { bits, shift, register, kind }
}

use Kind::{ClearLast, ClearLoad, Delta, High, Load};

/// Amplitude, period, the six stages' B and F, then what is added to the amplitude and to the period
/// each period.
const AM: u8 = 0;
const PR: u8 = 1;
const B0: u8 = 2;
const F0: u8 = 3;
const B1: u8 = 4;
const F1: u8 = 5;
const B2: u8 = 6;
const F2: u8 = 7;
const B3: u8 = 8;
const F3: u8 = 9;
const B4: u8 = 10;
const F4: u8 = 11;
const B5: u8 = 12;
const F5: u8 = 13;
const IA: u8 = 14;
const IP: u8 = 15;

/// The fields, those of an instruction in a mode one after the other (see [`RANGES`]).
pub(super) const FIELDS: [Field; 177] = [
    field(0, 0, AM, ClearLoad),
    field(8, 0, AM, ClearLoad),
    field(8, 0, PR, Load),
    field(8, 0, B0, Load),
    field(8, 0, F0, Load),
    field(8, 0, B1, Load),
    field(8, 0, F1, Load),
    field(8, 0, B2, Load),
    field(8, 0, F2, Load),
    field(8, 0, B3, Load),
    field(8, 0, F3, Load),
    field(8, 0, B4, Load),
    field(8, 0, F4, Load),
    field(8, 0, B5, Load),
    field(8, 0, F5, Load),
    field(8, 0, IA, Load),
    field(8, 0, IP, Load),
    field(6, 2, AM, ClearLoad),
    field(8, 0, PR, Load),
    field(4, 3, B3, Load),
    field(6, 2, F3, Load),
    field(7, 1, B4, Load),
    field(6, 2, F4, Load),
    field(8, 0, B5, Load),
    field(8, 0, F5, Load),
    field(6, 2, AM, ClearLoad),
    field(8, 0, PR, Load),
    field(6, 1, B3, Load),
    field(7, 1, F3, Load),
    field(8, 0, B4, Load),
    field(8, 0, F4, Load),
    field(8, 0, B5, Load),
    field(8, 0, F5, Load),
    field(0, 0, AM, ClearLast),
    field(6, 2, AM, Load),
    field(6, 2, F3, High),
    field(6, 2, F4, High),
    field(8, 0, F5, High),
    field(0, 0, AM, ClearLast),
    field(6, 2, AM, Load),
    field(7, 1, F3, High),
    field(8, 0, F4, High),
    field(8, 0, F5, High),
    field(0, 0, AM, Load),
    field(0, 0, AM, Load),
    field(4, 2, AM, Delta),
    field(5, 0, PR, Delta),
    field(3, 4, B0, Delta),
    field(3, 3, F0, Delta),
    field(3, 4, B1, Delta),
    field(3, 3, F1, Delta),
    field(3, 4, B2, Delta),
    field(3, 3, F2, Delta),
    field(3, 3, B3, Delta),
    field(4, 2, F3, Delta),
    field(4, 1, B4, Delta),
    field(4, 2, F4, Delta),
    field(5, 0, B5, Delta),
    field(5, 0, F5, Delta),
    field(4, 2, AM, Delta),
    field(5, 0, PR, Delta),
    field(4, 1, B0, Delta),
    field(4, 2, F0, Delta),
    field(4, 1, B1, Delta),
    field(4, 2, F1, Delta),
    field(4, 1, B2, Delta),
    field(4, 2, F2, Delta),
    field(4, 1, B3, Delta),
    field(5, 1, F3, Delta),
    field(5, 0, B4, Delta),
    field(5, 0, F4, Delta),
    field(5, 0, B5, Delta),
    field(5, 0, F5, Delta),
    field(0, 0, AM, ClearLast),
    field(6, 2, AM, Load),
    field(5, 3, F0, High),
    field(5, 3, F1, High),
    field(5, 3, F2, High),
    field(0, 0, AM, ClearLast),
    field(6, 2, AM, Load),
    field(6, 2, F0, High),
    field(6, 2, F1, High),
    field(6, 2, F2, High),
    field(6, 2, AM, ClearLoad),
    field(8, 0, PR, Load),
    field(3, 4, B0, Load),
    field(5, 3, F0, Load),
    field(3, 4, B1, Load),
    field(5, 3, F1, Load),
    field(3, 4, B2, Load),
    field(5, 3, F2, Load),
    field(4, 3, B3, Load),
    field(6, 2, F3, Load),
    field(7, 1, B4, Load),
    field(6, 2, F4, Load),
    field(5, 0, IA, Load),
    field(5, 0, IP, Load),
    field(6, 2, AM, ClearLoad),
    field(8, 0, PR, Load),
    field(6, 1, B0, Load),
    field(6, 2, F0, Load),
    field(6, 1, B1, Load),
    field(6, 2, F1, Load),
    field(6, 1, B2, Load),
    field(6, 2, F2, Load),
    field(6, 1, B3, Load),
    field(7, 1, F3, Load),
    field(8, 0, B4, Load),
    field(8, 0, F4, Load),
    field(5, 0, IA, Load),
    field(5, 0, IP, Load),
    field(4, 2, AM, Delta),
    field(5, 0, PR, Delta),
    field(3, 3, B3, Delta),
    field(4, 2, F3, Delta),
    field(4, 1, B4, Delta),
    field(4, 2, F4, Delta),
    field(5, 0, B5, Delta),
    field(5, 0, F5, Delta),
    field(4, 2, AM, Delta),
    field(5, 0, PR, Delta),
    field(4, 1, B3, Delta),
    field(5, 1, F3, Delta),
    field(5, 0, B4, Delta),
    field(5, 0, F4, Delta),
    field(5, 0, B5, Delta),
    field(5, 0, F5, Delta),
    field(6, 2, AM, Load),
    field(8, 0, PR, Load),
    field(6, 2, AM, ClearLoad),
    field(8, 0, PR, Load),
    field(3, 4, B0, Load),
    field(5, 3, F0, Load),
    field(3, 4, B1, Load),
    field(5, 3, F1, Load),
    field(3, 4, B2, Load),
    field(5, 3, F2, Load),
    field(4, 3, B3, Load),
    field(6, 2, F3, Load),
    field(7, 1, B4, Load),
    field(6, 2, F4, Load),
    field(8, 0, B5, Load),
    field(8, 0, F5, Load),
    field(5, 0, IA, Load),
    field(5, 0, IP, Load),
    field(6, 2, AM, ClearLoad),
    field(8, 0, PR, Load),
    field(6, 1, B0, Load),
    field(6, 2, F0, Load),
    field(6, 1, B1, Load),
    field(6, 2, F1, Load),
    field(6, 1, B2, Load),
    field(6, 2, F2, Load),
    field(6, 1, B3, Load),
    field(7, 1, F3, Load),
    field(8, 0, B4, Load),
    field(8, 0, F4, Load),
    field(8, 0, B5, Load),
    field(8, 0, F5, Load),
    field(5, 0, IA, Load),
    field(5, 0, IP, Load),
    field(0, 0, AM, ClearLast),
    field(6, 2, AM, Load),
    field(8, 0, PR, Load),
    field(5, 3, F0, High),
    field(5, 3, F1, High),
    field(5, 3, F2, High),
    field(5, 0, IA, Load),
    field(5, 0, IP, Load),
    field(0, 0, AM, ClearLast),
    field(6, 2, AM, Load),
    field(8, 0, PR, Load),
    field(6, 2, F0, High),
    field(6, 2, F1, High),
    field(6, 2, F2, High),
    field(5, 0, IA, Load),
    field(5, 0, IP, Load),
];

/// The first and the last field of each instruction (its code as it is read) in the modes 0 to 3; 0, 0 for
/// those without data too.
pub(super) const RANGES: [[(u8, u8); 4]; 16] = [
    [(0, 0), (0, 0), (0, 0), (0, 0)],
    [(0, 0), (0, 0), (0, 0), (0, 0)],
    [(17, 22), (17, 24), (25, 30), (25, 32)],
    [(83, 94), (129, 142), (97, 108), (145, 158)],
    [(83, 96), (129, 144), (97, 110), (145, 160)],
    [(73, 77), (74, 77), (78, 82), (79, 82)],
    [(33, 36), (34, 37), (38, 41), (39, 42)],
    [(127, 128), (127, 128), (127, 128), (127, 128)],
    [(1, 14), (1, 16), (1, 14), (1, 16)],
    [(45, 56), (45, 58), (59, 70), (59, 72)],
    [(161, 166), (162, 166), (169, 174), (170, 174)],
    [(111, 116), (111, 118), (119, 124), (119, 126)],
    [(161, 168), (162, 168), (169, 176), (170, 176)],
    [(0, 0), (0, 0), (0, 0), (0, 0)],
    [(0, 0), (0, 0), (0, 0), (0, 0)],
    [(0, 0), (0, 0), (0, 0), (0, 0)],
];

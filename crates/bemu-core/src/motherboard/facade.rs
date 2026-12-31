//! The machine as the host sees it: one [`Board`] built for its video chips (see
//! `bemu_chips::video`). Its variants are the boards there are; what they share is forwarded to
//! the one fitted, by `delegate!`: one choice per call, none in the board's own loop.
//!
//! What the facade does itself: what takes the whole machine (a trigger on the PC, which may
//! replace the board), and what moves the machine to another board (another CRTC, a CPC that
//! becomes a CPC+: see [`Board::with_video`]).

use super::*;
use bemu_chips::crtc::{Crtc0, Crtc1, Crtc2};
use bemu_chips::expansion_port::DeviceState;
use bemu_chips::video::mounts::*;
use bemu_chips::video::{CostDownAsic, Discrete40007_8, Discrete40010, PlusAsic};

/// The machine: its board, built for its video chips.
pub enum Motherboard {
    /// A 40010 and a CRTC 0 (HD6845S, UM6845).
    Ga40010Crtc0(Board<Discrete40010<Crtc0>>),
    /// A 40010 and a CRTC 1 (UM6845R, A or B).
    Ga40010Crtc1(Board<Discrete40010<Crtc1>>),
    /// A 40010 and a CRTC 2 (MC6845).
    Ga40010Crtc2(Board<Discrete40010<Crtc2>>),
    /// A 40007 or 40008 and a CRTC 0.
    Ga40007Crtc0(Board<Discrete40007_8<Crtc0>>),
    /// A 40007 or 40008 and a CRTC 1.
    Ga40007Crtc1(Board<Discrete40007_8<Crtc1>>),
    /// A 40007 or 40008 and a CRTC 2.
    Ga40007Crtc2(Board<Discrete40007_8<Crtc2>>),
    /// The cost-down board: its ASIC holds the Gate Array and the CRTC 4.
    CostDownAsic(Board<CostDownAsic>),
    /// The CPC+: its ASIC holds the Gate Array, the CRTC 3 and the CPC+'s video.
    PlusAsic(Board<PlusAsic>),
}

/// Which board a machine is built on: [`Motherboard`]'s variants. Its number ends a saved
/// state ([`Motherboard::save_state`]): the numbers stay as they are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Fit {
    // (number 0 was the board of the older Gate Array, now gone: a state of it is refused)
    /// A 40010 and a CRTC 0 (HD6845S, UM6845).
    Ga40010Crtc0 = 1,
    /// A 40010 and a CRTC 1 (UM6845R, A or B).
    Ga40010Crtc1,
    /// A 40010 and a CRTC 2 (MC6845).
    Ga40010Crtc2,
    /// A 40007 or 40008 and a CRTC 0.
    Ga40007Crtc0,
    /// A 40007 or 40008 and a CRTC 1.
    Ga40007Crtc1,
    /// A 40007 or 40008 and a CRTC 2.
    Ga40007Crtc2,
    /// The cost-down board: its ASIC holds the Gate Array and the CRTC 4.
    CostDownAsic,
    /// The CPC+: its ASIC holds the Gate Array, the CRTC 3 and the CPC+'s video.
    PlusAsic,
}

impl Fit {
    /// Every board, by its number.
    pub const ALL: [Fit; 8] = [
        Fit::Ga40010Crtc0,
        Fit::Ga40010Crtc1,
        Fit::Ga40010Crtc2,
        Fit::Ga40007Crtc0,
        Fit::Ga40007Crtc1,
        Fit::Ga40007Crtc2,
        Fit::CostDownAsic,
        Fit::PlusAsic,
    ];

    /// The board of a `model` with a CRTC of `crtc_type` and a Gate Array of `ga_type`, or why
    /// no such CPC was made: the table of `bemu_chips::video::mounts`, which the types check
    /// again when the board is built ([`mount`]).
    pub fn of(model: CpcModel, crtc_type: CrtcType, ga_type: GateArrayType) -> Result<Fit, String> {
        let name = model.name();
        match (model.is_plus(), crtc_type) {
            (true, CrtcType::Crtc3) => return Ok(Fit::PlusAsic),
            (true, _) => return Err(format!("the {name} has its CRTC in its ASIC (CRTC 3)")),
            (false, CrtcType::Crtc3) => {
                return Err(format!(
                    "CRTC 3 is inside the CPC+'s ASIC: the {name} cannot have it"
                ))
            }
            (false, CrtcType::Crtc4) if model == CpcModel::Cpc664 => {
                return Err("no 664 was made on the cost-down board (CRTC 4)".to_owned())
            }
            _ => {}
        }
        if model == CpcModel::Cpc664 && ga_type == GateArrayType::Ga40007_8 {
            return Err("no 664 board takes a 40007/40008: its Gate Array is a 40010".to_owned());
        }
        let ga40010 = ga_type == GateArrayType::Ga40010;
        Ok(match (crtc_type, ga40010) {
            (CrtcType::Crtc4, _) => Fit::CostDownAsic,
            (CrtcType::Crtc0, true) => Fit::Ga40010Crtc0,
            (CrtcType::Crtc1A | CrtcType::Crtc1B, true) => Fit::Ga40010Crtc1,
            (CrtcType::Crtc2, true) => Fit::Ga40010Crtc2,
            (CrtcType::Crtc0, false) => Fit::Ga40007Crtc0,
            (CrtcType::Crtc1A | CrtcType::Crtc1B, false) => Fit::Ga40007Crtc1,
            (CrtcType::Crtc2, false) => Fit::Ga40007Crtc2,
            (CrtcType::Crtc3, _) => unreachable!("refused above"),
        })
    }

    /// What a `model` has in place of a CRTC of `crtc_type` and a Gate Array of `ga_type` when
    /// no such CPC was made: a CPC+ has its ASIC's CRTC 3, a CPC a CRTC 0 for it, a 664 its
    /// 40010 and a CRTC 0 for the cost-down board's CRTC 4.
    pub fn nearest(model: CpcModel, crtc_type: CrtcType, ga_type: GateArrayType) -> (CrtcType, GateArrayType) {
        if model.is_plus() {
            (CrtcType::Crtc3, ga_type)
        } else if crtc_type == CrtcType::Crtc3 {
            Self::nearest(model, CrtcType::Crtc0, ga_type)
        } else if model == CpcModel::Cpc664 {
            let crtc_type = match crtc_type {
                CrtcType::Crtc4 => CrtcType::Crtc0,
                other => other,
            };
            (crtc_type, GateArrayType::Ga40010)
        } else {
            (crtc_type, ga_type)
        }
    }
}

/// `$body` with `$board`, the board fitted.
macro_rules! on_board {
    ($machine:expr, $board:ident => $body:expr) => {
        match $machine {
            $crate::motherboard::Motherboard::Ga40010Crtc0($board) => $body,
            $crate::motherboard::Motherboard::Ga40010Crtc1($board) => $body,
            $crate::motherboard::Motherboard::Ga40010Crtc2($board) => $body,
            $crate::motherboard::Motherboard::Ga40007Crtc0($board) => $body,
            $crate::motherboard::Motherboard::Ga40007Crtc1($board) => $body,
            $crate::motherboard::Motherboard::Ga40007Crtc2($board) => $body,
            $crate::motherboard::Motherboard::CostDownAsic($board) => $body,
            $crate::motherboard::Motherboard::PlusAsic($board) => $body,
        }
    };
}

pub(super) use on_board;

/// `$body` with the type `$v`, the video part of the board `$fit`.
macro_rules! on_fit {
    ($fit:expr, $v:ident => $body:expr) => {
        match $fit {
            Fit::Ga40010Crtc0 => {
                type $v = bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc0>;
                $body
            }
            Fit::Ga40010Crtc1 => {
                type $v = bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc1>;
                $body
            }
            Fit::Ga40010Crtc2 => {
                type $v = bemu_chips::video::Discrete40010<bemu_chips::crtc::Crtc2>;
                $body
            }
            Fit::Ga40007Crtc0 => {
                type $v = bemu_chips::video::Discrete40007_8<bemu_chips::crtc::Crtc0>;
                $body
            }
            Fit::Ga40007Crtc1 => {
                type $v = bemu_chips::video::Discrete40007_8<bemu_chips::crtc::Crtc1>;
                $body
            }
            Fit::Ga40007Crtc2 => {
                type $v = bemu_chips::video::Discrete40007_8<bemu_chips::crtc::Crtc2>;
                $body
            }
            Fit::CostDownAsic => {
                type $v = bemu_chips::video::CostDownAsic;
                $body
            }
            Fit::PlusAsic => {
                type $v = bemu_chips::video::PlusAsic;
                $body
            }
        }
    };
}

/// `$body` with the types `$m` (the model) and `$v` (the video part of the board `$fit`), for
/// the boards the model is made with: an arm compiles only if `$m: Mounts<$v>` (in `$body`, see
/// [`mount`]), so the list cannot hold a CPC that was not made. `None` for one not listed.
macro_rules! on_mount {
    ($model:expr, $fit:expr, $m:ident, $v:ident => $body:expr) => {{
        use bemu_chips::crtc::{Crtc0, Crtc1, Crtc2};
        use bemu_chips::video::{CostDownAsic, Discrete40007_8, Discrete40010, PlusAsic};
        macro_rules! arm {
            ($M:ty, $V:ty) => {{
                #[allow(dead_code)]
                type $m = $M;
                #[allow(dead_code)]
                type $v = $V;
                Some($body)
            }};
        }
        match ($model, $fit) {
            (CpcModel::Cpc464, Fit::Ga40010Crtc0) => arm!(Cpc464, Discrete40010<Crtc0>),
            (CpcModel::Cpc464, Fit::Ga40010Crtc1) => arm!(Cpc464, Discrete40010<Crtc1>),
            (CpcModel::Cpc464, Fit::Ga40010Crtc2) => arm!(Cpc464, Discrete40010<Crtc2>),
            (CpcModel::Cpc464, Fit::Ga40007Crtc0) => arm!(Cpc464, Discrete40007_8<Crtc0>),
            (CpcModel::Cpc464, Fit::Ga40007Crtc1) => arm!(Cpc464, Discrete40007_8<Crtc1>),
            (CpcModel::Cpc464, Fit::Ga40007Crtc2) => arm!(Cpc464, Discrete40007_8<Crtc2>),
            (CpcModel::Cpc464, Fit::CostDownAsic) => arm!(Cpc464, CostDownAsic),
            (CpcModel::Cpc664, Fit::Ga40010Crtc0) => arm!(Cpc664, Discrete40010<Crtc0>),
            (CpcModel::Cpc664, Fit::Ga40010Crtc1) => arm!(Cpc664, Discrete40010<Crtc1>),
            (CpcModel::Cpc664, Fit::Ga40010Crtc2) => arm!(Cpc664, Discrete40010<Crtc2>),
            // (no arm for a 664 with a 40007/40008 or a CRTC 4: `Cpc664: Mounts<..>` does not
            // hold, the arm would not compile)
            (CpcModel::Cpc6128, Fit::Ga40010Crtc0) => arm!(Cpc6128, Discrete40010<Crtc0>),
            (CpcModel::Cpc6128, Fit::Ga40010Crtc1) => arm!(Cpc6128, Discrete40010<Crtc1>),
            (CpcModel::Cpc6128, Fit::Ga40010Crtc2) => arm!(Cpc6128, Discrete40010<Crtc2>),
            (CpcModel::Cpc6128, Fit::Ga40007Crtc0) => arm!(Cpc6128, Discrete40007_8<Crtc0>),
            (CpcModel::Cpc6128, Fit::Ga40007Crtc1) => arm!(Cpc6128, Discrete40007_8<Crtc1>),
            (CpcModel::Cpc6128, Fit::Ga40007Crtc2) => arm!(Cpc6128, Discrete40007_8<Crtc2>),
            (CpcModel::Cpc6128, Fit::CostDownAsic) => arm!(Cpc6128, CostDownAsic),
            (CpcModel::Cpc464Plus, Fit::PlusAsic) => arm!(Cpc464Plus, PlusAsic),
            (CpcModel::Cpc6128Plus, Fit::PlusAsic) => arm!(Cpc6128Plus, PlusAsic),
            (CpcModel::Gx4000, Fit::PlusAsic) => arm!(Gx4000, PlusAsic),
            _ => None,
        }
    }};
}
pub(super) use on_mount;

/// The machine on a board for the video part `V`, of a model `M` made with it: the only way a
/// board becomes the machine ([`MotherboardBuilder::build`], [`Motherboard::refit_to`]).
pub(super) fn mount<M: Mounts<V>, V: VideoChips>(board: Board<V>) -> Motherboard
where
    Motherboard: From<Board<V>>,
{
    // (the board's own model may still be the one it leaves: `Motherboard::set_model` moves the
    // machine to the board of `M` first, then names the model. `M` only proves `V` is of it.)
    Motherboard::from(board)
}

impl From<Board<Discrete40010<Crtc0>>> for Motherboard {
    fn from(board: Board<Discrete40010<Crtc0>>) -> Self {
        Motherboard::Ga40010Crtc0(board)
    }
}

impl From<Board<Discrete40010<Crtc1>>> for Motherboard {
    fn from(board: Board<Discrete40010<Crtc1>>) -> Self {
        Motherboard::Ga40010Crtc1(board)
    }
}

impl From<Board<Discrete40010<Crtc2>>> for Motherboard {
    fn from(board: Board<Discrete40010<Crtc2>>) -> Self {
        Motherboard::Ga40010Crtc2(board)
    }
}

impl From<Board<Discrete40007_8<Crtc0>>> for Motherboard {
    fn from(board: Board<Discrete40007_8<Crtc0>>) -> Self {
        Motherboard::Ga40007Crtc0(board)
    }
}

impl From<Board<Discrete40007_8<Crtc1>>> for Motherboard {
    fn from(board: Board<Discrete40007_8<Crtc1>>) -> Self {
        Motherboard::Ga40007Crtc1(board)
    }
}

impl From<Board<Discrete40007_8<Crtc2>>> for Motherboard {
    fn from(board: Board<Discrete40007_8<Crtc2>>) -> Self {
        Motherboard::Ga40007Crtc2(board)
    }
}

impl From<Board<CostDownAsic>> for Motherboard {
    fn from(board: Board<CostDownAsic>) -> Self {
        Motherboard::CostDownAsic(board)
    }
}

impl From<Board<PlusAsic>> for Motherboard {
    fn from(board: Board<PlusAsic>) -> Self {
        Motherboard::PlusAsic(board)
    }
}

impl Default for Motherboard {
    fn default() -> Self {
        MotherboardBuilder::default().build()
    }
}

impl fmt::Debug for Motherboard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        on_board!(self, board => board.fmt(f))
    }
}

impl Motherboard {
    /// The board the machine is built on.
    pub fn fit(&self) -> Fit {
        match self {
            Motherboard::Ga40010Crtc0(_) => Fit::Ga40010Crtc0,
            Motherboard::Ga40010Crtc1(_) => Fit::Ga40010Crtc1,
            Motherboard::Ga40010Crtc2(_) => Fit::Ga40010Crtc2,
            Motherboard::Ga40007Crtc0(_) => Fit::Ga40007Crtc0,
            Motherboard::Ga40007Crtc1(_) => Fit::Ga40007Crtc1,
            Motherboard::Ga40007Crtc2(_) => Fit::Ga40007Crtc2,
            Motherboard::CostDownAsic(_) => Fit::CostDownAsic,
            Motherboard::PlusAsic(_) => Fit::PlusAsic,
        }
    }

    /// The board, for the tests that look at its parts: the machine must be on the board of `V`.
    #[cfg(test)]
    pub(crate) fn into_board<V: VideoChips + 'static>(self) -> Board<V> {
        let fit = self.fit();
        on_board!(self, board => {
            let board: Box<dyn std::any::Any> = Box::new(board);
            *board.downcast::<Board<V>>().unwrap_or_else(|_| panic!("the machine is on the board {fit:?}"))
        })
    }

    /// The machine moved to the board `fit` of `model` (the model it is, or becomes), its CRTC
    /// of `crtc_type` (see [`Board::with_video`]). `fit` is one [`Fit::of`] gave for `model`.
    fn refit_to(&mut self, model: CpcModel, fit: Fit, crtc_type: CrtcType) {
        if fit == self.fit() {
            return;
        }
        let machine = std::mem::replace(self, Motherboard::Ga40010Crtc0(Board::default()));
        on_board!(machine, board => self.take_board(board, model, fit, crtc_type));
    }

    /// The machine is on the board `fit` from now on, with what `board` has. A move is a function of
    /// its own, straight to its place: unoptimised, one with all the pairs of boards took 8 MB of
    /// stack for the copies of the machine, all there is on Linux.
    fn take_board<V: VideoChips>(&mut self, board: Board<V>, model: CpcModel, fit: Fit, crtc_type: CrtcType) {
        let mut board = Some(board);
        on_mount!(model, fit, M, W => (|| {
            let board = board.take().expect("one move").with_video::<W>(crtc_type);
            *self = mount::<M, W>(board);
        })())
        .expect("Fit::of gives the boards a model is made with");
    }

    /// The chips of a `model` (the model it is, or becomes) with a CRTC of `crtc_type` and a
    /// Gate Array of `ga_type`: the machine moves to their board, the CRTC fitted, the family
    /// named. Refused, and nothing changed, when no such CPC was made.
    fn fit_chips(
        &mut self,
        model: CpcModel,
        crtc_type: CrtcType,
        ga_type: GateArrayType,
    ) -> Result<(), String> {
        let fit = Fit::of(model, crtc_type, ga_type)?;
        on_board!(&mut *self, board => board.set_gate_array_type(ga_type));
        self.refit_to(model, fit, crtc_type);
        // (on the same board: Crtc1 holds the 1A and the 1B)
        on_board!(self, board => board.replace_crtc(crtc_type));
        Ok(())
    }

    /// Become a `model`: its ROMs, and RAM banking only on a 6128 (the
    /// MMR is then back to the base 64K). A CPC+ brings its CRTC 3; leaving one gives back the
    /// CRTC the CPC had before (CRTC 0 when there was none). A 664 brings its 40010, and a
    /// CRTC 0 in place of the cost-down board's CRTC 4: no 664 had either (see
    /// `bemu_chips::video::mounts`). Restart it afterwards.
    pub fn set_model(&mut self, model: CpcModel) {
        self.fit_model_chips(model);
        on_board!(self, board => board.set_model(model))
    }

    /// The chips `model` has, from the ones fitted ([`Self::set_model`]).
    fn fit_model_chips(&mut self, model: CpcModel) {
        let crtc_type = on_board!(self, board => board.crtc_for_model(model));
        let (crtc_type, ga_type) = Fit::nearest(model, crtc_type, self.gate_array_type());
        self.fit_chips(model, crtc_type, ga_type)
            .expect("the nearest chips are of a CPC that was made");
    }

    /// Fit a CRTC of another type while the machine runs: the registers (masked as the new
    /// chip stores them), the selected register and the counters go over to the new chip, as a
    /// version 3 snapshot carries them, so the picture goes on where it was. Refused when no such
    /// CPC was made: CRTC 3 is inside the CPC+'s ASIC (a CPC+ takes no other, a CPC cannot take
    /// it, see [`Self::change_model`]), and no 664 was made on the cost-down board (CRTC 4).
    pub fn change_crtc(&mut self, crtc_type: CrtcType) -> Result<(), String> {
        on_board!(self, board => board.check_crtc(crtc_type))?;
        self.fit_chips(self.model(), crtc_type, self.gate_array_type())?;
        on_board!(self, board => board.change_crtc(crtc_type))
    }

    /// Become another model while running, as [`Self::set_model`] then the reset button: the
    /// RAM, the discs, the tape, the cards on the ports and the extra RAM stay.
    pub fn change_model(&mut self, model: CpcModel) {
        if model == self.model() {
            return;
        }
        self.fit_model_chips(model);
        on_board!(self, board => board.change_model(model))
    }

    /// Fit a Gate Array of the family `ga_type` (the machine moves to its board, see
    /// [`Board::with_video`]); the ASICs hold their own, the family is kept for the CPC the
    /// machine goes back to. Refused on a 664, whose boards take a 40010 only.
    pub fn set_gate_array_type(&mut self, ga_type: GateArrayType) -> Result<(), String> {
        let (model, crtc_type) = (self.model(), self.crtc_type());
        if model == CpcModel::Cpc664 && ga_type != GateArrayType::Ga40010 {
            return Err("no 664 board takes a 40007/40008: its Gate Array is a 40010".to_owned());
        }
        self.fit_chips(model, crtc_type, ga_type)
    }

    /// The board's chips and fields as JSON, by their own names (what a saved state keeps): to
    /// compare two machines field by field.
    pub fn state_json(&self) -> serde_json::Value {
        on_board!(self, board => serde_json::to_value(board).unwrap_or(serde_json::Value::Null))
    }

    /// The state of the chips and of the board, without the RAM, the media (discs, tape: but
    /// where the tape's head is), the cards' own state and the host's side (logs, watches, hooks).
    /// Its last byte names the board.
    pub fn save_state(&self) -> Vec<u8> {
        let mut bytes = on_board!(self, board => board.save_state());
        bytes.push(self.fit() as u8);
        bytes
    }

    /// Back to a state of [`Motherboard::save_state`]. The RAM, the media, the ROMs and the host's
    /// side are left as they are.
    ///
    /// A state of another board (a snapshot of a 40007's taken on a machine built with a 40010:
    /// the SNA's own chunks do not say) moves the machine to that board first, once the state is
    /// known to be taken: every chip is then as it was saved, its inner state included. A state
    /// refused leaves the machine as it is.
    pub fn restore_state(&mut self, bytes: &[u8]) -> Result<(), String> {
        let Some((&number, bytes)) = bytes.split_last() else {
            return Err("an empty bemu state".to_owned());
        };
        let fit = *Fit::ALL
            .iter()
            .find(|&&fit| fit as u8 == number)
            .ok_or_else(|| format!("a bemu state of an unknown board ({number})"))?;
        if fit != self.fit() {
            let crtc_type =
                on_board!(&*self, board => on_fit!(fit, W => board.crtc_type_of_state::<W>(bytes)))?;
            // (the chips the move makes are replaced by the state's; the state is of this
            // model, `decode_state` checked it)
            if on_mount!(self.model(), fit, M, W => ()).is_none() {
                return Err(format!("the state is of a board the {} was not made with", self.model().name()));
            }
            self.refit_to(self.model(), fit, crtc_type);
        }
        on_board!(self, board => board.restore_state(bytes))
    }

    /// Completely execute an opcode, handing every tick's video output (the gate array's RGB
    /// and sync) to `on_tick`, without allocating.
    #[inline]
    pub fn execute_next_opcode_with_video<F>(&mut self, on_tick: F)
    where
        F: FnMut((RgbLevels, Sync)),
    {
        on_board!(self, board => board.execute_next_opcode_with_video(on_tick));
        self.fire_due_pc_trigger();
    }

    /// Completely execute an opcode, its picture going to `out`: a monitor (at the precision
    /// of a NOP it is given the ticks in rows, see [`crate::video_out::VideoOut`]).
    #[inline]
    pub fn execute_next_opcode_into<O: crate::video_out::VideoOut>(&mut self, out: &mut O) {
        on_board!(self, board => board.execute_next_opcode_into(out));
        self.fire_due_pc_trigger();
    }

    /// Completly execute an opcode and returns the set of video information associated
    pub fn execute_next_opcode(&mut self) -> Vec<(RgbLevels, Sync)> {
        let video = on_board!(self, board => board.execute_next_opcode());
        self.fire_due_pc_trigger();
        video
    }

    /// Completely execute an opcode without collecting video samples.
    /// Useful for CPU-only test harnesses where frame data is not consumed.
    #[inline]
    pub fn execute_next_opcode_no_video(&mut self) {
        on_board!(self, board => board.execute_next_opcode_no_video());
        self.fire_due_pc_trigger();
    }

    /// The trigger of [`Self::on_pc`], run when the instruction just executed ended on its
    /// address (see `Board::due_pc_trigger`).
    #[inline]
    pub(super) fn fire_due_pc_trigger(&mut self) {
        if let Some(action) = on_board!(self, board => board.due_pc_trigger()) {
            action(self);
        }
    }

    /// Run the trigger of [`Self::on_pc`] now (it did not fire: its address was never reached).
    pub fn fire_pc_trigger(&mut self) {
        if let Some(action) = on_board!(self, board => board.take_pc_trigger()) {
            action(self);
        }
    }


    /// What goes on when another machine replaces `other`: its tape deck, its tape recording
    /// and whether its I/O writes are watched.
    pub fn take_cassette_and_watches_from(&mut self, other: &mut Motherboard) {
        on_board!(other, other => on_board!(&mut *self, board => board.take_cassette_and_watches_from(other)))
    }

    delegate::delegate! {
        to match self {
            Motherboard::Ga40010Crtc0(board) => board,
            Motherboard::Ga40010Crtc1(board) => board,
            Motherboard::Ga40010Crtc2(board) => board,
            Motherboard::Ga40007Crtc0(board) => board,
            Motherboard::Ga40007Crtc1(board) => board,
            Motherboard::Ga40007Crtc2(board) => board,
            Motherboard::CostDownAsic(board) => board,
            Motherboard::PlusAsic(board) => board,
        } {
            pub fn cpu(&self) -> &Z80;
            pub fn cpu_mut(&mut self) -> &mut Z80;
            /// Generate the picture (the default), or not: frames nobody sees (a fast-forward) run faster
            /// without it, with no other difference to the machine. 
            pub fn set_video(&mut self, on: bool);
            /// The CRTC's type.
            pub fn crtc_type(&self) -> CrtcType;
            pub fn crtc_chip_name(&self) -> &'static str;
            /// R0 to R17 as written.
            pub fn crtc_registers(&self) -> [u8; 18];
            pub fn crtc_selected_register(&self) -> u8;
            pub fn crtc_counters(&self) -> CrtcCounters;
            /// The video memory address (MA) the CRTC counts.
            pub fn crtc_vma(&self) -> u16;
            /// CRTC register `r` as written.
            pub fn crtc_regs_r(&self, r: usize) -> u8;
            /// CRTC register `r` as the chip keeps it.
            pub fn crtc_register_value(&self, r: u8) -> u8;
            /// What a read of CRTC register `r` returns.
            pub fn crtc_do_read_register(&self, r: u8) -> u8;
            pub fn crtc_vsync(&self) -> bool;
            pub fn crtc_hsync(&self) -> bool;
            pub fn crtc_pin(&self, pin: CrtcPin) -> bool;
            /// The CRTC's registers, selected register and counters, as a snapshot holds them.
            pub fn crtc_restore(&mut self, regs: &[u8; 18], selected: u8, counters: Option<CrtcCounters>);
            /// CRTC register `r` written with `v` by no pin (a test, a debugger).
            pub fn crtc_write_register(&mut self, r: u8, v: u8);
            /// Log the CRTC's register writes from now.
            pub fn crtc_start_write_log(&mut self);
            /// The CRTC's register writes logged since.
            pub fn crtc_take_write_log(&mut self) -> Vec<(u8, u8, u8, u8, u8)>;
            /// The pens' and the border's colours, as hardware colour numbers.
            pub fn ga_palette(&self) -> [u8; 17];
            /// The same, as inks.
            pub fn ga_inks(&self) -> [Ink; 17];
            /// The pen the next ink write sets: 0-15, or 16 for the border.
            pub fn ga_selected_pen(&self) -> u8;
            /// The RMR (`0x80` | interrupt reset | ROM disables | mode).
            pub fn ga_rmr(&self) -> u8;
            /// The count of HSYNCs since the last interrupt (R52).
            pub fn ga_r52(&self) -> u8;
            /// The mode the pixels are decoded in.
            pub fn ga_mode(&self) -> u8;
            /// The mode written, which the next line takes.
            pub fn ga_next_mode(&self) -> u8;
            /// A Gate Array register written by no pin (a snapshot, a debugger).
            pub fn ga_load_register(&mut self, d: u8);
            /// The interrupt counter as a snapshot holds it.
            pub fn ga_load_r52(&mut self, count: u8);
            /// Whether the lower and the upper ROMs are paged in.
            pub fn ga_roms_paged(&self) -> (bool, bool);
            /// The CPC+'s video.
            pub fn ga_plus(&self) -> Option<&bemu_chips::asic::AsicVideo>;
            pub fn ga_plus_mut(&mut self) -> Option<&mut bemu_chips::asic::AsicVideo>;
            /// The Gate Array's sequencer (see `GaLike::ga_period`).
            pub fn ga_period(&self) -> u8;
            /// The Gate Array's family, as the machine's settings name it (kept on the ASIC boards,
            /// whose Gate Array is in the ASIC, for the CPC the machine goes back to).
            pub fn gate_array_type(&self) -> GateArrayType;
            pub fn ppi(&self) -> &dyn PpiState;
            pub fn ppi_mut(&mut self) -> &mut dyn PpiState;
            /// The PAL's memory mapping register (RAM banking), as last written.
            /// The upper ROM selected (the last number written to &DFxx).
            pub fn upper_rom_number(&self) -> u8;
            pub fn mmr(&self) -> u8;
            /// Set the MMR as if written to (a snapshot's), when RAM is banked.
            pub fn force_mmr(&mut self, value: u8);
            pub fn fdc(&self) -> &Fdc;
            pub fn fdc_mut(&mut self) -> &mut Fdc;
            /// Save the disc of `drive` to `file` (a DSK, an HFE, or `archive.zip[#entry]`) whenever the
            /// FDC wrote to it: when the motor stops, when another disc replaces it
            /// ([`Motherboard::insert_disc`]), and on [`Motherboard::save_modified_discs`]. None: never.
            pub fn set_disc_file(&mut self, drive: FdcDrive, file: Option<String>);
            /// Save the discs the FDC wrote to, to their files (see [`Motherboard::set_disc_file`]).
            pub fn save_modified_discs(&mut self);
            /// What the cards and the drives have for the user to know, once.
            pub fn take_notices(&mut self) -> Vec<String>;
            /// The files saved since the last call (a watcher should not take them for outside changes).
            pub fn take_saved_disc_files(&mut self) -> Vec<String>;
            /// Why the discs written to could not be saved, since the last call.
            pub fn take_disc_errors(&mut self) -> Vec<String>;
            /// Put `image` in `drive` (None ejects), the disc there saved first if it was written to.
            /// It has no file until [`Motherboard::set_disc_file`] gives it one.
            pub fn insert_disc(&mut self, drive: FdcDrive, image: Option<bemu_media::disc_image::DiscImage>);
            /// The drives whose disc was changed since the last call: the names a host has for the
            /// discs are those of others, unless it changed them itself (the debug server does too).
            pub fn take_changed_discs(&mut self) -> [bool; 2];
            /// The discs of the two drives change places, and the files they are saved in with them.
            pub fn swap_discs(&mut self);
            /// Put `tape` in the cassette deck (rewound, PLAY down: it plays when the CPC starts the
            /// motor); `None` ejects it.
            pub fn insert_tape(&mut self, tape: Option<bemu_media::tape::Tape>);
            /// Plug a card on the expansion port (after the ones already there). A card that does
            /// not fit this machine stays out: [`Motherboard::try_plug_expansion`] tells why.
            pub fn plug_expansion(&mut self, device: Box<dyn ExpansionDevice>);
            /// Plug a card on the expansion port, unless it cannot be fitted in this machine
            /// ([`ExpansionDevice::fits`]).
            pub fn try_plug_expansion(&mut self, device: Box<dyn ExpansionDevice>) -> Result<(), String>;
            /// Plug a device on the printer port (in place of the one there).
            pub fn plug_printer(&mut self, device: Box<dyn PrinterDevice>);
            pub fn expansion_port(&self) -> Option<&ExpansionPort>;
            pub fn expansion_port_mut(&mut self) -> Option<&mut ExpansionPort>;
            pub fn printer_port_mut(&mut self) -> Option<&mut PrinterPort>;
            pub fn printer_port(&self) -> Option<&PrinterPort>;
            /// The sound chips of the cards, named (`right`, `left` for a PlayCity), for the sound
            /// export.
            pub fn expansion_sound_chips(&mut self) -> Vec<(&'static str, &mut bemu_chips::psg::Psg)>;
            /// Record what the CPC writes on its cassette port (File > Tape > Record), from now.
            pub fn start_tape_recording(&mut self);
            /// The recording, as a CDT (`None`: not recording).
            pub fn stop_tape_recording(&mut self) -> Option<Vec<u8>>;
            pub fn tape_recorder(&self) -> Option<&bemu_media::tape::TapeRecorder>;
            pub fn tape_deck(&self) -> Option<&bemu_media::tape::TapeDeck>;
            pub fn tape_deck_mut(&mut self) -> Option<&mut bemu_media::tape::TapeDeck>;
            /// Whether the tape is heard on the speaker (a 464 or a 464 Plus only: their deck's
            /// preamplifier is wired to it, the external deck of a 664 or a 6128 is not).
            pub fn tape_speaker(&self) -> bool;
            /// The tape heard on a 464's speaker (`true`, as on the real machine) or not.
            pub fn set_tape_speaker(&mut self, on: bool);
            pub fn psg(&self) -> &Psg;
            pub fn psg_mut(&mut self) -> &mut Psg;
            /// Start (`Some`) or stop (`None`) producing PSG audio samples - see
            /// [`AudioConfig`] for the format.
            pub fn set_audio_output(&mut self, config: Option<AudioConfig>);
            /// The PSG audio samples produced since the last call (interleaved
            /// left/right in stereo); empty when no audio output is configured.
            pub fn take_audio_samples(&mut self) -> Vec<f32>;
            pub fn keyboard(&self) -> &KeyboardMatrix;
            pub fn keyboard_mut(&mut self) -> &mut KeyboardMatrix;
            pub fn t_state_counter(&self) -> &Counter;
            pub fn nops_counter(&self) -> &Counter;
            pub fn nops_counter_mut(&mut self) -> &mut Counter;
            /// Press the reset button: the chips are reset and the CPU restarts at
            /// 0, as at power on (RAM is kept). [`Self::reset`] alone leaves the
            /// CPU's /WAIT low: it never runs again.
            pub fn restart(&mut self);
            /// Power the machine off and on: [`Self::restart`] with every RAM
            /// bank (extra pages and expansion included) cleared.
            pub fn power_cycle(&mut self);
            /// Reset all the components of the motherboard
            /// Set what reading a port that no chip decodes returns (the CPC leaves
            /// the bus floating: &FF unless something drives it).
            pub fn set_floating_bus(&mut self, value: u8);
            pub fn reset(&mut self);
            /// Execute one tick on all the components of the motherboard and returns the
            /// corresponding gate array information
            /// TODO check if it must be generated before or after
            pub fn tick(&mut self) -> (RgbLevels, Sync);
            /// Watch `address`: [`Self::pc_watch_hit`] tells whether an instruction there was reached since
            /// (`None`: no watch). One comparison per instruction while a watch is set: the typist waits so
            /// for the firmware to read the keyboard (see `Typist::when_waiting_for_a_key` in bemu-basic).
            pub fn watch_pc(&mut self, address: Option<u16>);
            /// Run `action` at the instruction boundary where the PC reaches `address`, once: the code
            /// of the firmware that waits for a key is in the mainline there, not in an interrupt, so
            /// a program can be started or a program put in memory. Replaces the previous trigger.
            pub fn on_pc(&mut self, address: u16, action: PcTrigger);
            /// The host changed what the machine is (a model, a ROM, a disc, a card, a reset).
            pub fn host_changed(&mut self);
            /// Which machine this is, and how many times the host changed it: a past kept of another
            /// identity is of another machine (see `bemu-rewind`).
            pub fn host_identity(&self) -> (u64, u64);
            /// The host changed the machine's memory while it ran (a BASIC program put in): a
            /// checkpoint follows (see `bemu-rewind`).
            pub fn host_edited(&mut self);
            /// How many times the host changed the machine while it ran (a trigger on the PC).
            pub fn host_edits(&self) -> u64;
            /// Whether a trigger waits for the PC (see [`Self::on_pc`]).
            pub fn has_pc_trigger(&self) -> bool;
            /// The machine runs again what it ran (`true`): its writes to the host are left out.
            pub fn set_replaying(&mut self, replaying: bool);
            /// How finely the board is stepped.
            pub fn precision(&self) -> Precision;
            /// Step the board so from the next instruction on (the machine's state is the same
            /// under each).
            pub fn set_precision(&mut self, precision: Precision);
            /// Why a board set to [`Precision::Auto`] runs as [`Precision::Nop`] for now.
            pub fn fallback(&self) -> Fallback;
            /// The host says why auto has to give up the detail of its picture, or that it has
            /// not.
            pub fn set_fallback(&mut self, fallback: Fallback);
            /// The precision the next instruction is stepped at, `Ga` or `Nop` (see `Board`'s).
            pub fn precision_in_force(&self) -> Precision;
            /// The precision as a host shows it: `ga`, `nop`, `auto`, `auto, too slow`,
            /// `ga (device)` and the like (see `ticks_forced_by`).
            pub fn precision_shown(&self) -> &'static str;
            /// Why the board is stepped on the ticks whatever its precision says, if it is.
            pub fn ticks_forced_by(&self) -> Option<&'static str>;
            /// T-states stepped on the Z80's clock since the machine was built: the others were
            /// stepped on the ticks.
            pub fn quarters_run(&self) -> u64;
            /// Those of them that were quiet, each one step off the ticks.
            pub fn quiet_quarters_run(&self) -> u64;
            /// Whether the watched address was reached (see [`Self::watch_pc`]).
            pub fn pc_watch_hit(&self) -> bool;
            /// Return the opcode that will be executed
            pub fn disassemble_next_instruction(&self) -> DisassembledInstruction;
            /// Disassemble a bunch of instruction given an address
            pub fn disassemble_instructions_from(&self, pc: u16, count: usize,) -> Vec<DisassembledInstruction>;
            /// Disassemble the instruction at the given address
            pub fn disassemble_instruction_at(&self, pc: u16) -> DisassembledInstruction;
            /// Execute the right amount of ticks to be sure next CPU tick will be in the start of an instruction
            pub fn tick_until_next_instruction(&mut self);
            /// Provides the memory configuration for a proper access
            /// Fill the extra RAM page `page` (a 128K snapshot's second 64K, ...).
            pub fn load_extra_ram_page(&mut self, page: usize, data: &[u8]);
            pub fn memory_config(&self) -> MemoryConfig;
            /// Changes the rom configuration of the machine
            pub fn force_rom_config(&mut self, config: RomConfig);
            /// The RAM the CPU can reach in all, in KB: 64K without banking, else 64K and the extra
            /// pages.
            pub fn total_ram_kb(&self) -> usize;
            /// The RAM in all (64K to 576K, in 64K steps): the extra pages are added or removed, the
            /// ones kept keep what they hold. The model's own RAM (64K, 128K on a 6128) is
            /// `None`.
            pub fn set_total_ram_kb(&mut self, kb: Option<usize>) -> Result<(), String>;
            /// Unplug the first card of type `T` from the expansion port, the machine running on.
            pub fn unplug_expansion<T: ExpansionDevice>(&mut self) -> Option<Box<dyn ExpansionDevice>>;
            /// Plug `device` on the joystick port, in place of joystick 1 (the one there is unplugged).
            pub fn plug_joystick_port(&mut self, device: Box<dyn JoystickPortDevice>);
            /// Take the device off the joystick port: joystick 1 answers again.
            pub fn unplug_joystick_port(&mut self) -> Option<Box<dyn JoystickPortDevice>>;
            /// The device on the joystick port, if any.
            pub fn joystick_port(&self) -> Option<&dyn JoystickPortDevice>;
            pub fn joystick_port_mut(&mut self) -> Option<&mut dyn JoystickPortDevice>;
            /// Whether the device on the joystick port is a `T`.
            pub fn has_joystick_port<T: JoystickPortDevice>(&self) -> bool;
            /// A device plugged follows the mouse's moves (a mouse, not a light gun): the host can
            /// capture its pointer.
            pub fn wants_relative_pointer(&self) -> bool;
            /// The host's mouse moved (once a poll): the pointing devices plugged follow it.
            pub fn pointer(&mut self, pointer: &Pointer);
            /// Whether a card of type `T` is on the expansion port.
            pub fn has_expansion<T: ExpansionDevice>(&self) -> bool;
            /// Take every card off the expansion port.
            pub fn unplug_expansions(&mut self) -> Vec<Box<dyn ExpansionDevice>>;
            /// Plug `cards`, but those of a kind already plugged.
            pub fn plug_expansions_missing(&mut self, cards: Vec<Box<dyn ExpansionDevice>>);
            /// Unplug whatever is on the printer port.
            pub fn unplug_printer(&mut self) -> Option<Box<dyn PrinterDevice>>;
            /// Put `cartridge` in the slot of a CPC+ (`None`: its system cartridge). Restart it
            /// afterwards, as the cartridge is changed with the power off.
            pub fn insert_cartridge(&mut self, cartridge: Option<bemu_chips::asic::Cartridge>);
            /// Put in the slot of a CPC+ a cartridge with a processor of its own (a C4CPC), whose
            /// memory is what it holds at power on. Restart the machine afterwards.
            pub fn plug_cartridge_device(&mut self, device: Box<dyn CartridgeDevice>) -> Result<(), String>;
            /// The cartridge in the slot, if it is a `T`.
            pub fn cartridge_device<T: CartridgeDevice>(&self) -> Option<&T>;
            pub fn cartridge_device_mut<T: CartridgeDevice>(&mut self) -> Option<&mut T>;
            /// The cartridge with a processor of its own is switched off and on (its button): its
            /// memory is filled again. Restart the machine afterwards.
            pub fn power_on_cartridge_device(&mut self) -> Result<(), String>;
            /// The memory of the cartridge with a processor of its own holds `cartridge` now.
            /// Restart the machine afterwards.
            pub fn fill_cartridge_device(&mut self, cartridge: bemu_chips::asic::Cartridge);
            /// The cartridge in the slot of a CPC+ (`None`: its system cartridge, or a CPC).
            pub fn cartridge(&self) -> Option<&bemu_chips::asic::Cartridge>;
            /// The cartridge of a CPC+, the system one included (`None`: a CPC).
            pub fn any_cartridge(&self) -> Option<&bemu_chips::asic::Cartridge>;
            /// One byte of cartridge page `page` (a CPC+), whatever is paged.
            pub fn read_cartridge_byte(&self, page: u8, offset: u16) -> Option<u8>;
            /// The cartridge page upper ROM `number` reads (a CPC+; `None`: a ROM of its own, a CPC).
            pub fn cartridge_page_of_upper_rom(&self, number: u8) -> Option<u8>;
            /// The CPC+'s register page is at &4000-&7FFF now (RMR2 bits 4-3 at 3).
            pub fn register_page_mapped(&self) -> bool;
            /// One byte of the CPC+'s register page (`address` in &4000-&7FFF), as the CPU reads it
            /// there: `None` where no register answers (the RAM then), or on a CPC.
            pub fn read_register_page(&self, address: u16) -> Option<u8>;
            /// The CPC+'s ASIC.
            pub fn asic(&self) -> Option<&bemu_chips::asic::Asic>;
            /// The CPC+'s analogue input `channel` (0-7) reads `value` (0-&3F).
            pub fn set_analogue_input(&mut self, channel: usize, value: u8);
            /// The CPC+'s ASIC as a snapshot's "CPC+" chunk; `None` on a CPC.
            pub fn asic_snapshot_chunk(&self) -> Option<Vec<u8>>;
            /// Restore the CPC+'s ASIC from a snapshot's "CPC+" chunk.
            pub fn restore_asic_snapshot_chunk(&mut self, chunk: &[u8]) -> Result<(), String>;
            /// Fit `data` as upper ROM `slot` (`None` empties the slot: selecting it gives BASIC, as
            /// on a CPC).
            /// The ROM fitted in upper ROM `slot`, if any.
            pub fn upper_rom(&self, slot: u8) -> Option<&[u8]>;
            pub fn set_upper_rom(&mut self, slot: u8, data: Option<&[u8]>) -> Result<(), String>;
            /// The lower ROM of a CPC (a CPC+'s is a page of its cartridge).
            pub fn lower_rom(&self) -> Option<&[u8]>;
            /// Fit `data` as the lower ROM of a CPC, or the model's own back with `None`. Another
            /// model or another language comes with its own.
            pub fn set_lower_rom(&mut self, data: Option<&[u8]>) -> Result<(), String>;
            /// Fit or remove a disc interface (a DDI-1 on a 464): AMSDOS as upper
            /// ROM 7 and the FDC on its ports.
            pub fn set_disc_interface(&mut self, fitted: bool);
            pub fn has_disc_interface(&self) -> bool;
            /// Whether the MMR banks RAM (6128, or RAM expansion).
            pub fn has_ram_banking(&self) -> bool;
            /// Fit the ROMs of a language: refused when there are none of it for the model.
            pub fn set_keyboard_layout(&mut self, layout: bemu_input::keyboard::KeyboardLayout,) -> Result<(), String>;
            /// What the keys type, as the ROMs fitted say.
            pub fn keyboard_layout(&self) -> bemu_input::keyboard::KeyboardLayout;
            pub fn model(&self) -> CpcModel;
            pub fn disable_lower_rom(&mut self);
            pub fn disable_upper_rom(&mut self);
            /// Change how many extra 64kb RAM pages are fitted, beyond the base
            /// 64kb every CPC has (1 = a stock 128K CPC 6128, the default; up to 7
            /// = a fully populated 512K expansion, the standard CPC6128-style RAM
            /// select's own limit). See [`Memory::set_extra_pages`]. For a real
            /// >512K expansion card (up to 4MB), use [`Self::plug_large_ram_expansion`]
            /// > instead - it calls this with the card's own bank count.
            pub fn set_extra_ram_pages(&mut self, pages: usize);
            /// All the RAM, as a snapshot stores it: the main 64K then, when RAM is banked, each extra
            /// page of the machine (not the banks of a large expansion card).
            pub fn ram_dump(&self) -> Vec<u8>;
            /// How many extra 64kb RAM pages are currently fitted.
            pub fn extra_ram_pages(&self) -> usize;
            /// Plugs a [`LargeRamExpansion`] (the standard Yarek/RAM7/CPC4MB-style
            /// >512K protocol, see `src/expansion.rs`) into the expansion port,
            /// > with `bank_count` 64kb banks fitted (up to 64 = 4MB) - the card's own
            /// > [`Page`]s, not `Memory`'s (see [`Expansion`]'s doc comment
            /// > for why). `Memory::additional_memory` (the CPC's own on-board extra
            /// > page) is left exactly as it was: real hardware wires a plugged-in
            /// > card to the same bus lines, so once one *is* plugged in,
            /// > `RamConfig::with_expansion_high_bits` always redirects every access
            /// > that would have reached it to the card instead - it becomes
            /// > unreachable, not explicitly resized away, matching the spec's own
            /// > note that a real card "replaces", not adds to, that internal page.
            pub fn plug_large_ram_expansion(&mut self, bank_count: usize);
            /// Removes whatever [`LargeRamExpansion`] was plugged in (a no-op if
            /// none was), reverting to the stock machine's own single extra page -
            /// automatically reachable again, since `memory_config()` stops calling
            /// `with_expansion_high_bits` at all once `large_ram_expansion` is
            /// `None`.
            pub fn unplug_large_ram_expansion(&mut self);
            /// How many 64kb banks the currently plugged-in `LargeRamExpansion`
            /// provides, if any - `None` on a stock machine.
            pub fn large_ram_expansion_bank_count(&self) -> Option<usize>;
            /// Write `buffer` at `addr` on, as the CPU would (the CPC+'s register page included).
            pub fn write_buffer(&mut self, addr: u16, buffer: &[u8]);
            /// Write one memory byte according to the memory configuration
            pub fn write_byte(&mut self, addr: u16, byte: u8);
            /// Write `word` at `addr` (low byte first), as the CPU would.
            pub fn write_word(&mut self, addr: u16, word: u16);
            /// Read one memory byte according to the memory configuration
            pub fn read_byte(&self, addr: u16) -> u8;
            /// Debug/diagnostic: one byte of a physical RAM bank, whatever the
            /// current CPU mapping, ROMs ignored.
            pub fn read_physical_ram(&self, page: bemu_chips::memory::PageNumber, bank: bemu_chips::memory::BankNumber, offset: u16,) -> u8;
            /// Record (`true`) or not (`false`, the default) the CPU's bus accesses
            /// for [`Self::take_bus_accesses`]. Watching does not change timing.
            pub fn watch_bus(&mut self, watch: bool);
            /// Record (`true`) or not (the default) the I/O writes alone, for [`Self::take_io_writes`]
            /// (a timing overlay): cheaper than [`Self::watch_bus`].
            pub fn watch_io_writes(&mut self, watch: bool);
            /// The I/O writes `(port, value)` since the last call (none when not watching).
            pub fn take_io_writes(&mut self) -> std::vec::IntoIter<(u16, u8)>;
            /// See [`InterruptsNow`].
            pub fn interrupts_now(&self) -> InterruptsNow;
            /// Follow (`true`) or not (`false`, the default) when the CRTC's VSYNC and HSYNC start, for
            /// [`Self::take_irregular_syncs`]. Watching does not change timing; starting again forgets
            /// the syncs seen before.
            pub fn watch_syncs(&mut self, watch: bool);
            /// Whether the syncs are followed ([`Self::watch_syncs`]).
            pub fn watches_syncs(&self) -> bool;
            /// The syncs that started an unusual time after the previous one of their kind, since the
            /// last call: a VSYNC not 312 lines (19968 NOPs) after the previous VSYNC, an HSYNC not 64
            /// NOPs after the previous HSYNC. Empty when not watching.
            pub fn take_irregular_syncs(&mut self) -> Vec<IrregularSync>;
            /// Look for `events` on each tick, for [`Self::take_events`]; for none, look for nothing. It
            /// does not change the timing, but the board is stepped on its ticks meanwhile.
            pub fn watch_events(&mut self, events: BoardEvents);
            /// The events looked for.
            pub fn watched_events(&self) -> BoardEvents;
            /// Those met since the last call, in their order, each with the T-state it came at.
            pub fn take_events(&mut self) -> Vec<(BoardEvent, usize)>;
            /// The accesses recorded since the last call (empty when not watching).
            pub fn take_bus_accesses(&mut self) -> Vec<BusAccess>;
            /// Keep (`true`) or not the addresses the CPU uses, for
            /// [`Self::take_access_maps`]; they start empty, from now.
            pub fn keep_access_maps(&mut self, keep: bool);
            /// Whether the addresses used are kept ([`Self::keep_access_maps`]).
            pub fn keeps_access_maps(&self) -> bool;
            /// The addresses used since the last call (and the T-state they start at), the maps
            /// starting again empty; `None` when not kept.
            pub fn take_access_maps(&mut self) -> Option<(usize, AccessMaps)>;
            /// Where the CPU address `addr` lands under the current mapping.
            pub fn physical_address(&self, addr: u16) -> PhysicalAddress;
            /// How many 16K RAM banks exist: the base 64K plus the extra pages, on
            /// board or on an expansion card.
            /// Where a write to `addr` goes: always RAM, whatever ROM is read there.
            pub fn physical_address_for_write(&self, addr: u16) -> PhysicalAddress;
            pub fn physical_bank_count(&self) -> u16;
            /// One byte of a 16K RAM bank (see [`Self::physical_bank_count`]),
            /// whatever the CPU mapping. `None` for a bank that does not exist.
            pub fn read_bank_byte(&self, bank: u16, offset: u16) -> Option<u8>;
            /// Write one byte of a 16K RAM bank; `false` for a bank that does not
            /// exist.
            pub fn write_bank_byte(&mut self, bank: u16, offset: u16, byte: u8) -> bool;
            /// Write one byte of the base 64K RAM, whatever is mapped for the CPU
            /// (ROM overlays, extra RAM pages) - the counterpart of
            /// [`Self::read_video_ram_byte`].
            pub fn write_base_ram(&mut self, addr: u16, byte: u8);
            /// Read a byte the way the video hardware sees it: always from RAM, even
            /// where a ROM is currently overlaid for the CPU (the gate array fetches
            /// screen bytes from RAM regardless of the CPU's ROM mapping), and
            /// always from the CPC's fixed base 64K (banks 0-3), regardless of
            /// whatever extra RAM page the CPU's own MMR paging currently has
            /// banked in. On real hardware the gate array's video-fetch address
            /// lines are wired only to the base RAM ICs, entirely independently of
            /// the CPU's own memory mapping - a demo using the MMR to page in an
            /// extra 64K page (e.g. to hold an off-screen layer) never makes that
            /// page visible to the CRTC/GA, only to the CPU. So this deliberately
            /// never consults `self.memory_config()` at all: the standard identity
            /// config (`MemoryConfig::default()`, ROMs off, base Bank0-3) is the
            /// video hardware's *only* view, full stop.
            pub fn read_video_ram_byte(&self, addr: u16) -> u8;
            /// Read a byte as if the lower ROM was mapped in (and no upper ROM),
            /// whatever the CPU's current mapping is - e.g. to reach the firmware
            /// character matrix at &3800 while a ROM-disabled routine is running.
            pub fn read_lower_rom_byte(&self, addr: u16) -> u8;
            pub fn read_word(&self, addr: u16) -> u16;
            pub fn pc(&self) -> u16;
            pub fn sp(&self) -> u16;
            pub fn af(&self) -> u16;
            pub fn af2(&self) -> u16;
            pub fn iff1(&self) -> bool;
            pub fn bc(&self) -> u16;
            pub fn de(&self) -> u16;
            pub fn hl(&self) -> u16;
            pub fn ix(&self) -> u16;
            pub fn iy(&self) -> u16;
            pub fn a(&self) -> u8;
            pub fn b(&self) -> u8;
            pub fn d(&self) -> u8;
            pub fn h(&self) -> u8;
            pub fn ixh(&self) -> u8;
            pub fn iyh(&self) -> u8;
            pub fn c(&self) -> u8;
            pub fn e(&self) -> u8;
            pub fn l(&self) -> u8;
            pub fn x(&self) -> u8;
            pub fn y(&self) -> u8;
            pub fn set_pc(&mut self, value: u16);
            pub fn set_sp(&mut self, value: u16);
            pub fn set_af(&mut self, value: u16);
            pub fn set_bc(&mut self, value: u16);
            pub fn set_de(&mut self, value: u16);
            pub fn set_hl(&mut self, value: u16);
            pub fn set_ix(&mut self, value: u16);
            pub fn set_iy(&mut self, value: u16);
            pub fn is_aligned_with_new_instruction(&self) -> bool;
            /// Whether running on from a state saved now does what the machine does: `Err` names what
            /// a replay could not do again (a card with no state, or one using the host's files or
            /// network).
            pub fn replayable(&self) -> Result<(), String>;
            /// The state of [`Motherboard::save_state`] part by part, each named: what tells which chip
            /// two states differ by.
            pub fn state_parts(&self) -> Vec<(&'static str, Vec<u8>)>;
            /// [`Self::state_parts`] less what only the picture reads: equal for two machines that
            /// ran the same program, one of them at the precision of a NOP.
            pub fn state_parts_without_pixels(&self) -> Vec<(&'static str, Vec<u8>)>;
            /// The video chips of [`Self::state_parts_without_pixels`], a field per line.
            pub fn video_described_without_pixels(&self) -> String;
            /// The devices that keep their state (the cards, the printer port's, the joystick port's),
            /// and the names of those that keep none.
            pub fn device_state_list(&self) -> (Vec<&dyn DeviceState>, Vec<&'static str>);
            /// The devices of [`Motherboard::device_state_list`] that keep their state, to restore.
            pub fn device_states_mut(&mut self) -> Vec<&mut dyn DeviceState>;
            /// How many times the devices changed the host's files so far (see
            /// [`DeviceState::host_writes`]).
            pub fn host_writes(&self) -> u64;
            /// The state of each device that keeps one, by its record code ([`DeviceState`]), and the
            /// names of the devices that keep none.
            pub fn device_states(&self) -> (Vec<([u8; 4], Vec<u8>)>, Vec<&'static str>);
            /// Back to the states of [`Motherboard::device_states`]: each device takes the record of its
            /// code; one without its record is left as it is.
            pub fn restore_device_states(&mut self, records: &[([u8; 4], &[u8])]) -> Result<(), String>;
            /// All the RAM by 16K banks: the machine's (its 64K, then each extra page), then a large
            /// expansion card's.
            pub fn ram_banks(&self) -> Vec<&[u8; 0x4000]>;
            /// The banks of [`Motherboard::ram_banks`], to write.
            pub fn ram_banks_mut(&mut self) -> Vec<&mut [u8; 0x4000]>;
            /// A hash of the state and of the RAM: two machines with the same are in the same state, as
            /// far as what runs next.
            pub fn state_hash(&self) -> u64;
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    /// What a machine shows and holds after `instructions` instructions from power on: every
    /// tick's video output, the RAM, the CPU's registers and the T-states counted.
    fn run(mut machine: Motherboard, instructions: usize) -> (Vec<(RgbLevels, Sync)>, Vec<u8>, [u16; 4], String) {
        let mut video = Vec::new();
        for _ in 0..instructions {
            machine.execute_next_opcode_with_video(|tick| video.push(tick));
        }
        let cpu = [machine.pc(), machine.sp(), machine.af(), machine.hl()];
        (video, machine.ram_dump(), cpu, format!("{:?}", machine.t_state_counter()))
    }

    fn builder(crtc_type: CrtcType, ga_type: GateArrayType) -> MotherboardBuilder {
        let mut builder = MotherboardBuilder::default();
        builder.set_crtc(crtc_type).set_gate_array_type(ga_type);
        builder
    }

    /// The colours a machine shows after the HSYNC ends on lines where the mode was changed:
    /// an HSYNC of `r3` characters ends inside the display (R1 = 50); with 2 of them the mode changes
    /// within a byte (ACCC 9.3.4.3); every byte is #B2, pen n is shown as n, the border as 16.
    fn mode_split(mut machine: Motherboard, r3: u8, from: u8, to: u8) -> Vec<Vec<u8>> {
        for _ in 0..60_000 {
            machine.execute_next_opcode_no_video();
        }
        // 16 hardware colours of distinct levels, and the border's
        const HW: [u8; 17] = [0, 2, 3, 4, 5, 6, 7, 10, 11, 12, 13, 14, 15, 18, 19, 20, 21];
        for (pen, hw) in HW.iter().enumerate() {
            machine.ga_load_register(pen as u8);
            machine.ga_load_register(0x40 | hw);
        }
        let mut banks = machine.ram_banks_mut();
        banks[3].fill(0xb2);
        #[rustfmt::skip]
        let program = [
            0xf3, // DI
            0x01, 0x03, 0xbc, 0xed, 0x49, 0x01, 0x80 | r3, 0xbd, 0xed, 0x49, // R3
            0x01, 0x01, 0xbc, 0xed, 0x49, 0x01, 0x32, 0xbd, 0xed, 0x49, // R1 = 50
            0x01, 0x8c | from, 0x7f, 0xed, 0x49, 0x06, 0x0f, 0x10, 0xfe, // mode `from`, wait
            0x01, 0x8c | to, 0x7f, 0xed, 0x49, 0x06, 0x0f, 0x10, 0xfe, // mode `to`, wait
            0x18, 0xec, // JR to `from`
        ];
        banks[1][..program.len()].copy_from_slice(&program);
        machine.set_pc(0x4000);
        let mut video = Vec::new();
        for _ in 0..20_000 {
            machine.execute_next_opcode_with_video(|tick| video.push(tick));
        }
        let pen = |levels: RgbLevels| {
            HW.iter()
                .position(|&hw| bemu_chips::ga40010::INKS_40010[usize::from(hw)] == levels)
                .map_or(99, |pen| pen as u8)
        };
        let mut lines = Vec::new();
        let mut black = 0;
        for (i, (rgb, _)) in video.iter().enumerate() {
            if pen(*rgb) == 99 {
                black += 1;
            // (33 pixels for 2 characters with a CRTC 2: ACCC 9.3.4.3)
            } else if matches!(std::mem::take(&mut black) as i32 - 16 * i32::from(r3), 0 | 1) {
                lines.push(video[i..].iter().take(16).map(|(rgb, _)| pen(*rgb)).collect());
            }
        }
        lines
    }

    /// A mode changed within a byte (ACCC 9.3.4.3, its tables for an HSYNC that
    /// ends inside the display, byte #B2), on the same pixel with the CRTCs 0, 1 and 2 (9.3.4.1),
    /// whose HS pins do not move together: the 40007 and 40008 take one bit fewer from a mode 2
    /// left and read 1s for the bits gone, the 40010 0s; from mode 0 or 1 both show the same.
    #[test]
    fn a_mode_changed_within_a_byte_shows_the_pens_of_the_compendium() {
        let (b, d) = ([1, 0, 1, 1, 0, 0, 1, 0], [13; 4]);
        // the first 8 pixels shown in the new mode: the byte whose mode changed, then the next
        let to_2 = |c: [u8; 3]| [c[0], c[1], c[2], b[0], b[1], b[2], b[3], b[4]];
        for (ga_type, from, to, there, back) in [
            // mode 2 to 0: (0, b0, 0, b2) or (1, b1, 1, b3); mode 0 to 2: b6, b5, b4
            (GateArrayType::Ga40010, 2, 0, [0, 0, 0, 0, d[0], d[1], d[2], d[3]], to_2([0, 1, 1])),
            (GateArrayType::Ga40007_8, 2, 0, [14, 14, 14, 14, d[0], d[1], d[2], d[3]], to_2([0, 1, 1])),
            // mode 2 to 1: (0, b2) (0, b1) or (1, b3) (1, b2); mode 1 to 2: b5, b4, b3
            (GateArrayType::Ga40010, 2, 1, [0, 0, 1, 1, 1, 1, 0, 0], to_2([1, 1, 0])),
            (GateArrayType::Ga40007_8, 2, 1, [2, 2, 2, 2, 1, 1, 0, 0], to_2([1, 1, 0])),
            // mode 1 to 0: (0, b3, b1, b5) or (1, b3, b1, b5); mode 0 to 1: (b2, b6) (b1, b5)
            (GateArrayType::Ga40010, 1, 0, [3, 3, 3, 3, d[0], d[1], d[2], d[3]], [0, 0, 3, 3, 1, 1, 0, 0]),
            (GateArrayType::Ga40007_8, 1, 0, [11, 11, 11, 11, d[0], d[1], d[2], d[3]], [0, 0, 3, 3, 1, 1, 0, 0]),
        ] {
            for crtc_type in [CrtcType::Crtc0, CrtcType::Crtc1A, CrtcType::Crtc2] {
                let lines = mode_split(builder(crtc_type, ga_type).build(), 2, from, to);
                for (a, z, pens) in [(from, to, there), (to, from, back)] {
                    // a pixel of the old mode before them, but with a CRTC 1, whose black is as
                    // much longer: the last quarter of mode 0's, a half of mode 1's (b6, b2), and
                    // of mode 2 b3, or b4 on the 40007 and 40008, a period late
                    let old = match (a, ga_type) {
                        (0, _) => d[0],
                        (2, GateArrayType::Ga40007_8) => b[3],
                        (2, _) => b[4],
                        _ => 0,
                    };
                    let mut expected = pens.to_vec();
                    if crtc_type != CrtcType::Crtc1A {
                        expected.insert(0, old);
                    }
                    assert!(
                        lines.iter().any(|line| line.starts_with(&expected)),
                        "{crtc_type:?}, {ga_type:?}, mode {a} to {z}: {expected:?} in none of\n{:?}",
                        lines.iter().map(|line| &line[..9]).collect::<std::collections::BTreeSet<_>>()
                    );
                }
            }
        }
    }

    /// After an HSYNC of 3 characters no byte is cut: the Gate Array has had the new mode since
    /// the third one began, and the byte whose end the black uncovers is wholly in it (Shaker
    /// BI H, the photo of a real CRTC 0). See `GaKind::MODE_TICKS`.
    #[test]
    fn a_mode_changed_by_a_longer_hsync_cuts_no_byte() {
        // the second half of #B2 in mode 0, then its first half
        // (the pixel before them, with a CRTC 0 and 2, is the last of the first half)
        let (whole, cut) = ([4, 4, 4, 4, 13, 13, 13, 13], [0, 0, 0, 0, 13, 13, 13, 13]);
        for crtc_type in [CrtcType::Crtc0, CrtcType::Crtc1A, CrtcType::Crtc2] {
            let lines = mode_split(builder(crtc_type, GateArrayType::Ga40010).build(), 3, 2, 0);
            let first = usize::from(crtc_type != CrtcType::Crtc1A);
            let shows = |pens: [u8; 8]| lines.iter().any(|line| line[first..first + 8] == pens);
            assert!(shows(whole) && !shows(cut), "{crtc_type:?}");
        }
    }

    /// [`a_mode_changed_within_a_byte_shows_the_pens_of_the_compendium`] on the ASIC of the
    /// cost-down CPC (ACCC 9.3.4.5, CRTC 4), which takes the mode a
    /// microsecond later: a pixel of the old mode, then the pens the ACCC reads in the rest of the
    /// byte, all on the same place of the line.
    #[test]
    fn a_mode_changed_within_a_byte_on_a_crtc_4_shows_the_pens_of_the_compendium() {
        let table: [(u8, u8, &[u8]); 9] = [
            // b5, then (0, b2, b0, b4) (0, b1, 0, b3); (b0, b4) (0, b3) (0, b2); (0, 0, b0, b4)..
            (2, 0, &[1, 1, 1, 4, 4, 4, 4]),
            (2, 1, &[1, 1, 1, 0, 0, 0, 0]),
            (2, 3, &[1, 1, 1, 0, 0, 0, 0]),
            // (b1, b5, b3, b7), then (b3, b7) (b2, b6) (b1, b5); b7 to b3; (0, 0, b3, b7)..
            (0, 1, &[13, 1, 1, 0, 0, 3, 3]),
            (0, 2, &[13, 1, 0, 1, 1, 0]),
            (0, 3, &[13, 1, 1, 0, 0, 0, 0]),
            // (b3, b7), then (b0, b4, b2, b6) (0, b3, b1, b5); b6 to b2; (0, 0, b2, b6)..
            (1, 0, &[1, 4, 4, 3, 3, 3, 3]),
            (1, 2, &[1, 0, 1, 1, 0, 0]),
            (1, 3, &[1, 0, 0, 3, 3, 3, 3]),
        ];
        for (from, to, pens) in table {
            let lines =
                mode_split(builder(CrtcType::Crtc4, GateArrayType::default()).build(), 2, from, to);
            assert!(
                lines.iter().any(|line| line[1..].starts_with(pens)),
                "mode {from} to {to}: {pens:?} in none of\n{:?}",
                lines.iter().map(|line| &line[..]).collect::<std::collections::BTreeSet<_>>()
            );
        }
    }

    /// Where a palette written over and over changes the colour on the line (ticks from the
    /// end of the monitor's HSYNC, mod 16), in mode `mode` (every byte #FF, pen 1 in mode 2,
    /// 3 in mode 1).
    fn palette_edges(mut machine: Motherboard, mode: u8) -> std::collections::BTreeMap<usize, usize> {
        for _ in 0..60_000 {
            machine.execute_next_opcode_no_video();
        }
        let mut banks = machine.ram_banks_mut();
        banks[3].fill(0xff);
        let pen = if mode == 2 { 1 } else { 3 };
        #[rustfmt::skip]
        let program = [
            0xf3, // DI
            0x01, 0x8c | mode, 0x7f, 0xed, 0x49, // the mode
            0x01, pen, 0x7f, 0xed, 0x49, // the pen
            0x0e, 0x4b, 0xed, 0x49, 0x0e, 0x54, 0xed, 0x49, // white, black
            0x18, 0xf6, // JR to white
        ];
        banks[1][..program.len()].copy_from_slice(&program);
        machine.set_pc(0x4000);
        let mut video = Vec::new();
        for _ in 0..20_000 {
            machine.execute_next_opcode_with_video(|tick| video.push(tick));
        }
        let mut edges = std::collections::BTreeMap::new();
        let mut since = None;
        for w in video.windows(2) {
            if w[0].1.hsync && !w[1].1.hsync {
                since = Some(0);
            }
            if let Some(n) = &mut since {
                *n += 1;
                if *n > 40 && *n < 600 && w[0].0 != w[1].0 {
                    *edges.entry(*n % 16).or_insert(0) += 1;
                }
            }
        }
        edges
    }

    /// An ink written reaches mode 2's pixels a tick sooner than modes 0 and 1's on the 40010
    /// (its first pixel of mode 2 is a tick sooner), the same on the cost-down ASIC (40226):
    /// ACCC 9.2.2, the drawings of page 50.
    #[test]
    fn an_ink_written_reaches_the_pixels_of_the_compendium() {
        // (where an ink written changes the colour, mod 16: the most seen, the other edges
        // being the display's own)
        let edge = |crtc_type, mode| {
            let edges = palette_edges(builder(crtc_type, GateArrayType::Ga40010).build(), mode);
            edges.into_iter().max_by_key(|&(_, n)| n).map(|(at, _)| at)
        };
        assert_eq!(edge(CrtcType::Crtc0, 1), Some(12));
        assert_eq!(edge(CrtcType::Crtc0, 2), Some(11));
        assert_eq!(edge(CrtcType::Crtc4, 1), Some(12));
        assert_eq!(edge(CrtcType::Crtc4, 2), Some(12));
    }

    /// The 40007 and 40008 show the 40010's picture when no mode changes within a byte (see
    /// `Ga40007_8`): the firmware's start is the same, but the first colour
    /// out of the power on, a tick sooner.
    #[test]
    fn the_40007_shows_the_40010s_picture() {
        let a = run(builder(CrtcType::Crtc0, GateArrayType::Ga40010).build(), 60_000);
        let b = run(builder(CrtcType::Crtc0, GateArrayType::Ga40007_8).build(), 60_000);
        let differ: Vec<usize> = (0..a.0.len()).filter(|&i| a.0[i] != b.0[i]).collect();
        assert_eq!(differ, [7]);
        assert!(a.1 == b.1);
        assert_eq!((a.2, a.3), (b.2, b.3));
    }

    /// The last whole frame a machine shows after `instructions`: its lines from the end of
    /// each monitor HSYNC, from the start of the monitor's VSYNC.
    fn last_frame(mut machine: Motherboard, instructions: usize) -> Vec<Vec<RgbLevels>> {
        let mut video = Vec::new();
        for i in 0..instructions {
            if i + 40_000 > instructions {
                machine.execute_next_opcode_with_video(|tick| video.push(tick));
            } else {
                machine.execute_next_opcode_no_video();
            }
        }
        let mut lines: Vec<Vec<RgbLevels>> = Vec::new();
        let mut frames = Vec::new();
        for w in video.windows(2) {
            if !w[0].1.vsync && w[1].1.vsync {
                frames.push(std::mem::take(&mut lines));
            }
            if w[0].1.hsync && !w[1].1.hsync {
                lines.push(Vec::new());
            }
            if let Some(line) = lines.last_mut() {
                line.push(w[1].0);
            }
        }
        frames.pop().expect("a whole frame")
    }

    /// A frame's pixels as one number (FNV-1a over the levels, line by line).
    fn frame_hash(frame: &[Vec<RgbLevels>]) -> u64 {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for line in frame {
            for byte in line.iter().flat_map(|c| [c.r(), c.g(), c.b(), -1.0]).map(|v| v as i32 as u8) {
                hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        hash
    }

    /// The CPC+ on its ASIC shows what it showed on the board it had before (the older Gate
    /// Array, now gone, against which these were measured): an ink written along the line
    /// changes the colour on the same pixels in each mode (see [`palette_edges`]), and BASIC's
    /// start is the same picture.
    #[test]
    fn the_plus_shows_the_older_boards_picture() {
        let mut plus = MotherboardBuilder::default();
        plus.set_model(CpcModel::Cpc6128Plus);
        assert_eq!(plus.build().fit(), Fit::PlusAsic);
        let mode_0 = [(0, 3), (2, 863), (3, 600)];
        let modes_1_2 = [(0, 3), (2, 863), (3, 600), (8, 1920)];
        for (mode, edges) in [(0, &mode_0[..]), (1, &modes_1_2[..]), (2, &modes_1_2[..])] {
            let seen: Vec<_> = palette_edges(plus.build(), mode).into_iter().collect();
            // (one more or less where the instructions looked at start or end inside a line)
            let same = |(a, b): (&(usize, usize), &(usize, usize))| a.0 == b.0 && a.1.abs_diff(b.1) <= 1;
            assert!(seen.len() == edges.len() && seen.iter().zip(edges).all(same), "mode {mode}: {seen:?}");
        }
        let frame = last_frame(plus.build(), 600_000);
        assert_eq!(frame_hash(&frame), 8292341135883605717, "BASIC's start");
    }

    /// Another CRTC moves the machine to its board, the registers and the Gate Array's state
    /// with it; a CPC+ goes to its ASIC, and back.
    #[test]
    fn another_crtc_moves_the_machine_to_its_board() {
        let mut machine = builder(CrtcType::Crtc0, GateArrayType::Ga40010).build();
        for _ in 0..30_000 {
            machine.execute_next_opcode_no_video();
        }
        let (registers, palette, rmr) = (machine.crtc_registers(), machine.ga_palette(), machine.ga_rmr());
        let period = machine.ga_period();
        machine.change_crtc(CrtcType::Crtc2).unwrap();
        assert_eq!(machine.fit(), Fit::Ga40010Crtc2);
        assert_eq!(machine.crtc_type(), CrtcType::Crtc2);
        // as the new chip stores them (a CRTC 2 has no VSYNC width in R3)
        for r in [0, 1, 2, 4, 5, 6, 7, 9, 12, 13] {
            assert_eq!(machine.crtc_registers()[r], registers[r], "R{r}");
        }
        assert_eq!(machine.crtc_registers()[3], registers[3] & 0x0f);
        assert_eq!((machine.ga_palette(), machine.ga_rmr(), machine.ga_period()), (palette, rmr, period));
        machine.change_crtc(CrtcType::Crtc1B).unwrap();
        assert_eq!((machine.fit(), machine.crtc_type()), (Fit::Ga40010Crtc1, CrtcType::Crtc1B));
        machine.change_crtc(CrtcType::Crtc1A).unwrap();
        assert_eq!((machine.fit(), machine.crtc_type()), (Fit::Ga40010Crtc1, CrtcType::Crtc1A));
        // the CPC+ is on its ASIC, and gives back the CRTC it had
        machine.change_model(CpcModel::Cpc6128Plus);
        assert_eq!((machine.fit(), machine.crtc_type()), (Fit::PlusAsic, CrtcType::Crtc3));
        machine.change_model(CpcModel::Cpc6128);
        assert_eq!((machine.fit(), machine.crtc_type()), (Fit::Ga40010Crtc1, CrtcType::Crtc1A));
        machine.set_gate_array_type(GateArrayType::Ga40007_8).unwrap();
        assert_eq!(machine.fit(), Fit::Ga40007Crtc1);
        for _ in 0..30_000 {
            machine.execute_next_opcode_no_video();
        }
        // a state names its board: a machine on another moves to it
        let state = machine.save_state();
        let mut other = builder(CrtcType::Crtc0, GateArrayType::Ga40010).build();
        other.restore_state(&state).unwrap();
        assert_eq!((other.fit(), other.crtc_type()), (Fit::Ga40007Crtc1, CrtcType::Crtc1A));
    }

    /// The CPCs that were made (ACCC, the Gate Array compatibility table): a 464 and a 6128 take
    /// a 40007/40008 or a 40010 with a CRTC 0, 1 or 2, or come on the cost-down board (CRTC 4);
    /// a 664 has a 40010 and a CRTC 0, 1 or 2; a CPC+ its ASIC's CRTC 3. Every other is refused,
    /// and the builder fits the nearest one made.
    #[test]
    fn only_the_cpcs_made_are_built() {
        let crtcs = [
            CrtcType::Crtc0,
            CrtcType::Crtc1A,
            CrtcType::Crtc1B,
            CrtcType::Crtc2,
            CrtcType::Crtc3,
            CrtcType::Crtc4,
        ];
        let gas = [GateArrayType::Ga40010, GateArrayType::Ga40007_8];
        for model in CpcModel::ALL {
            for crtc_type in crtcs {
                for ga_type in gas {
                    let made = match model {
                        CpcModel::Cpc464 | CpcModel::Cpc6128 => crtc_type != CrtcType::Crtc3,
                        CpcModel::Cpc664 => {
                            !matches!(crtc_type, CrtcType::Crtc3 | CrtcType::Crtc4)
                                && ga_type == GateArrayType::Ga40010
                        }
                        _ => crtc_type == CrtcType::Crtc3,
                    };
                    let mut builder = MotherboardBuilder::default();
                    builder
                        .set_model(model)
                        .set_crtc(crtc_type)
                        .set_gate_array_type(ga_type);
                    let what = format!("{model:?} {crtc_type:?} {ga_type:?}");
                    assert_eq!(Fit::of(model, crtc_type, ga_type).is_ok(), made, "{what}");
                    // (the builder makes a CPC with a CRTC 3 a CPC+, and gives a CPC+ its CRTC 3)
                    let (model, crtc_type) = (builder.model(), builder.crtc());
                    let made = Fit::of(model, crtc_type, ga_type).is_ok();
                    assert_eq!(builder.check().is_ok(), made, "{what}");
                    let machine = builder.build();
                    let built = (machine.model(), machine.crtc_type(), machine.gate_array_type());
                    let nearest = Fit::nearest(model, crtc_type, ga_type);
                    if made {
                        assert_eq!(built, (model, crtc_type, ga_type), "{what}");
                    } else {
                        assert_eq!(built, (model, nearest.0, nearest.1), "{what}");
                        assert!(Fit::of(model, nearest.0, nearest.1).is_ok(), "{what}");
                    }
                }
            }
        }
    }

    /// A machine running as a CPC that was not made is refused, and left as it is; becoming a
    /// 664 brings its own chips.
    #[test]
    fn a_running_machine_stays_a_cpc_that_was_made() {
        let mut builder = MotherboardBuilder::default();
        builder
            .set_model(CpcModel::Cpc6128)
            .set_crtc(CrtcType::Crtc1A)
            .set_gate_array_type(GateArrayType::Ga40007_8);
        let mut machine = builder.build();
        machine.change_model(CpcModel::Cpc664);
        assert_eq!(machine.gate_array_type(), GateArrayType::Ga40010);
        assert_eq!(machine.crtc_type(), CrtcType::Crtc1A);
        assert!(machine.set_gate_array_type(GateArrayType::Ga40007_8).is_err());
        assert!(machine.change_crtc(CrtcType::Crtc4).is_err());
        assert_eq!(machine.gate_array_type(), GateArrayType::Ga40010);
        assert_eq!(machine.crtc_type(), CrtcType::Crtc1A);

        let mut builder = MotherboardBuilder::default();
        builder.set_model(CpcModel::Cpc6128).set_crtc(CrtcType::Crtc4);
        let mut machine = builder.build();
        machine.change_model(CpcModel::Cpc664);
        assert_eq!(machine.crtc_type(), CrtcType::Crtc0);
        machine.change_model(CpcModel::Cpc464);
        assert!(machine.change_crtc(CrtcType::Crtc4).is_ok());
        assert!(machine.set_gate_array_type(GateArrayType::Ga40007_8).is_ok());
    }

    /// A machine restored from a state (a snapshot's BEMU chunk, a rewind checkpoint) goes on
    /// as the one saved, tick by tick: every chip keeps its inner state in it. The machine it is
    /// restored on is built on another board (the other Gate Array): it moves to the state's.
    #[test]
    fn a_restored_machine_runs_on_as_the_one_saved() {
        for (crtc_type, ga_type) in [
            (CrtcType::Crtc0, GateArrayType::Ga40010),
            (CrtcType::Crtc1A, GateArrayType::Ga40007_8),
            (CrtcType::Crtc2, GateArrayType::Ga40010),
            (CrtcType::Crtc4, GateArrayType::Ga40010),
        ] {
            let mut saved = builder(crtc_type, ga_type).build();
            // in the middle of a frame, the firmware running
            for _ in 0..40_000 {
                saved.execute_next_opcode_no_video();
            }
            let other_ga = match ga_type {
                GateArrayType::Ga40010 => GateArrayType::Ga40007_8,
                GateArrayType::Ga40007_8 => GateArrayType::Ga40010,
            };
            let mut restored = builder(crtc_type, other_ga).build();
            restored.restore_state(&saved.save_state()).unwrap();
            let banks: Vec<[u8; 0x4000]> = saved.ram_banks().into_iter().copied().collect();
            for (bank, data) in restored.ram_banks_mut().into_iter().zip(&banks) {
                *bank = *data;
            }
            assert_eq!(restored.fit(), saved.fit(), "{crtc_type:?}");
            assert_eq!(restored.save_state(), saved.save_state(), "{crtc_type:?}: the state");
            let (a, b) = (run(saved, 20_000), run(restored, 20_000));
            let first = a.0.iter().zip(&b.0).position(|(x, y)| x != y);
            assert_eq!(first, None, "{crtc_type:?}: the first tick that differs");
            assert!(a.1 == b.1, "{crtc_type:?}: the RAM");
            assert_eq!((a.2, &a.3), (b.2, &b.3), "{crtc_type:?}: the CPU");
        }
        // a state the machine cannot take leaves it on its board
        let cpc = builder(CrtcType::Crtc0, GateArrayType::Ga40010).build();
        let mut plus = MotherboardBuilder::default();
        let mut plus = plus.set_model(CpcModel::Cpc6128Plus).build();
        let before = plus.save_state();
        assert!(plus.restore_state(&cpc.save_state()).is_err());
        assert_eq!(plus.fit(), Fit::PlusAsic);
        assert_eq!(plus.save_state(), before);
    }
}

//! The builder of a machine: its model, its chips, its memory, its cards.

use super::*;

/// The cards [`MotherboardBuilder::plug`] takes.
const MOST_CARDS: usize = 16;

/// TODO add the other kinds of varitions
#[derive(Default, Clone, Copy)]
pub struct MotherboardBuilder {
    /// How finely the board is stepped (`None`: as `BEMU_PRECISION` says, the ticks without it)
    precision: Option<Precision>,
    /// The type of CRTC in the motherboard
    crtc_type: Option<CrtcType>,
    /// Which of the two classic Gate Array chip families is fitted - see
    /// [`bemu_chips::ga::GateArrayType`]'s own doc comment.
    ga_type: Option<bemu_chips::ga::GateArrayType>,
    /// The manufacturer identity the firmware reads back via PPI port B
    /// (bits 1-3) to pick which name ("Amstrad", "Schneider", ...) to print
    /// in the boot banner.
    brand: Option<Brand>,
    keyboard_layout: Option<bemu_input::keyboard::KeyboardLayout>,
    /// The cards of the expansion port that need no file (see [`Self::plug`]).
    cards: [Option<fn() -> Box<dyn ExpansionDevice>>; MOST_CARDS],
    #[cfg(feature = "ext-digiblaster")]
    digiblaster: bool,
    /// An AMX mouse on the joystick port.
    amx_mouse: bool,
    /// A Gunstick on the joystick port.
    gunstick: bool,
    /// A DMP2000 printer on the printer port.
    dmp2000: bool,
    /// The files it writes by itself, once idle.
    dmp2000_export: Option<&'static str>,
    dmp2000_charset: u8,
    /// Another EPROM than the one embedded, for the printer's characters.
    dmp2000_font: Option<&'static [u8]>,
    dmp2000_realtime: bool,
    /// Willy with an OPL3LPT, at this base.
    #[cfg(feature = "ext-willy")]
    willy_opl3: Option<u16>,
    /// If interruption are allowed
    enable_interruptions: bool, // false by default
    disable_lower_rom: bool, // false by default
    disable_upper_rom: bool, // false by defualt
    extra_ram_pages: Option<usize>,
    large_ram_expansion_banks: Option<usize>,
    model: Option<CpcModel>,
    disc_interface: Option<bool>,
}

impl MotherboardBuilder {
    /// How finely the board is stepped (see [`Precision`]).
    pub fn set_precision(&mut self, precision: Precision) -> &mut Self {
        self.precision = Some(precision);
        self
    }

    /// CRTC 3 makes the machine a CPC+ (its ASIC holds that CRTC), and a CPC+ has no other.
    pub fn set_crtc(&mut self, crtc_type: CrtcType) -> &mut Self {
        self.crtc_type = Some(crtc_type);
        self
    }

    /// Which of the two classic Gate Array chip families is fitted - see
    /// [`bemu_chips::ga::GateArrayType`]'s own doc comment. Defaults to the
    /// 40010 (unset), matching what this emulator always modelled before
    /// this option existed.
    pub fn set_gate_array_type(&mut self, ga_type: bemu_chips::ga::GateArrayType) -> &mut Self {
        self.ga_type = Some(ga_type);
        self
    }

    /// The machine: its ROMs and RAM banking (6128 if unset).
    pub fn set_model(&mut self, model: CpcModel) -> &mut Self {
        self.model = Some(model);
        self
    }

    /// Fit (a DDI-1 on a 464) or remove the disc interface: the model's
    /// own if unset.
    pub fn set_disc_interface(&mut self, fitted: bool) -> &mut Self {
        self.disc_interface = Some(fitted);
        self
    }

    /// The ROMs of a language and its keyboard (French: AZERTY), where there are some for the
    /// model (see `KeyboardLayout::fits`), or the English ones.
    pub fn set_keyboard_layout(&mut self, layout: bemu_input::keyboard::KeyboardLayout) -> &mut Self {
        self.keyboard_layout = Some(layout);
        self
    }

    /// Plug a card that needs no file, as it is when switched on.
    pub fn plug<T: ExpansionDevice + Default>(&mut self) -> &mut Self {
        let place = self.cards.iter_mut().find(|card| card.is_none()).expect("a place for the card");
        *place = Some(|| Box::<T>::default());
        self
    }

    /// Plug an AMX mouse on the joystick port (in place of joystick 1).
    pub fn plug_amx_mouse(&mut self) -> &mut Self {
        self.amx_mouse = true;
        self
    }

    /// Plug a Gunstick (a light gun) on the joystick port (in place of joystick 1).
    pub fn plug_gunstick(&mut self) -> &mut Self {
        self.gunstick = true;
        self
    }

    /// Plug Willy with an OPL3LPT (an OPL3) at `base` (&FEBC usually).
    #[cfg(feature = "ext-willy")]
    pub fn plug_willy_opl3(&mut self, base: u16) -> &mut Self {
        self.willy_opl3 = Some(base);
        self
    }

    /// Plug an Amstrad DMP2000 printer on the printer port.
    pub fn plug_dmp2000(&mut self) -> &mut Self {
        self.dmp2000 = true;
        self
    }

    /// The DMP2000's EPROM (its characters).
    pub fn set_dmp2000_font(&mut self, eprom: &'static [u8]) -> &mut Self {
        self.dmp2000_font = Some(eprom);
        self
    }

    /// The DMP2000's character set (ESC R n's numbers), and whether it takes its real time.
    pub fn set_dmp2000(&mut self, charset: u8, realtime: bool) -> &mut Self {
        self.dmp2000_charset = charset;
        self.dmp2000_realtime = realtime;
        self
    }

    /// The DMP2000 writes its files (`prefix.txt`...) by itself, a while after its last byte.
    pub fn export_dmp2000_to(&mut self, prefix: &'static str) -> &mut Self {
        self.dmp2000_export = Some(prefix);
        self
    }

    /// Plug a Digiblaster (an 8-bit DAC on the printer port).
    #[cfg(feature = "ext-digiblaster")]
    pub fn plug_digiblaster(&mut self) -> &mut Self {
        self.digiblaster = true;
        self
    }

    pub fn set_brand(&mut self, brand: Brand) -> &mut Self {
        self.brand = Some(brand);
        self
    }

    pub fn enable_interruptions(&mut self) -> &mut Self {
        self.enable_interruptions = true;
        self
    }

    pub fn disable_lower_rom(&mut self) -> &mut Self {
        self.disable_lower_rom = true;
        self
    }

    pub fn disable_upper_rom(&mut self) -> &mut Self {
        self.disable_upper_rom = true;
        self
    }

    /// Fit `pages` extra 64kb RAM pages beyond the base 64kb every CPC has
    /// (1 = a stock 128K CPC 6128, the default if unset; up to 7 = a fully
    /// populated 512K expansion). See [`Motherboard::set_extra_ram_pages`].
    pub fn set_extra_ram_pages(&mut self, pages: usize) -> &mut Self {
        self.extra_ram_pages = Some(pages);
        self
    }

    /// Plugs a [`bemu_chips::expansion::LargeRamExpansion`] (the standard
    /// Yarek/RAM7/CPC4MB-style >512K protocol) into the expansion port,
    /// with `bank_count` 64kb banks fitted (up to 64 = 4MB). See
    /// [`Motherboard::plug_large_ram_expansion`].
    pub fn plug_large_ram_expansion(&mut self, bank_count: usize) -> &mut Self {
        self.large_ram_expansion_banks = Some(bank_count);
        self
    }

    /// The CRTC chosen (the default one if unset).
    /// The RAM it is built with, in KB (`None`: the model's own).
    pub fn ram_kb(&self) -> Option<usize> {
        match (self.large_ram_expansion_banks, self.extra_ram_pages) {
            (Some(banks), _) => Some(64 + 64 * banks),
            (None, Some(pages)) => Some(64 * (1 + pages)),
            (None, None) => None,
        }
    }

    /// The model chosen (the default one if unset).
    pub fn model(&self) -> CpcModel {
        let model = self.model.unwrap_or_default();
        match self.crtc_type {
            Some(CrtcType::Crtc3) => model.for_crtc(3),
            _ => model,
        }
    }

    /// The CRTC of the machine: the one chosen, CRTC 3 on a CPC+.
    pub fn crtc(&self) -> CrtcType {
        if self.model().is_plus() {
            CrtcType::Crtc3
        } else {
            self.crtc_type.unwrap_or_default()
        }
    }

    /// The Gate Array chosen (the default one if unset).
    pub fn gate_array_type(&self) -> bemu_chips::ga::GateArrayType {
        self.ga_type.unwrap_or_default()
    }

    /// Whether such a CPC was made: its model, its CRTC and its Gate Array (the table of
    /// `bemu_chips::video::mounts`). [`Self::build`] builds the nearest one that was.
    pub fn check(&self) -> Result<(), String> {
        Fit::of(self.model(), self.crtc(), self.gate_array_type()).map(drop)
    }

    pub fn build(mut self) -> Motherboard {
        let model = self.model();
        if let Err(e) = self.check() {
            let (crtc_type, ga_type) = Fit::nearest(model, self.crtc(), self.gate_array_type());
            eprintln!("{e}: a {crtc_type:?} and a {ga_type:?} are fitted");
            self.crtc_type = Some(crtc_type);
            self.ga_type = Some(ga_type);
        }
        let fit = Fit::of(model, self.crtc(), self.gate_array_type())
            .expect("the nearest chips are of a CPC that was made");
        facade::on_mount!(model, fit, M, V => facade::mount::<M, V>(self.build_board::<V>()))
            .expect("Fit::of gives the boards a model is made with")
    }

    /// The board, built for the video part `V` (see [`Fit`]).
    fn build_board<V: VideoChips>(self) -> Board<V> {
        let (model, crtc_type) = (self.model(), self.crtc());

        let mut motherboard = Board::<V> {
            video: V::for_crtc(crtc_type),
            ..Default::default()
        };
        if let Some(precision) = self.precision {
            motherboard.set_precision(precision);
        }
        if self.model.is_some() || model.is_plus() {
            motherboard.set_model(model);
        }
        if let Some(fitted) = self.disc_interface {
            motherboard.set_disc_interface(fitted);
        }
        if let Some(layout) = self.keyboard_layout {
            if let Err(e) = motherboard.set_keyboard_layout(layout) {
                eprintln!("{e}");
            }
        }
        for card in self.cards.into_iter().flatten() {
            motherboard.plug_expansion(card());
        }
        if self.amx_mouse {
            motherboard.plug_joystick_port(Box::new(crate::mice::AmxMouse::default()));
        }
        if self.gunstick {
            motherboard.plug_joystick_port(Box::new(crate::mice::Gunstick::default()));
        }
        #[cfg(feature = "ext-willy")]
        if let Some(base) = self.willy_opl3 {
            motherboard.plug_expansion(Box::new(bemu_ext_willy::willy::Opl3Lpt::new(base)));
        }
        #[cfg(feature = "ext-digiblaster")]
        if self.digiblaster {
            motherboard.plug_printer(Box::new(crate::sound_cards::Digiblaster::default()));
        }
        if self.dmp2000 {
            let mut printer = bemu_ext_dmp2000::dmp2000::Dmp2000::with_os_rom(bemu_base::roms::OS6128.get());
            if let Some(prefix) = self.dmp2000_export {
                printer.export_to(prefix);
            }
            // its own characters: the EPROM it has, or the one it is given
            if let Err(e) = printer.load_font_rom(self.dmp2000_font.unwrap_or(bemu_base::roms::DMP2000.get()))
            {
                eprintln!("DMP2000's EPROM: {e}");
            }
            printer.set_international_set(self.dmp2000_charset);
            printer.set_realtime(self.dmp2000_realtime);
            motherboard.plug_printer(Box::new(printer));
        }
        if let Some(brand) = self.brand {
            motherboard.ppi.set_brand(brand);
        }
        if let Some(ga_type) = self.ga_type {
            motherboard.ga_type = ga_type;
        }
        motherboard.fit_crtc_chips();

        if self.disable_lower_rom {
            motherboard.disable_lower_rom();
        }
        if self.disable_upper_rom {
            motherboard.disable_upper_rom();
        }
        if let Some(pages) = self.extra_ram_pages {
            motherboard.set_extra_ram_pages(pages);
        }
        if let Some(bank_count) = self.large_ram_expansion_banks {
            motherboard.plug_large_ram_expansion(bank_count);
        }
        motherboard.stabilize_run();

        if self.enable_interruptions {
            motherboard.cpu.iff1 = true;
            motherboard.cpu.iff2 = true;
            motherboard.cpu.im = InterruptMode::Mode1;
        }

        motherboard
    }
}

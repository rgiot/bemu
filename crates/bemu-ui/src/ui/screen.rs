//! Debug > Code and memory > Screen memory: the video RAM as the CRTC and the Gate Array show it, from the
//! CRTC's start address, width and character height and the Gate Array's mode and inks - or from
//! the address, width, height and mode given (a sprite sheet, a screen not shown yet). The picture
//! is cpclib-dap's (`screen_view_matrix`, what its VS Code screen view draws).

use bemu_core::motherboard::Motherboard;

/// The window's fields (empty: the CRTC's / Gate Array's).
#[derive(Default)]
pub(crate) struct ScreenState {
    address: String,
    width: String,
    row_height: String,
    rows: String,
    /// `None`: the Gate Array's mode.
    mode: Option<u8>,
    /// The bytes one after the other (a sprite sheet) rather than the CRTC's interleaving.
    linear: bool,
    /// The window's own inks for some pens (firmware numbers): never written to the CPC.
    overrides: [Option<u8>; 16],
    /// Read through a paging of its own (the paging form), not the RAM the CRTC shows.
    own_paging: bool,
    paging: super::paging::Paging,
    texture: Option<egui::TextureHandle>,
    /// What the picture was made of (a hash of its bytes, its shape and its colours) and its
    /// size: the same, it is not made again.
    drawn: Option<(u64, [usize; 2])>,
}

impl ScreenState {
    /// The picture is made again (in another context).
    pub(crate) fn forget_texture(&mut self) {
        self.texture = None;
        self.drawn = None;
    }

    #[cfg(test)]
    pub(crate) fn has_texture(&self) -> bool {
        self.texture.is_some()
    }
}

/// Where the byte `column` of picture line `line` is: the CRTC's addressing (each character row
/// `width` bytes on, each of its lines &800 further, within the 16K page of `start`).
pub(crate) fn byte_address(start: u16, width: u16, row_height: u16, line: u16, column: u16) -> u16 {
    let base = start & 0xc000;
    let row = line / row_height.max(1);
    let raster = line % row_height.max(1) % 8;
    base + ((start & 0x3fff)
        .wrapping_add(row.wrapping_mul(width))
        .wrapping_add(raster * 0x800)
        .wrapping_add(column)
        & 0x3fff)
}

fn field(ui: &mut egui::Ui, label: &str, text: &mut String, hint: String) {
    ui.label(label);
    // what is no number is said so (the CRTC's value, the hint, is used meanwhile)
    let wrong = !text.trim().is_empty() && number(text).is_none();
    let response = ui.add(
        egui::TextEdit::singleline(text)
            .hint_text(hint)
            .desired_width(56.0)
            .text_color_opt(wrong.then(|| ui.visuals().error_fg_color)),
    );
    if wrong {
        response.on_hover_text("Not a number: the CRTC's value is used");
    }
}

fn number(text: &str) -> Option<u16> {
    let text = text.trim();
    match text
        .strip_prefix('&')
        .or_else(|| text.strip_prefix('#'))
        .or_else(|| text.strip_prefix("0x"))
    {
        Some(hex) => u16::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    }
}

pub fn show(ui: &mut egui::Ui, mb: &Motherboard, state: &mut ScreenState) {
    let crtc = mb.crtc_registers();
    let crtc_start = cpclib_dap::inspect::crtc_screen_start_address(crtc[12], crtc[13]) as u16;
    let (crtc_width, crtc_height) = cpclib_dap::inspect::crtc_screen_defaults(&crtc);
    let ga_mode = mb.ga_mode();
    ui.horizontal(|ui| {
        field(
            ui,
            "Address",
            &mut state.address,
            format!("&{crtc_start:04X}"),
        );
        field(ui, "Width", &mut state.width, format!("{crtc_width}"));
        field(
            ui,
            "Lines/row",
            &mut state.row_height,
            format!("{crtc_height}"),
        );
        field(ui, "Rows", &mut state.rows, format!("{}", crtc[6]));
    });
    ui.horizontal(|ui| {
        ui.label("Mode");
        let names = ["Gate Array's", "0", "1", "2", "3"];
        let mut index = state.mode.map_or(0, |m| usize::from(m) + 1);
        egui::ComboBox::from_id_salt("screen-mode")
            .show_index(ui, &mut index, 5, |i| names[i].to_owned());
        state.mode = (index > 0).then(|| index as u8 - 1);
        ui.checkbox(&mut state.linear, "Linear").on_hover_text(
            "The bytes one after the other (a sprite sheet), not the CRTC's interleaving",
        );
        if ui.button("The CRTC's").clicked() {
            *state = ScreenState {
                texture: state.texture.take(),
                ..ScreenState::default()
            };
        }
    });
    // the bytes: the main 64K, as the CRTC reads them, or through a paging of one's own (another
    // bank, a ROM, a CPC+'s cartridge page)
    ui.checkbox(&mut state.own_paging, "Read through a paging of its own")
        .on_hover_text(
            "Unchecked: the main 64K, what the CRTC shows whatever the CPU has paged in",
        );
    if state.own_paging {
        super::paging::show(ui, "screen", mb, &mut state.paging);
    }
    pens(ui, mb, state);
    let start = number(&state.address).unwrap_or(crtc_start);
    let width = number(&state.width)
        .unwrap_or(crtc_width as u16)
        .clamp(1, 128);
    let row_height = number(&state.row_height)
        .unwrap_or(crtc_height as u16)
        .clamp(1, 32);
    let rows = number(&state.rows)
        .unwrap_or(u16::from(crtc[6]))
        .clamp(1, 64);
    let mode = state.mode.unwrap_or(ga_mode);
    let lines = rows * row_height;
    // the RAM the CRTC reads (the base 64K, whatever the CPU has paged in), or the window's paging
    let memory: Vec<u8> = (0..=0xffffu16)
        .map(|address| {
            if state.own_paging {
                state.paging.read(mb, address)
            } else {
                mb.read_bank_byte(address / 0x4000, address & 0x3fff)
                    .unwrap_or(0)
            }
        })
        .collect();
    // a CPC+: each pen a distinct ink, read back as the pen, then coloured by the ASIC's 12-bit
    // palette (the 27 inks cannot say its 4096 colours)
    let plus = mb.ga_plus();
    let pens: Vec<u8> = match plus {
        Some(_) => (0..17)
            .map(|pen| cpclib::image::ga::Ink::INKS[pen].gate_array_value() & 0x1f)
            .collect(),
        None => mb.ga_inks()
            .iter()
            .map(|ink| ink.hardware_number() & 0x1f)
            .collect(),
    };
    // made again only when what it shows changed (a machine paused: the same picture)
    let key = {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        (&memory, &pens, start, width, lines, row_height, mode, state.linear, state.overrides)
            .hash(&mut hasher);
        if let Some(video) = plus {
            for pen in 0..17 {
                super::chips::rgb_color(video.rgb(pen)).to_array().hash(&mut hasher);
            }
        }
        hasher.finish()
    };
    if state.texture.is_none() || state.drawn.map(|(drawn, _)| drawn) != Some(key) {
    let palette =
        cpclib_dap::inspect::palette_from_raw_ga(&pens.try_into().expect("16 pens and the border"));
    let encoding = if state.linear {
        cpclib_dap::inspect::ScreenEncoding::Cpc
    } else {
        cpclib_dap::inspect::ScreenEncoding::Screen
    };
    let matrix = match cpclib_dap::inspect::screen_view_matrix(
        usize::from(start),
        usize::from(width),
        usize::from(lines),
        mode,
        &palette,
        &memory,
        usize::from(row_height),
        &if plus.is_some() {
            // the overrides are coloured below, with the pens read back
            Vec::new()
        } else {
            state
                .overrides
                .iter()
                .map(|ink| ink.map(|n| cpclib::image::ga::Ink::INKS[usize::from(n)]))
                .collect::<Vec<_>>()
        },
        encoding,
    ) {
        Ok(matrix) => matrix,
        Err(error) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
            state.drawn = None;
            return;
        }
    };
    let mut picture = matrix.as_image();
    if let Some(video) = plus {
        // the marker inks back to their pens, coloured as the ASIC (or the window) has them
        let marker = |pen: usize| cpclib::image::ink::INKS_RGB_VALUES[pen].0;
        let markers: Vec<[u8; 3]> = (0..17).map(marker).collect();
        let colours: Vec<[u8; 3]> = (0..17)
            .map(|pen| match state.overrides.get(pen).copied().flatten() {
                Some(ink) => {
                    let c = super::widgets::ink_color(ink);
                    [c.r(), c.g(), c.b()]
                }
                None => {
                    let c = super::chips::rgb_color(video.rgb(pen));
                    [c.r(), c.g(), c.b()]
                }
            })
            .collect();
        for pixel in picture.pixels_mut() {
            if let Some(pen) = markers.iter().position(|m| *m == pixel.0) {
                pixel.0 = colours[pen];
            }
        }
    }
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let image = egui::ColorImage::from_rgb([w, h], picture.as_raw());
    match &mut state.texture {
        Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
        None => {
            state.texture =
                Some(ui.ctx().load_texture("screen-memory", image, egui::TextureOptions::NEAREST));
        }
    }
    state.drawn = Some((key, [w, h]));
    }
    let (Some(texture), Some((_, [w, h]))) = (state.texture.clone(), state.drawn) else {
        return;
    };
    let response = ui.add(egui::Image::new(&texture).sense(egui::Sense::hover()));
    // the byte under the pointer
    if let Some(pointer) = response.hover_pos() {
        let rect = response.rect;
        let x = ((pointer.x - rect.left()) / rect.width() * w as f32) as usize;
        let y = ((pointer.y - rect.top()) / rect.height() * h as f32) as usize;
        let (column, line) = ((x / 8) as u16, (y / 2) as u16);
        if column < width && line < lines {
            let address = if state.linear {
                start
                    .wrapping_add(line.wrapping_mul(width))
                    .wrapping_add(column)
            } else {
                byte_address(start, width, row_height, line, column)
            };
            // the byte the picture is made of: through the window's paging when it has one
            let byte = if state.own_paging {
                state.paging.read(mb, address)
            } else {
                mb.read_bank_byte(address / 0x4000, address & 0x3fff)
                    .unwrap_or(0)
            };
            response.on_hover_text(format!(
                "&{address:04X}: &{byte:02X} {byte:#010b} (line {line}, byte {column})"
            ));
        }
    }
    ui.weak(format!(
        "{} bytes × {lines} lines from &{start:04X}, mode {mode}",
        width
    ));
}

/// The pens as the window draws them: the Gate Array's inks, or the window's own for the pens
/// clicked (cpclib's VS Code screen view: to read a sprite in other colours). A click on a pen
/// shows the 27 inks to pick from.
fn pens(ui: &mut egui::Ui, mb: &Motherboard, state: &mut ScreenState) {
    use super::widgets::{colour_picker, ink_color, Picked};
    let palette = mb.ga_inks();
    let plus = mb.ga_plus();
    ui.horizontal(|ui| {
        ui.label("Pens");
        for pen in 0..16 {
            // the window's ink, else the machine's colour (a CPC+'s 12 bits)
            let (colour, tooltip) = match (state.overrides[pen], plus) {
                (Some(ink), _) => (
                    ink_color(ink),
                    format!("pen {pen}: ink {ink} (the window's; a click: another)"),
                ),
                (None, Some(video)) => (
                    super::chips::rgb_color(video.rgb(pen)),
                    format!(
                        "pen {pen}: &{:03X} (the ASIC's; a click: an ink instead)",
                        video.palette_entry(pen)
                    ),
                ),
                (None, None) => (
                    ink_color(palette[pen].number()),
                    format!(
                        "pen {pen}: ink {} (the Gate Array's; a click: another)",
                        palette[pen].number()
                    ),
                ),
            };
            let id = egui::Id::unique(("screen-pen", pen));
            match colour_picker(
                ui,
                id,
                colour,
                state.overrides[pen].is_some(),
                true,
                &tooltip,
            ) {
                Some(Picked::Ink(ink)) => state.overrides[pen] = Some(ink),
                Some(Picked::Reset) => state.overrides[pen] = None,
                None => {}
            }
        }
        if ui
            .add_enabled(
                state.overrides.iter().any(Option::is_some),
                egui::Button::new(if plus.is_some() {
                    "The ASIC's"
                } else {
                    "The Gate Array's"
                }),
            )
            .clicked()
        {
            state.overrides = [None; 16];
        }
    });
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn the_screen_is_addressed_as_the_crtc_does() {
        // the standard screen: line 1 is &800 on, character row 1 is 80 bytes on
        assert_eq!(byte_address(0xc000, 80, 8, 0, 0), 0xc000);
        assert_eq!(byte_address(0xc000, 80, 8, 1, 0), 0xc800);
        assert_eq!(byte_address(0xc000, 80, 8, 8, 3), 0xc053);
        // within its 16K page
        assert_eq!(
            byte_address(0xc000, 80, 8, 7, 0x7ff),
            0xc000 | (0x3800 + 0x7ff)
        );
    }
}

//! Debug > Code and memory > Screen memory: the video RAM as the CRTC and the Gate Array show it, from the
//! CRTC's start address, width and character height and the Gate Array's mode and inks - or from
//! the address, width, height and mode given (a sprite sheet, a screen not shown yet). The picture
//! is cpclib-dap's (`screen_view_matrix`, what its VS Code screen view draws).

use bemu_commands::commands::{CommandBus, CommandTarget};
use bemu_core::motherboard::Motherboard;

/// The order of the bytes in the memory.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub(crate) enum Order {
    /// The CRTC's: a character row after the other, its lines &800 apart.
    #[default]
    Crtc,
    /// A line after the other.
    Lines,
    /// A line after the other, one in two from right to left.
    ZigZag,
    /// A column of bytes after the other.
    Columns,
}

impl Order {
    const ALL: [(Self, &'static str); 4] = [
        (Self::Crtc, "The CRTC's"),
        (Self::Lines, "Lines"),
        (Self::ZigZag, "Zig-zag lines"),
        (Self::Columns, "Columns"),
    ];
}

/// How large the picture is.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
enum Zoom {
    /// All of it in the window.
    #[default]
    Fit,
    /// A mode 2 pixel is that many points.
    Times(u8),
}

/// The bytes and the lines of the picture chosen, both ends in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Selection {
    columns: (u16, u16),
    lines: (u16, u16),
}

impl Selection {
    fn between(a: (u16, u16), b: (u16, u16)) -> Self {
        Self {
            columns: (a.0.min(b.0), a.0.max(b.0)),
            lines: (a.1.min(b.1), a.1.max(b.1)),
        }
    }
    fn width(self) -> u16 {
        self.columns.1 - self.columns.0 + 1
    }
    fn height(self) -> u16 {
        self.lines.1 - self.lines.0 + 1
    }
}

/// What the picture was made of last.
struct Drawn {
    key: u64,
    picture: image::RgbImage,
    /// Its bytes, line by line.
    bytes: Vec<u8>,
    width: u16,
    lines: u16,
}

/// The window's fields (empty: the CRTC's / Gate Array's).
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub(crate) struct ScreenState {
    address: String,
    width: String,
    row_height: String,
    rows: String,
    /// `None`: the Gate Array's mode.
    mode: Option<u8>,
    order: Order,
    zoom: Zoom,
    /// The bytes and the character rows ruled.
    grid: bool,
    #[serde(skip)]
    selection: Option<Selection>,
    /// The byte and the line a selection being dragged started at.
    #[serde(skip)]
    from: Option<(u16, u16)>,
    /// The window's own inks for some pens (firmware numbers): never written to the CPC.
    overrides: [Option<u8>; 16],
    /// Read through a paging of its own (the paging form), not the RAM the CRTC shows.
    own_paging: bool,
    paging: super::paging::Paging,
    #[serde(skip)]
    texture: Option<egui::TextureHandle>,
    #[serde(skip)]
    drawn: Option<Drawn>,
}

impl ScreenState {
    /// The picture is made again (in another context).
    pub(crate) fn forget_texture(&mut self) {
        self.texture = None;
        self.drawn = None;
    }

    /// Where byte `column` of picture line `line` is.
    fn at(order: Order, start: u16, (width, lines, row_height): (u16, u16, u16), line: u16, column: u16) -> u16 {
        let offset = match order {
            Order::Crtc => return byte_address(start, width, row_height, line, column),
            Order::Lines => line.wrapping_mul(width).wrapping_add(column),
            Order::ZigZag if line % 2 == 1 => line.wrapping_mul(width).wrapping_add(width - 1 - column),
            Order::ZigZag => line.wrapping_mul(width).wrapping_add(column),
            Order::Columns => column.wrapping_mul(lines).wrapping_add(line),
        };
        start.wrapping_add(offset)
    }

    /// The bytes chosen, line by line (all of them without a selection).
    fn chosen(&self) -> Option<(Selection, Vec<u8>)> {
        let drawn = self.drawn.as_ref()?;
        let whole = Selection { columns: (0, drawn.width - 1), lines: (0, drawn.lines - 1) };
        let selection = self
            .selection
            .filter(|s| s.columns.1 < drawn.width && s.lines.1 < drawn.lines)
            .unwrap_or(whole);
        let bytes = (selection.lines.0..=selection.lines.1)
            .flat_map(|line| (selection.columns.0..=selection.columns.1).map(move |column| (line, column)))
            .map(|(line, column)| drawn.bytes[usize::from(line) * usize::from(drawn.width) + usize::from(column)])
            .collect();
        Some((selection, bytes))
    }

    /// What the command `id` writes to a file.
    pub(crate) fn file(&self, id: &str) -> Option<Vec<u8>> {
        let (selection, bytes) = self.chosen()?;
        if id == "screen-save-bytes" {
            return Some(bytes);
        }
        let picture = image::imageops::crop_imm(
            &self.drawn.as_ref()?.picture,
            u32::from(selection.columns.0) * 8,
            u32::from(selection.lines.0) * 2,
            u32::from(selection.width()) * 8,
            u32::from(selection.height()) * 2,
        )
        .to_image();
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(picture).write_to(&mut png, image::ImageFormat::Png).ok()?;
        Some(png.into_inner())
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
    super::widgets::number_field(ui, text, &hint, 56.0, 10, "Not a number: the CRTC's value is used");
}

fn number(text: &str) -> Option<u16> {
    super::widgets::parse_number(text, 10).and_then(|n| u16::try_from(n).ok())
}

pub fn show(ui: &mut egui::Ui, target: &dyn CommandTarget, bus: &mut CommandBus, state: &mut ScreenState) {
    let mb = target.motherboard();
    let crtc = mb.crtc_registers();
    let crtc_start = cpclib_dap::inspect::crtc_screen_start_address(crtc[12], crtc[13]) as u16;
    let (crtc_width, crtc_height) = cpclib_dap::inspect::crtc_screen_defaults(&crtc);
    let ga_mode = mb.ga_mode();
    ui.horizontal(|ui| {
        field(
            ui,
            "Address",
            &mut state.address,
            super::widgets::fmt::address(crtc_start),
        );
        let page = number(&state.width).unwrap_or(crtc_width as u16).wrapping_mul(8);
        let at = number(&state.address).unwrap_or(crtc_start);
        for (label, to, tip) in [
            ("-", at.wrapping_sub(page), "Eight lines of bytes before"),
            ("+", at.wrapping_add(page), "Eight lines of bytes further"),
        ] {
            if ui.small_button(label).on_hover_text(tip).clicked() {
                state.address = super::widgets::fmt::address(to);
            }
        }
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
        ui.label("Bytes");
        let name = Order::ALL.iter().find(|(order, _)| *order == state.order).map_or("", |(_, name)| name);
        egui::ComboBox::from_id_salt("screen-order")
            .selected_text(name)
            .show_ui(ui, |ui| {
                for (order, name) in Order::ALL {
                    ui.selectable_value(&mut state.order, order, name);
                }
            })
            .response
            .on_hover_text("How the bytes follow each other: the CRTC's interleaving, or a sprite sheet's order");
        if ui.button("The CRTC's").clicked() {
            *state = ScreenState {
                texture: state.texture.take(),
                zoom: state.zoom,
                grid: state.grid,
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
    let shape = (width, lines, row_height);
    // the RAM the CRTC reads (the base 64K, whatever the CPU has paged in), or the window's paging
    let read = |state: &ScreenState, address: u16| {
        if state.own_paging {
            state.paging.read(mb, address)
        } else {
            mb.read_bank_byte(address / 0x4000, address & 0x3fff).unwrap_or(0)
        }
    };
    let bytes: Vec<u8> = (0..lines)
        .flat_map(|line| (0..width).map(move |column| (line, column)))
        .map(|(line, column)| read(state, ScreenState::at(state.order, start, shape, line, column)))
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
        (&bytes, &pens, width, lines, mode, state.overrides)
            .hash(&mut hasher);
        if let Some(video) = plus {
            for pen in 0..17 {
                super::chips::rgb_color(video.rgb(pen)).to_array().hash(&mut hasher);
            }
        }
        hasher.finish()
    };
    if state.texture.is_none() || state.drawn.as_ref().map(|drawn| drawn.key) != Some(key) {
    let palette =
        cpclib_dap::inspect::palette_from_raw_ga(&pens.try_into().expect("16 pens and the border"));
    let matrix = match cpclib_dap::inspect::screen_view_matrix(
        0,
        usize::from(width),
        usize::from(lines),
        mode,
        &palette,
        &bytes,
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
        cpclib_dap::inspect::ScreenEncoding::Cpc,
    ) {
        Ok(matrix) => matrix,
        Err(error) => {
            super::widgets::error(ui, error);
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
    let picture = image::RgbImage::from_raw(w as u32, h as u32, picture.into_raw()).expect("its size");
    state.drawn = Some(Drawn { key, picture, bytes, width, lines });
    }
    tools(ui, target, bus, state, start, shape);
    let Some(texture) = state.texture.clone() else {
        return;
    };
    // a byte is 8 mode 2 pixels wide, a line two high
    let natural = egui::vec2(f32::from(width) * 8.0, f32::from(lines) * 2.0);
    let space = ui.available_size() - egui::vec2(0.0, 4.0);
    let scale = match state.zoom {
        Zoom::Fit => (space.x / natural.x).min(space.y.max(120.0) / natural.y).max(0.1),
        Zoom::Times(n) => f32::from(n),
    };
    egui::ScrollArea::both()
        .id_salt("screen-picture")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let sized = egui::load::SizedTexture::new(texture.id(), natural * scale);
            let response = ui.add(egui::Image::new(sized).sense(egui::Sense::click_and_drag()));
            picture(ui, &response, state, scale, start, shape, |state, address| read(state, address));
        });
}

/// The zoom, the grid, and what is done with the bytes chosen.
fn tools(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    state: &mut ScreenState,
    start: u16,
    shape: (u16, u16, u16),
) {
    ui.horizontal_wrapped(|ui| {
        ui.label("Zoom");
        let name = |zoom: Zoom| match zoom {
            Zoom::Fit => "Fit".to_owned(),
            Zoom::Times(n) => format!("×{n}"),
        };
        egui::ComboBox::from_id_salt("screen-zoom")
            .selected_text(name(state.zoom))
            .width(60.0)
            .show_ui(ui, |ui| {
                for zoom in [Zoom::Fit, Zoom::Times(1), Zoom::Times(2), Zoom::Times(3), Zoom::Times(4), Zoom::Times(8)] {
                    ui.selectable_value(&mut state.zoom, zoom, name(zoom));
                }
            });
        ui.checkbox(&mut state.grid, "Grid")
            .on_hover_text("The bytes and the character rows (Lines/row) ruled");
        ui.separator();
        let Some((selection, bytes)) = state.chosen() else {
            return;
        };
        super::widgets::command_button(ui, target, bus, "screen-save-picture", "Save picture…");
        super::widgets::command_button(ui, target, bus, "screen-save-bytes", "Save bytes…");
        if ui
            .button("Copy as db")
            .on_hover_text("Copy the bytes as lines of an assembler's source")
            .clicked()
        {
            let lines: Vec<String> = bytes
                .chunks(usize::from(selection.width()))
                .map(|line| {
                    let hex: Vec<String> = line.iter().map(|byte| format!("&{byte:02X}")).collect();
                    format!("\tdb {}", hex.join(","))
                })
                .collect();
            ui.copy_text(lines.join("\n") + "\n");
        }
        if state.selection.is_some() {
            let first = ScreenState::at(state.order, start, shape, selection.lines.0, selection.columns.0);
            ui.weak(format!(
                "{} bytes × {} lines from {}",
                selection.width(),
                selection.height(),
                super::widgets::fmt::address(first)
            ));
            if ui.small_button("Unselect").clicked() {
                state.selection = None;
            }
        } else {
            ui.weak(format!("{} bytes × {} lines", shape.0, shape.1))
                .on_hover_text("Drag on the picture to choose some of it");
        }
    });
}

/// What is over the picture: the grid, the bytes chosen (dragged), the byte under the pointer.
fn picture(
    ui: &egui::Ui,
    response: &egui::Response,
    state: &mut ScreenState,
    scale: f32,
    start: u16,
    shape: (u16, u16, u16),
    read: impl Fn(&ScreenState, u16) -> u8,
) {
    let (width, lines, row_height) = shape;
    let rect = response.rect;
    let (cell_w, cell_h) = (8.0 * scale, 2.0 * scale);
    let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
    if state.grid && cell_w >= 4.0 {
        let stroke = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(70));
        for column in 0..=width {
            painter.vline(rect.left() + f32::from(column) * cell_w, rect.y_range(), stroke);
        }
        for line in (0..=lines).step_by(usize::from(row_height)) {
            painter.hline(rect.x_range(), rect.top() + f32::from(line) * cell_h, stroke);
        }
    }
    let byte_at = |pos: egui::Pos2| {
        let column = ((pos.x - rect.left()) / cell_w).clamp(0.0, f32::from(width - 1)) as u16;
        let line = ((pos.y - rect.top()) / cell_h).clamp(0.0, f32::from(lines - 1)) as u16;
        (column, line)
    };
    if response.drag_started() {
        state.from = ui.input(|i| i.pointer.press_origin()).map(byte_at);
    }
    if let (true, Some(from), Some(pos)) = (response.dragged(), state.from, response.interact_pointer_pos()) {
        state.selection = Some(Selection::between(from, byte_at(pos)));
    }
    if response.clicked() {
        state.selection = None;
    }
    if let Some(Selection { columns, lines }) = state.selection {
        let corner = |column: u16, line: u16| {
            rect.min + egui::vec2(f32::from(column) * cell_w, f32::from(line) * cell_h)
        };
        let chosen = egui::Rect::from_min_max(corner(columns.0, lines.0), corner(columns.1 + 1, lines.1 + 1));
        // seen on any colour: dark in light
        painter.rect_stroke(chosen, 0.0, egui::Stroke::new(3.0, egui::Color32::BLACK), egui::StrokeKind::Outside);
        painter.rect_stroke(chosen, 0.0, egui::Stroke::new(1.0, egui::Color32::WHITE), egui::StrokeKind::Outside);
    }
    if let Some(pointer) = response.hover_pos() {
        let (column, line) = byte_at(pointer);
        let address = ScreenState::at(state.order, start, shape, line, column);
        let byte = read(state, address);
        response.clone().on_hover_text_at_pointer(format!(
            "&{address:04X}: {} ({}) (line {line}, byte {column})",
            super::widgets::fmt::value(byte),
            super::widgets::fmt::bin8(byte)
        ));
    }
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
    fn the_bytes_follow_the_order_chosen() {
        let at = |order, line, column| ScreenState::at(order, 0x4000, (4, 16, 8), line, column);
        assert_eq!(at(Order::Crtc, 1, 0), 0x4800);
        assert_eq!(at(Order::Lines, 1, 1), 0x4005);
        assert_eq!((at(Order::ZigZag, 0, 1), at(Order::ZigZag, 1, 0)), (0x4001, 0x4007));
        assert_eq!(at(Order::Columns, 3, 2), 0x4000 + 2 * 16 + 3);
    }

    #[test]
    fn the_bytes_chosen_are_saved() {
        let state = ScreenState {
            selection: Some(Selection::between((2, 1), (1, 0))),
            drawn: Some(Drawn {
                key: 0,
                picture: image::RgbImage::new(4 * 8, 2 * 2),
                bytes: (0..8).collect(),
                width: 4,
                lines: 2,
            }),
            ..Default::default()
        };
        assert_eq!(state.file("screen-save-bytes"), Some(vec![1, 2, 5, 6]));
        let png = state.file("screen-save-picture").unwrap();
        let picture = image::load_from_memory(&png).unwrap().to_rgb8();
        assert_eq!((picture.width(), picture.height()), (16, 4));
    }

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

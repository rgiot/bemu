//! Debug > Code and memory > Screen memory: the video RAM as the CRTC and the Gate Array show it, from the
//! CRTC's start address, width and character height and the Gate Array's mode and inks - or from
//! the address, width, height and mode given (a sprite sheet, a screen not shown yet). The picture
//! is cpclib-dap's (`screen_view_matrix`, what its VS Code screen view draws).
//!
//! The graphics of a program are looked for with it too: the bytes as tiles side by side, as a CPC+'s
//! sprites, or with the bits of a pixel together; drawn over, turned over and turned in the RAM.

use bemu_commands::commands::{Arg, CommandBus, CommandTarget};
use bemu_core::motherboard::Motherboard;

use super::pixels::{Pixels, Turn};

/// The width of a tile when none is given, in bytes.
const TILE: u16 = 4;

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
    /// Tiles side by side, each a line after the other: a tile is `Tile` bytes by `Lines/row` lines.
    Tiles,
}

impl Order {
    const ALL: [(Self, &'static str); 5] = [
        (Self::Crtc, "The CRTC's"),
        (Self::Lines, "Lines"),
        (Self::ZigZag, "Zig-zag lines"),
        (Self::Columns, "Columns"),
        (Self::Tiles, "Tiles"),
    ];
}

/// What the pointer does on the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Tool {
    #[default]
    Select,
    Draw,
    Fill,
}

/// The picture's shape, in bytes and lines.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Shape {
    width: u16,
    lines: u16,
    row_height: u16,
    /// The width of a tile ([`Order::Tiles`]).
    tile: u16,
}

/// What was in the RAM: a bank, an offset in it, the byte.
type Place = (u16, u16, u8);

/// How many changes can be undone.
const UNDO: usize = 100;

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
pub(super) struct Selection {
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
    /// Made larger to whole tiles.
    fn whole_tiles(self, shape: Shape) -> Self {
        let whole = |(from, to): (u16, u16), size: u16| (from / size * size, to / size * size + size - 1);
        Self { columns: whole(self.columns, shape.tile), lines: whole(self.lines, shape.row_height) }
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
    /// The width of a byte in the picture, in its pixels.
    cell: u16,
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
    /// The width of a tile, in bytes.
    tile: String,
    pixels: Pixels,
    zoom: Zoom,
    /// The bytes and the character rows ruled.
    grid: bool,
    #[serde(skip)]
    selection: Option<Selection>,
    #[serde(skip)]
    tool: Tool,
    /// The pen drawn with.
    #[serde(skip)]
    pen: u8,
    /// The pixel a line being drawn is at.
    #[serde(skip)]
    last: Option<(u16, u16)>,
    /// The line being drawn changed something: what it changes next is undone with it.
    #[serde(skip)]
    drawing: bool,
    /// What the changes wrote over, the last at the end; a line drawn is one.
    #[serde(skip)]
    undo: Vec<Vec<Place>>,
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
    fn at(order: Order, start: u16, shape: Shape, line: u16, column: u16) -> u16 {
        let Shape { width, lines, row_height, tile } = shape;
        let offset = match order {
            Order::Crtc => return byte_address(start, width, row_height, line, column),
            Order::Lines => line.wrapping_mul(width).wrapping_add(column),
            Order::ZigZag if line % 2 == 1 => line.wrapping_mul(width).wrapping_add(width - 1 - column),
            Order::ZigZag => line.wrapping_mul(width).wrapping_add(column),
            Order::Columns => column.wrapping_mul(lines).wrapping_add(line),
            Order::Tiles => (line / row_height * (width / tile) + column / tile)
                .wrapping_mul(tile * row_height)
                .wrapping_add(line % row_height * tile + column % tile),
        };
        start.wrapping_add(offset)
    }

    /// The bank of RAM and the offset in it of what is shown at `address`; `None`: a ROM, a register.
    fn place(&self, mb: &Motherboard, address: u16) -> Option<(u16, u16)> {
        use bemu_debug::paging::Source;
        let block = address / 0x4000;
        let bank = match self.own_paging {
            false => block,
            true if self.paging.writes => self.paging.write_bank(mb, block),
            true => match self.paging.source(mb, block) {
                Source::Ram(bank) => bank,
                _ => return None,
            },
        };
        (bank < mb.physical_bank_count()).then_some((bank, address & 0x3fff))
    }

    /// Have `bytes` (their index in the picture, and what they become) written to the RAM; what was
    /// there is kept to undo it, with the change before when it is the same line being drawn.
    /// Whether anything changes.
    fn write(&mut self, bytes: &[(usize, u8)], mb: &Motherboard, bus: &mut CommandBus, start: u16, shape: Shape) -> bool {
        let Some(drawn) = &self.drawn else { return false };
        let changed: Vec<(Place, u8)> = bytes
            .iter()
            .filter(|(at, byte)| drawn.bytes[*at] != *byte)
            .filter_map(|&(at, byte)| {
                let (line, column) = (at / usize::from(shape.width), at % usize::from(shape.width));
                let address = Self::at(self.order, start, shape, line as u16, column as u16);
                let (bank, offset) = self.place(mb, address)?;
                Some(((bank, offset, drawn.bytes[at]), byte))
            })
            .collect();
        if changed.is_empty() {
            return false;
        }
        send(bus, changed.iter().map(|&((bank, offset, _), byte)| (bank, offset, byte)));
        let before = changed.into_iter().map(|(place, _)| place);
        match self.undo.last_mut() {
            Some(last) if self.drawing => last.extend(before),
            _ => self.undo.push(before.collect()),
        }
        if self.undo.len() > UNDO {
            self.undo.remove(0);
        }
        true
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
        if id == name!("screen-save-bytes") {
            return Some(bytes);
        }
        let cell = u32::from(self.drawn.as_ref()?.cell);
        let picture = image::imageops::crop_imm(
            &self.drawn.as_ref()?.picture,
            u32::from(selection.columns.0) * cell,
            u32::from(selection.lines.0) * 2,
            u32::from(selection.width()) * cell,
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

/// Have the machine write `places` (the last first: a byte drawn on twice gets back its first value).
fn send(bus: &mut CommandBus, places: impl DoubleEndedIterator<Item = Place>) {
    let text: Vec<String> = places.rev().map(|(bank, offset, byte)| format!("{bank}:{offset:04X}={byte:02X}")).collect();
    bus.push_with(id!("screen-write-bytes"), Some(Arg::Text(text.join(" "))));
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
    // what is no number is said so (the hint is used meanwhile)
    super::widgets::number_field(ui, text, &hint, 56.0, 10, "Not a number: the value of the empty field is used");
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
        let tiles = state.order == Order::Tiles;
        let high = if tiles { number(&state.row_height).unwrap_or(crtc_height as u16) } else { 8 };
        let page = number(&state.width).unwrap_or(crtc_width as u16).wrapping_mul(high);
        let at = number(&state.address).unwrap_or(crtc_start);
        for (label, to, tip) in [
            ("-", at.wrapping_sub(page), if tiles { "A row of tiles before" } else { "Eight lines of bytes before" }),
            ("−1", at.wrapping_sub(1), "A byte before"),
            ("+1", at.wrapping_add(1), "A byte further"),
            ("+", at.wrapping_add(page), if tiles { "A row of tiles further" } else { "Eight lines of bytes further" }),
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
        if state.order == Order::Tiles {
            field(ui, "Tile", &mut state.tile, TILE.to_string());
        }
        ui.label("Pixels");
        let before = state.pixels;
        egui::ComboBox::from_id_salt("screen-pixels")
            .selected_text(state.pixels.name())
            .show_ui(ui, |ui| {
                for pixels in Pixels::ALL {
                    ui.selectable_value(&mut state.pixels, pixels, pixels.name()).on_hover_text(pixels.says());
                }
            })
            .response
            .on_hover_text(state.pixels.says());
        if state.pixels == Pixels::Sprite && before != Pixels::Sprite {
            // the CPC+'s: 16 by 16, a byte a pixel
            state.order = Order::Tiles;
            state.tile = "16".into();
            state.row_height = "16".into();
            state.width = "128".into();
            state.selection = None;
        }
        if ui.button("The CRTC's").clicked() {
            *state = ScreenState {
                texture: state.texture.take(),
                zoom: state.zoom,
                grid: state.grid,
                tool: state.tool,
                pen: state.pen,
                undo: std::mem::take(&mut state.undo),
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
    let tile = number(&state.tile).unwrap_or(TILE).clamp(1, width);
    // (whole tiles side by side)
    let width = if state.order == Order::Tiles { width / tile * tile } else { width };
    let rows = number(&state.rows)
        .unwrap_or(u16::from(crtc[6]))
        .clamp(1, 64);
    let mode = state.mode.unwrap_or(ga_mode);
    let lines = rows * row_height;
    let shape = Shape { width, lines, row_height, tile };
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
        (&bytes, &pens, width, lines, mode, state.overrides, state.pixels).hash(&mut hasher);
        if let Some(video) = plus {
            for pen in 0..32 {
                super::chips::rgb_color(video.rgb(pen)).to_array().hash(&mut hasher);
            }
        }
        hasher.finish()
    };
    let cell = if state.pixels == Pixels::Sprite { 2 } else { 8 };
    if state.texture.is_none() || state.drawn.as_ref().map(|drawn| drawn.key) != Some(key) {
    let picture = if state.pixels == Pixels::Sprite {
        // a byte a pixel, as wide as high
        let colours: Vec<[u8; 3]> = (0..16).map(|pen| pen_colour(mb, state, pen).0).map(|c| [c.r(), c.g(), c.b()]).collect();
        image::RgbImage::from_fn(u32::from(width) * 2, u32::from(lines) * 2, |x, y| {
            image::Rgb(colours[usize::from(bytes[(y / 2 * u32::from(width) + x / 2) as usize] & 15)])
        })
    } else {
    let palette =
        cpclib_dap::inspect::palette_from_raw_ga(&pens.try_into().expect("16 pens and the border"));
    // (the bits of the pixels where the Gate Array takes them)
    let shown: Vec<u8> = bytes.iter().map(|&byte| state.pixels.as_the_gate_array_s(mode, byte)).collect();
    let matrix = match cpclib_dap::inspect::screen_view_matrix(
        0,
        usize::from(width),
        usize::from(lines),
        mode,
        &palette,
        &shown,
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
    image::RgbImage::from_raw(picture.width(), picture.height(), picture.into_raw()).expect("its size")
    };
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let image = egui::ColorImage::from_rgb([w, h], picture.as_raw());
    match &mut state.texture {
        Some(texture) => texture.set(image, egui::TextureOptions::NEAREST),
        None => {
            state.texture =
                Some(ui.ctx().load_texture("screen-memory", image, egui::TextureOptions::NEAREST));
        }
    }
    state.drawn = Some(Drawn { key, picture, bytes, width, lines, cell });
    }
    // (what was chosen in another shape: the tiles it touches, or nothing)
    state.selection = state.selection.filter(|s| s.columns.1 < width && s.lines.1 < lines);
    if state.order == Order::Tiles {
        state.selection = state.selection.map(|s| s.whole_tiles(shape));
    }
    tools(ui, target, bus, state, start, shape, mode);
    let Some(texture) = state.texture.clone() else {
        return;
    };
    // a byte is 8 mode 2 pixels wide (a sprite's pixel is as wide as it is high), a line two high
    let natural = egui::vec2(f32::from(width) * f32::from(cell), f32::from(lines) * 2.0);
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
            draw(&response, state, mb, bus, start, shape, mode);
        });
}

/// The zoom, the grid, and what is done with the bytes chosen.
fn tools(
    ui: &mut egui::Ui,
    target: &dyn CommandTarget,
    bus: &mut CommandBus,
    state: &mut ScreenState,
    start: u16,
    shape: Shape,
    mode: u8,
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
            .on_hover_text("The bytes (or the tiles) and the character rows (Lines/row) ruled");
        ui.separator();
        for (tool, name, tip) in [
            (Tool::Select, "Select", "A drag chooses bytes, or whole tiles (a click: one, with Shift: up to it)"),
            (Tool::Draw, "Draw", "Draw in the CPC's memory with the pen; the right button takes the pen under the pointer"),
            (Tool::Fill, "Fill", "Fill the area of one colour under the pointer, within its tile or the selection"),
        ] {
            ui.selectable_value(&mut state.tool, tool, name).on_hover_text(tip);
        }
        if state.tool != Tool::Select {
            let count = state.pixels.pens(mode);
            state.pen = state.pen.min(count - 1);
            for pen in 0..count {
                let (rect, response) = ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::click());
                ui.painter().rect_filled(rect, 2.0, pen_colour(target.motherboard(), state, pen.into()).0);
                if pen == state.pen {
                    ui.painter().rect_stroke(rect, 2.0, ui.visuals().selection.stroke, egui::StrokeKind::Outside);
                }
                if response.on_hover_text(format!("Draw with pen {pen}")).clicked() {
                    state.pen = pen;
                }
            }
        }
        if ui.add_enabled(!state.undo.is_empty(), egui::Button::new("Undo")).on_hover_text("Put back the bytes the last change wrote over").clicked() {
            if let Some(before) = state.undo.pop() {
                send(bus, before.into_iter());
            }
        }
        ui.separator();
        let Some((selection, bytes)) = state.chosen() else {
            return;
        };
        super::widgets::command_button(ui, target, bus, name!("screen-save-picture"), "Save picture…");
        super::widgets::command_button(ui, target, bus, name!("screen-save-bytes"), "Save bytes…");
        if ui
            .button("Copy as db")
            .on_hover_text("Copy the bytes as lines of an assembler's source")
            .clicked()
        {
            let lines: Vec<String> = bytes
                .chunks(usize::from(selection.width()))
                .map(|line| {
                    let hex: Vec<String> = line.iter().map(|byte| format!("0x{byte:02X}")).collect();
                    format!("\tdb {}", hex.join(","))
                })
                .collect();
            ui.copy_text(lines.join("\n") + "\n");
        }
        if state.selection.is_some() {
            // each tile by itself, or all that is chosen as one
            let (w, h) = if state.order == Order::Tiles { (shape.tile, shape.row_height) } else { (selection.width(), selection.height()) };
            let square = w * state.pixels.per_byte(mode) == h;
            for (turn, name) in [(Turn::Across, "Flip across"), (Turn::Down, "Flip down"), (Turn::Left, "Turn left"), (Turn::Right, "Turn right")] {
                let enabled = square || matches!(turn, Turn::Across | Turn::Down);
                let button = ui.add_enabled(enabled, egui::Button::new(name).small()).on_disabled_hover_text("As many pixels wide as lines high only");
                if button.clicked() {
                    let mut changed = Vec::new();
                    for line in (selection.lines.0..=selection.lines.1).step_by(h.into()) {
                        for column in (selection.columns.0..=selection.columns.1).step_by(w.into()) {
                            let places: Vec<usize> = (line..line + h)
                                .flat_map(|line| (column..column + w).map(move |column| usize::from(line) * usize::from(shape.width) + usize::from(column)))
                                .collect();
                            let all = &state.drawn.as_ref().expect("chosen in it").bytes;
                            let tile: Vec<u8> = places.iter().map(|&at| all[at]).collect();
                            changed.extend(places.into_iter().zip(turn.of(&tile, w.into(), state.pixels, mode)));
                        }
                    }
                    state.write(&changed, target.motherboard(), bus, start, shape);
                }
            }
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
            ui.weak(format!("{} bytes × {} lines", shape.width, shape.lines))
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
    shape: Shape,
    read: impl Fn(&ScreenState, u16) -> u8,
) {
    let Shape { width, lines, row_height, tile } = shape;
    let tiles = state.order == Order::Tiles;
    let rect = response.rect;
    let (cell_w, cell_h) = (rect.width() / f32::from(width), 2.0 * scale);
    let painter = ui.painter_at(rect.intersect(ui.clip_rect()));
    let ruled = if tiles { tile } else { 1 };
    if state.grid && cell_w * f32::from(ruled) >= 4.0 {
        let stroke = egui::Stroke::new(1.0, egui::Color32::from_white_alpha(70));
        for column in (0..=width).step_by(ruled.into()) {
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
    let whole = |selection: Selection| if tiles { selection.whole_tiles(shape) } else { selection };
    let selecting = state.tool == Tool::Select;
    if selecting && response.drag_started() {
        state.from = ui.input(|i| i.pointer.press_origin()).map(byte_at);
    }
    if let (true, Some(from), Some(pos)) = (selecting && response.dragged(), state.from, response.interact_pointer_pos()) {
        state.selection = Some(whole(Selection::between(from, byte_at(pos))));
    }
    if selecting && response.clicked() {
        // a tile, or up to it; else nothing
        let shift = ui.input(|i| i.modifiers.shift);
        state.selection = response.interact_pointer_pos().filter(|_| tiles).map(byte_at).map(|to| {
            let from = state.from.filter(|_| shift && state.selection.is_some()).unwrap_or(to);
            state.from = Some(from);
            whole(Selection::between(from, to))
        });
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
            "0x{address:04X}: {} ({}) (line {line}, byte {column})",
            super::widgets::fmt::value(byte),
            super::widgets::fmt::bin8(byte)
        ));
    }
}

/// Draw, or fill, where the pointer is.
fn draw(response: &egui::Response, state: &mut ScreenState, mb: &Motherboard, bus: &mut CommandBus, start: u16, shape: Shape, mode: u8) {
    let Some(pos) = response.interact_pointer_pos().filter(|_| state.tool != Tool::Select) else {
        (state.last, state.drawing) = (None, false);
        return;
    };
    let Some(drawn) = &state.drawn else { return };
    let (pixels, across) = (state.pixels, state.pixels.per_byte(mode));
    let within = |share: f32, count: u16| (share * f32::from(count)).clamp(0.0, f32::from(count - 1)) as u16;
    let rect = response.rect;
    let to = (
        within((pos.x - rect.left()) / rect.width(), shape.width * across),
        within((pos.y - rect.top()) / rect.height(), shape.lines),
    );
    let index = |(x, y): (u16, u16)| usize::from(y) * usize::from(shape.width) + usize::from(x / across);
    let ctx = &response.ctx;
    if ctx.input(|i| i.pointer.secondary_down()) {
        state.pen = pixels.pen(mode, drawn.bytes[index(to)], to.0 % across);
        return;
    }
    if !response.is_pointer_button_down_on() {
        (state.last, state.drawing) = (None, false);
        return;
    }
    let address = ScreenState::at(state.order, start, shape, to.1, to.0 / across);
    if state.place(mb, address).is_none() {
        // (a ROM, a register)
        ctx.set_cursor_icon(egui::CursorIcon::NotAllowed);
    }
    let mut changed = std::collections::BTreeMap::new();
    let mut dot = |at: (u16, u16)| {
        let byte = changed.entry(index(at)).or_insert(drawn.bytes[index(at)]);
        *byte = pixels.with_pen(mode, *byte, at.0 % across, state.pen);
    };
    let first = state.last.is_none();
    if state.tool == Tool::Fill {
        if first {
            // within its tile, or the selection it is in
            let here = Selection::between((to.0 / across, to.1), (to.0 / across, to.1));
            let inside = |s: &Selection| {
                (s.columns.0..=s.columns.1).contains(&here.columns.0) && (s.lines.0..=s.lines.1).contains(&here.lines.0)
            };
            let all = Selection { columns: (0, shape.width - 1), lines: (0, shape.lines - 1) };
            let area = match state.order {
                Order::Tiles => here.whole_tiles(shape),
                _ => state.selection.filter(inside).unwrap_or(all),
            };
            let pen = |at: (u16, u16)| pixels.pen(mode, drawn.bytes[index(at)], at.0 % across);
            let old = pen(to);
            let (left, right) = (area.columns.0 * across, area.columns.1 * across + across - 1);
            let across_all = usize::from(shape.width * across);
            let mut seen = vec![false; across_all * usize::from(shape.lines)];
            let mut new = |(x, y): (u16, u16)| !std::mem::replace(&mut seen[usize::from(y) * across_all + usize::from(x)], true);
            new(to);
            let mut next = vec![to];
            while let Some((x, y)) = next.pop() {
                dot((x, y));
                let around = [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)];
                next.extend(around.into_iter().filter(|&(x, y)| {
                    (left..=right).contains(&x) && (area.lines.0..=area.lines.1).contains(&y) && pen((x, y)) == old && new((x, y))
                }));
            }
        }
    } else {
        // a line from where the pointer was
        let from = state.last.unwrap_or(to);
        let (dx, dy) = (i32::from(to.0) - i32::from(from.0), i32::from(to.1) - i32::from(from.1));
        let steps = dx.abs().max(dy.abs()).max(1);
        for step in 0..=steps {
            dot(((i32::from(from.0) + dx * step / steps) as u16, (i32::from(from.1) + dy * step / steps) as u16));
        }
    }
    state.last = Some(to);
    let changed: Vec<(usize, u8)> = changed.into_iter().collect();
    state.drawing |= state.write(&changed, mb, bus, start, shape);
}

/// The colour of a pen as the window shows it, and what it is: the window's own ink, else the
/// machine's (the CPC+'s 12 bits; the sprites have a palette of their own there).
fn pen_colour(mb: &Motherboard, state: &ScreenState, pen: usize) -> (egui::Color32, String) {
    use super::widgets::ink_color;
    let sprite = state.pixels == Pixels::Sprite;
    match (state.overrides[pen], mb.ga_plus()) {
        (Some(ink), _) => (ink_color(ink), format!("pen {pen}: ink {ink} (the window's; a click: another)")),
        _ if sprite && pen == 0 => (egui::Color32::from_gray(40), "pen 0: a sprite is transparent there".to_owned()),
        (None, Some(video)) => {
            let entry = if sprite { 16 + pen } else { pen };
            (
                super::chips::rgb_color(video.rgb(entry)),
                format!("pen {pen}: 0x{:03X} (the ASIC's; a click: an ink instead)", video.palette_entry(entry)),
            )
        }
        (None, None) => {
            let ink = mb.ga_inks()[pen].number();
            (ink_color(ink), format!("pen {pen}: ink {ink} (the Gate Array's; a click: another)"))
        }
    }
}

/// The pens as the window draws them: the Gate Array's inks, or the window's own for the pens
/// clicked (cpclib's VS Code screen view: to read a sprite in other colours). A click on a pen
/// shows the 27 inks to pick from.
fn pens(ui: &mut egui::Ui, mb: &Motherboard, state: &mut ScreenState) {
    use super::widgets::{colour_picker, Picked};
    let plus = mb.ga_plus();
    ui.horizontal(|ui| {
        ui.label("Pens");
        for pen in 0..16 {
            let (colour, tooltip) = pen_colour(mb, state, pen);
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

    const SHAPE: Shape = Shape { width: 4, lines: 16, row_height: 8, tile: 2 };

    #[test]
    fn the_bytes_follow_the_order_chosen() {
        let at = |order, line, column| ScreenState::at(order, 0x4000, SHAPE, line, column);
        assert_eq!(at(Order::Crtc, 1, 0), 0x4800);
        assert_eq!(at(Order::Lines, 1, 1), 0x4005);
        assert_eq!((at(Order::ZigZag, 0, 1), at(Order::ZigZag, 1, 0)), (0x4001, 0x4007));
        assert_eq!(at(Order::Columns, 3, 2), 0x4000 + 2 * 16 + 3);
        // tiles of 2 bytes by 8 lines: the second is 16 bytes on, the third (the next row) 32
        assert_eq!((at(Order::Tiles, 0, 1), at(Order::Tiles, 1, 0)), (0x4001, 0x4002));
        assert_eq!((at(Order::Tiles, 0, 2), at(Order::Tiles, 9, 3)), (0x4010, 0x4000 + 48 + 3));
    }

    /// The window over a machine, and a pointer on it.
    struct Window {
        ctx: egui::Context,
        state: ScreenState,
        target: crate::ui::tests::Target,
        bus: CommandBus,
        shown: egui::Rect,
        time: f64,
    }

    impl Window {
        fn new(state: ScreenState) -> Self {
            let mut target = crate::ui::tests::Target(
                Motherboard::default(),
                bemu_commands::commands::debugger(),
                bemu_commands::commands::HostSettings::default(),
            );
            for offset in 0..64 {
                target.0.write_bank_byte(1, offset, 0);
            }
            let (ctx, bus) = (egui::Context::default(), CommandBus::default());
            let mut window = Self { ctx, state, target, bus, shown: egui::Rect::NOTHING, time: 0.0 };
            window.frame(vec![]);
            window.frame(vec![]);
            window
        }

        /// A frame, then the commands it gave.
        fn frame(&mut self, events: Vec<egui::Event>) {
            self.time += 0.02;
            let raw = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(900.0, 700.0))),
                time: Some(self.time),
                events,
                ..Default::default()
            };
            let (target, bus, state) = (&self.target, &mut self.bus, &mut self.state);
            let mut output = self.ctx.run_ui(raw, |ui| show(ui, target, bus, state));
            output.textures_delta.clear();
            let texture = self.state.texture.as_ref().expect("a picture").id();
            let picture = output.shapes.iter().find(|shape| shape.shape.texture_id() == texture).expect("shown");
            self.shown = picture.shape.visual_bounding_rect();
            self.bus.run(&mut self.target);
        }

        /// From a pixel to another (of a picture of `size` pixels), the button down.
        fn drag(&mut self, size: (u16, u16), from: (u16, u16), to: (u16, u16), button: egui::PointerButton) {
            let shown = self.shown;
            let at = |(x, y): (u16, u16)| {
                shown.min + shown.size() * egui::vec2((f32::from(x) + 0.5) / f32::from(size.0), (f32::from(y) + 0.5) / f32::from(size.1))
            };
            let press = |pos, pressed| egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE };
            self.frame(vec![egui::Event::PointerMoved(at(from))]);
            self.frame(vec![press(at(from), true)]);
            if to != from {
                self.frame(vec![egui::Event::PointerMoved(at(to))]);
            }
            self.frame(vec![press(at(to), false)]);
            self.frame(vec![]);
        }

        fn undo(&mut self) {
            let before = self.state.undo.pop().expect("a change");
            send(&mut self.bus, before.into_iter());
            self.frame(vec![]);
        }

        fn ram(&self) -> Vec<u8> {
            (0..32).map(|offset| self.target.0.read_bank_byte(1, offset).unwrap()).collect()
        }
    }

    /// Two tiles of 8 by 8 pixels in mode 2 at &4000, side by side.
    fn two_tiles() -> ScreenState {
        ScreenState {
            address: "&4000".into(),
            width: "2".into(),
            tile: "1".into(),
            row_height: "8".into(),
            rows: "1".into(),
            mode: Some(2),
            order: Order::Tiles,
            pen: 1,
            ..Default::default()
        }
    }

    /// The pointer draws in the CPC's RAM: a line across two tiles, a fill that stays in its tile, and
    /// each is undone.
    #[test]
    fn the_pointer_draws_in_the_ram() {
        use egui::PointerButton::{Primary, Secondary};
        let mut window = Window::new(ScreenState { tool: Tool::Draw, ..two_tiles() });
        let blank = vec![0; 32];
        assert_eq!(window.ram(), blank);
        window.drag((16, 8), (4, 1), (11, 1), Primary);
        let mut line = blank.clone();
        (line[1], line[9]) = (0x0f, 0xf0);
        assert_eq!(window.ram(), line, "line 1 of both tiles");
        window.state.tool = Tool::Fill;
        window.drag((16, 8), (0, 5), (0, 5), Primary);
        assert_eq!(window.ram()[..8], [0xff; 8]);
        assert_eq!(window.ram()[8..], line[8..], "the other tile");
        // the right button takes the pen under it
        window.drag((16, 8), (15, 7), (15, 7), Secondary);
        assert_eq!((window.state.pen, window.ram()[15]), (0, 0));
        // a line that begins where nothing changes is undone alone, not with the change before
        window.state.tool = Tool::Draw;
        window.state.pen = 1;
        let filled = window.ram();
        window.drag((16, 8), (4, 1), (15, 1), Primary);
        assert_eq!(window.ram()[9], 0xff);
        window.undo();
        assert_eq!(window.ram(), filled);
        for expected in [line, blank] {
            window.undo();
            assert_eq!(window.ram(), expected);
        }
        assert!(window.state.undo.is_empty());
    }

    /// A click chooses a whole tile, a drag all those it touches; a tile is turned by itself.
    #[test]
    fn tiles_are_chosen_whole() {
        use egui::PointerButton::Primary;
        let mut window = Window::new(two_tiles());
        window.drag((16, 8), (9, 3), (9, 3), Primary);
        assert_eq!(window.state.selection, Some(Selection { columns: (1, 1), lines: (0, 7) }));
        window.drag((16, 8), (2, 2), (12, 4), Primary);
        assert_eq!(window.state.selection, Some(Selection { columns: (0, 1), lines: (0, 7) }));
        assert_eq!(window.ram(), [0; 32], "nothing drawn");
        // larger tiles: the one it is now in; then a picture it is not in
        window.state.selection = Some(Selection { columns: (1, 1), lines: (0, 7) });
        window.state.tile = "2".into();
        window.frame(vec![]);
        assert_eq!(window.state.selection, Some(Selection { columns: (0, 1), lines: (0, 7) }));
        (window.state.tile, window.state.width) = ("1".into(), "1".into());
        window.frame(vec![]);
        assert_eq!(window.state.selection, None);
    }

    /// What was chosen before the bytes were shown as tiles is the tiles it touches: none is cut.
    #[test]
    fn a_selection_grows_to_whole_tiles() {
        let chosen = Selection { columns: (1, 2), lines: (3, 9) };
        let whole = chosen.whole_tiles(SHAPE);
        assert_eq!(whole, Selection { columns: (0, 3), lines: (0, 15) });
        assert!(whole.columns.1 < SHAPE.width && whole.lines.1 < SHAPE.lines);
    }

    /// What is in a ROM is not drawn on.
    #[test]
    fn a_rom_is_not_written() {
        let mut state = ScreenState { tool: Tool::Draw, own_paging: true, address: "&0000".into(), ..two_tiles() };
        state.paging.follow = false;
        let mut window = Window::new(state);
        window.drag((16, 8), (0, 0), (15, 7), egui::PointerButton::Primary);
        assert!(window.state.undo.is_empty());
        // nor is a bank the machine has not
        window.state.paging.ram_config = 4;
        window.state.paging.page = 40;
        window.state.address = "&4000".into();
        window.frame(vec![]);
        window.drag((16, 8), (0, 0), (15, 7), egui::PointerButton::Primary);
        assert!(window.state.undo.is_empty());
        assert!(window.bus.take_reports().all(|report| report.result.is_ok()));
    }

    /// A CPC+'s sprite: a byte a pixel, 16 by 16.
    #[test]
    fn the_pixels_of_a_sprite_are_bytes() {
        let state = ScreenState { tool: Tool::Draw, pixels: Pixels::Sprite, width: "16".into(), tile: "16".into(), pen: 9, row_height: "16".into(), ..two_tiles() };
        let mut window = Window::new(state);
        window.drag((16, 16), (3, 1), (3, 1), egui::PointerButton::Primary);
        assert_eq!(window.ram()[16 + 3], 9);
        assert_eq!(window.state.drawn.as_ref().unwrap().picture.dimensions(), (32, 32));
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
                cell: 8,
            }),
            ..Default::default()
        };
        assert_eq!(state.file(name!("screen-save-bytes")), Some(vec![1, 2, 5, 6]));
        let png = state.file(name!("screen-save-picture")).unwrap();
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

//! The disc editor's CatArt tab, and the CPC's own characters for its file names.
//!
//! A catalogue can be a picture: entries whose names are control codes (cursor moves, colours,
//! the characters below 32) draw it when CAT prints them. The tab shows what CAT shows: a CPC
//! of its own (see [`bemu_commands::catart`]) runs `MODE n:CAT` on a copy of the disc, at full
//! speed, in a thread where there are threads. Names are drawn with the font of the machine's
//! ROM (&3800), which has a glyph for every byte, the codes below 32 included.

use bemu_core::motherboard::Motherboard;
use bemu_media::disc_image::DiscImage;

/// The picture of the disc in a mode, made or being made.
pub(super) struct CatArt {
    pub(super) mode: u8,
    /// The disc and the mode of the picture shown (or being made).
    made_for: Option<(u64, u8)>,
    picture: Option<Result<egui::TextureHandle, String>>,
    #[cfg(not(target_arch = "wasm32"))]
    pending: Option<std::sync::mpsc::Receiver<Result<image::RgbImage, String>>>,
    #[cfg(target_arch = "wasm32")]
    made: Option<Result<image::RgbImage, String>>,
}

/// The entries of the directory that are no file name (they draw).
pub(super) fn drawing_entries(disc: &DiscImage) -> usize {
    disc.amsdos_catalog()
        .iter()
        .filter(|entry| !entry.is_plausible_filename())
        .count()
}

impl Default for CatArt {
    /// MODE 1, the mode of a CPC switched on.
    fn default() -> Self {
        Self {
            mode: 1,
            made_for: None,
            picture: None,
            #[cfg(not(target_arch = "wasm32"))]
            pending: None,
            #[cfg(target_arch = "wasm32")]
            made: None,
        }
    }
}

impl CatArt {
    /// Boot the CPC that shows the catalogues, in the background (the first picture is then
    /// made at once).
    pub(super) fn prepare() {
        #[cfg(not(target_arch = "wasm32"))]
        let _ = std::thread::Builder::new()
            .name("catart-boot".into())
            .spawn(bemu_commands::catart::prepare);
    }

    pub(super) fn show(&mut self, ui: &mut egui::Ui, disc: &DiscImage, hash: u64) {
        let drawing = drawing_entries(disc);
        ui.horizontal(|ui| {
            ui.label("CAT in");
            for mode in 0..3 {
                ui.selectable_value(&mut self.mode, mode, format!("MODE {mode}"));
            }
            ui.separator();
            if drawing == 0 {
                ui.weak("No entry draws: the catalogue is plain");
            } else {
                let entries = if drawing == 1 { "entry draws" } else { "entries draw" };
                ui.label(format!("{drawing} {entries} (CatArt)"));
            }
        });
        self.receive(ui.ctx());
        // one CPC at a time: a disc that changes while it runs (a program writing on it) is
        // shown again once it is done, the last picture kept meanwhile
        let wanted = (hash, self.mode);
        if self.made_for != Some(wanted) && !self.running() {
            self.start(disc.clone(), wanted);
            self.receive(ui.ctx());
        }
        ui.separator();
        if self.running() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("A CPC runs CAT…");
            });
        }
        match &self.picture {
            None => {}
            Some(Err(error)) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            Some(Ok(texture)) => {
                // a row of the picture is a scanline: twice as tall as a pixel is wide
                let size = texture.resolution_vec2() * egui::vec2(1.0, 2.0);
                let scale = (ui.available_width() / size.x)
                    .min(ui.available_height() / size.y)
                    .max(0.1);
                ui.centered_and_justified(|ui| {
                    ui.add(egui::Image::new((texture.id(), size * scale)))
                        .on_hover_text(format!("MODE {}:CAT on a 6128, as it shows", self.mode));
                });
            }
        }
    }

    /// The picture is made again (in another context).
    pub(super) fn forget_texture(&mut self) {
        self.picture = None;
        self.made_for = None;
    }

    /// Whether a picture is being made.
    fn running(&self) -> bool {
        #[cfg(not(target_arch = "wasm32"))]
        return self.pending.is_some();
        #[cfg(target_arch = "wasm32")]
        false
    }

    fn start(&mut self, disc: DiscImage, wanted: (u64, u8)) {
        self.made_for = Some(wanted);
        #[cfg(not(target_arch = "wasm32"))]
        {
            let (send, receive) = std::sync::mpsc::channel();
            let mode = wanted.1;
            let started = std::thread::Builder::new()
                .name("catart".into())
                .spawn(move || {
                    let _ = send.send(bemu_commands::catart::catart(disc, mode));
                });
            match started {
                Ok(_) => self.pending = Some(receive),
                Err(error) => self.picture = Some(Err(error.to_string())),
            }
        }
        // no threads: made now (a fraction of a second)
        #[cfg(target_arch = "wasm32")]
        {
            self.made = Some(bemu_commands::catart::catart(disc, wanted.1));
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        let made = match &self.pending {
            Some(pending) => match pending.try_recv() {
                Ok(made) => {
                    self.pending = None;
                    Some(made)
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(std::time::Duration::from_millis(50));
                    None
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    Some(Err("the CPC stopped".to_owned()))
                }
            },
            None => None,
        };
        #[cfg(target_arch = "wasm32")]
        let made = self.made.take();
        if let Some(made) = made {
            self.picture = Some(made.map(|picture| {
                let size = [picture.width() as usize, picture.height() as usize];
                let image = egui::ColorImage::from_rgb(size, picture.as_raw());
                ctx.load_texture("catart", image, egui::TextureOptions::NEAREST)
            }));
        }
    }
}

/// The 256 characters of the ROM, 8×8 each, on a 16×16 grid, white where a pixel is set.
pub(super) struct RomFont {
    texture: egui::TextureHandle,
    /// The bytes it was made of (another ROM: made again).
    bytes: Vec<u8>,
}

/// Where the firmware's characters are in the lower ROM.
const FONT: u16 = 0x3800;

fn font_bytes(motherboard: &Motherboard) -> Vec<u8> {
    (0..2048u16).map(|i| motherboard.read_lower_rom_byte(FONT + i)).collect()
}

impl RomFont {
    /// The font of `motherboard`'s ROM, kept in `kept` while it does not change.
    pub(super) fn of<'a>(kept: &'a mut Option<Self>, ctx: &egui::Context, motherboard: &Motherboard) -> &'a Self {
        let bytes = font_bytes(motherboard);
        if kept.as_ref().is_none_or(|font| font.bytes != bytes) {
            let mut image = egui::ColorImage::filled([128, 128], egui::Color32::TRANSPARENT);
            for (code, glyph) in bytes.chunks(8).enumerate() {
                let (x0, y0) = ((code % 16) * 8, (code / 16) * 8);
                for (row, bits) in glyph.iter().enumerate() {
                    for column in 0..8 {
                        if bits & (0x80 >> column) != 0 {
                            image[(x0 + column, y0 + row)] = egui::Color32::WHITE;
                        }
                    }
                }
            }
            let texture = ctx.load_texture("rom-font", image, egui::TextureOptions::NEAREST);
            *kept = Some(Self { texture, bytes });
        }
        kept.as_ref().expect("made above")
    }

    /// `text` from `left_center` with the ROM's glyphs (each character its byte, as the CPC
    /// prints it), a glyph `height` high and as wide (mode 1's square pixels; 16: a pixel two
    /// points each way): the right edge.
    pub(super) fn paint(&self, painter: &egui::Painter, left_center: egui::Pos2, text: &str, height: f32, color: egui::Color32) -> f32 {
        let size = egui::vec2(height, height);
        let mut x = left_center.x;
        for c in text.chars() {
            let code = (c as u32 & 0xff) as usize;
            let uv = egui::Rect::from_min_size(
                egui::pos2((code % 16) as f32 / 16.0, (code / 16) as f32 / 16.0),
                egui::vec2(1.0 / 16.0, 1.0 / 16.0),
            );
            let rect = egui::Rect::from_min_size(egui::pos2(x, left_center.y - height / 2.0), size);
            painter.image(self.texture.id(), rect, uv, color);
            x += size.x;
        }
        x
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entries_made_of_control_codes_draw() {
        let mut disc = DiscImage::formatted_data();
        bemu_media::amsdos::add_file(&mut disc, "0:HELLO.BAS", b"x", true).unwrap();
        assert_eq!(drawing_entries(&disc), 0);
        // a second entry, LOCATE 20,10 then a name: what CatArt is made of
        let mut entry = vec![0u8; 32];
        entry[1..12].copy_from_slice(&[0x1f, 20, 10, b'*', b'*', b'*', b' ', b' ', b' ', b' ', b' ']);
        disc.write_sector_bytes(0, 0, 0, 0, 32, &entry).unwrap();
        assert_eq!(drawing_entries(&disc), 1);
    }
}

//! The Viewer tab of the disc editor (see [`super::disc`]): a file's BASIC listing, its text or
//! its bytes.

use bemu_media::amsdos::{self, FileInfo};
use bemu_media::disc_image::DiscImage;

use super::widgets::{fmt, icon_button, Icon};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Basic,
    Text,
    Hex,
}

/// What of a file can be shown: its modes (the first is the one it opens in).
fn modes(file: &FileInfo) -> &'static [Mode] {
    match &file.header {
        None => &[Mode::Text, Mode::Hex],
        Some(header) => match (header.file_type >> 1) & 7 {
            0 => &[Mode::Basic, Mode::Hex],
            3 => &[Mode::Text, Mode::Hex],
            _ => &[Mode::Hex],
        },
    }
}

/// The text of an ASCII file, to its end (&1A), without its CRs.
fn ascii(data: &[u8]) -> String {
    let end = data.iter().position(|&b| b == 0x1a).unwrap_or(data.len());
    String::from_utf8_lossy(&data[..end]).replace('\r', "")
}

/// The text of `file`: an ASCII file's, a BASIC program's listing; none for a binary file.
pub(super) fn file_text(disc: &DiscImage, file: &FileInfo) -> Option<String> {
    content(disc, file, modes(file)[0]).ok().filter(|_| modes(file)[0] != Mode::Hex)
}

/// `file` as `mode` shows it, or why it cannot be.
fn content(disc: &DiscImage, file: &FileInfo, mode: Mode) -> Result<String, String> {
    let data = amsdos::read_file(disc, &file.key(), false)?;
    Ok(match mode {
        Mode::Text => ascii(&data),
        // bit 0 of the type: protected, encrypted on the disc
        Mode::Basic if file.header.as_ref().is_some_and(|h| h.file_type & 1 != 0) => {
            return Err("A protected BASIC program: it cannot be listed (Run starts it)".into());
        }
        Mode::Basic => bemu_basic::basic_program::listing_of_file(&data)?,
        Mode::Hex => dump(&data),
    })
}

/// Sixteen bytes a line: the offset, the bytes, their characters.
fn dump(data: &[u8]) -> String {
    let mut text = String::new();
    for (row, bytes) in data.chunks(16).enumerate() {
        let hex: String = bytes.iter().map(|b| format!("{b:02X} ")).collect();
        let chars: String = bytes
            .iter()
            .map(|&b| if (0x20..0x7f).contains(&b) { b as char } else { '.' })
            .collect();
        text.push_str(&format!("{:04X}  {hex:<48} {chars}\n", row * 16));
    }
    text
}

/// What the user did in the tab.
#[derive(Default)]
pub(super) struct Answer {
    /// Another file is to be shown.
    pub chosen: Option<String>,
    pub run: bool,
}

/// What is shown, kept while the disc and the choices do not change.
struct Shown {
    version: (usize, u64),
    key: String,
    mode: Mode,
    text: Result<String, String>,
    /// Where each line of `text` is.
    lines: Vec<std::ops::Range<usize>>,
}

#[derive(Default)]
pub(super) struct Viewer {
    /// The mode chosen for a file (else its first).
    mode: Option<(String, Mode)>,
    shown: Option<Shown>,
    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
    colours: super::listing::BasicColours,
}

impl Viewer {
    /// Show `file`, one of `files`; `version` changes when the disc does.
    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        disc: &DiscImage,
        version: (usize, u64),
        files: &[&FileInfo],
        file: &FileInfo,
        runnable: Option<Result<(), &'static str>>,
    ) -> Answer {
        let mut answer = Answer::default();
        let key = file.key();
        let choices = modes(file);
        let mut mode = match &self.mode {
            Some((of, mode)) if *of == key && choices.contains(mode) => *mode,
            _ => choices[0],
        };
        let name = |f: &FileInfo| if f.user == 0 { f.name.clone() } else { f.key() };

        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("disc-viewer-file")
                .selected_text(egui::RichText::new(name(file)).monospace())
                .width(140.0)
                .show_ui(ui, |ui| {
                    for f in files {
                        let text = egui::RichText::new(name(f)).monospace();
                        if ui.selectable_label(f.key() == key, text).clicked() {
                            answer.chosen = Some(f.key());
                        }
                    }
                });
            if let Some(runnable) = runnable {
                answer.run = icon_button(ui, Icon::Run, "Run", runnable.is_ok())
                    .on_hover_text("Restart the CPC and RUN it")
                    .on_disabled_hover_text(runnable.err().unwrap_or_default())
                    .clicked();
            }
            ui.separator();
            for &choice in choices {
                let label = match choice {
                    Mode::Basic => "BASIC",
                    Mode::Text => "Text",
                    Mode::Hex => "Hex",
                };
                if ui.selectable_value(&mut mode, choice, label).clicked() {
                    self.mode = Some((key.clone(), mode));
                }
            }
        });
        ui.weak(match &file.header {
            None => format!("ASCII (no header), {} bytes on the disc", file.bytes),
            Some(h) => format!(
                "{}, {} bytes, load {}, exec {}",
                h.type_name,
                h.length,
                fmt::address(h.load),
                fmt::address(h.exec)
            ),
        });
        ui.separator();

        let stale = self
            .shown
            .as_ref()
            .is_none_or(|s| s.version != version || s.key != key || s.mode != mode);
        if stale {
            let text = content(disc, file, mode);
            let mut lines = Vec::new();
            if let Ok(text) = &text {
                let mut start = 0;
                for line in text.split_inclusive('\n') {
                    lines.push(start..start + line.trim_end_matches('\n').len());
                    start += line.len();
                }
            }
            self.shown = Some(Shown { version, key: key.clone(), mode, text, lines });
        }
        let Some(shown) = &self.shown else { return answer };
        let text = match &shown.text {
            Ok(text) => text,
            Err(why) => {
                ui.label(why);
                return answer;
            }
        };
        if ui.button("Copy all").on_hover_text("The whole of it, to paste in an editor").clicked() {
            ui.ctx().copy_text(text.clone());
        }
        // a listing (a BASIC file without header too) is coloured where cpclib-lsp is
        let listing = mode == Mode::Basic || (mode == Mode::Text && file.name.ends_with(".BAS"));
        #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
        if listing {
            self.colours.update(ui.ctx(), text);
        }
        let font = egui::FontId::monospace(12.0);
        let row = ui.fonts_mut(|f| f.row_height(&font));
        egui::ScrollArea::both()
            .id_salt(("disc-viewer", &shown.key, shown.mode == Mode::Hex))
            .auto_shrink([false, false])
            .show_rows(ui, row, shown.lines.len(), |ui, rows| {
                let color = ui.visuals().text_color();
                for number in rows {
                    let line = &text[shown.lines[number].clone()];
                    #[cfg(all(feature = "assembler", not(target_arch = "wasm32")))]
                    let pieces = if listing {
                        self.colours.pieces(ui.visuals(), number, line, 0..line.len())
                    } else {
                        Vec::new()
                    };
                    #[cfg(not(all(feature = "assembler", not(target_arch = "wasm32"))))]
                    let pieces = {
                        let _ = listing;
                        Vec::new()
                    };
                    let job = super::listing::job(line, font.clone(), color, &pieces);
                    ui.add(egui::Label::new(job).wrap_mode(egui::TextWrapMode::Extend));
                }
            });
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An ASCII file's text to its end (&1A), without its CRs; a BASIC program's listing;
    /// nothing of a binary file, which has its bytes.
    #[test]
    fn the_content_of_a_file() {
        let mut disc = DiscImage::formatted_data();
        amsdos::add_file(&mut disc, "0:README.TXT", b"HELLO\r\nWORLD\r\n\x1agarbage", false).unwrap();
        amsdos::add_file(&mut disc, "0:CODE.BIN", &[0xc9; 10], true).unwrap();
        // 10 PRINT 1 tokenised: length, line number, PRINT (&BF), a space, 1 (&0F), end of line, end
        let basic = [0x08, 0x00, 0x0a, 0x00, 0xbf, 0x20, 0x0f, 0x00, 0x00, 0x00];
        amsdos::add_file(&mut disc, "0:PROG.BAS", &basic, true).unwrap();
        amsdos::set_header(&mut disc, "0:PROG.BAS", 0, 0x170, 0).unwrap();
        // protected (encrypted on the disc), and ASCII with a header
        amsdos::add_file(&mut disc, "0:SECRET.BAS", &basic, true).unwrap();
        amsdos::set_header(&mut disc, "0:SECRET.BAS", 1, 0x170, 0).unwrap();
        amsdos::add_file(&mut disc, "0:NOTES.TXT", b"A\r\nB\x1a", true).unwrap();
        amsdos::set_header(&mut disc, "0:NOTES.TXT", 6, 0, 0).unwrap();
        let catalogue = amsdos::catalogue(&disc).unwrap();
        let file = |name: &str| catalogue.files.iter().find(|f| f.name == name).unwrap();
        let text = |name: &str| file_text(&disc, file(name));
        assert_eq!(text("README.TXT").as_deref(), Some("HELLO\nWORLD\n"));
        assert_eq!(text("CODE.BIN"), None);
        assert_eq!(text("PROG.BAS").map(|t| t.trim().to_owned()).as_deref(), Some("10 PRINT 1"));
        assert_eq!(text("SECRET.BAS"), None);
        assert!(content(&disc, file("SECRET.BAS"), Mode::Basic).unwrap_err().contains("protected"));
        assert_eq!(text("NOTES.TXT").as_deref(), Some("A\nB"));
        let hex = content(&disc, file("CODE.BIN"), Mode::Hex).unwrap();
        assert!(hex.starts_with("0000  C9 C9 "), "{hex}");
        assert_eq!(modes(file("CODE.BIN")), [Mode::Hex]);
    }
}

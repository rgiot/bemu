//! Video capture for the `bemu` binary's `--record` option (part of the
//! binary, not of the library).
//!
//! Every frame the monitor completes is piped as raw RGB to an external
//! `ffmpeg`, at the CPC's own frame rate: a frame is 312 lines of 64us,
//! 19968us, i.e. 15625/312 (~50.08) frames per second. The frames are the
//! ones the `--display` filter produces, as in the window. The PSG samples go to a
//! temporary raw file; when the recording ends a second `ffmpeg` pass muxes
//! them with the video. Both are produced in emulated time, so picture and
//! sound stay in sync even when the emulation runs slower than real time.
//!
//! The container is chosen by `ffmpeg` from the output file's extension (`.mp4`,
//! `.mkv`, `.webm`, ...). For `.mp4`, `.mkv` and `.mov` the final pass follows ACE's
//! video settings: 2160 lines high, bt601 -> bt709, x264 at CRF 25. Their sound is kept at
//! 192kHz, lossless (FLAC, ALAC in `.mov`) where ACE uses MP3, which stops at 48kHz; other
//! containers (`.webm`) get ffmpeg's codec at 48kHz. Its crop is not
//! applied (our frames are the `--display` filter's), only its display aspect, which
//! differs on a CPC+ (its wider picture).
//!
//! That final pass takes a while (a 4K x264 encode): it runs in the background ([`Encoding`]),
//! and says how far it is (ffmpeg's `-progress`).
//!
//! A live recording (`--record-live`, Video > Encode while recording) makes the final video
//! while the machine runs instead, with x264's `veryfast` preset (about the same size at CRF 25,
//! but the encoder must keep up with 50 frames a second: a machine too slow for it slows the
//! emulation down, the video's timing staying right). The final pass then only adds the sound,
//! the video copied: a few seconds.

use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use bemu::psg::AudioConfig;

/// The CPC frame rate, as a fraction ffmpeg understands.
const FRAME_RATE: &str = "15625/312";

/// The height of the final video.
const VIDEO_HEIGHT: usize = 2160;

/// ACE's output sizes (3008x2160 and 3064x2160): the display aspect of the picture.
const CPC_ASPECT: (usize, usize) = (3008, 2160);
const PLUS_ASPECT: (usize, usize) = (3064, 2160);

pub struct Recorder {
    output: PathBuf,
    width: usize,
    height: usize,
    /// The encoder fed with raw frames (video only).
    encoder: Child,
    frames_in: BufWriter<ChildStdin>,
    video_only: PathBuf,
    audio: Option<(AudioConfig, PathBuf, BufWriter<std::fs::File>)>,
    plus: bool,
    /// The video is encoded as recorded (its final codec): the final pass only adds the sound.
    live: bool,
    frames: usize,
    /// Reused for the RGB bytes of each frame.
    rgb: Vec<u8>,
}

impl Recorder {
    /// Start recording `width`x`height` frames, with the PSG's samples in
    /// the `audio` format if any. `plus` is for a CPC+, whose picture is wider. `live`: the
    /// video encoded as it is recorded (see the module).
    pub fn start(
        output: &Path,
        width: usize,
        height: usize,
        audio: Option<AudioConfig>,
        plus: bool,
        live: bool,
    ) -> Result<Self, String> {
        check_ffmpeg()?;
        // live, the video in its final codec: Matroska holds x264 (and is readable when ffmpeg
        // stops early); the other containers keep their own codecs, so their own extension
        let video_only = match output.extension().and_then(|e| e.to_str()) {
            Some(extension) if live && !uses_ace_settings(output) => {
                temporary(output, &format!("video.{extension}"))
            }
            _ => temporary(output, "video.mkv"),
        };
        let size = format!("{width}x{height}");
        let mut command = Command::new("ffmpeg");
        command
            .args([
                "-y",
                "-loglevel",
                "error",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
            ])
            .args(["-s", &size, "-framerate", FRAME_RATE, "-i", "-"]);
        if !live {
            // Lossless intermediate: the final pass picks the real codec.
            command.args(["-c:v", "ffv1"]);
        } else if uses_ace_settings(output) {
            command
                .args(ace_video_args(plus))
                .args(["-preset", "veryfast"]);
        }
        if live {
            command.args(["-pix_fmt", "yuv420p"]);
        }
        command.arg(&video_only).stdin(Stdio::piped());
        detach_from_terminal_signals(&mut command);
        let encoder = command
            .spawn()
            .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
        let mut encoder = encoder;
        let frames_in = BufWriter::new(encoder.stdin.take().unwrap());

        let audio = match audio {
            Some(config) => {
                let path = temporary(output, "audio.raw");
                let file =
                    std::fs::File::create(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                Some((config, path, BufWriter::new(file)))
            }
            None => None,
        };

        Ok(Self {
            output: output.to_owned(),
            width,
            height,
            encoder,
            frames_in,
            video_only,
            audio,
            plus,
            live,
            frames: 0,
            rgb: Vec::with_capacity(width * height * 3),
        })
    }

    /// Add one frame of 0RGB pixels, `width * height` of them.
    pub fn frame(&mut self, pixels: &[u32]) -> Result<(), String> {
        assert_eq!(
            pixels.len(),
            self.width * self.height,
            "the frame is not the recording's size"
        );
        self.rgb.clear();
        for &pixel in pixels {
            self.rgb
                .extend_from_slice(&[(pixel >> 16) as u8, (pixel >> 8) as u8, pixel as u8]);
        }
        self.frames_in
            .write_all(&self.rgb)
            .map_err(|e| format!("ffmpeg stopped: {e}"))?;
        self.frames += 1;
        Ok(())
    }

    /// Add PSG samples (interleaved as in the recording's `AudioConfig`).
    pub fn samples(&mut self, samples: &[f32]) -> Result<(), String> {
        let Some((_, path, out)) = &mut self.audio else {
            return Ok(());
        };
        for &sample in samples {
            let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
            out.write_all(&value.to_le_bytes())
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }

    /// Close the encoder and write the final file, in the background: the [`Encoding`] says how
    /// far it is, and when it is over the number of frames recorded.
    pub fn finish(self) -> Encoding {
        let frames = self.frames;
        let done = Arc::new(AtomicUsize::new(0));
        let thread = {
            let done = done.clone();
            std::thread::spawn(move || self.encode(&done))
        };
        Encoding {
            frames,
            done,
            thread: Some(thread),
            result: None,
        }
    }

    /// The final pass: `done` counts the frames it has written.
    fn encode(mut self, done: &AtomicUsize) -> Result<usize, String> {
        self.frames_in
            .flush()
            .map_err(|e| format!("ffmpeg stopped: {e}"))?;
        drop(self.frames_in);
        let status = self.encoder.wait().map_err(|e| e.to_string())?;
        if !status.success() {
            return Err(format!(
                "the ffmpeg video encoder failed ({status}) while recording {}; its own message, if any, is above. \
                 The frames received so far are in {}",
                self.output.display(),
                self.video_only.display()
            ));
        }

        let mut mux = Command::new("ffmpeg");
        mux.args(["-y", "-loglevel", "error", "-i"])
            .arg(&self.video_only);
        if let Some((config, path, mut out)) = self.audio.take() {
            out.flush()
                .map_err(|e| format!("{}: {e}", path.display()))?;
            mux.args(["-f", "s16le", "-ar", &config.sample_rate.to_string()])
                .args(["-ac", &config.nb_channels().to_string(), "-i"])
                .arg(&path);
            self.audio = Some((config, path, out));
        }
        if self.live {
            // the video already in its codec: only the sound to encode
            mux.args(["-c:v", "copy"]);
        } else if uses_ace_settings(&self.output) {
            mux.args(ace_video_args(self.plus));
        }
        if self.audio.is_some() {
            match lossless_audio_codec(&self.output) {
                // the sound kept as produced, at 192kHz
                Some(codec) => mux.args(["-codec:a", codec]),
                // the others' codecs (Opus, Vorbis...) go up to 48kHz: ffmpeg resamples
                None => mux.args(["-ar", "48000"]),
            };
        }
        if !self.live {
            // yuv420p: the pixel format every player can read (live, already so).
            mux.args(["-pix_fmt", "yuv420p"]);
        }
        mux.arg(&self.output);
        // how far it is: `frame=N` lines on its standard output
        mux.args(["-progress", "pipe:1", "-nostats"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        detach_from_terminal_signals(&mut mux);
        let mut child = mux
            .spawn()
            .map_err(|e| format!("cannot start ffmpeg: {e}"))?;
        if let Some(out) = child.stdout.take() {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if let Some(frame) = line.strip_prefix("frame=") {
                    if let Ok(frame) = frame.trim().parse() {
                        done.store(frame, Ordering::Relaxed);
                    }
                }
            }
        }
        let status = child.wait().map_err(|e| e.to_string())?;

        let _ = std::fs::remove_file(&self.video_only);
        if let Some((_, path, _)) = &self.audio {
            let _ = std::fs::remove_file(path);
        }
        if !status.success() {
            return Err(format!(
                "ffmpeg failed to write {} ({status}); its own message, if any, is above",
                self.output.display()
            ));
        }
        Ok(self.frames)
    }
}

/// The final pass of a recording, running in the background ([`Recorder::finish`]).
pub struct Encoding {
    /// The frames of the recording.
    frames: usize,
    /// The frames written so far.
    done: Arc<AtomicUsize>,
    thread: Option<JoinHandle<Result<usize, String>>>,
    result: Option<Result<usize, String>>,
}

impl Encoding {
    /// How far it is, from 0 to 1.
    pub fn fraction(&self) -> f32 {
        if self.frames == 0 {
            return 1.0;
        }
        (self.done.load(Ordering::Relaxed) as f32 / self.frames as f32).min(1.0)
    }

    /// The end, once it is over: the number of frames, or what went wrong.
    pub fn poll(&mut self) -> Option<Result<usize, String>> {
        if self.thread.as_ref().is_some_and(JoinHandle::is_finished) {
            let thread = self.thread.take().unwrap();
            self.result = Some(
                thread
                    .join()
                    .unwrap_or_else(|_| Err("the video encoding panicked".to_owned())),
            );
        }
        self.result.take()
    }

    /// Waits for the end, telling `progress` how far it is (from 0 to 1) every quarter second.
    pub fn wait(mut self, mut progress: impl FnMut(f32)) -> Result<usize, String> {
        loop {
            progress(self.fraction());
            if let Some(result) = self.poll() {
                return result;
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
}

/// Waits for `encoding`, showing on the terminal how far it is (`<path>: encoding 42%`, on one
/// line that ends when it is over).
pub fn wait_on_terminal(encoding: Encoding, path: &Path) -> Result<usize, String> {
    let mut shown = None;
    let result = encoding.wait(|fraction| {
        let percent = (fraction * 100.0) as u32;
        if shown != Some(percent) {
            shown = Some(percent);
            eprint!("\r{}: encoding {percent}%", path.display());
        }
    });
    eprintln!();
    result
}

/// Ctrl+C is sent to the whole foreground process group: without this the
/// encoder would be killed at the same time as the emulator, before the last
/// frames are flushed, and fail with an unexplained exit status 255.
fn detach_from_terminal_signals(command: &mut Command) {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
}

/// The lossless codec that keeps the 192kHz sound in `output`'s container: FLAC in `.mp4` and
/// `.mkv`, ALAC in `.mov` (which has no FLAC). The others (`.webm`...) keep ffmpeg's codec.
fn lossless_audio_codec(output: &Path) -> Option<&'static str> {
    let extension = output.extension()?.to_str()?.to_ascii_lowercase();
    match extension.as_str() {
        "mp4" | "mkv" => Some("flac"),
        "mov" => Some("alac"),
        _ => None,
    }
}

/// ACE's video settings (see the module): 2160 lines high, bt601 -> bt709, x264 at CRF 25.
fn ace_video_args(plus: bool) -> Vec<String> {
    let (aspect_width, aspect_height) = if plus { PLUS_ASPECT } else { CPC_ASPECT };
    // an even width, as yuv420p needs
    let video_width = VIDEO_HEIGHT * aspect_width / aspect_height / 2 * 2;
    let filter = format!(
        "colorspace=all=bt709:iall=bt601-6-625:fast=1,scale={video_width}:{VIDEO_HEIGHT},setsar=1:1"
    );
    [
        "-vf",
        &filter,
        "-colorspace",
        "1",
        "-color_primaries",
        "1",
        "-color_trc",
        "1",
        "-vcodec",
        "libx264",
        "-crf",
        "25",
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The containers the x264 settings suit; the others (`.webm`...) keep ffmpeg's codecs.
fn uses_ace_settings(output: &Path) -> bool {
    output
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| {
            ["mp4", "mkv", "mov"]
                .iter()
                .any(|known| extension.eq_ignore_ascii_case(known))
        })
}

fn check_ffmpeg() -> Result<(), String> {
    match Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .status()
    {
        Ok(status) if status.success() => Ok(()),
        _ => Err("--record needs ffmpeg in the PATH (https://ffmpeg.org)".to_owned()),
    }
}

/// A scratch file next to the output: `<output>.<suffix>`.
fn temporary(output: &Path, suffix: &str) -> PathBuf {
    let mut name = output.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{suffix}"));
    output.with_file_name(name)
}

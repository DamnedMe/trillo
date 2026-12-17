//! Linux: the `ffmpeg` program reads the video and writes raw pictures and
//! raw sound into pipes. It knows every format a phone records (H.264,
//! HEVC, VP9, AV1), turns standing videos upright by itself, and it is on
//! every desktop that plays videos at all; without it the video goes to
//! the computer's own player.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::Duration;

use super::{Frame, Frames, Probe, Sound};

/// Sound is read in pieces of this many frames (about 20 ms).
const SOUND_CHUNK: usize = 1024;

/// What ffprobe says about a file.
#[derive(Debug, Default, PartialEq)]
pub(super) struct Info {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub rotation: i32,
    pub duration: Option<Duration>,
    pub sound: bool,
}

pub(super) fn probe(path: &Path) -> Result<Info, String> {
    let out = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "stream=codec_type,width,height,avg_frame_rate:stream_side_data=rotation:stream_tags=rotate:format=duration",
            "-of",
            "default=nw=1",
        ])
        .arg(path)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| missing(&e))?;
    if !out.status.success() {
        let why = String::from_utf8_lossy(&out.stderr);
        return Err(format!("ffprobe: {}", why.trim()));
    }
    let info = parse(&String::from_utf8_lossy(&out.stdout));
    if info.width == 0 || info.height == 0 {
        return Err("nessuna immagine nel video".into());
    }
    Ok(info)
}

fn missing(e: &std::io::Error) -> String {
    if e.kind() == std::io::ErrorKind::NotFound {
        "manca ffmpeg".into()
    } else {
        format!("ffmpeg non avviato: {e}")
    }
}

/// Reads ffprobe's `key=value` lines: the first video stream, whether any
/// sound stream follows, the duration.
pub(super) fn parse(text: &str) -> Info {
    let mut info = Info::default();
    let mut video_seen = false;
    let mut in_video = false;
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once('=') else {
            continue;
        };
        match key {
            "codec_type" => {
                in_video = value == "video" && !video_seen;
                video_seen |= value == "video";
                if value == "audio" {
                    info.sound = true;
                }
            }
            "width" if in_video => info.width = value.parse().unwrap_or(0),
            "height" if in_video => info.height = value.parse().unwrap_or(0),
            "avg_frame_rate" if in_video => {
                info.fps = value
                    .split_once('/')
                    .and_then(|(n, d)| {
                        let (n, d) = (n.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
                        (d > 0.0).then(|| n / d)
                    })
                    .unwrap_or(0.0);
            }
            "rotation" | "TAG:rotate" if in_video => {
                info.rotation = value.parse::<f64>().map(|v| v as i32).unwrap_or(0);
            }
            "duration" => {
                if let Ok(s) = value.parse::<f64>()
                    && s.is_finite()
                    && s > 0.0
                {
                    info.duration = Some(Duration::from_secs_f64(s));
                }
            }
            _ => {}
        }
    }
    info
}

/// The size the pictures are made: upright, no larger than `max`, even.
pub(super) fn output_size(info: &Info, max: (u32, u32)) -> (u32, u32) {
    let (w, h) = if info.rotation.rem_euclid(180) == 90 {
        (info.height, info.width)
    } else {
        (info.width, info.height)
    };
    let scale = (f64::from(max.0) / f64::from(w))
        .min(f64::from(max.1) / f64::from(h))
        .min(1.0);
    let even = |v: f64| ((v.round() as u32) & !1).max(2);
    (even(f64::from(w) * scale), even(f64::from(h) * scale))
}

/// A running ffmpeg, killed when dropped.
struct Pipe {
    child: Child,
    out: BufReader<ChildStdout>,
}

impl Pipe {
    fn start(command: &mut Command) -> Result<Self, String> {
        let mut child = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| missing(&e))?;
        let out = child.stdout.take().ok_or("ffmpeg senza uscita")?;
        Ok(Self {
            child,
            out: BufReader::with_capacity(1 << 20, out),
        })
    }

    /// Fills `buf`; `false` at a clean end.
    fn read(&mut self, buf: &mut [u8]) -> Result<bool, String> {
        let mut got = 0;
        while got < buf.len() {
            match self.out.read(&mut buf[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        Ok(got == buf.len())
    }

    /// Whether ffmpeg ended without any output at all (a file it cannot
    /// read).
    fn failed_silently(&mut self) -> bool {
        self.out.fill_buf().map(|b| b.is_empty()).unwrap_or(true)
            && self.child.wait().map(|s| !s.success()).unwrap_or(true)
    }
}

impl Drop for Pipe {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn ffmpeg(path: &Path, at: Duration) -> Command {
    let mut c = Command::new("ffmpeg");
    c.args(["-nostdin", "-hide_banner", "-v", "error"]);
    if !at.is_zero() {
        c.arg("-ss").arg(format!("{:.3}", at.as_secs_f64()));
    }
    c.arg("-i").arg(path);
    c
}

struct Pictures {
    pipe: Pipe,
    width: u32,
    height: u32,
    at: Duration,
    fps: f64,
    count: u64,
}

impl Frames for Pictures {
    fn next(&mut self) -> Result<Option<Frame>, String> {
        let mut rgba = vec![0u8; self.width as usize * self.height as usize * 4];
        if !self.pipe.read(&mut rgba)? {
            if self.count == 0 && self.pipe.failed_silently() {
                return Err("ffmpeg non legge questo video".into());
            }
            return Ok(None);
        }
        let pts = self.at + Duration::from_secs_f64(self.count as f64 / self.fps);
        self.count += 1;
        Ok(Some(Frame {
            pts,
            width: self.width,
            height: self.height,
            rgba,
        }))
    }
}

pub(super) fn open_frames(
    path: &Path,
    at: Duration,
    max: (u32, u32),
) -> Result<(Box<dyn Frames>, Probe), String> {
    let info = probe(path)?;
    let (width, height) = output_size(&info, max);
    // Pictures at an even pace (the video's own, at most 60 a second), so
    // each one's time follows from its number.
    let fps = if info.fps >= 1.0 {
        info.fps.min(60.0)
    } else {
        30.0
    };
    let pipe = Pipe::start(
        ffmpeg(path, at)
            .args(["-map", "0:v:0", "-an", "-sn", "-vf"])
            .arg(format!("scale={width}:{height}:flags=bilinear"))
            .arg("-r")
            .arg(format!("{fps:.3}"))
            .args(["-pix_fmt", "rgba", "-f", "rawvideo", "-"]),
    )?;
    Ok((
        Box::new(Pictures {
            pipe,
            width,
            height,
            at,
            fps,
            count: 0,
        }),
        Probe {
            duration: info.duration,
        },
    ))
}

struct Samples {
    pipe: Pipe,
    at: Duration,
    rate: u32,
    frames: u64,
}

impl Sound for Samples {
    fn next(&mut self) -> Result<Option<(Duration, Vec<f32>)>, String> {
        let mut bytes = vec![0u8; SOUND_CHUNK * 2 * 4];
        let mut got = 0;
        while got < bytes.len() {
            match self.pipe.out.read(&mut bytes[got..]) {
                Ok(0) => break,
                Ok(n) => got += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.to_string()),
            }
        }
        let got = got - got % 8;
        if got == 0 {
            return Ok(None);
        }
        let samples: Vec<f32> = bytes[..got]
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b))
            .collect();
        let pts = self.at + Duration::from_secs_f64(self.frames as f64 / f64::from(self.rate));
        self.frames += (samples.len() / 2) as u64;
        Ok(Some((pts, samples)))
    }
}

pub(super) fn open_sound(
    path: &Path,
    at: Duration,
    rate: u32,
) -> Result<Option<Box<dyn Sound>>, String> {
    if !probe(path)?.sound {
        return Ok(None);
    }
    let pipe = Pipe::start(
        ffmpeg(path, at)
            .args(["-map", "0:a:0", "-vn", "-sn", "-ac", "2", "-ar"])
            .arg(rate.to_string())
            .args(["-f", "f32le", "-"]),
    )?;
    Ok(Some(Box::new(Samples {
        pipe,
        at,
        rate,
        frames: 0,
    })))
}

//! Generated video: test pictures and the simulated colleagues of the demo.
//!
//! Everything is drawn on the CPU at a small size; the interface scales it.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::FrameFn;

/// What a generator draws.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pattern {
    /// Shown instead of the webcam when there is none.
    NoCamera,
    /// A blurred person silhouette on a coloured backdrop (hue in degrees).
    Person { hue: f32, seed: u32 },
    /// A document, as if somebody shared their screen.
    Screen,
}

impl Pattern {
    fn size(self) -> (u32, u32) {
        match self {
            Pattern::Screen => (960, 540),
            _ => (320, 180),
        }
    }
}

/// Draws one frame of `pattern` at time `t` (seconds).
pub fn render(pattern: Pattern, t: f32) -> (u32, u32, Vec<u8>) {
    let (w, h) = pattern.size();
    let mut px = vec![0u8; (w * h * 4) as usize];
    match pattern {
        Pattern::NoCamera => draw_no_camera(&mut px, w, h, t),
        Pattern::Person { hue, seed } => draw_person(&mut px, w, h, t, hue, seed),
        Pattern::Screen => draw_screen(&mut px, w, h),
    }
    (w, h, px)
}

/// Runs a pattern on its own thread at 15 frames per second.
pub struct Generator {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Generator {
    pub fn start(pattern: Pattern, on_frame: FrameFn) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let thread = std::thread::Builder::new()
            .name("trillo-synth".into())
            .spawn(move || {
                let start = Instant::now();
                let period = Duration::from_millis(66);
                // A document does not move: send it once a second only.
                let period = if pattern == Pattern::Screen {
                    Duration::from_secs(1)
                } else {
                    period
                };
                while !stop_flag.load(Ordering::Relaxed) {
                    let (w, h, px) = render(pattern, start.elapsed().as_secs_f32());
                    on_frame(w, h, px);
                    std::thread::sleep(period);
                }
            })
            .expect("spawn synth thread");
        Self {
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Generator {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn hsl(h: f32, s: f32, l: f32) -> [f32; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = (h.rem_euclid(360.0)) / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [r + m, g + m, b + m]
}

fn put(px: &mut [u8], i: usize, c: [f32; 3]) {
    px[i] = (c[0].clamp(0.0, 1.0) * 255.0) as u8;
    px[i + 1] = (c[1].clamp(0.0, 1.0) * 255.0) as u8;
    px[i + 2] = (c[2].clamp(0.0, 1.0) * 255.0) as u8;
    px[i + 3] = 255;
}

fn mix(a: [f32; 3], b: [f32; 3], k: f32) -> [f32; 3] {
    let k = k.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * k,
        a[1] + (b[1] - a[1]) * k,
        a[2] + (b[2] - a[2]) * k,
    ]
}

/// Smooth 0..1 falloff of a soft-edged ellipse.
fn blob(x: f32, y: f32, cx: f32, cy: f32, rx: f32, ry: f32, soft: f32) -> f32 {
    let d = (((x - cx) / rx).powi(2) + ((y - cy) / ry).powi(2)).sqrt();
    (1.0 - (d - 1.0 + soft) / (2.0 * soft)).clamp(0.0, 1.0)
}

fn draw_person(px: &mut [u8], w: u32, h: u32, t: f32, hue: f32, seed: u32) {
    let phase = seed as f32 * 1.7;
    let sway = (t * 0.6 + phase).sin() * 0.012;
    let nod = (t * 0.9 + phase).sin() * 0.008;
    let top = hsl(hue, 0.35, 0.78);
    let bottom = hsl(hue + 20.0, 0.30, 0.58);
    let skin = hsl(25.0 + seed as f32 * 6.0, 0.30, 0.62);
    let shirt = hsl(hue + 180.0, 0.18, 0.34);
    let aspect = w as f32 / h as f32;
    for y in 0..h {
        for x in 0..w {
            let u = x as f32 / w as f32;
            let v = y as f32 / h as f32;
            let mut c = mix(top, bottom, v);
            // soft window light from the left
            c = mix(
                c,
                [1.0, 1.0, 1.0],
                blob(u * aspect, v, 0.25, 0.2, 0.6, 0.5, 0.6) * 0.18,
            );
            let body = blob(u * aspect, v, (0.5 + sway) * aspect, 1.05, 0.34, 0.36, 0.12);
            c = mix(c, shirt, body);
            let head = blob(
                u * aspect,
                v,
                (0.5 + sway * 1.4) * aspect,
                0.46 + nod,
                0.13,
                0.2,
                0.18,
            );
            c = mix(c, skin, head);
            // vignette
            let vig = blob(u, v, 0.5, 0.5, 0.75, 0.75, 0.5);
            c = mix([c[0] * 0.75, c[1] * 0.75, c[2] * 0.75], c, vig);
            put(px, ((y * w + x) * 4) as usize, c);
        }
    }
}

fn draw_no_camera(px: &mut [u8], w: u32, h: u32, t: f32) {
    let a = hsl(230.0, 0.12, 0.18);
    let b = hsl(250.0, 0.14, 0.26);
    for y in 0..h {
        for x in 0..w {
            let u = x as f32 / w as f32;
            let v = y as f32 / h as f32;
            let glow = blob(u, v, 0.5 + (t * 0.3).sin() * 0.15, 0.45, 0.35, 0.5, 0.6);
            let c = mix(a, b, glow);
            put(px, ((y * w + x) * 4) as usize, c);
        }
    }
}

fn draw_screen(px: &mut [u8], w: u32, h: u32) {
    let page_bg = [0.94, 0.95, 0.97];
    let paper = [1.0, 1.0, 1.0];
    let ink = [0.62, 0.65, 0.72];
    let title = [0.09, 0.09, 0.11];
    let accent = [0.86, 0.15, 0.47];
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = page_bg;
            if (0.2..0.8).contains(&u) && (0.06..1.0).contains(&v) {
                c = paper;
                let line = ((v - 0.24) / 0.045).floor();
                let in_line = ((v - 0.24) / 0.045).fract() < 0.38;
                if (0.12..0.16).contains(&v) && (0.25..0.55).contains(&u) {
                    c = title;
                } else if v > 0.24 && in_line && line < 12.0 {
                    let len = 0.72 - (line * 0.37).sin().abs() * 0.18;
                    if u > 0.25 && u < 0.25 + 0.5 * len {
                        c = ink;
                    }
                }
                if (0.82..0.92).contains(&v) && (0.25..0.45).contains(&u) {
                    c = accent;
                }
            }
            put(px, ((y * w + x) * 4) as usize, c);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_have_the_declared_size_and_are_opaque() {
        for p in [
            Pattern::NoCamera,
            Pattern::Person {
                hue: 200.0,
                seed: 1,
            },
            Pattern::Screen,
        ] {
            let (w, h, px) = render(p, 1.0);
            assert_eq!(px.len(), (w * h * 4) as usize);
            assert!(px.chunks(4).all(|c| c[3] == 255));
        }
    }
}

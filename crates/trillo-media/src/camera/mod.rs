//! Webcam capture: Media Foundation on Windows, V4L2 on Linux (CachyOS).
//!
//! Windows uses its own Media Foundation code (`media_foundation.rs`) instead of
//! nokhwa: nokhwa 0.10 only opened the first device with exactly 1280x720
//! MJPEG at a whole frame rate, so most laptop webcams (NV12 or YUY2 only,
//! 29.97 fps, or an infrared camera listed first) were never found.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use crate::FrameFn;

#[cfg(not(windows))]
mod nokhwa_device;
#[cfg(not(windows))]
use nokhwa_device::Device;

#[cfg(windows)]
mod media_foundation;
#[cfg(windows)]
use media_foundation::Device;

/// What the call says when there is no webcam at all.
pub const NO_CAMERA: &str = "Nessuna webcam trovata: gli altri vedono le tue iniziali";

/// One RGBA frame: width, height, pixels.
type Rgba = (u32, u32, Vec<u8>);

/// A running webcam. Dropping it releases the device.
pub struct Webcam {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub width: u32,
    pub height: u32,
}

impl Webcam {
    /// Opens a webcam and sends its frames to `on_frame`.
    ///
    /// On failure the callback is handed back with a reason the person can
    /// read, so the caller can fall back to a generated picture.
    pub fn start(on_frame: FrameFn) -> Result<Self, (String, FrameFn)> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, u32), (String, FrameFn)>>();

        // The camera is opened and read on the same thread: on Windows the
        // Media Foundation objects must not move between threads.
        let thread = std::thread::Builder::new()
            .name("trillo-webcam".into())
            .spawn(move || {
                let mut device = match Device::open() {
                    Ok(d) => d,
                    Err(e) => {
                        let _ = ready_tx.send(Err((e, on_frame)));
                        return;
                    }
                };
                let _ = ready_tx.send(Ok(device.size()));
                let mut failures = 0u32;
                while !stop_flag.load(Ordering::Relaxed) {
                    match device.frame() {
                        Ok(Some((w, h, rgba))) => {
                            failures = 0;
                            on_frame(w, h, rgba);
                        }
                        Ok(None) => {}
                        Err(e) => {
                            failures += 1;
                            if failures == 1 || failures.is_multiple_of(100) {
                                tracing::warn!("fotogramma della webcam perso ({failures}): {e}");
                            }
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                    }
                }
            })
            .map_err(|e| e.to_string());

        let thread = match thread {
            Ok(t) => t,
            Err(e) => unreachable_callback(e),
        };
        match ready_rx.recv() {
            Ok(Ok((width, height))) => Ok(Self {
                stop,
                thread: Some(thread),
                width,
                height,
            }),
            Ok(Err(failure)) => {
                let _ = thread.join();
                Err(failure)
            }
            Err(_) => {
                let _ = thread.join();
                Err((
                    "il thread della webcam si è chiuso".into(),
                    Box::new(|_, _, _| {}),
                ))
            }
        }
    }
}

fn unreachable_callback(e: String) -> ! {
    panic!("impossibile avviare il thread della webcam: {e}")
}

impl Drop for Webcam {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// True for infrared cameras (Windows Hello): they only see in grey and are
/// tried last.
#[cfg_attr(not(windows), allow(dead_code))]
fn is_infrared(name: &str) -> bool {
    let lower = name.to_lowercase();
    lower.contains("infrared")
        || lower.contains("infrarossi")
        || lower
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| w == "ir")
}

/// How good a camera mode is for a call: the larger the better. Prefers at
/// least 15 fps, then the biggest picture up to 1280x720, then about 30 fps,
/// then formats that are cheap to decode (`format_rank`, higher is better).
#[cfg_attr(not(windows), allow(dead_code))]
fn mode_score(width: u32, height: u32, fps: f64, format_rank: u8) -> (bool, bool, u64, u32, u8) {
    const TARGET: u64 = 1280 * 720;
    let area = u64::from(width) * u64::from(height);
    let fits = area <= TARGET;
    let size = if fits { area } else { u64::MAX - area };
    let fps_close = 1000 - (fps.min(60.0) - 30.0).abs().round() as u32;
    (fps >= 14.5, fits, size, fps_close, format_rank)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infrared_cameras_are_recognised() {
        assert!(is_infrared("Integrated IR Camera"));
        assert!(is_infrared("HP IR Camera"));
        assert!(is_infrared("Intel(R) RealSense(TM) 3D Camera (Infrared)"));
        assert!(!is_infrared("Integrated Camera"));
        assert!(!is_infrared("Logitech BRIO"));
        assert!(!is_infrared("HD Webcam (Microsoft LifeCam)"));
    }

    #[test]
    fn mode_prefers_720p_at_30_fps() {
        let modes = [
            (1920, 1080, 30.0, 3),
            (1280, 720, 30.0, 1),
            (1280, 720, 10.0, 3),
            (640, 480, 30.0, 3),
            (1280, 720, 29.97, 3),
        ];
        let best = modes
            .iter()
            .max_by_key(|(w, h, f, r)| mode_score(*w, *h, *f, *r))
            .unwrap();
        assert_eq!(*best, (1280, 720, 29.97, 3));
    }

    #[test]
    fn mode_takes_smallest_oversize_when_nothing_fits() {
        let modes = [(3840, 2160, 30.0, 3), (1920, 1080, 30.0, 1)];
        let best = modes
            .iter()
            .max_by_key(|(w, h, f, r)| mode_score(*w, *h, *f, *r))
            .unwrap();
        assert_eq!(*best, (1920, 1080, 30.0, 1));
    }
}

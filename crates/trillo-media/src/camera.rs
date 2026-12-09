//! Webcam capture: Media Foundation on Windows, V4L2 on Linux (CachyOS).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use nokhwa::Camera;
use nokhwa::pixel_format::RgbAFormat;
use nokhwa::utils::{
    CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution,
};

use crate::FrameFn;

/// A running webcam. Dropping it releases the device.
pub struct Webcam {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    pub width: u32,
    pub height: u32,
}

impl Webcam {
    /// Opens the first webcam and sends its frames to `on_frame`.
    ///
    /// On failure the callback is handed back, so the caller can fall back
    /// to a generated picture.
    pub fn start(on_frame: FrameFn) -> Result<Self, (String, FrameFn)> {
        let stop = Arc::new(AtomicBool::new(false));
        let stop_flag = stop.clone();
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(u32, u32), (String, FrameFn)>>();

        // The camera is opened and read on the same thread: on Windows the
        // Media Foundation objects must not move between threads.
        let thread = std::thread::Builder::new()
            .name("trillo-webcam".into())
            .spawn(move || {
                let wanted = CameraFormat::new(Resolution::new(1280, 720), FrameFormat::MJPEG, 30);
                let format =
                    RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(wanted));
                let mut camera = match Camera::new(CameraIndex::Index(0), format)
                    .and_then(|mut c| c.open_stream().map(|_| c))
                {
                    Ok(c) => c,
                    Err(e) => {
                        let _ = ready_tx.send(Err((e.to_string(), on_frame)));
                        return;
                    }
                };
                let res = camera.resolution();
                let _ = ready_tx.send(Ok((res.width(), res.height())));
                while !stop_flag.load(Ordering::Relaxed) {
                    match camera.frame().map_err(|e| e.to_string()).and_then(to_rgba) {
                        Ok((w, h, rgba)) => on_frame(w, h, rgba),
                        Err(e) => {
                            tracing::warn!("fotogramma della webcam perso: {e}");
                            std::thread::sleep(std::time::Duration::from_millis(50));
                        }
                    }
                }
                let _ = camera.stop_stream();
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

/// Converts a camera frame to RGBA. MJPEG (what most webcams send at 720p)
/// is decoded with zune-jpeg; raw formats go through nokhwa.
fn to_rgba(buf: nokhwa::Buffer) -> Result<(u32, u32, Vec<u8>), String> {
    if buf.source_frame_format() == FrameFormat::MJPEG {
        return decode_jpeg(buf.buffer());
    }
    let img = buf
        .decode_image::<RgbAFormat>()
        .map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    Ok((w, h, img.into_raw()))
}

fn decode_jpeg(data: &[u8]) -> Result<(u32, u32, Vec<u8>), String> {
    use zune_core::bytestream::ZCursor;
    use zune_core::colorspace::ColorSpace;
    use zune_core::options::DecoderOptions;

    let options = DecoderOptions::default()
        .jpeg_set_out_colorspace(ColorSpace::RGBA)
        .set_strict_mode(false);
    let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), options);
    let pixels = decoder.decode().map_err(|e| e.to_string())?;
    let (w, h) = decoder.dimensions().ok_or("JPEG senza dimensioni")?;
    Ok((w as u32, h as u32, pixels))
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

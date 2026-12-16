//! Linux (and other non-Windows) webcams through nokhwa.

use nokhwa::Camera;
use nokhwa::pixel_format::RgbAFormat;
use nokhwa::utils::{
    CameraFormat, CameraIndex, FrameFormat, RequestedFormat, RequestedFormatType, Resolution,
};

use super::Rgba;

pub(super) struct Device {
    camera: Camera,
}

impl Device {
    pub(super) fn open() -> Result<Self, String> {
        let wanted = CameraFormat::new(Resolution::new(1280, 720), FrameFormat::MJPEG, 30);
        let format = RequestedFormat::new::<RgbAFormat>(RequestedFormatType::Closest(wanted));
        let camera = Camera::new(CameraIndex::Index(0), format)
            .and_then(|mut c| c.open_stream().map(|_| c))
            .map_err(|e| {
                tracing::warn!("webcam non aperta: {e}");
                super::NO_CAMERA.to_string()
            })?;
        Ok(Self { camera })
    }

    pub(super) fn size(&self) -> (u32, u32) {
        let res = self.camera.resolution();
        (res.width(), res.height())
    }

    pub(super) fn frame(&mut self) -> Result<Option<Rgba>, String> {
        self.camera
            .frame()
            .map_err(|e| e.to_string())
            .and_then(to_rgba)
            .map(Some)
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let _ = self.camera.stop_stream();
    }
}

/// Converts a camera frame to RGBA. MJPEG (what most webcams send at 720p)
/// is decoded with zune-jpeg; raw formats go through nokhwa.
fn to_rgba(buf: nokhwa::Buffer) -> Result<Rgba, String> {
    if buf.source_frame_format() == FrameFormat::MJPEG {
        return decode_jpeg(buf.buffer());
    }
    let img = buf
        .decode_image::<RgbAFormat>()
        .map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    Ok((w, h, img.into_raw()))
}

fn decode_jpeg(data: &[u8]) -> Result<Rgba, String> {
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

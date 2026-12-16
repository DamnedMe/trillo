//! Windows webcams through Media Foundation's source reader.
//!
//! Every video camera is tried in turn (infrared ones last). For each, the
//! best native mode for a call is chosen (see [`super::mode_score`]) and the
//! source reader is asked for RGB32: Windows itself decodes MJPEG and
//! converts NV12 or YUY2, so any webcam format works.

use windows::Win32::Foundation::E_ACCESSDENIED;
use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFActivate, IMFAttributes, IMFMediaSource, IMFMediaType, IMFSourceReader,
    MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_RATE,
    MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE,
    MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_VERSION, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromMediaSource, MFEnumDeviceSources, MFMediaType_Video,
    MFSTARTUP_NOSOCKET, MFShutdown, MFStartup, MFVideoFormat_MJPG, MFVideoFormat_NV12,
    MFVideoFormat_RGB32, MFVideoFormat_YUY2,
};
use windows::Win32::System::Com::{
    COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree, CoUninitialize,
};
use windows::core::{Interface, PWSTR};

use super::Rgba;

const STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;

/// COM and Media Foundation for the capture thread; undone on drop.
struct Runtime;

impl Runtime {
    fn start() -> Result<Self, String> {
        // SAFETY: plain initialisation calls, undone in Drop on this thread.
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED)
                .ok()
                .map_err(|e| format!("COM non avviato: {e}"))?;
            if let Err(e) = MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET) {
                CoUninitialize();
                return Err(format!("Media Foundation non avviato: {e}"));
            }
        }
        Ok(Self)
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        // SAFETY: matches the successful calls in `start`.
        unsafe {
            let _ = MFShutdown();
            CoUninitialize();
        }
    }
}

pub(super) struct Device {
    // Dropped in this order: the reader before the source, both before
    // Media Foundation and COM are shut down.
    reader: IMFSourceReader,
    source: IMFMediaSource,
    width: u32,
    height: u32,
    stride: i32,
    _runtime: Runtime,
}

impl Device {
    pub(super) fn open() -> Result<Self, String> {
        let runtime = Runtime::start()?;
        let mut cameras = cameras()?;
        if cameras.is_empty() {
            return Err(super::NO_CAMERA.into());
        }
        cameras.sort_by_key(|(name, _)| super::is_infrared(name));
        let mut reasons = Vec::new();
        for (name, activate) in &cameras {
            match open_camera(activate) {
                Ok((source, reader)) => {
                    let (width, height, stride) = match output_size(&reader) {
                        Ok(size) => size,
                        Err(e) => {
                            // SAFETY: the source was activated above.
                            unsafe {
                                let _ = source.Shutdown();
                            }
                            reasons.push((name.clone(), e));
                            continue;
                        }
                    };
                    tracing::info!("webcam aperta: {name} ({width}x{height})");
                    return Ok(Self {
                        reader,
                        source,
                        width,
                        height,
                        stride,
                        _runtime: runtime,
                    });
                }
                Err(e) => {
                    tracing::warn!("webcam {name} non aperta: {e}");
                    reasons.push((name.clone(), e));
                }
            }
        }
        if reasons.iter().any(|(_, e)| e.code() == E_ACCESSDENIED) {
            return Err(
                "La webcam è bloccata da Windows: attivala in Impostazioni › Privacy › Fotocamera"
                    .into(),
            );
        }
        let (name, e) = &reasons[0];
        tracing::warn!("nessuna webcam utilizzabile, la prima ({name}): {e}");
        Err("La webcam non si apre: forse la sta usando un'altra app".into())
    }

    pub(super) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub(super) fn frame(&mut self) -> Result<Option<Rgba>, String> {
        let mut flags = 0u32;
        let mut sample = None;
        // SAFETY: all out-pointers live for the call.
        unsafe {
            self.reader
                .ReadSample(STREAM, 0, None, Some(&mut flags), None, Some(&mut sample))
        }
        .map_err(|e| e.to_string())?;
        let flags = flags as i32;
        if flags & (MF_SOURCE_READERF_ERROR.0 | MF_SOURCE_READERF_ENDOFSTREAM.0) != 0 {
            return Err("la webcam si è fermata".into());
        }
        if flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 != 0 {
            let (w, h, s) = output_size(&self.reader).map_err(|e| e.to_string())?;
            (self.width, self.height, self.stride) = (w, h, s);
        }
        // A missing sample is a stream tick (a gap): nothing to show.
        let Some(sample) = sample else {
            return Ok(None);
        };
        // SAFETY: the buffer stays locked only while the rows are copied.
        unsafe {
            let buffer = sample
                .ConvertToContiguousBuffer()
                .map_err(|e| e.to_string())?;
            let (w, h) = (self.width as usize, self.height as usize);
            if let Ok(buffer2d) = buffer.cast::<IMF2DBuffer>() {
                let mut scan0 = std::ptr::null_mut();
                let mut pitch = 0i32;
                buffer2d
                    .Lock2D(&mut scan0, &mut pitch)
                    .map_err(|e| e.to_string())?;
                let rgba = copy_bgrx(scan0, pitch as isize, w, h);
                let _ = buffer2d.Unlock2D();
                return Ok(Some((self.width, self.height, rgba)));
            }
            let mut data = std::ptr::null_mut();
            let mut len = 0u32;
            buffer
                .Lock(&mut data, None, Some(&mut len))
                .map_err(|e| e.to_string())?;
            let pitch = self.stride as isize;
            let needed = pitch.unsigned_abs() * h;
            let result = if (len as usize) < needed || pitch.unsigned_abs() < w * 4 {
                Err(format!("fotogramma troppo corto: {len} byte"))
            } else {
                // A negative stride means the picture is stored bottom-up.
                let first = if pitch < 0 {
                    data.add(needed - pitch.unsigned_abs())
                } else {
                    data
                };
                Ok(Some((
                    self.width,
                    self.height,
                    copy_bgrx(first, pitch, w, h),
                )))
            };
            let _ = buffer.Unlock();
            result
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: the source is ours; shutting it down frees the camera.
        unsafe {
            let _ = self.source.Shutdown();
        }
    }
}

/// Copies RGB32 rows (B, G, R, unused) into tightly packed RGBA.
///
/// # Safety
/// `first` must point to `height` rows of at least `width * 4` bytes,
/// `pitch` bytes apart.
unsafe fn copy_bgrx(first: *const u8, pitch: isize, width: usize, height: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        // SAFETY: guaranteed by the caller.
        let row =
            unsafe { std::slice::from_raw_parts(first.offset(y as isize * pitch), width * 4) };
        for px in row.chunks_exact(4) {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    out
}

/// All video cameras, with their names.
fn cameras() -> Result<Vec<(String, IMFActivate)>, String> {
    // SAFETY: Media Foundation is running on this thread; the array is
    // freed once its entries are moved out.
    unsafe {
        let attrs = attributes(1).map_err(|e| e.to_string())?;
        attrs
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
            .map_err(|e| e.to_string())?;
        let mut list: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut list, &mut count)
            .map_err(|e| format!("elenco delle webcam non letto: {e}"))?;
        let mut out = Vec::new();
        if !list.is_null() {
            for i in 0..count as usize {
                if let Some(activate) = (*list.add(i)).take() {
                    out.push((friendly_name(&activate), activate));
                }
            }
            CoTaskMemFree(Some(list as *const _));
        }
        Ok(out)
    }
}

fn friendly_name(activate: &IMFActivate) -> String {
    let mut name = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: the string is allocated by Media Foundation and freed here.
    unsafe {
        if activate
            .GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut name, &mut len)
            .is_err()
        {
            return "senza nome".into();
        }
        let text = name.to_string().unwrap_or_default();
        CoTaskMemFree(Some(name.0 as *const _));
        text
    }
}

fn attributes(size: u32) -> windows::core::Result<IMFAttributes> {
    let mut attrs = None;
    // SAFETY: out-pointer lives for the call.
    unsafe { MFCreateAttributes(&mut attrs, size)? };
    attrs.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))
}

/// Activates one camera and sets up a reader that hands out RGB32.
fn open_camera(activate: &IMFActivate) -> windows::core::Result<(IMFMediaSource, IMFSourceReader)> {
    // SAFETY: Media Foundation is running on this thread.
    unsafe {
        let source: IMFMediaSource = activate.ActivateObject()?;
        let reader = (|| {
            let attrs = attributes(1)?;
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_ADVANCED_VIDEO_PROCESSING, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &attrs)?;
            choose_native_mode(&reader);
            let output = MFCreateMediaType()?;
            output.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
            output.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
            reader.SetCurrentMediaType(STREAM, None, &output)?;
            reader.SetStreamSelection(STREAM, true)?;
            Ok(reader)
        })();
        match reader {
            Ok(reader) => Ok((source, reader)),
            Err(e) => {
                let _ = source.Shutdown();
                Err(e)
            }
        }
    }
}

/// Picks the camera's own mode closest to 720p at 30 fps. If the camera
/// refuses it, its default mode stays.
fn choose_native_mode(reader: &IMFSourceReader) {
    let mut best: Option<(_, IMFMediaType)> = None;
    for index in 0.. {
        // SAFETY: reading attributes of a media type we own.
        let Ok(mode) = (unsafe { reader.GetNativeMediaType(STREAM, index) }) else {
            break;
        };
        let Some((w, h)) = unsafe { mode.GetUINT64(&MF_MT_FRAME_SIZE) }.ok().map(split) else {
            continue;
        };
        let fps = unsafe { mode.GetUINT64(&MF_MT_FRAME_RATE) }
            .ok()
            .map(split)
            .filter(|(_, den)| *den != 0)
            .map_or(30.0, |(num, den)| f64::from(num) / f64::from(den));
        let rank = match unsafe { mode.GetGUID(&MF_MT_SUBTYPE) } {
            Ok(g) if g == MFVideoFormat_MJPG => 1,
            Ok(g) if g == MFVideoFormat_NV12 => 3,
            Ok(g) if g == MFVideoFormat_YUY2 => 2,
            _ => 0,
        };
        let score = super::mode_score(w, h, fps, rank);
        if best.as_ref().is_none_or(|(s, _)| score > *s) {
            best = Some((score, mode));
        }
    }
    if let Some((_, mode)) = best {
        // SAFETY: the type came from this reader.
        if let Err(e) = unsafe { reader.SetCurrentMediaType(STREAM, None, &mode) } {
            tracing::warn!("modo della webcam non scelto, resta quello predefinito: {e}");
        }
    }
}

/// Size and row stride of what the reader hands out.
fn output_size(reader: &IMFSourceReader) -> windows::core::Result<(u32, u32, i32)> {
    // SAFETY: reading attributes of the reader's current type.
    unsafe {
        let current = reader.GetCurrentMediaType(STREAM)?;
        let (width, height) = split(current.GetUINT64(&MF_MT_FRAME_SIZE)?);
        let stride = current
            .GetUINT32(&MF_MT_DEFAULT_STRIDE)
            .map_or(width as i32 * 4, |s| s as i32);
        Ok((width, height, stride))
    }
}

/// Media Foundation packs two 32-bit numbers (width and height, or a
/// fraction) into one 64-bit attribute.
fn split(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

//! Windows: Media Foundation's source reader opens the file and decodes it
//! with the codecs of Windows itself (H.264 and AAC always; HEVC, VP9 and
//! AV1 when their free extensions from the Store are there, as they are on
//! most PCs). Pictures come as RGB32, sound as 32-bit float; turning a
//! standing video upright, shrinking it and matching the speakers' rate is
//! done here.

use std::path::Path;
use std::time::Duration;

use windows::Win32::Media::MediaFoundation::{
    IMF2DBuffer, IMFAttributes, IMFMediaType, IMFSample, IMFSourceReader, MF_MT_AUDIO_NUM_CHANNELS,
    MF_MT_AUDIO_SAMPLES_PER_SECOND, MF_MT_DEFAULT_STRIDE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE,
    MF_MT_MINIMUM_DISPLAY_APERTURE, MF_MT_SUBTYPE, MF_MT_VIDEO_ROTATION, MF_PD_DURATION,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_AUDIO_STREAM, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READER_MEDIASOURCE, MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MF_VERSION, MFAudioFormat_Float,
    MFCreateAttributes, MFCreateMediaType, MFCreateSourceReaderFromURL, MFMediaType_Audio,
    MFMediaType_Video, MFSTARTUP_NOSOCKET, MFShutdown, MFStartup, MFVideoArea, MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Variant::{VT_I8, VT_UI8};
use windows::core::{GUID, HSTRING};

use super::{Frame, Frames, Probe, Resampler, Sound, rotate, to_stereo};

const VIDEO: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const AUDIO: u32 = MF_SOURCE_READER_FIRST_AUDIO_STREAM.0 as u32;

/// COM and Media Foundation for one reader thread; undone on drop.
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

/// Hundreds of nanoseconds, Media Foundation's unit of time.
fn hns(d: Duration) -> i64 {
    (d.as_nanos() / 100) as i64
}

fn from_hns(t: i64) -> Duration {
    Duration::from_nanos(t.max(0) as u64 * 100)
}

/// Two 32-bit numbers packed into one 64-bit attribute.
fn split(value: u64) -> (u32, u32) {
    ((value >> 32) as u32, value as u32)
}

fn reader(path: &Path, stream: u32, at: Duration) -> windows::core::Result<IMFSourceReader> {
    // SAFETY: Media Foundation is running on this thread.
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1)?;
        let attrs =
            attrs.ok_or_else(|| windows::core::Error::from(windows::Win32::Foundation::E_FAIL))?;
        // Colour conversion to RGB32 by Windows itself.
        attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
        let url = HSTRING::from(path.as_os_str());
        let reader = MFCreateSourceReaderFromURL(&url, &attrs)?;
        reader.SetStreamSelection(MF_SOURCE_READER_ALL_STREAMS.0 as u32, false)?;
        reader.SetStreamSelection(stream, true)?;
        if !at.is_zero() {
            reader.SetCurrentPosition(&GUID::zeroed(), &position(hns(at)))?;
        }
        Ok(reader)
    }
}

/// A time for `SetCurrentPosition`: a 64-bit integer in a PROPVARIANT.
fn position(t: i64) -> PROPVARIANT {
    let mut inner = PROPVARIANT_0_0 {
        vt: VT_I8,
        ..Default::default()
    };
    inner.Anonymous.hVal = t;
    PROPVARIANT {
        Anonymous: PROPVARIANT_0 {
            Anonymous: std::mem::ManuallyDrop::new(inner),
        },
    }
}

fn duration(reader: &IMFSourceReader) -> Option<Duration> {
    // SAFETY: reading an attribute of the open file.
    let value = unsafe {
        reader.GetPresentationAttribute(MF_SOURCE_READER_MEDIASOURCE.0 as u32, &MF_PD_DURATION)
    }
    .ok()?;
    // SAFETY: the union is read as the type its tag names.
    let t = unsafe {
        let v = &value.Anonymous.Anonymous;
        (v.vt == VT_UI8).then_some(v.Anonymous.uhVal)?
    };
    (t > 0).then(|| Duration::from_nanos(t.saturating_mul(100)))
}

/// One sample from the reader: `None` at the end.
fn read(
    reader: &IMFSourceReader,
    stream: u32,
) -> Result<Option<(i64, Option<IMFSample>, bool)>, String> {
    let mut flags = 0u32;
    let mut time = 0i64;
    let mut sample = None;
    // SAFETY: all out-pointers live for the call.
    unsafe {
        reader.ReadSample(
            stream,
            0,
            None,
            Some(&mut flags),
            Some(&mut time),
            Some(&mut sample),
        )
    }
    .map_err(|e| e.to_string())?;
    let flags = flags as i32;
    if flags & MF_SOURCE_READERF_ERROR.0 != 0 {
        return Err("errore nella lettura del video".into());
    }
    if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 != 0 && sample.is_none() {
        return Ok(None);
    }
    Ok(Some((
        time,
        sample,
        flags & MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 != 0,
    )))
}

struct Pictures {
    reader: IMFSourceReader,
    at: Duration,
    width: u32,
    height: u32,
    stride: i32,
    /// The part of each picture that is the video (decoders pad 1080 to
    /// 1088).
    visible: (u32, u32),
    rotation: u32,
    // Dropped last, after the reader.
    _runtime: Runtime,
}

impl Pictures {
    fn sizes(&mut self) -> windows::core::Result<()> {
        // SAFETY: reading attributes of the reader's current type.
        unsafe {
            let current = self.reader.GetCurrentMediaType(VIDEO)?;
            let (w, h) = split(current.GetUINT64(&MF_MT_FRAME_SIZE)?);
            self.width = w;
            self.height = h;
            self.stride = current
                .GetUINT32(&MF_MT_DEFAULT_STRIDE)
                .map_or(w as i32 * 4, |s| s as i32);
            self.visible = aperture(&current).unwrap_or((w, h));
        }
        Ok(())
    }

    fn picture(&self, sample: &IMFSample) -> Result<Vec<u8>, String> {
        let (w, h) = (self.width as usize, self.height as usize);
        let (vw, vh) = (
            (self.visible.0 as usize).min(w),
            (self.visible.1 as usize).min(h),
        );
        // SAFETY: the buffer stays locked only while the rows are copied.
        unsafe {
            let buffer = sample
                .ConvertToContiguousBuffer()
                .map_err(|e| e.to_string())?;
            if let Ok(buffer2d) = windows::core::Interface::cast::<IMF2DBuffer>(&buffer) {
                let mut scan0 = std::ptr::null_mut();
                let mut pitch = 0i32;
                buffer2d
                    .Lock2D(&mut scan0, &mut pitch)
                    .map_err(|e| e.to_string())?;
                let rgba = copy_bgrx(scan0, pitch as isize, vw, vh);
                let _ = buffer2d.Unlock2D();
                return Ok(rgba);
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
                Ok(copy_bgrx(first, pitch, vw, vh))
            };
            let _ = buffer.Unlock();
            result
        }
    }
}

impl Frames for Pictures {
    fn next(&mut self) -> Result<Option<Frame>, String> {
        loop {
            let Some((time, sample, changed)) = read(&self.reader, VIDEO)? else {
                return Ok(None);
            };
            if changed {
                self.sizes().map_err(|e| e.to_string())?;
            }
            let Some(sample) = sample else {
                continue;
            };
            let pts = from_hns(time);
            // After a seek the reader starts at the key frame before: the
            // pictures up to the place asked for are skipped.
            if pts + Duration::from_millis(20) < self.at {
                continue;
            }
            let rgba = self.picture(&sample)?;
            let frame = Frame {
                pts,
                width: self.visible.0.min(self.width),
                height: self.visible.1.min(self.height),
                rgba,
            };
            return Ok(Some(rotate(frame, self.rotation)));
        }
    }
}

/// The visible area of a picture, if the decoder says it is smaller.
fn aperture(t: &IMFMediaType) -> Option<(u32, u32)> {
    let mut area = MFVideoArea::default();
    // SAFETY: the blob is written into a struct of its own size.
    let ok = unsafe {
        let bytes = std::slice::from_raw_parts_mut(
            (&mut area as *mut MFVideoArea).cast::<u8>(),
            std::mem::size_of::<MFVideoArea>(),
        );
        t.GetBlob(&MF_MT_MINIMUM_DISPLAY_APERTURE, bytes, None)
            .is_ok()
    };
    (ok && area.Area.cx > 0
        && area.Area.cy > 0
        && area.OffsetX.value == 0
        && area.OffsetY.value == 0)
        .then_some((area.Area.cx as u32, area.Area.cy as u32))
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
        for px in row.as_chunks::<4>().0 {
            out.extend_from_slice(&[px[2], px[1], px[0], 255]);
        }
    }
    out
}

pub(super) fn open_frames(
    path: &Path,
    at: Duration,
    _max: (u32, u32),
) -> Result<(Box<dyn Frames>, Probe), String> {
    let runtime = Runtime::start()?;
    let reader = reader(path, VIDEO, at).map_err(|e| format!("video non aperto: {e}"))?;
    // SAFETY: Media Foundation is running on this thread.
    let rotation = unsafe {
        reader
            .GetNativeMediaType(VIDEO, 0)
            .and_then(|t| t.GetUINT32(&MF_MT_VIDEO_ROTATION))
            .unwrap_or(0)
    };
    // SAFETY: as above.
    unsafe {
        let output = MFCreateMediaType().map_err(|e| e.to_string())?;
        output
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
            .map_err(|e| e.to_string())?;
        output
            .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
            .map_err(|e| e.to_string())?;
        reader
            .SetCurrentMediaType(VIDEO, None, &output)
            .map_err(|e| format!("Windows non sa leggere questo video: {e}"))?;
    }
    let probe = Probe {
        duration: duration(&reader),
    };
    let mut pictures = Pictures {
        reader,
        at,
        width: 0,
        height: 0,
        stride: 0,
        visible: (0, 0),
        // The turn that makes the picture upright, clockwise (checked on
        // a real Windows: a video marked "a quarter anticlockwise" by
        // ffmpeg says 270 here).
        rotation: rotation % 360,
        _runtime: runtime,
    };
    pictures.sizes().map_err(|e| e.to_string())?;
    Ok((Box::new(pictures), probe))
}

struct Samples {
    reader: IMFSourceReader,
    at: Duration,
    channels: usize,
    rate: u32,
    resampler: Resampler,
    out_rate: u32,
    _runtime: Runtime,
}

impl Samples {
    fn format(&mut self) -> windows::core::Result<()> {
        // SAFETY: reading attributes of the reader's current type.
        unsafe {
            let current = self.reader.GetCurrentMediaType(AUDIO)?;
            self.channels = current.GetUINT32(&MF_MT_AUDIO_NUM_CHANNELS)? as usize;
            let rate = current.GetUINT32(&MF_MT_AUDIO_SAMPLES_PER_SECOND)?;
            if rate != self.rate {
                self.rate = rate;
                self.resampler = Resampler::new(rate, self.out_rate);
            }
        }
        Ok(())
    }
}

impl Sound for Samples {
    fn next(&mut self) -> Result<Option<(Duration, Vec<f32>)>, String> {
        loop {
            let Some((time, sample, changed)) = read(&self.reader, AUDIO)? else {
                return Ok(None);
            };
            if changed {
                self.format().map_err(|e| e.to_string())?;
            }
            let Some(sample) = sample else {
                continue;
            };
            let mut floats = Vec::new();
            // SAFETY: the buffer stays locked only while it is copied.
            unsafe {
                let buffer = sample
                    .ConvertToContiguousBuffer()
                    .map_err(|e| e.to_string())?;
                let mut data = std::ptr::null_mut();
                let mut len = 0u32;
                buffer
                    .Lock(&mut data, None, Some(&mut len))
                    .map_err(|e| e.to_string())?;
                let n = len as usize / 4;
                floats.extend_from_slice(std::slice::from_raw_parts(data.cast::<f32>(), n));
                let _ = buffer.Unlock();
            }
            let channels = self.channels.max(1);
            let mut pts = from_hns(time);
            // The samples before the place asked for (after a seek).
            if pts < self.at {
                let skip =
                    ((self.at - pts).as_secs_f64() * f64::from(self.rate)) as usize * channels;
                if skip >= floats.len() {
                    continue;
                }
                floats.drain(..skip - skip % channels);
                pts = self.at;
            }
            let stereo = to_stereo(&floats, channels);
            return Ok(Some((pts, self.resampler.run(&stereo))));
        }
    }
}

pub(super) fn open_sound(
    path: &Path,
    at: Duration,
    rate: u32,
) -> Result<Option<Box<dyn Sound>>, String> {
    let runtime = Runtime::start()?;
    let reader = reader(path, AUDIO, at);
    let reader = match reader {
        Ok(r) => r,
        // No sound stream at all: a silent video.
        Err(_) => return Ok(None),
    };
    // SAFETY: Media Foundation is running on this thread.
    unsafe {
        let output = MFCreateMediaType().map_err(|e| e.to_string())?;
        output
            .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Audio)
            .map_err(|e| e.to_string())?;
        output
            .SetGUID(&MF_MT_SUBTYPE, &MFAudioFormat_Float)
            .map_err(|e| e.to_string())?;
        if reader.SetCurrentMediaType(AUDIO, None, &output).is_err() {
            return Ok(None);
        }
    }
    let mut samples = Samples {
        reader,
        at,
        channels: 2,
        rate: 0,
        resampler: Resampler::new(rate, rate),
        out_rate: rate,
        _runtime: runtime,
    };
    samples.format().map_err(|e| e.to_string())?;
    Ok(Some(Box::new(samples)))
}

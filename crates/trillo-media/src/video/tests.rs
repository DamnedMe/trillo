use super::*;

fn frame(width: u32, height: u32) -> Frame {
    // Each pixel holds its own coordinates, to follow it around.
    let mut rgba = Vec::new();
    for y in 0..height {
        for x in 0..width {
            rgba.extend([x as u8, y as u8, 0, 255]);
        }
    }
    Frame {
        pts: Duration::ZERO,
        width,
        height,
        rgba,
    }
}

fn pixel(f: &Frame, x: u32, y: u32) -> [u8; 2] {
    let i = ((y * f.width + x) * 4) as usize;
    [f.rgba[i], f.rgba[i + 1]]
}

#[test]
fn a_standing_video_is_turned_upright() {
    let f = rotate(frame(4, 2), 90);
    assert_eq!((f.width, f.height), (2, 4));
    // Clockwise: the bottom-left corner goes to the top-left.
    assert_eq!(pixel(&f, 0, 0), [0, 1]);
    assert_eq!(pixel(&f, 1, 0), [0, 0]);
    let f = rotate(frame(4, 2), 270);
    assert_eq!(pixel(&f, 0, 0), [3, 0]);
    let f = rotate(frame(4, 2), 180);
    assert_eq!((f.width, f.height), (4, 2));
    assert_eq!(pixel(&f, 0, 0), [3, 1]);
}

#[test]
fn large_pictures_are_halved_to_fit() {
    let f = fit(frame(100, 60), (60, 60));
    assert_eq!((f.width, f.height), (50, 30));
    let f = fit(frame(100, 60), (200, 200));
    assert_eq!((f.width, f.height), (100, 60));
    // Each new pixel is the average of its square.
    let f = fit(frame(4, 4), (2, 2));
    assert_eq!(pixel(&f, 1, 1), [2, 2]);
}

#[test]
fn sound_becomes_stereo() {
    assert_eq!(to_stereo(&[0.5, -0.5], 1), vec![0.5, 0.5, -0.5, -0.5]);
    let six = [0.1, 0.2, 1.0, 0.0, 0.0, 0.0];
    let s = to_stereo(&six, 6);
    assert!((s[0] - 0.8).abs() < 1e-6 && (s[1] - 0.9).abs() < 1e-6);
}

#[test]
fn resampling_keeps_the_length_and_the_joins() {
    let mut r = Resampler::new(44_100, 48_000);
    let input: Vec<f32> = (0..4410).flat_map(|i| [i as f32, i as f32]).collect();
    let mut out = Vec::new();
    for piece in input.chunks(882) {
        out.extend(r.run(piece));
    }
    let frames = out.len() / 2;
    assert!((frames as i64 - 4800).abs() <= 3, "{frames}");
    // A ramp stays a ramp across the joins.
    for w in out.chunks_exact(2).collect::<Vec<_>>().windows(2) {
        let d = w[1][0] - w[0][0];
        assert!((d - 44_100.0 / 48_000.0).abs() < 1e-3, "{d}");
    }
    let mut same = Resampler::new(48_000, 48_000);
    assert_eq!(same.run(&[1.0, 2.0]), vec![1.0, 2.0]);
}

#[test]
fn the_clock_stops_and_moves() {
    let mut c = Clock {
        base: 2.0,
        since: None,
    };
    assert_eq!(c.position(), 2.0);
    c.start();
    std::thread::sleep(Duration::from_millis(20));
    c.stop();
    let p = c.position();
    assert!(p > 2.015 && p < 2.2, "{p}");
}

#[cfg(not(windows))]
mod with_ffmpeg {
    use super::super::ffmpeg::{Info, output_size, parse};
    use super::*;

    #[test]
    fn ffprobe_lines_are_read() {
        let text = "codec_type=video\nwidth=1920\nheight=1080\navg_frame_rate=30000/1001\nrotation=-90\ncodec_type=audio\navg_frame_rate=0/0\nduration=12.5\n";
        let info = parse(text);
        assert_eq!((info.width, info.height, info.rotation), (1920, 1080, -90));
        assert!((info.fps - 29.97).abs() < 0.01);
        assert!(info.sound);
        assert_eq!(info.duration, Some(Duration::from_millis(12_500)));
        assert!(!parse("codec_type=video\nwidth=2\nheight=2\n").sound);
    }

    #[test]
    fn pictures_are_upright_and_fit() {
        let info = Info {
            width: 1920,
            height: 1080,
            rotation: -90,
            ..Info::default()
        };
        assert_eq!(output_size(&info, (1280, 1280)), (720, 1280));
        let info = Info {
            rotation: 0,
            ..info
        };
        assert_eq!(output_size(&info, (1280, 1280)), (1280, 720));
        assert_eq!(output_size(&info, (4000, 4000)), (1920, 1080));
    }

    /// A real video made by ffmpeg, read back; skipped where ffmpeg is
    /// missing.
    #[test]
    fn a_real_video_is_read() {
        let dir = std::env::temp_dir().join(format!("trillo-video-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prova.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x240:rate=25:duration=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2:sample_rate=44100",
                "-pix_fmt",
                "yuv420p",
                "-shortest",
            ])
            .arg(&path)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            eprintln!("ffmpeg non c'è: prova saltata");
            return;
        }
        let (mut frames, probe) =
            super::super::backend::open_frames(&path, Duration::from_secs(1), (160, 160)).unwrap();
        assert!(
            probe
                .duration
                .is_some_and(|d| d > Duration::from_millis(1900))
        );
        let first = frames.next().unwrap().unwrap();
        assert_eq!((first.width, first.height), (160, 120));
        assert_eq!(first.pts, Duration::from_secs(1));
        let mut count = 1;
        while frames.next().unwrap().is_some() {
            count += 1;
        }
        assert!((24..=26).contains(&count), "{count}");
        let mut sound = super::super::backend::open_sound(&path, Duration::ZERO, 48_000)
            .unwrap()
            .unwrap();
        let mut total = 0;
        while let Some((_, s)) = sound.next().unwrap() {
            total += s.len() / 2;
        }
        assert!((95_000..=97_000).contains(&total), "{total}");
        // Not a video at all.
        std::fs::write(dir.join("no.mp4"), b"nothing").unwrap();
        assert!(
            super::super::backend::open_frames(&dir.join("no.mp4"), Duration::ZERO, (100, 100))
                .is_err()
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// The whole player: opens, plays to the end, seeks.
    #[test]
    fn the_player_plays_and_seeks() {
        let dir = std::env::temp_dir().join(format!("trillo-player-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("prova.mp4");
        let made = std::process::Command::new("ffmpeg")
            .args([
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=320x240:rate=25:duration=1",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&path)
            .status();
        if !made.is_ok_and(|s| s.success()) {
            return;
        }
        let mut p = VideoPlayer::open(&path, (320, 240));
        let start = Instant::now();
        let mut pictures = 0;
        while start.elapsed() < Duration::from_secs(5) {
            let t = p.tick();
            pictures += usize::from(t.frame.is_some());
            if t.status == Status::Ended {
                break;
            }
            assert!(!matches!(t.status, Status::Failed(_)), "{:?}", t.status);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(p.status(), &Status::Ended);
        assert!(pictures >= 20, "{pictures}");
        assert!(start.elapsed() >= Duration::from_millis(900));
        // Back to the middle, paused: the picture there shows.
        p.pause();
        p.seek(Duration::from_millis(500));
        let start = Instant::now();
        let mut shown = None;
        while start.elapsed() < Duration::from_secs(3) {
            let t = p.tick();
            if let Some(f) = t.frame {
                shown = Some(f.pts);
            }
            if t.status == Status::Paused {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(p.status(), &Status::Paused);
        assert_eq!(shown, Some(Duration::from_millis(500)));
        std::fs::remove_dir_all(&dir).ok();
    }
}

/// The two small videos in `tests/data`, read by this computer's reader
/// (Media Foundation on Windows, ffmpeg elsewhere). Skipped where the
/// reader is missing (no ffmpeg) or, with `TRILLO_VIDEO_TEST=0`, by choice.
mod real_files {
    use super::*;

    fn data(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name)
    }

    fn reader_here() -> bool {
        if std::env::var("TRILLO_VIDEO_TEST").as_deref() == Ok("0") {
            return false;
        }
        cfg!(windows)
            || std::process::Command::new("ffprobe")
                .arg("-version")
                .output()
                .is_ok()
    }

    fn rgb(f: &Frame, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * f.width + x) * 4) as usize;
        [f.rgba[i], f.rgba[i + 1], f.rgba[i + 2]]
    }

    #[test]
    fn h264_and_aac_are_read() {
        if !reader_here() {
            return;
        }
        let path = data("prova.mp4");
        let (mut frames, probe) = backend::open_frames(&path, Duration::ZERO, (640, 480)).unwrap();
        let d = probe.duration.expect("durata");
        assert!(
            d > Duration::from_millis(1900) && d < Duration::from_millis(2200),
            "{d:?}"
        );
        let first = frames.next().unwrap().unwrap();
        assert_eq!((first.width, first.height), (320, 240));
        // Media Foundation does not apply the MP4 edit list: the first
        // picture may say a few frames past zero (160 ms here), and the
        // sound follows the same timeline.
        assert!(first.pts < Duration::from_millis(250), "{:?}", first.pts);
        let mut count = 1;
        let mut last = first.pts;
        while let Some(f) = frames.next().unwrap() {
            assert!(f.pts > last);
            last = f.pts;
            count += 1;
        }
        assert!((46..=51).contains(&count), "{count}");
        let mut sound = backend::open_sound(&path, Duration::ZERO, 48_000)
            .unwrap()
            .expect("audio");
        let mut total = 0;
        while let Some((_, s)) = sound.next().unwrap() {
            assert_eq!(s.len() % 2, 0);
            total += s.len() / 2;
        }
        assert!((93_000..=99_000).contains(&total), "{total}");
    }

    #[test]
    fn a_seek_starts_at_the_place_asked() {
        if !reader_here() {
            return;
        }
        let path = data("prova.mp4");
        let at = Duration::from_millis(1200);
        let (mut frames, _) = backend::open_frames(&path, at, (640, 480)).unwrap();
        let f = frames.next().unwrap().unwrap();
        assert!(
            f.pts + Duration::from_millis(30) >= at && f.pts < at + Duration::from_millis(80),
            "{:?}",
            f.pts
        );
        let mut sound = backend::open_sound(&path, at, 48_000).unwrap().unwrap();
        let (pts, _) = sound.next().unwrap().unwrap();
        assert!(
            pts + Duration::from_millis(30) >= at && pts < at + Duration::from_millis(80),
            "{pts:?}"
        );
    }

    /// Recorded lying down (red on the left) with a note to turn it a
    /// quarter anticlockwise: upright, red is at the bottom.
    #[test]
    fn a_standing_video_comes_upright() {
        if !reader_here() {
            return;
        }
        let (mut frames, _) =
            backend::open_frames(&data("in-piedi.mp4"), Duration::ZERO, (640, 640)).unwrap();
        let f = frames.next().unwrap().unwrap();
        assert_eq!((f.width, f.height), (240, 320));
        let top = rgb(&f, 120, 10);
        let bottom = rgb(&f, 120, 310);
        assert!(top[2] > 200 && top[0] < 60, "in alto {top:?}");
        assert!(bottom[0] > 200 && bottom[2] < 60, "in basso {bottom:?}");
    }
}

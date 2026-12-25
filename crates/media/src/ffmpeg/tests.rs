use std::process::Command;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use std::{env, fs, process};

use sdw_core::MediaKind;

use super::{MediaPlayer, MediaSink, generate_video_thumbnail, probe_media};
use crate::{PlaybackState, PlaybackStatus, VideoFrame, decode_image_capped};

struct TestSink {
    frames: Arc<Mutex<Vec<(u32, u32, u64)>>>,
    statuses: Arc<Mutex<Vec<PlaybackStatus>>>,
    errors: Arc<Mutex<Vec<String>>>,
    signal: Arc<Condvar>,
}

impl MediaSink for TestSink {
    fn on_frame(&self, frame: Arc<VideoFrame>) {
        if let Ok(mut list) = self.frames.lock() {
            list.push((frame.width(), frame.height(), frame.pts_ms()));
        }
        self.signal.notify_all();
    }

    fn on_status(&self, status: PlaybackStatus) {
        if let Ok(mut list) = self.statuses.lock() {
            list.push(status);
        }
        self.signal.notify_all();
    }

    fn on_error(&self, message: String) {
        if let Ok(mut list) = self.errors.lock() {
            list.push(message);
        }
        self.signal.notify_all();
    }
}

fn wait_until<T>(
    state: &Mutex<T>,
    signal: &Condvar,
    gate: &Mutex<()>,
    timeout: Duration,
    predicate: impl Fn(&T) -> bool,
) -> bool {
    let deadline = Instant::now() + timeout;
    let mut lock = gate.lock().unwrap();
    loop {
        if let Ok(guard) = state.lock()
            && predicate(&guard)
        {
            return true;
        }
        let Some(remaining) = deadline.checked_duration_since(Instant::now()) else {
            return false;
        };
        let wait_for = remaining.min(Duration::from_millis(25));
        let (guard, _) = signal.wait_timeout(lock, wait_for).unwrap();
        lock = guard;
    }
}

#[test]
fn probes_thumbnails_and_plays_video_with_seek_when_ffmpeg_cli_present() {
    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("clip.mp4");

    let status = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=10:duration=1",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ])
        .arg(&video)
        .status();

    let Ok(exit) = status else {
        let _ = fs::remove_dir_all(&dir);
        return;
    };
    if !exit.success() {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let probe = probe_media(&video).unwrap();
    assert_eq!(probe.kind, MediaKind::Video);
    assert_eq!((probe.width, probe.height), (Some(160), Some(90)));
    assert!(probe.duration_ms.is_some_and(|d| d >= 800));

    let thumb = dir.join("thumb.webp");
    let thumb_probe = generate_video_thumbnail(&video, &thumb, 80).unwrap();
    assert_eq!(thumb_probe.kind, MediaKind::Video);
    let decoded = decode_image_capped(&thumb, 1000, 1000).unwrap();
    assert_eq!((decoded.width, decoded.height), (80, 45));

    let frames = Arc::new(Mutex::new(Vec::new()));
    let statuses = Arc::new(Mutex::new(Vec::new()));
    let errors = Arc::new(Mutex::new(Vec::new()));
    let signal = Arc::new(Condvar::new());
    let gate = Mutex::new(());
    let sink = TestSink {
        frames: Arc::clone(&frames),
        statuses: Arc::clone(&statuses),
        errors: Arc::clone(&errors),
        signal: Arc::clone(&signal),
    };

    let timeout = Duration::from_secs(5);
    let player = MediaPlayer::open(video, false, true, false, sink).unwrap();
    assert!(wait_until(&frames, &signal, &gate, timeout, |f| !f.is_empty()));

    let before_seek_frames = frames.lock().unwrap().len();
    player.seek(500);
    assert!(wait_until(&frames, &signal, &gate, timeout, |f| f.len()
        > before_seek_frames));

    player.play();
    assert!(wait_until(&statuses, &signal, &gate, timeout, |s| {
        s.iter().any(|st| st.state == PlaybackState::Playing)
    }));
    std::thread::sleep(Duration::from_millis(120));
    player.pause();
    assert!(wait_until(&statuses, &signal, &gate, timeout, |s| {
        s.last().is_some_and(|st| st.state == PlaybackState::Paused)
    }));
    assert!(errors.lock().unwrap().is_empty());

    let before_stop_frames = frames.lock().unwrap().len();
    player.stop();
    assert!(wait_until(&statuses, &signal, &gate, timeout, |s| {
        s.last()
            .is_some_and(|st| st.state == PlaybackState::Stopped && st.position_ms == 0)
    }));
    assert!(wait_until(&frames, &signal, &gate, timeout, |f| f.len()
        > before_stop_frames));
    drop(player);

    let _ = fs::remove_dir_all(&dir);
}

struct SinkHarness {
    frames: Arc<Mutex<Vec<(u32, u32, u64)>>>,
    statuses: Arc<Mutex<Vec<PlaybackStatus>>>,
    errors: Arc<Mutex<Vec<String>>>,
    signal: Arc<Condvar>,
    gate: Mutex<()>,
}

impl SinkHarness {
    fn new() -> (Self, TestSink) {
        let frames = Arc::new(Mutex::new(Vec::new()));
        let statuses = Arc::new(Mutex::new(Vec::new()));
        let errors = Arc::new(Mutex::new(Vec::new()));
        let signal = Arc::new(Condvar::new());
        let sink = TestSink {
            frames: Arc::clone(&frames),
            statuses: Arc::clone(&statuses),
            errors: Arc::clone(&errors),
            signal: Arc::clone(&signal),
        };
        let harness = Self {
            frames,
            statuses,
            errors,
            signal,
            gate: Mutex::new(()),
        };
        (harness, sink)
    }
}

fn run_ffmpeg(args: &[&str], out: &std::path::Path) -> bool {
    let Ok(exit) = Command::new("ffmpeg").args(args).arg(out).status() else {
        return false;
    };
    exit.success()
}

#[test]
fn mono_pcm_audio_resamples_and_drains_without_decoder_errors() {
    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-mono-pcm-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let audio = dir.join("silence.wav");
    fs::write(&audio, include_bytes!("../../tests/fixtures/silence.wav")).unwrap();
    let (harness, sink) = SinkHarness::new();
    let (tx, rx) = std::sync::mpsc::channel();
    let player =
        MediaPlayer::open_with_audio_output(audio, false, true, false, sink, move |consumer| {
            tx.send(consumer).unwrap();
            Some((48_000, 2, ()))
        })
        .unwrap();
    let mut consumer = rx.recv_timeout(Duration::from_secs(3)).unwrap();
    player.play();
    let deadline = Instant::now() + Duration::from_secs(5);
    let mut output = [0.0; 4_800];
    let mut samples = 0;
    loop {
        let errors = harness.errors.lock().unwrap();
        assert!(errors.is_empty(), "decoder errors: {errors:?}");
        drop(errors);
        samples += consumer.pop_into(&mut output, 2);
        if harness
            .statuses
            .lock()
            .unwrap()
            .last()
            .is_some_and(|status| {
                status.state == PlaybackState::Paused && status.position_ms == 2_000
            })
        {
            break;
        }
        assert!(Instant::now() < deadline, "audio did not finish playing");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(samples, 48_000 * 2 * 2);
    drop(player);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn normalizes_tagged_full_range_video_before_uploading_planes() {
    use super::player::copy_video_frame;
    use super::{decode_first_video_frame, open_demuxer};
    use crate::{ColorMatrix, ColorRange, FramePool};

    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-colors-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("clip.mkv");
    if !run_ffmpeg(
        &[
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=black:s=160x90:d=0.1",
            "-vf",
            "geq=lum='if(lt(X,W/2),0,76)':cb='if(lt(X,W/2),128,85)':cr='if(lt(X,W/2),128,255)'",
            "-c:v",
            "ffv1",
            "-color_range",
            "pc",
            "-colorspace",
            "smpte170m",
        ],
        &video,
    ) {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let mut demuxer = open_demuxer(&video).unwrap();
    let raw = decode_first_video_frame(&mut demuxer, 0).unwrap().unwrap();
    let frame = copy_video_frame(raw, &mut None, &FramePool::new(1)).unwrap();
    assert_eq!(frame.color().matrix, ColorMatrix::Bt709);
    assert_eq!(frame.color().range, ColorRange::Limited);
    assert_eq!(frame.y_plane()[0], 16);
    assert!(frame.y_plane()[140].abs_diff(63) <= 2);
    assert!(frame.u_or_uv_plane()[70].abs_diff(102) <= 2);
    assert!(frame.v_plane()[70].abs_diff(240) <= 5);

    let thumb = dir.join("thumb.webp");
    generate_video_thumbnail(&video, &thumb, 80).unwrap();
    let decoded = decode_image_capped(&thumb, 1000, 1000).unwrap();
    assert_eq!(&decoded.pixels[..4], &[0, 0, 0, 255]);
    let red = &decoded.pixels[70 * 4..71 * 4];
    assert!(red[0] >= 245 && red[1] <= 5 && red[2] <= 5 && red[3] == 255);
    drop(demuxer);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn play_resumes_paused_video_with_frames_queued_at_demux_eof() {
    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-resume-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("clip.mp4");
    if !run_ffmpeg(
        &[
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=2:duration=1.5",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ],
        &video,
    ) {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let (harness, sink) = SinkHarness::new();
    let timeout = Duration::from_secs(5);
    let player = MediaPlayer::open(video, false, true, true, sink).unwrap();
    assert!(wait_until(
        &harness.frames,
        &harness.signal,
        &harness.gate,
        timeout,
        |frames| { frames.last().is_some_and(|frame| frame.2 == 500) }
    ));
    player.pause();
    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |statuses| {
            statuses
                .last()
                .is_some_and(|status| status.state == PlaybackState::Paused)
        }
    ));
    let (paused_pos, resume_start) = {
        let statuses = harness.statuses.lock().unwrap();
        (statuses.last().unwrap().position_ms, statuses.len())
    };
    assert!((400..1_000).contains(&paused_pos));
    player.play();
    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |statuses| { statuses.len() > resume_start }
    ));
    let resumed = harness.statuses.lock().unwrap()[resume_start];
    assert_eq!(resumed.state, PlaybackState::Playing);
    assert_eq!(resumed.position_ms, paused_pos);
    drop(player);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn delayed_audio_plays_after_the_video_has_started() {
    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-delayed-audio-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("clip.mp4");
    if !run_ffmpeg(
        &[
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=30:duration=2",
            "-itsoffset",
            "1.2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.5",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &video,
    ) {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let (harness, sink) = SinkHarness::new();
    let (tx, rx) = std::sync::mpsc::channel();
    let player =
        MediaPlayer::open_with_audio_output(video, false, false, true, sink, move |consumer| {
            tx.send(consumer).unwrap();
            Some((48_000, 2, ()))
        })
        .unwrap();
    let mut consumer = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    let start = Instant::now();
    let mut first_audio_at = None;
    let mut output = [0.0; 480];
    while start.elapsed() < Duration::from_secs(5) {
        consumer.pop_into(&mut output, 2);
        if output.iter().any(|&sample| sample.abs() > 0.001) {
            first_audio_at.get_or_insert(start.elapsed());
        }
        if harness
            .statuses
            .lock()
            .unwrap()
            .last()
            .is_some_and(|status| status.state == PlaybackState::Paused)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    let first_audio_at = first_audio_at.expect("delayed track never reached the output");
    assert!(first_audio_at >= Duration::from_secs(1));
    assert!(
        harness
            .frames
            .lock()
            .unwrap()
            .iter()
            .any(|frame| frame.2 >= 1_800)
    );
    assert!(harness.errors.lock().unwrap().is_empty());
    drop(player);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn replay_after_eof_and_seek_while_stopped_preserve_position() {
    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-replay-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("clip.mp4");

    if !run_ffmpeg(
        &[
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=15:duration=0.6",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.6",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &video,
    ) {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let (harness, sink) = SinkHarness::new();
    let timeout = Duration::from_secs(5);
    let player = MediaPlayer::open(video, false, true, true, sink).unwrap();

    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |s| s.last().is_some_and(|st| st.state == PlaybackState::Paused),
    ));

    let replay_start = harness.statuses.lock().unwrap().len();
    player.play();
    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |s| s[replay_start..]
            .iter()
            .any(|st| st.state == PlaybackState::Playing),
    ));
    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |s| s[replay_start..]
            .iter()
            .any(|st| st.state == PlaybackState::Paused),
    ));

    player.stop();
    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |s| s
            .last()
            .is_some_and(|st| st.state == PlaybackState::Stopped),
    ));

    let before_seek_frames = harness.frames.lock().unwrap().len();
    player.seek(350);
    assert!(wait_until(
        &harness.frames,
        &harness.signal,
        &harness.gate,
        timeout,
        |f| f.len() > before_seek_frames,
    ));

    let play_after_seek = harness.statuses.lock().unwrap().len();
    player.play();
    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |s| s[play_after_seek..]
            .iter()
            .any(|st| st.state == PlaybackState::Playing),
    ));
    let statuses = harness.statuses.lock().unwrap();
    let first_playing = statuses[play_after_seek..]
        .iter()
        .find(|st| st.state == PlaybackState::Playing)
        .unwrap();
    assert!(first_playing.position_ms >= 300);
    assert!(harness.errors.lock().unwrap().is_empty());
    drop(statuses);
    drop(player);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn video_and_audio_only_finish_without_audio_output() {
    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-noaudio-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("clip.mp4");
    let audio = dir.join("clip.m4a");

    if !run_ffmpeg(
        &[
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=15:duration=0.5",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.5",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &video,
    ) || !run_ffmpeg(
        &[
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.4",
            "-c:a",
            "aac",
        ],
        &audio,
    ) {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let timeout = Duration::from_secs(5);
    let (v_harness, v_sink) = SinkHarness::new();
    let v_player =
        MediaPlayer::open_with_audio_output(
            video,
            false,
            true,
            true,
            v_sink,
            |_| None::<(_, _, ())>,
        )
        .unwrap();
    assert!(wait_until(
        &v_harness.statuses,
        &v_harness.signal,
        &v_harness.gate,
        timeout,
        |s| s.last().is_some_and(|st| st.state == PlaybackState::Paused),
    ));
    assert!(!v_harness.frames.lock().unwrap().is_empty());
    assert!(v_harness.errors.lock().unwrap().is_empty());
    drop(v_player);

    let (a_harness, a_sink) = SinkHarness::new();
    let a_player =
        MediaPlayer::open_with_audio_output(
            audio,
            false,
            true,
            true,
            a_sink,
            |_| None::<(_, _, ())>,
        )
        .unwrap();
    assert!(wait_until(
        &a_harness.statuses,
        &a_harness.signal,
        &a_harness.gate,
        timeout,
        |s| s.last().is_some_and(|st| st.state == PlaybackState::Paused),
    ));
    assert!(a_harness.errors.lock().unwrap().is_empty());
    drop(a_player);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn video_continues_playing_after_shorter_audio_track_ends() {
    let dir = env::temp_dir().join(format!("sdw-media-ffmpeg-short-audio-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let video = dir.join("clip.mp4");

    if !run_ffmpeg(
        &[
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=20:duration=1.2",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=0.2",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
            "-c:a",
            "aac",
        ],
        &video,
    ) {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let (harness, sink) = SinkHarness::new();
    let timeout = Duration::from_secs(5);
    let player = MediaPlayer::open(video, false, true, true, sink).unwrap();

    assert!(wait_until(
        &harness.statuses,
        &harness.signal,
        &harness.gate,
        timeout,
        |s| s.last().is_some_and(|st| st.state == PlaybackState::Paused),
    ));
    assert!(
        harness
            .frames
            .lock()
            .unwrap()
            .iter()
            .any(|(_, _, pts)| *pts >= 800)
    );
    assert!(harness.errors.lock().unwrap().is_empty());
    drop(player);

    let _ = fs::remove_dir_all(&dir);
}

use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use std::{env, fs, process};

use iced::futures::channel::mpsc;
use sdw_core::{MediaExt, MediaHash, MediaKind};
use sdw_library::{cas_file_path, thumb_file_path};
use sdw_media::{ImageCacheKey, ImageTier, MediaPlayer, PlaybackState, PlaybackStatus};

use super::{
    MediaEngine, MediaEvent, MediaEventBus, MediaSlot, OpenedPlayer, PendingOpen, SlotSink,
    VideoTarget, load_or_generate_image,
};

#[test]
fn event_bus_recovers_and_buffers_when_stream_receiver_drops() {
    let bus = MediaEventBus::new(1);
    let (tx1, rx1) = mpsc::channel(4);
    assert!(bus.attach(tx1).is_empty());
    drop(rx1);

    bus.emit(MediaEvent::Error {
        slot: MediaSlot::Preview,
        generation: 1,
        message: "frame0-buffered".into(),
    });

    let (tx2, _rx2) = mpsc::channel(4);
    let buffered = bus.attach(tx2);
    assert_eq!(buffered.len(), 1);
    assert!(matches!(
        &buffered[0],
        MediaEvent::Error { message, .. } if message.as_ref() == "frame0-buffered"
    ));
}

#[test]
fn failed_image_decode_is_not_retried_until_failures_are_cleared() {
    let dir = env::temp_dir().join(format!("sdw-media-engine-fail-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    let media_dir = dir.join("cas");
    let thumb_dir = dir.join("thumbs");
    fs::create_dir_all(&media_dir).unwrap();
    fs::create_dir_all(&thumb_dir).unwrap();

    let sha = MediaHash::parse("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
        .unwrap();
    let ext = MediaExt::parse("png").unwrap();
    let key = ImageCacheKey {
        sha256: sha.clone(),
        tier: ImageTier::Thumb,
    };

    let mut engine = MediaEngine::new();
    assert!(
        engine
            .request_image(
                &media_dir,
                &thumb_dir,
                sha.clone(),
                ext.clone(),
                MediaKind::Image,
                ImageTier::Thumb,
                |_| (),
            )
            .is_some()
    );
    engine.mark_image_failed(key);

    assert!(
        engine
            .request_image(
                &media_dir,
                &thumb_dir,
                sha.clone(),
                ext.clone(),
                MediaKind::Image,
                ImageTier::Thumb,
                |_| (),
            )
            .is_none()
    );

    engine.clear_media_failures(&sha);
    assert!(
        engine
            .request_image(
                &media_dir,
                &thumb_dir,
                sha,
                ext,
                MediaKind::Image,
                ImageTier::Thumb,
                |_| (),
            )
            .is_some()
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn missing_video_thumbnail_regenerates_via_ffmpeg_instead_of_image_decoder() {
    let dir = env::temp_dir().join(format!("sdw-media-engine-vthumb-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    let media_dir = dir.join("cas");
    let thumb_dir = dir.join("thumbs");
    fs::create_dir_all(&media_dir).unwrap();
    fs::create_dir_all(&thumb_dir).unwrap();

    let sha = MediaHash::parse("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")
        .unwrap();
    let ext = MediaExt::parse("mp4").unwrap();
    let cas = cas_file_path(&media_dir, &sha, &ext);
    fs::create_dir_all(cas.parent().unwrap()).unwrap();

    let ok = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=10:duration=0.3",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&cas)
        .status()
        .is_ok_and(|s| s.success());
    if !ok {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let thumb = thumb_file_path(&thumb_dir, &sha);
    assert!(!thumb.exists());

    let decoded = load_or_generate_image(
        &media_dir,
        &thumb_dir,
        &sha,
        &ext,
        MediaKind::Video,
        ImageTier::Thumb,
    )
    .unwrap();
    assert_eq!((decoded.width, decoded.height), (160, 90));
    assert!(thumb.is_file());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sync_slot_deduplicates_pending_open_and_buffers_early_events() {
    let dir = env::temp_dir().join(format!("sdw-media-engine-sync-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    let media_dir = dir.join("cas");
    fs::create_dir_all(&media_dir).unwrap();

    let sha = MediaHash::parse("cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc")
        .unwrap();
    let ext = MediaExt::parse("mp4").unwrap();
    let target = VideoTarget {
        sha256: sha.clone(),
        ext: ext.clone(),
        looping: false,
        muted: true,
        auto_play: false,
    };

    let mut engine = MediaEngine::new();
    assert!(
        engine
            .sync_slot(
                MediaSlot::Preview,
                &media_dir,
                Some(target.clone()),
                |_, _, _| ()
            )
            .is_some()
    );
    assert!(engine.has_active_player());
    assert_eq!(engine.slot_sha256(MediaSlot::Preview), Some(&sha));

    let mut updated = target;
    updated.looping = true;
    updated.auto_play = true;
    assert!(
        engine
            .sync_slot(
                MediaSlot::Preview,
                &media_dir,
                Some(updated.clone()),
                |_, _, _| ()
            )
            .is_none()
    );
    engine.pause(MediaSlot::Preview);
    assert!(
        engine
            .sync_slot(MediaSlot::Preview, &media_dir, Some(updated), |_, _, _| ())
            .is_none()
    );
    assert!(!engine.pending_opens[&MediaSlot::Preview].target.auto_play);

    let generation = engine
        .pending_opens
        .get(&MediaSlot::Preview)
        .unwrap()
        .generation;
    engine.apply_event(MediaEvent::Status {
        slot: MediaSlot::Preview,
        generation,
        status: PlaybackStatus {
            state: PlaybackState::Playing,
            position_ms: 120,
            duration_ms: Some(1_000),
            muted: true,
            looping: true,
        },
    });
    assert!(
        engine
            .pending_opens
            .get(&MediaSlot::Preview)
            .unwrap()
            .buffered_status
            .is_some()
    );

    assert!(
        engine
            .finish_open(MediaSlot::Preview, generation, Err("missing file".into()))
            .is_some()
    );
    assert!(!engine.has_active_player());

    assert!(
        engine
            .sync_slot(
                MediaSlot::Preview,
                &media_dir,
                Some(VideoTarget {
                    sha256: sha.clone(),
                    ext,
                    looping: false,
                    muted: true,
                    auto_play: false,
                }),
                |_, _, _| (),
            )
            .is_none()
    );

    engine.clear_media_failures(&sha);
    assert!(Arc::strong_count(&engine.bus) >= 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cancelled_live_open_never_starts_playback() {
    let dir = env::temp_dir().join(format!("sdw-media-engine-cancel-{}", process::id()));
    let sha = MediaHash::parse("dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd")
        .unwrap();
    let ext = MediaExt::parse("mp4").unwrap();
    let clip = cas_file_path(&dir, &sha, &ext);
    fs::create_dir_all(clip.parent().unwrap()).unwrap();
    let ok = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "testsrc=size=160x90:rate=10:duration=1",
            "-c:v",
            "libx264",
            "-pix_fmt",
            "yuv420p",
        ])
        .arg(&clip)
        .status()
        .is_ok_and(|status| status.success());
    if !ok {
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    let mut engine = MediaEngine::new();
    let task = engine
        .sync_slot(
            MediaSlot::Live,
            &dir,
            Some(VideoTarget {
                sha256: sha,
                ext,
                looping: false,
                muted: false,
                auto_play: true,
            }),
            |_, _, _| (),
        )
        .unwrap();
    engine.sync_slot(MediaSlot::Live, &dir, None, |_, _, _| ());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
    let initial_state = loop {
        if let Some(state) = engine
            .bus
            .state
            .lock()
            .unwrap()
            .pending
            .iter()
            .find_map(|event| match event {
                MediaEvent::Status { status, .. } => Some(status.state),
                _ => None,
            })
        {
            break state;
        }
        assert!(std::time::Instant::now() < deadline, "player never opened");
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    assert_eq!(initial_state, PlaybackState::Paused);
    drop(task);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn accepted_live_open_respects_latest_autoplay() {
    let dir = env::temp_dir().join(format!("sdw-media-engine-autoplay-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let clip = dir.join("silence.wav");
    fs::write(
        &clip,
        include_bytes!("../../../media/tests/fixtures/silence.wav"),
    )
    .unwrap();

    let target = VideoTarget {
        sha256: MediaHash::parse(
            "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
        )
        .unwrap(),
        ext: MediaExt::parse("wav").unwrap(),
        looping: false,
        muted: true,
        auto_play: true,
    };
    for (pause_during_open, expected) in [
        (false, PlaybackState::Playing),
        (true, PlaybackState::Paused),
    ] {
        let mut engine = MediaEngine::new();
        let slot = MediaSlot::Live;
        let generation = 1;
        engine.pending_opens.insert(
            slot,
            PendingOpen {
                generation,
                target: target.clone(),
                synced_auto_play: target.auto_play,
                seek_ms: None,
                buffered_frame: None,
                buffered_status: None,
                buffered_error: None,
            },
        );
        if pause_during_open {
            engine.pause(slot);
        }
        let sink = SlotSink {
            slot,
            generation,
            bus: Arc::clone(&engine.bus),
        };
        let player = MediaPlayer::open(clip.clone(), false, true, false, sink).unwrap();
        let opened = OpenedPlayer::new(player, target.clone());
        assert!(engine.finish_open(slot, generation, Ok(opened)).is_none());

        engine.set_looping(slot, true);
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let events = std::mem::take(&mut engine.bus.state.lock().unwrap().pending);
            for event in events {
                if let MediaEvent::Error { message, .. } = &event {
                    panic!("player failed: {message}");
                }
                if let MediaEvent::Status { status, .. } = event
                    && status.looping
                {
                    assert_eq!(status.state, expected);
                    engine.apply_event(event);
                }
            }
            if engine
                .status(slot)
                .is_some_and(|status| status.state == expected && status.looping)
            {
                break;
            }
            assert!(
                Instant::now() < deadline,
                "player did not report its playback state"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn concurrent_delete_and_reimport_same_hash_never_leaves_row_without_cas_file() {
    use std::sync::{Barrier, Mutex};
    use std::thread;

    let dir = env::temp_dir().join(format!("sdw-media-engine-cas-race-{}", process::id()));
    let _ = fs::remove_dir_all(&dir);
    let media_dir = dir.join("cas");
    let thumb_dir = dir.join("thumbs");
    fs::create_dir_all(&media_dir).unwrap();
    fs::create_dir_all(&thumb_dir).unwrap();

    let src = dir.join("icon.png");
    fs::write(
        &src,
        include_bytes!("../../../../assets/logo/png/app-icon-32.png"),
    )
    .unwrap();

    let library = Arc::new(Mutex::new(sdw_library::Library::open_in_memory().unwrap()));
    let cas_locks = super::CasLocks::default();

    for round in 0..8 {
        let prepared =
            super::prepare_media_import(&src, &media_dir, &thumb_dir, &cas_locks).unwrap();
        let initial = {
            let lib = library.lock().unwrap();
            super::commit_media_import(&lib, &src, &media_dir, &thumb_dir, &prepared, &cas_locks)
                .unwrap()
        };

        let barrier = Arc::new(Barrier::new(2));
        let b_del = Arc::clone(&barrier);
        let lib_del = Arc::clone(&library);
        let locks_del = cas_locks.clone();
        let md_del = media_dir.clone();
        let td_del = thumb_dir.clone();
        let del_handle = thread::spawn(move || {
            b_del.wait();
            let lib = lib_del.lock().unwrap();
            super::delete_media_with_files(&lib, initial.id, &md_del, &td_del, &locks_del).unwrap();
        });

        barrier.wait();
        let reimported =
            super::prepare_media_import(&src, &media_dir, &thumb_dir, &cas_locks).unwrap();
        del_handle.join().unwrap();

        let summary = {
            let lib = library.lock().unwrap();
            super::commit_media_import(&lib, &src, &media_dir, &thumb_dir, &reimported, &cas_locks)
                .unwrap()
        };

        assert!(
            cas_file_path(&media_dir, &summary.sha256, &summary.ext).is_file(),
            "CAS file missing after round {round}"
        );
        assert!(
            thumb_file_path(&thumb_dir, &summary.sha256).is_file(),
            "thumbnail missing after round {round}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

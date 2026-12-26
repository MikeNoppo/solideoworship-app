mod bus;
mod storage;
#[cfg(test)]
mod tests;

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use iced::futures::channel::mpsc;
use iced::futures::{SinkExt, StreamExt};
use iced::widget::image::Handle;
use iced::{Subscription, Task};
use sdw_core::slide::Slide;
use sdw_core::{BackgroundMedia, MediaExt, MediaHash, MediaKind};
use sdw_library::{MediaSummary, cas_file_path, thumb_file_path};
use sdw_media::{
    ByteLruCache, CachedBytes, ImageCacheKey, ImageTier, MediaPlayer, PlaybackStatus,
    SeekDebouncer, VideoFrame,
};

use self::bus::{BusHandle, MediaEventBus, SlotSink};
use self::storage::load_or_generate_image;
pub use self::storage::{
    CasLocks, commit_media_import, delete_media_with_files, media_ref, prepare_media_import,
    resolve_slide_media_config,
};
use crate::message::Message;
use crate::render::slide::{ImageBackdrop, MediaBackdrop, VideoBackdrop};
use crate::work::Outcome;

const IMAGE_CACHE_MAX_BYTES: usize = 128 * 1024 * 1024;
const SEEK_DEBOUNCE: Duration = Duration::from_millis(80);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MediaSlot {
    Preview = 1,
    Live = 2,
}

impl MediaSlot {
    pub const fn stream_id(self) -> u64 {
        self as u64
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ViewportSlot {
    Preview = 1,
    LivePanel = 2,
    OutputWindow = 3,
}

impl ViewportSlot {
    pub const fn instance_id(self) -> u64 {
        self as u64
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VideoTarget {
    pub sha256: MediaHash,
    pub ext: MediaExt,
    pub looping: bool,
    pub muted: bool,
    pub auto_play: bool,
}

#[derive(Debug, Clone)]
pub enum MediaEvent {
    Frame {
        slot: MediaSlot,
        generation: u64,
        frame: Arc<VideoFrame>,
    },
    Status {
        slot: MediaSlot,
        generation: u64,
        status: PlaybackStatus,
    },
    Error {
        slot: MediaSlot,
        generation: u64,
        message: Box<str>,
    },
}

#[derive(Clone)]
struct CachedHandle {
    handle: Handle,
    bytes: usize,
}

impl CachedBytes for CachedHandle {
    fn byte_len(&self) -> usize {
        self.bytes
    }
}

#[derive(Debug, Clone)]
pub struct OpenedPlayer {
    player: Arc<Mutex<Option<MediaPlayer>>>,
    opened_target: VideoTarget,
}

impl OpenedPlayer {
    fn new(player: MediaPlayer, opened_target: VideoTarget) -> Self {
        Self {
            player: Arc::new(Mutex::new(Some(player))),
            opened_target,
        }
    }

    fn take(&self) -> Option<MediaPlayer> {
        self.player.lock().ok().and_then(|mut slot| slot.take())
    }
}

struct PendingOpen {
    generation: u64,
    target: VideoTarget,
    synced_auto_play: bool,
    seek_ms: Option<u64>,
    buffered_frame: Option<Arc<VideoFrame>>,
    buffered_status: Option<PlaybackStatus>,
    buffered_error: Option<Box<str>>,
}

struct SlotPlayer {
    target: VideoTarget,
    synced_looping: bool,
    synced_muted: bool,
    generation: u64,
    player: MediaPlayer,
    frame: Option<Arc<VideoFrame>>,
    status: PlaybackStatus,
    error: Option<Box<str>>,
    seek_debouncer: SeekDebouncer,
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub key: ImageCacheKey,
    pub handle: Handle,
    pub bytes: usize,
}

pub struct MediaEngine {
    images: ByteLruCache<ImageCacheKey, CachedHandle>,
    in_flight: HashSet<ImageCacheKey>,
    failed_images: HashSet<ImageCacheKey>,
    slots: HashMap<MediaSlot, SlotPlayer>,
    pending_opens: HashMap<MediaSlot, PendingOpen>,
    failed_videos: HashSet<(MediaHash, MediaExt)>,
    next_generation: u64,
    bus: Arc<MediaEventBus>,
    cas_locks: CasLocks,
}

impl Default for MediaEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaEngine {
    pub fn new() -> Self {
        Self {
            images: ByteLruCache::new(IMAGE_CACHE_MAX_BYTES),
            in_flight: HashSet::new(),
            failed_images: HashSet::new(),
            slots: HashMap::new(),
            pending_opens: HashMap::new(),
            failed_videos: HashSet::new(),
            next_generation: 1,
            bus: MediaEventBus::new(1),
            cas_locks: CasLocks::default(),
        }
    }

    pub fn cas_locks(&self) -> CasLocks {
        self.cas_locks.clone()
    }

    pub fn image_handle(&self, key: &ImageCacheKey) -> Option<&Handle> {
        self.images.peek(key).map(|entry| &entry.handle)
    }

    pub fn store_decoded_image(&mut self, decoded: DecodedImage) {
        self.in_flight.remove(&decoded.key);
        self.failed_images.remove(&decoded.key);
        self.images.insert(
            decoded.key,
            CachedHandle {
                handle: decoded.handle,
                bytes: decoded.bytes,
            },
        );
    }

    pub fn mark_image_failed(&mut self, key: ImageCacheKey) {
        self.in_flight.remove(&key);
        self.failed_images.insert(key);
    }

    pub fn clear_media_failures(&mut self, sha256: &MediaHash) {
        self.failed_images.remove(&ImageCacheKey {
            sha256: sha256.clone(),
            tier: ImageTier::Thumb,
        });
        self.failed_images.remove(&ImageCacheKey {
            sha256: sha256.clone(),
            tier: ImageTier::Stage,
        });
        self.failed_videos.retain(|(hash, _)| hash != sha256);
    }

    pub fn clear_all_failures(&mut self) {
        self.failed_images.clear();
        self.failed_videos.clear();
    }

    pub fn evict_media(&mut self, sha256: &MediaHash) {
        self.clear_media_failures(sha256);
        self.images.remove(&ImageCacheKey {
            sha256: sha256.clone(),
            tier: ImageTier::Thumb,
        });
        self.images.remove(&ImageCacheKey {
            sha256: sha256.clone(),
            tier: ImageTier::Stage,
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub fn request_image<M: Send + 'static>(
        &mut self,
        media_dir: &Path,
        thumb_dir: &Path,
        sha256: MediaHash,
        ext: MediaExt,
        kind: MediaKind,
        tier: ImageTier,
        on_done: impl FnMut(Result<DecodedImage, Box<str>>) -> M + Send + 'static,
    ) -> Option<Task<M>> {
        if kind == MediaKind::Audio || (tier == ImageTier::Stage && kind != MediaKind::Image) {
            return None;
        }

        let key = ImageCacheKey {
            sha256: sha256.clone(),
            tier,
        };
        if self.images.get(&key).is_some()
            || self.failed_images.contains(&key)
            || !self.in_flight.insert(key.clone())
        {
            return None;
        }

        let media_dir = media_dir.to_path_buf();
        let thumb_dir = thumb_dir.to_path_buf();
        let cas_locks = self.cas_locks.clone();
        let task = crate::work::background(move || {
            let decoded = cas_locks.with_lock(&sha256, || {
                load_or_generate_image(&media_dir, &thumb_dir, &sha256, &ext, kind, tier)
            })?;
            let bytes = decoded.byte_len();
            let raw = iced::advanced::graphics::core::Bytes::from_owner(decoded.pixels);
            let handle = Handle::from_rgba(decoded.width, decoded.height, raw);
            Ok(DecodedImage { key, handle, bytes })
        })
        .map(on_done);

        Some(task)
    }

    fn retire_slot(&mut self, slot: MediaSlot) {
        if let Some(old) = self.slots.remove(&slot) {
            retire_player(old.player);
        }
    }

    pub fn sync_slot<M: Send + 'static>(
        &mut self,
        slot: MediaSlot,
        media_dir: &Path,
        target: Option<VideoTarget>,
        on_opened: impl FnOnce(MediaSlot, u64, Outcome<OpenedPlayer>) -> M + Send + 'static,
    ) -> Option<Task<M>> {
        let Some(target) = target else {
            self.pending_opens.remove(&slot);
            self.retire_slot(slot);
            return None;
        };

        if let Some(existing) = self.slots.get_mut(&slot)
            && existing.target.sha256 == target.sha256
            && existing.target.ext == target.ext
        {
            self.pending_opens.remove(&slot);
            if existing.synced_looping != target.looping {
                existing.player.set_looping(target.looping);
                existing.synced_looping = target.looping;
                existing.target.looping = target.looping;
                existing.status.looping = target.looping;
            }
            if existing.synced_muted != target.muted {
                existing.player.set_muted(target.muted);
                existing.synced_muted = target.muted;
                existing.target.muted = target.muted;
                existing.status.muted = target.muted;
            }
            return None;
        }

        if let Some(pending) = self.pending_opens.get_mut(&slot)
            && pending.target.sha256 == target.sha256
            && pending.target.ext == target.ext
        {
            pending.target.looping = target.looping;
            pending.target.muted = target.muted;
            if pending.synced_auto_play != target.auto_play {
                pending.synced_auto_play = target.auto_play;
                pending.target.auto_play = target.auto_play;
            }
            return None;
        }

        if self
            .failed_videos
            .contains(&(target.sha256.clone(), target.ext.clone()))
        {
            self.pending_opens.remove(&slot);
            self.retire_slot(slot);
            return None;
        }

        self.retire_slot(slot);
        let generation = self.next_generation;
        self.next_generation = self.next_generation.wrapping_add(1);
        self.pending_opens.insert(
            slot,
            PendingOpen {
                generation,
                synced_auto_play: target.auto_play,
                target: target.clone(),
                seek_ms: None,
                buffered_frame: None,
                buffered_status: None,
                buffered_error: None,
            },
        );

        let path = cas_file_path(media_dir, &target.sha256, &target.ext);
        let sink = SlotSink {
            slot,
            generation,
            bus: Arc::clone(&self.bus),
        };
        let mut on_opened = Some(on_opened);
        let task = crate::work::background(move || {
            let player = MediaPlayer::open(path, target.looping, target.muted, false, sink)
                .map_err(|err| err.to_string().into_boxed_str())?;
            Ok(OpenedPlayer::new(player, target))
        })
        .map(move |res| {
            let callback = on_opened
                .take()
                .expect("MediaPlayerOpened mapper called more than once");
            callback(slot, generation, res)
        });

        Some(task)
    }

    pub fn finish_open(
        &mut self,
        slot: MediaSlot,
        generation: u64,
        result: Outcome<OpenedPlayer>,
    ) -> Option<Box<str>> {
        if self.pending_opens.get(&slot).map(|p| p.generation) != Some(generation) {
            if let Ok(opened) = result
                && let Some(player) = opened.take()
            {
                retire_player(player);
            }
            return None;
        }

        let pending = self.pending_opens.remove(&slot)?;
        match result {
            Ok(opened) => {
                let player = opened.take()?;
                if pending.target.looping != opened.opened_target.looping {
                    player.set_looping(pending.target.looping);
                }
                if pending.target.muted != opened.opened_target.muted {
                    player.set_muted(pending.target.muted);
                }
                if let Some(ms) = pending.seek_ms {
                    player.seek(ms);
                }
                self.retire_slot(slot);
                let auto_play = pending.target.auto_play;
                let duration_ms = player.probe().duration_ms;
                let status = pending.buffered_status.unwrap_or(PlaybackStatus {
                    duration_ms,
                    muted: pending.target.muted,
                    looping: pending.target.looping,
                    ..PlaybackStatus::default()
                });
                self.slots.insert(
                    slot,
                    SlotPlayer {
                        synced_looping: pending.target.looping,
                        synced_muted: pending.target.muted,
                        target: pending.target,
                        generation,
                        player,
                        frame: pending.buffered_frame,
                        status,
                        error: pending.buffered_error,
                        seek_debouncer: SeekDebouncer::new(SEEK_DEBOUNCE),
                    },
                );
                if auto_play {
                    self.play(slot);
                }
                None
            }
            Err(err) => {
                self.failed_videos
                    .insert((pending.target.sha256, pending.target.ext));
                Some(err)
            }
        }
    }

    pub fn play(&mut self, slot: MediaSlot) {
        if let Some(player) = self.slots.get(&slot) {
            player.player.play();
        } else if let Some(pending) = self.pending_opens.get_mut(&slot) {
            pending.target.auto_play = true;
        }
    }

    pub fn pause(&mut self, slot: MediaSlot) {
        if let Some(player) = self.slots.get(&slot) {
            player.player.pause();
        } else if let Some(pending) = self.pending_opens.get_mut(&slot) {
            pending.target.auto_play = false;
        }
    }

    pub fn stop(&mut self, slot: MediaSlot) {
        if let Some(player) = self.slots.get(&slot) {
            player.player.stop();
        } else if let Some(pending) = self.pending_opens.get_mut(&slot) {
            pending.target.auto_play = false;
            pending.seek_ms = Some(0);
        }
    }

    pub fn seek(&mut self, slot: MediaSlot, target_ms: u64) {
        let Some(entry) = self.slots.get_mut(&slot) else {
            return;
        };
        let clamped = entry
            .status
            .duration_ms
            .map_or(target_ms, |dur| target_ms.min(dur));
        entry.status.position_ms = clamped;
        if let Some(ms) = entry.seek_debouncer.request(clamped, Instant::now()) {
            entry.player.seek(ms);
        }
    }

    pub fn commit_seek(&mut self, slot: MediaSlot) {
        let Some(entry) = self.slots.get_mut(&slot) else {
            return;
        };
        if let Some(ms) = entry.seek_debouncer.flush(Instant::now()) {
            entry.status.position_ms = ms;
            entry.player.seek(ms);
        }
    }

    pub fn seek_immediate(&mut self, slot: MediaSlot, target_ms: u64) {
        if let Some(entry) = self.slots.get(&slot) {
            entry.player.seek(target_ms);
        } else if let Some(pending) = self.pending_opens.get_mut(&slot) {
            pending.seek_ms = Some(target_ms);
        }
    }

    pub fn set_muted(&mut self, slot: MediaSlot, muted: bool) {
        if let Some(entry) = self.slots.get_mut(&slot) {
            entry.target.muted = muted;
            entry.status.muted = muted;
            entry.player.set_muted(muted);
        } else if let Some(pending) = self.pending_opens.get_mut(&slot) {
            pending.target.muted = muted;
        }
    }

    pub fn set_looping(&mut self, slot: MediaSlot, looping: bool) {
        if let Some(entry) = self.slots.get_mut(&slot) {
            entry.target.looping = looping;
            entry.status.looping = looping;
            entry.player.set_looping(looping);
        } else if let Some(pending) = self.pending_opens.get_mut(&slot) {
            pending.target.looping = looping;
        }
    }

    pub fn frame(&self, slot: MediaSlot) -> Option<&Arc<VideoFrame>> {
        self.slots.get(&slot).and_then(|entry| entry.frame.as_ref())
    }

    pub fn status(&self, slot: MediaSlot) -> Option<PlaybackStatus> {
        self.slots.get(&slot).map(|entry| entry.status)
    }

    pub fn slot_sha256(&self, slot: MediaSlot) -> Option<&MediaHash> {
        self.slots
            .get(&slot)
            .map(|entry| &entry.target.sha256)
            .or_else(|| self.pending_opens.get(&slot).map(|p| &p.target.sha256))
    }

    pub fn has_active_player(&self) -> bool {
        !self.slots.is_empty() || !self.pending_opens.is_empty()
    }

    pub fn apply_event(&mut self, event: MediaEvent) {
        match event {
            MediaEvent::Frame {
                slot,
                generation,
                frame,
            } => {
                if let Some(entry) = self.slots.get_mut(&slot)
                    && entry.generation == generation
                {
                    entry.frame = Some(frame);
                } else if let Some(pending) = self.pending_opens.get_mut(&slot)
                    && pending.generation == generation
                {
                    pending.buffered_frame = Some(frame);
                }
            }
            MediaEvent::Status {
                slot,
                generation,
                status,
            } => {
                if let Some(entry) = self.slots.get_mut(&slot)
                    && entry.generation == generation
                {
                    entry.status = status;
                } else if let Some(pending) = self.pending_opens.get_mut(&slot)
                    && pending.generation == generation
                {
                    pending.buffered_status = Some(status);
                }
            }
            MediaEvent::Error {
                slot,
                generation,
                message,
            } => {
                if let Some(entry) = self.slots.get_mut(&slot)
                    && entry.generation == generation
                {
                    entry.error = Some(message);
                } else if let Some(pending) = self.pending_opens.get_mut(&slot)
                    && pending.generation == generation
                {
                    pending.buffered_error = Some(message);
                }
            }
        }
    }

    pub fn subscription(&self) -> Subscription<MediaEvent> {
        if !self.has_active_player() {
            return Subscription::none();
        }
        let handle = BusHandle(self.bus.id, Arc::clone(&self.bus));
        Subscription::run_with(handle, |BusHandle(_, bus)| {
            let bus = Arc::clone(bus);
            iced::stream::channel(32, async move |mut output| {
                let (tx, mut rx) = mpsc::channel(32);
                for pending in bus.attach(tx) {
                    let _ = output.send(pending).await;
                }
                while let Some(event) = rx.next().await {
                    let _ = output.send(event).await;
                }
            })
        })
    }

    pub fn stage_backdrop<'a>(
        &'a self,
        slide: Option<&'a Slide>,
        background: Option<&'a BackgroundMedia>,
        slot: MediaSlot,
        viewport: ViewportSlot,
    ) -> MediaBackdrop<'a> {
        let Some((media, fit, _, _)) = resolve_slide_media_config(slide, background) else {
            return MediaBackdrop {
                image: None,
                video: None,
                element_images: Some((self, ImageTier::Stage)),
            };
        };
        match media.kind {
            MediaKind::Video => {
                if let Some(frame) = self.frame(slot) {
                    return MediaBackdrop {
                        image: None,
                        video: Some(VideoBackdrop {
                            stream_id: slot.stream_id(),
                            instance_id: viewport.instance_id(),
                            frame,
                            fit,
                        }),
                        element_images: Some((self, ImageTier::Stage)),
                    };
                }
                let thumb_key = ImageCacheKey {
                    sha256: media.sha256.clone(),
                    tier: ImageTier::Thumb,
                };
                MediaBackdrop {
                    image: self
                        .image_handle(&thumb_key)
                        .map(|handle| ImageBackdrop { handle, fit }),
                    video: None,
                    element_images: Some((self, ImageTier::Stage)),
                }
            }
            MediaKind::Image => {
                let stage_key = ImageCacheKey {
                    sha256: media.sha256.clone(),
                    tier: ImageTier::Stage,
                };
                let thumb_key = ImageCacheKey {
                    sha256: media.sha256.clone(),
                    tier: ImageTier::Thumb,
                };
                let handle = self
                    .image_handle(&stage_key)
                    .or_else(|| self.image_handle(&thumb_key));
                MediaBackdrop {
                    image: handle.map(|handle| ImageBackdrop { handle, fit }),
                    video: None,
                    element_images: Some((self, ImageTier::Stage)),
                }
            }
            MediaKind::Audio => MediaBackdrop::default(),
        }
    }

    pub fn thumbnail_backdrop<'a>(
        &'a self,
        slide: &'a Slide,
        background: Option<&'a BackgroundMedia>,
    ) -> MediaBackdrop<'a> {
        let Some((media, fit, _, _)) = resolve_slide_media_config(Some(slide), background) else {
            return MediaBackdrop {
                image: None,
                video: None,
                element_images: Some((self, ImageTier::Thumb)),
            };
        };
        if media.kind == MediaKind::Audio {
            return MediaBackdrop {
                image: None,
                video: None,
                element_images: Some((self, ImageTier::Thumb)),
            };
        }
        let key = ImageCacheKey {
            sha256: media.sha256.clone(),
            tier: ImageTier::Thumb,
        };
        MediaBackdrop {
            image: self
                .image_handle(&key)
                .map(|handle| ImageBackdrop { handle, fit }),
            video: None,
            element_images: Some((self, ImageTier::Thumb)),
        }
    }

    pub fn request_thumbnails(
        &mut self,
        items: &[MediaSummary],
        media_dir: &Path,
        thumb_dir: &Path,
    ) -> Task<Message> {
        let mut tasks = Vec::new();
        for item in items {
            if !matches!(item.kind, MediaKind::Image | MediaKind::Video) {
                continue;
            }
            let has_thumb = thumb_file_path(thumb_dir, &item.sha256).is_file();
            let has_cas = has_thumb || cas_file_path(media_dir, &item.sha256, &item.ext).is_file();
            if !has_cas {
                continue;
            }
            let key = ImageCacheKey {
                sha256: item.sha256.clone(),
                tier: ImageTier::Thumb,
            };
            if let Some(task) = self.request_image(
                media_dir,
                thumb_dir,
                item.sha256.clone(),
                item.ext.clone(),
                item.kind,
                ImageTier::Thumb,
                move |result| Message::MediaImageDecoded(key.clone(), result),
            ) {
                tasks.push(task);
            }
        }
        Task::batch(tasks)
    }

    pub fn request_element_images(
        &mut self,
        slide: &Slide,
        tier: ImageTier,
        media_dir: &Path,
        thumb_dir: &Path,
        tasks: &mut Vec<Task<Message>>,
    ) {
        let Some(elements) = slide.elements.as_deref() else {
            return;
        };
        for element in elements {
            if let sdw_core::SlideElement::Image { media, .. } = element {
                let has_thumb =
                    tier == ImageTier::Thumb && thumb_file_path(thumb_dir, &media.sha256).is_file();
                let has_cas =
                    has_thumb || cas_file_path(media_dir, &media.sha256, &media.ext).is_file();
                if !has_cas {
                    continue;
                }
                let key = ImageCacheKey {
                    sha256: media.sha256.clone(),
                    tier,
                };
                if let Some(task) = self.request_image(
                    media_dir,
                    thumb_dir,
                    media.sha256.clone(),
                    media.ext.clone(),
                    media.kind,
                    tier,
                    move |result| Message::MediaImageDecoded(key.clone(), result),
                ) {
                    tasks.push(task);
                }
            }
        }
    }
}

impl crate::render::slide::ElementImageLookup for MediaEngine {
    fn image_for(&self, sha256: &sdw_core::MediaHash, tier: ImageTier) -> Option<&Handle> {
        let key = ImageCacheKey {
            sha256: sha256.clone(),
            tier,
        };
        self.image_handle(&key).or_else(|| {
            if tier == ImageTier::Stage {
                self.image_handle(&ImageCacheKey {
                    sha256: sha256.clone(),
                    tier: ImageTier::Thumb,
                })
            } else {
                None
            }
        })
    }
}

pub struct SlotMediaPlan {
    sha256: MediaHash,
    ext: MediaExt,
    kind: MediaKind,
    looping: bool,
    muted: bool,
    is_standalone: bool,
}

#[derive(Clone, Copy)]
pub struct SlotSyncPolicy {
    pub auto_play_visible: bool,
    pub force_muted: bool,
    pub require_standalone_for_video: bool,
}

pub fn plan_slot_media(
    slide: Option<&Slide>,
    background: Option<&BackgroundMedia>,
) -> Option<SlotMediaPlan> {
    let is_standalone = slide.and_then(|s| s.media.as_ref()).is_some();
    let (media, _fit, looping, muted) = resolve_slide_media_config(slide, background)?;
    Some(SlotMediaPlan {
        sha256: media.sha256.clone(),
        ext: media.ext.clone(),
        kind: media.kind,
        looping,
        muted,
        is_standalone,
    })
}

pub fn prepare_slot_sync(
    media_engine: &mut MediaEngine,
    slot: MediaSlot,
    plan: Option<SlotMediaPlan>,
    media_dir: &Path,
    thumb_dir: &Path,
    policy: SlotSyncPolicy,
    tasks: &mut Vec<Task<Message>>,
) -> bool {
    let Some(plan) = plan else {
        if let Some(task) =
            media_engine.sync_slot(slot, media_dir, None, Message::MediaPlayerOpened)
        {
            tasks.push(task);
        }
        return false;
    };

    let has_cas = cas_file_path(media_dir, &plan.sha256, &plan.ext).is_file();
    let missing = (plan.is_standalone || !policy.require_standalone_for_video) && !has_cas;
    if plan.is_standalone && !has_cas {
        if let Some(task) =
            media_engine.sync_slot(slot, media_dir, None, Message::MediaPlayerOpened)
        {
            tasks.push(task);
        }
        return true;
    }

    let request_stage = plan.kind == MediaKind::Image
        && (plan.is_standalone || !policy.require_standalone_for_video);
    let tiers: &[ImageTier] = if request_stage {
        &[ImageTier::Stage, ImageTier::Thumb]
    } else if matches!(plan.kind, MediaKind::Image | MediaKind::Video) {
        &[ImageTier::Thumb]
    } else {
        &[]
    };
    for &tier in tiers {
        let has_source = has_cas
            || (tier == ImageTier::Thumb && thumb_file_path(thumb_dir, &plan.sha256).is_file());
        if has_source {
            let key = ImageCacheKey {
                sha256: plan.sha256.clone(),
                tier,
            };
            if let Some(task) = media_engine.request_image(
                media_dir,
                thumb_dir,
                plan.sha256.clone(),
                plan.ext.clone(),
                plan.kind,
                tier,
                move |result| Message::MediaImageDecoded(key.clone(), result),
            ) {
                tasks.push(task);
            }
        }
    }

    let video_allowed = !policy.require_standalone_for_video || plan.is_standalone;
    let target =
        if video_allowed && matches!(plan.kind, MediaKind::Video | MediaKind::Audio) && has_cas {
            Some(VideoTarget {
                sha256: plan.sha256,
                ext: plan.ext,
                looping: plan.looping,
                muted: policy.force_muted || plan.muted,
                auto_play: policy.auto_play_visible
                    && (plan.kind == MediaKind::Video || !policy.force_muted),
            })
        } else {
            None
        };

    if let Some(task) = media_engine.sync_slot(slot, media_dir, target, Message::MediaPlayerOpened)
    {
        tasks.push(task);
    }
    missing
}

fn retire_player(player: MediaPlayer) {
    player.silence_for_close();
    let _ = std::thread::Builder::new()
        .name("sdw-media-close".to_owned())
        .spawn(move || drop(player));
}

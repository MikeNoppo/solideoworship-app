use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use iced::Task;
use sdw_core::slide::{ContentKind, Slide};
use sdw_core::{BackgroundMedia, OutputState, Presentation, ScheduleItem};
use sdw_library::{MediaId, MediaSummary};
use sdw_media::PlaybackState;

use crate::i18n::{fill, t};
use crate::media_engine::{self, MediaSlot, ViewportSlot};
use crate::message::{MediaDrop, Message};
use crate::render::slide::MediaBackdrop;
use crate::work::{self, Outcome};
use crate::{App, DOUBLE_CLICK, SONG_LIMIT, Toast, paths};

impl App {
    pub(crate) fn handle_media_import_picked(&mut self, path: Option<PathBuf>) -> Task<Message> {
        let Some(path) = path else {
            return Task::none();
        };
        self.media_imports_in_flight += 1;
        let media_dir = paths::media_dir();
        let thumb_dir = paths::thumb_cache_dir();
        let store = self.store.clone();
        let cas_locks = self.media.cas_locks();
        let src_path = path.clone();
        let commit_media_dir = media_dir.clone();
        let commit_thumb_dir = thumb_dir.clone();
        let commit_locks = cas_locks.clone();
        work::background(move || {
            media_engine::prepare_media_import(&path, &media_dir, &thumb_dir, &cas_locks)
        })
        .then(move |prepared| match prepared {
            Ok(new_media) => {
                let src_path = src_path.clone();
                let media_dir = commit_media_dir.clone();
                let thumb_dir = commit_thumb_dir.clone();
                let cas_locks = commit_locks.clone();
                store.run(
                    move |library| {
                        media_engine::commit_media_import(
                            library, &src_path, &media_dir, &thumb_dir, &new_media, &cas_locks,
                        )
                    },
                    Message::MediaImported,
                )
            }
            Err(error) => Task::done(Message::MediaImported(Err(error))),
        })
    }

    pub(crate) fn handle_media_imported(&mut self, result: Outcome<MediaSummary>) -> Task<Message> {
        self.media_imports_in_flight = self.media_imports_in_flight.saturating_sub(1);
        match result {
            Ok(summary) => {
                self.media.clear_media_failures(&summary.sha256);
                let text = fill(t().library.media_imported, &[("title", &summary.title)]);
                self.show_toast(Toast::Done(text.into_boxed_str()));
                self.load_media()
            }
            Err(error) => {
                self.library_error = Some(error);
                Task::none()
            }
        }
    }

    pub(crate) fn handle_media_previewed(&mut self, id: MediaId) -> Task<Message> {
        let is_double = self
            .media_click
            .is_some_and(|(last, when)| last == id && when.elapsed() <= DOUBLE_CLICK);
        if is_double {
            self.media_click = None;
            return self.handle(Message::MediaPicked(id));
        }
        self.media_click = Some((id, Instant::now()));
        self.preview_ticket += 1;
        if let Some(summary) = self.media_results.iter().find(|item| item.id == id) {
            self.schedule.preview_item(
                ScheduleItem::Media(media_engine::media_ref(summary)),
                None,
                &self.settings.styles,
            );
        }
        Task::none()
    }

    pub(crate) fn handle_media_picked(&mut self, id: MediaId) {
        self.preview_ticket += 1;
        if let Some(summary) = self.media_results.iter().find(|item| item.id == id) {
            self.schedule.push(
                ScheduleItem::Media(media_engine::media_ref(summary)),
                None,
                &self.settings.styles,
            );
        }
    }

    pub(crate) fn handle_media_delete_requested(&self, id: MediaId) -> Task<Message> {
        let media_dir = paths::media_dir();
        let thumb_dir = paths::thumb_cache_dir();
        let cas_locks = self.media.cas_locks();
        self.store.run(
            move |library| {
                media_engine::delete_media_with_files(
                    library, id, &media_dir, &thumb_dir, &cas_locks,
                )
            },
            Message::MediaDeleted,
        )
    }

    pub(crate) fn handle_media_deleted(
        &mut self,
        result: Outcome<Option<MediaSummary>>,
    ) -> Task<Message> {
        match result {
            Ok(Some(summary)) => {
                self.media.evict_media(&summary.sha256);
                let text = fill(t().library.media_deleted, &[("title", &summary.title)]);
                self.show_toast(Toast::Done(text.into_boxed_str()));
                self.schedule
                    .clear_backgrounds_of(&summary.sha256, &self.settings.styles);
                let clear_bg_task = self.clear_deleted_backgrounds(&summary.sha256);
                Task::batch([clear_bg_task, self.load_media()])
            }
            Ok(None) => Task::none(),
            Err(error) => {
                self.library_error = Some(error);
                Task::none()
            }
        }
    }

    pub(crate) fn handle_media_set_background(
        &self,
        kind: ContentKind,
        id: MediaId,
    ) -> Task<Message> {
        let Some(summary) = self.media_results.iter().find(|item| item.id == id) else {
            return Task::none();
        };
        let Some(bg) = BackgroundMedia::for_media(media_engine::media_ref(summary)) else {
            return Task::none();
        };
        self.set_theme_background(kind, Some(bg))
    }

    pub(crate) fn toggle_media_play(&mut self, slot: MediaSlot) {
        if self
            .media
            .status(slot)
            .is_some_and(|status| status.state == PlaybackState::Playing)
        {
            self.media.pause(slot);
        } else {
            self.media.play(slot);
        }
    }

    pub(crate) fn toggle_media_mute(&mut self, slot: MediaSlot) {
        if let Some(status) = self.media.status(slot) {
            self.media.set_muted(slot, !status.muted);
        }
    }

    pub(crate) fn toggle_media_loop(&mut self, slot: MediaSlot) {
        if let Some(status) = self.media.status(slot) {
            self.media.set_looping(slot, !status.looping);
        }
    }

    pub(crate) fn live_backdrop(&self, viewport: ViewportSlot) -> MediaBackdrop<'_> {
        let frame = self.live_frame();
        if !frame.background_media_visible {
            return MediaBackdrop::default();
        }
        self.media.stage_backdrop(
            frame.slide,
            frame.theme.background_media.as_ref(),
            MediaSlot::Live,
            viewport,
        )
    }

    pub(crate) fn preview_stage_backdrop<'a>(
        &'a self,
        slide: &'a Slide,
        background: Option<&'a BackgroundMedia>,
    ) -> MediaBackdrop<'a> {
        self.media.stage_backdrop(
            Some(slide),
            background,
            MediaSlot::Preview,
            ViewportSlot::Preview,
        )
    }

    pub(crate) fn thumbnail_backdrop<'a>(
        &'a self,
        slide: &'a Slide,
        background: Option<&'a BackgroundMedia>,
    ) -> MediaBackdrop<'a> {
        self.media.thumbnail_backdrop(slide, background)
    }

    pub(crate) fn load_media(&self) -> Task<Message> {
        if !self.library_ready || self.library_unavailable.is_some() {
            return Task::none();
        }
        let filter = self.media_filter;
        let query = self.media_search.clone();
        self.store.run(
            move |library| library.list_media(filter, &query, SONG_LIMIT),
            Message::MediaLoaded,
        )
    }

    pub(crate) fn request_media_thumbnails(&mut self) -> Task<Message> {
        let media_dir = paths::media_dir();
        let thumb_dir = paths::thumb_cache_dir();
        self.media
            .request_thumbnails(&self.media_results, &media_dir, &thumb_dir)
    }

    pub(crate) fn sync_media(&mut self) -> Task<Message> {
        let media_dir = paths::media_dir();
        let thumb_dir = paths::thumb_cache_dir();
        let mut tasks = Vec::new();

        let preview_plan = self.schedule.preview().and_then(|preview| {
            let slide = Some(preview.current());
            let theme = self.settings.styles.theme(preview.deck().kind);
            media_engine::plan_slot_media(slide, preview.deck().background_or(theme))
        });
        let preview_missing = media_engine::prepare_slot_sync(
            &mut self.media,
            MediaSlot::Preview,
            preview_plan,
            &media_dir,
            &thumb_dir,
            media_engine::SlotSyncPolicy {
                auto_play_visible: true,
                force_muted: true,
                require_standalone_for_video: true,
            },
            &mut tasks,
        );
        self.preview_media_missing = preview_missing;
        if let Some(preview) = self.schedule.preview() {
            for slide in preview.slides() {
                self.media.request_element_images(
                    slide,
                    sdw_media::ImageTier::Thumb,
                    &media_dir,
                    &thumb_dir,
                    &mut tasks,
                );
            }
        }

        let live_visible = self.output.is_some()
            && matches!(self.output_state, OutputState::Show | OutputState::Clear);
        let live_plan = if self.live.is_none() && self.output.is_none() {
            None
        } else {
            let slide = self.live.as_ref().map(Presentation::current);
            let theme = self.scene_theme();
            media_engine::plan_slot_media(slide, theme.background_media.as_ref())
        };
        let live_missing = media_engine::prepare_slot_sync(
            &mut self.media,
            MediaSlot::Live,
            live_plan,
            &media_dir,
            &thumb_dir,
            media_engine::SlotSyncPolicy {
                auto_play_visible: live_visible,
                force_muted: false,
                require_standalone_for_video: false,
            },
            &mut tasks,
        );
        let was_live_missing = self.live_media_missing;
        self.live_media_missing = live_missing;
        if live_missing && !was_live_missing {
            self.flash(t().slides.media_missing.to_owned());
        }
        if let Some(live) = self.live.as_ref() {
            self.media.request_element_images(
                live.current(),
                sdw_media::ImageTier::Stage,
                &media_dir,
                &thumb_dir,
                &mut tasks,
            );
        }

        Task::batch(tasks)
    }

    pub(crate) fn apply_media_drop(&mut self, id: MediaId, drop: MediaDrop) {
        let Some(media) = self
            .media_results
            .iter()
            .find(|item| item.id == id)
            .map(media_engine::media_ref)
        else {
            return;
        };
        self.preview_ticket += 1;

        match drop {
            MediaDrop::Insert(index) => {
                self.schedule.insert(
                    index,
                    ScheduleItem::Media(media),
                    None,
                    &self.settings.styles,
                );
            }
            MediaDrop::Background(index) => {
                if !self.schedule.takes_background(index, media.kind) {
                    return;
                }
                let title = Arc::clone(&media.title);
                let background = BackgroundMedia::for_media(media);
                let _ = self
                    .schedule
                    .set_background(index, background, &self.settings.styles);
                self.schedule.select(index);
                let item = &self.schedule.entries()[index].deck().title;
                let text = fill(
                    t().schedule.background_set,
                    &[("title", &title), ("item", item)],
                );
                self.show_toast(Toast::Done(text.into_boxed_str()));
            }
        }
    }

    pub(crate) fn set_theme_background(
        &self,
        kind: ContentKind,
        background: Option<BackgroundMedia>,
    ) -> Task<Message> {
        let mut settings = self.settings.clone();
        match kind {
            ContentKind::Song => settings.styles.song.theme.background_media = background,
            ContentKind::Scripture => settings.styles.scripture.theme.background_media = background,
            ContentKind::Media | ContentKind::Presentation => return Task::none(),
        }
        self.save_settings(self.modal_ticket, Box::new(settings), false)
    }

    fn clear_deleted_backgrounds(&self, sha256: &sdw_core::MediaHash) -> Task<Message> {
        let mut settings = self.settings.clone();
        let mut changed = false;
        for bg in [
            &mut settings.styles.song.theme.background_media,
            &mut settings.styles.scripture.theme.background_media,
        ] {
            let matches_sha = bg
                .as_ref()
                .is_some_and(|item| &item.media().sha256 == sha256);
            if matches_sha {
                *bg = None;
                changed = true;
            }
        }
        if changed {
            self.save_settings(self.modal_ticket, Box::new(settings), false)
        } else {
            Task::none()
        }
    }
}

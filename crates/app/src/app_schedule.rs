use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use iced::{Task, window};
use sdw_core::{ScheduleItem, Song};
use sdw_library::{SongId, schedule_file};

use crate::files::{self, SaveFailure, SaveTarget};
use crate::i18n::{fill, t};
use crate::message::{Message, Notice, OpenedSchedule, Pending, UnsavedChoice};
use crate::schedule::Entry;
use crate::work::{self, Outcome};
use crate::{App, Drag, Modal, ScheduleMenu, ScheduleSave, Toast};

const QUIT_FLUSH: Duration = Duration::from_secs(2);

pub(crate) fn open_schedule(path: PathBuf) -> Task<Outcome<OpenedSchedule>> {
    work::background(move || {
        let items = schedule_file::open(&path).map_err(work::describe)?;
        let modified = fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .ok();
        Ok((path, items, modified))
    })
}

impl App {
    pub(crate) fn handle_schedule_context_menu(
        &mut self,
        target: Option<usize>,
        position: iced::Point,
    ) {
        if self.modal.is_some() {
            return;
        }
        self.menu = None;
        let valid = target.filter(|&index| index < self.schedule.entries().len());
        if let Some(index) = valid {
            self.preview_ticket += 1;
            self.schedule.select(index);
        }
        self.schedule_menu = Some(ScheduleMenu {
            position,
            target: valid,
            add_open: false,
        });
    }

    pub(crate) fn handle_drag_ended(&mut self) -> Task<Message> {
        match self.drag.take() {
            Some(Drag::Row { from, over }) => {
                self.schedule.move_entry(from, over);
                Task::none()
            }
            Some(Drag::Song {
                id,
                target: Some(index),
                ..
            }) => {
                self.preview_ticket += 1;
                self.store.run(
                    move |library| library.song(id),
                    move |result| Message::SongInserted(index, id, result),
                )
            }
            Some(Drag::Media {
                id,
                target: Some(drop),
                ..
            }) => {
                self.apply_media_drop(id, drop);
                Task::none()
            }
            Some(Drag::Song { target: None, .. } | Drag::Media { target: None, .. }) | None => {
                Task::none()
            }
        }
    }

    pub(crate) fn handle_unsaved_choice(&mut self, choice: UnsavedChoice) -> Task<Message> {
        let Some(Modal::Unsaved(pending)) = self.modal else {
            return Task::none();
        };

        self.modal = None;

        match choice {
            UnsavedChoice::Save => self.request_schedule_save(false, Some(pending)),
            UnsavedChoice::Discard if pending == Pending::Update => self.install_update(true),
            UnsavedChoice::Discard => {
                if pending == Pending::Quit {
                    self.schedule.clear();
                }
                self.proceed(pending)
            }
            UnsavedChoice::Cancel => Task::none(),
        }
    }

    pub(crate) fn handle_schedule_opened(&mut self, result: Outcome<OpenedSchedule>) {
        match result {
            Ok((path, items, modified)) => {
                let opened = fill(
                    t().status.opened,
                    &[(
                        "file",
                        &path.file_name().unwrap_or_default().to_string_lossy(),
                    )],
                );
                self.schedule.load(path, items, &self.settings.styles);
                self.media.clear_all_failures();
                self.saved_at = modified;
                self.notices
                    .retain(|notice| !matches!(notice, Notice::Recovered | Notice::Taken(_)));
                self.flash(if self.live.is_some() {
                    format!(
                        "{opened} · {} · {}",
                        t().status.rebuilt,
                        t().status.live_unchanged
                    )
                } else {
                    format!("{opened} · {}", t().status.rebuilt)
                });
            }
            Err(error) => self.notify(Notice::Failure(error)),
        }
    }

    pub(crate) fn handle_schedule_save_path(
        &mut self,
        id: u64,
        target: Option<SaveTarget>,
    ) -> Task<Message> {
        if self.schedule_save.is_none_or(|save| save.id != id) {
            return Task::none();
        }
        match target {
            Some(target) => self.write_schedule(id, target),
            None => {
                self.schedule_save = None;
                Task::none()
            }
        }
    }

    pub(crate) fn handle_schedule_saved(
        &mut self,
        id: u64,
        revision: u64,
        result: Result<PathBuf, SaveFailure>,
    ) -> Task<Message> {
        let Some(save) = self.schedule_save.filter(|save| save.id == id) else {
            return Task::none();
        };
        self.schedule_save = None;

        match result {
            Ok(path) => {
                self.schedule.mark_saved(path, revision);
                self.saved_at = Some(SystemTime::now());
                self.notices
                    .retain(|notice| !matches!(notice, Notice::Recovered | Notice::Taken(_)));

                match save.pending {
                    Some(pending) if !self.schedule.is_dirty() => self.proceed(pending),
                    _ => Task::none(),
                }
            }
            Err(SaveFailure::Taken(name)) => {
                self.notices
                    .retain(|notice| !matches!(notice, Notice::Taken(_)));
                self.notify(Notice::Taken(
                    fill(t().files.taken_title, &[("name", &name)]).into_boxed_str(),
                ));
                self.flash(format!(
                    "{} · {}",
                    t().status.not_saved,
                    t().status.name_taken
                ));
                Task::none()
            }
            Err(SaveFailure::Failed(error)) => {
                self.notify(Notice::Failure(error));
                Task::none()
            }
        }
    }

    pub(crate) fn remove_entry(&mut self, index: usize) {
        self.dismiss_menus();
        self.preview_ticket += 1;
        let Some(entry) = self.schedule.remove(index) else {
            return;
        };

        self.hovered_row = None;
        self.drag = None;
        let text = fill(t().schedule.removed, &[("title", &entry.deck().title)]).into_boxed_str();
        self.show_toast(Toast::Removed {
            index,
            entry: Box::new(entry),
            text,
        });
    }

    pub(crate) fn insert_song(&mut self, index: Option<usize>, id: SongId, result: Outcome<Song>) {
        match result {
            Ok(song) => {
                let item = ScheduleItem::Song(song);
                match index {
                    Some(index) => {
                        self.schedule
                            .insert(index, item, Some(id), &self.settings.styles);
                    }
                    None => {
                        self.schedule.push(item, Some(id), &self.settings.styles);
                    }
                }
            }
            Err(error) => self.library_error = Some(error),
        }
    }

    pub(crate) fn sync_recovery(&mut self) {
        if let Some(job) = self.recovery.sync(&self.schedule) {
            self.store.run_detached(move || job.run());
        }
    }

    pub(crate) fn guard(&mut self, pending: Pending) -> Task<Message> {
        if self.modal.is_some() {
            return Task::none();
        }

        if self.schedule.is_dirty() {
            self.open_modal(Modal::Unsaved(pending));
            return Task::none();
        }

        self.proceed(pending)
    }

    fn proceed(&mut self, pending: Pending) -> Task<Message> {
        match pending {
            Pending::New => {
                self.schedule.clear();
                self.saved_at = None;
                self.notices
                    .retain(|notice| !matches!(notice, Notice::Recovered | Notice::Taken(_)));
                self.flash(match &self.live {
                    Some(live) => format!(
                        "{} · {}",
                        t().status.new_schedule,
                        fill(t().status.live_kept, &[("title", &live.deck().title)])
                    ),
                    None => t().status.new_schedule.to_owned(),
                });
                Task::none()
            }
            Pending::Open => match self.control {
                Some(control) => files::pick_schedule(control).map(Message::ScheduleFilePicked),
                None => Task::none(),
            },
            Pending::Quit => {
                self.flush_shutdown();
                self.close_control()
            }
            Pending::Update => self.install_update(false),
        }
    }

    pub(crate) fn flush_shutdown(&mut self) -> bool {
        if let Some(scale) = self.zoom_save_pending.take() {
            let _ = self.save_ui_scale(scale);
        }
        self.sync_recovery();
        self.store.flush(QUIT_FLUSH)
    }

    pub(crate) fn close_control(&self) -> Task<Message> {
        match self.control {
            Some(control) => window::close(control),
            None => iced::exit(),
        }
    }

    pub(crate) fn request_schedule_save(
        &mut self,
        save_as: bool,
        pending: Option<Pending>,
    ) -> Task<Message> {
        self.dismiss_menus();
        if let Some(save) = &mut self.schedule_save {
            if pending.is_some() {
                save.pending = pending;
            }
            self.flash(t().status.saving_schedule.to_owned());
            return Task::none();
        }
        let target = self
            .schedule
            .path()
            .filter(|_| !save_as)
            .map(|path| SaveTarget::existing(path.to_path_buf()));
        if self.control.is_none() && target.is_none() {
            return Task::none();
        }

        self.schedule_save_id += 1;
        let id = self.schedule_save_id;
        self.schedule_save = Some(ScheduleSave { id, pending });
        match target {
            Some(target) => self.write_schedule(id, target),
            None => {
                let control = self.control.expect("save dialog requires a control window");
                files::choose_schedule_path(control, self.schedule.path())
                    .map(move |target| Message::ScheduleSavePathChosen(id, target))
            }
        }
    }

    fn write_schedule(&self, id: u64, target: SaveTarget) -> Task<Message> {
        let items = self.schedule.items();
        let revision = self.schedule.revision();

        work::background(move || {
            if target.is_taken() {
                let name = target.path.file_name().unwrap_or_default();
                return Ok(Err(SaveFailure::Taken(
                    name.to_string_lossy().into_owned().into_boxed_str(),
                )));
            }

            Ok(schedule_file::save(&target.path, &items)
                .map(|()| target.path)
                .map_err(|error| SaveFailure::Failed(work::describe(error))))
        })
        .map(move |result| {
            Message::ScheduleSaved(
                id,
                revision,
                result.unwrap_or_else(|error| Err(SaveFailure::Failed(error))),
            )
        })
    }

    pub(crate) fn schedule_name(&self) -> &str {
        self.schedule
            .path()
            .and_then(Path::file_stem)
            .and_then(OsStr::to_str)
            .unwrap_or(t().toolbar.untitled)
    }

    pub(crate) fn is_live(&self, entry: &Entry) -> bool {
        self.live.is_some() && self.live_entry == Some(entry.key())
    }
}

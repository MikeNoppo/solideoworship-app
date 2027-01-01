use std::fs::File;
use std::io::BufReader;

use iced::widget::operation;
use iced::{Task, window};
use sdw_core::settings::{UI_SCALE_DEFAULT, step_ui_scale};
use sdw_core::{Settings, Song};
use sdw_library::{ImportReport, SongId};

use crate::bible_manager;
use crate::bug_report;
use crate::display::{self, Display};
use crate::editor::{self, Editor};
use crate::i18n::{fill, t};
use crate::message::{Message, Notice, UnsavedChoice, Zoom};
use crate::theme_dialog;
use crate::work::{self, Outcome};
use crate::{App, Modal, Toast, files, paths, report, style};

const IMPORT_BUFFER: usize = 64 * 1024;

impl App {
    pub(crate) fn open_editor(&mut self, origin: Option<SongId>, song: &Song) -> Task<Message> {
        self.open_modal(Modal::Editor(Box::new(Editor::with_style(
            origin,
            song,
            &self.settings.styles.song,
        ))));

        operation::focus(editor::TITLE_INPUT)
    }

    pub(crate) fn open_modal(&mut self, modal: Modal) {
        self.dismiss_menus();
        self.drag = None;
        self.modal_ticket += 1;
        self.modal = Some(modal);
    }

    pub(crate) fn clear_pending_crash(&mut self) {
        self.pending_crash = None;
        self.notices.retain(|notice| *notice != Notice::Crash);
        let path = paths::crash_file();
        let _ = work::background(move || {
            report::clear_crash(&path);
            Ok(())
        });
    }

    pub(crate) fn modal_for(&mut self, ticket: u64) -> Option<&mut Modal> {
        (ticket == self.modal_ticket)
            .then_some(self.modal.as_mut())
            .flatten()
    }

    pub(crate) fn close_modal(&mut self, ticket: u64) {
        if ticket == self.modal_ticket {
            self.modal = None;
        }
    }

    pub(crate) fn handle_editor_message(&mut self, message: editor::Message) -> Task<Message> {
        let ticket = self.modal_ticket;
        let Some(Modal::Editor(editor)) = &mut self.modal else {
            return Task::none();
        };

        match editor.update(message) {
            editor::Action::None => Task::none(),
            editor::Action::Focus(id) => operation::focus(id),
            editor::Action::Close => {
                self.modal = None;
                Task::none()
            }
            editor::Action::Save {
                origin,
                song,
                close,
            } => self.store.run(
                move |library| {
                    let id = match origin {
                        Some(id) => library.update_song(id, &song).map(|()| id)?,
                        None => library.insert_song(&song)?,
                    };

                    Ok((id, song))
                },
                move |result| Message::SongSaved(ticket, close, result),
            ),
            editor::Action::Delete(id) => {
                let title: Box<str> = editor.name().into();

                self.store.run(
                    move |library| library.delete_song(id),
                    move |result| Message::SongDeleted(ticket, id, title, result),
                )
            }
        }
    }

    pub(crate) fn handle_song_saved(
        &mut self,
        ticket: u64,
        close: bool,
        result: Outcome<(SongId, Song)>,
    ) -> Task<Message> {
        match result {
            Ok((id, song)) => {
                if close {
                    self.close_modal(ticket);
                } else if ticket == self.modal_ticket
                    && let Some(Modal::Editor(editor)) = &mut self.modal
                {
                    editor.mark_applied(id, &song);
                }
                self.show_toast(Toast::Saved {
                    id,
                    text: fill(t().library.saved, &[("title", &song.title())]).into_boxed_str(),
                });
                self.schedule.replace_song(id, &song, &self.settings.styles);
                Task::batch([self.search_songs(), self.count_songs()])
            }
            Err(error) => self.editor_failed(ticket, error),
        }
    }

    pub(crate) fn handle_song_deleted(
        &mut self,
        ticket: u64,
        id: SongId,
        title: Box<str>,
        result: Outcome<()>,
    ) -> Task<Message> {
        match result {
            Ok(()) => {
                self.close_modal(ticket);
                self.show_toast(Toast::Deleted(
                    fill(t().library.deleted, &[("title", &title)]).into_boxed_str(),
                ));
                self.schedule.forget_song(id);
                Task::batch([self.search_songs(), self.count_songs()])
            }
            Err(error) => self.editor_failed(ticket, error),
        }
    }

    fn editor_failed(&mut self, ticket: u64, error: Box<str>) -> Task<Message> {
        match self.modal_for(ticket) {
            Some(Modal::Editor(editor)) => editor.fail(error),
            _ => self.library_error = Some(error),
        }

        Task::none()
    }

    pub(crate) fn handle_modal_dismissed(&mut self) -> Task<Message> {
        match &self.modal {
            Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Dismiss)),
            Some(Modal::PresentationEditor(_)) => self.update(Message::PresentationEditor(
                crate::presentation_editor::Message::Dismiss,
            )),
            Some(Modal::Theme(_)) => self.update(Message::Theme(theme_dialog::Message::Cancel)),
            Some(Modal::Unsaved(_)) => self.update(Message::Unsaved(UnsavedChoice::Cancel)),
            Some(Modal::Bibles(_)) => {
                self.update(Message::BibleManager(bible_manager::Message::Close))
            }
            Some(Modal::Report(_)) => self.update(Message::BugReport(bug_report::Message::Dismiss)),
            Some(Modal::Alerts(_) | Modal::Foldback(_)) => {
                self.modal = None;
                Task::none()
            }
            _ => Task::none(),
        }
    }

    pub(crate) fn handle_save_shortcut(&mut self) -> Task<Message> {
        match &self.modal {
            Some(Modal::Editor(_)) => self.update(Message::Editor(editor::Message::Save)),
            Some(Modal::PresentationEditor(_)) => self.update(Message::PresentationEditor(
                crate::presentation_editor::Message::Save,
            )),
            Some(Modal::Theme(_)) => self.update(Message::Theme(theme_dialog::Message::Save)),
            Some(Modal::Unsaved(_)) => self.update(Message::Unsaved(UnsavedChoice::Save)),
            Some(Modal::Report(_)) => self.update(Message::BugReport(bug_report::Message::Submit)),
            Some(Modal::Bibles(_) | Modal::Alerts(_) | Modal::Foldback(_)) => Task::none(),
            None => self.update(Message::ScheduleSaveRequested),
        }
    }

    pub(crate) fn handle_theme_message(&mut self, message: theme_dialog::Message) -> Task<Message> {
        let ticket = self.modal_ticket;
        let Some(Modal::Theme(dialog)) = &mut self.modal else {
            return Task::none();
        };

        match dialog.update(message) {
            theme_dialog::Action::None => Task::none(),
            theme_dialog::Action::Close => {
                self.modal = None;
                Task::none()
            }
            theme_dialog::Action::SaveSettings(settings, close_after_save) => {
                self.save_settings(ticket, settings, close_after_save)
            }
            theme_dialog::Action::RefreshDisplays => work::background(display::all)
                .map(move |result| Message::SettingsDisplaysLoaded(ticket, result)),
        }
    }

    pub(crate) fn handle_settings_saved(
        &mut self,
        ticket: u64,
        close_after_save: bool,
        result: Outcome<Box<Settings>>,
    ) -> Task<Message> {
        match result {
            Ok(mut settings) => {
                settings.general.ui_scale = self.settings.general.ui_scale;
                settings.foldback.clone_from(&self.settings.foldback);
                let task = self.apply_settings(*settings);
                let settings = &self.settings;
                if ticket == self.modal_ticket {
                    if let Some(Modal::Theme(dialog)) = &mut self.modal {
                        dialog.saved(settings);
                    }
                    if close_after_save {
                        self.close_modal(ticket);
                    }
                }
                self.show_toast(Toast::Done(t().settings.saved.into()));
                self.flash(format!(
                    "{} · {}",
                    t().settings.saved,
                    t().settings.saved_detail
                ));
                task
            }
            Err(error) => {
                match self.modal_for(ticket) {
                    Some(Modal::Theme(dialog)) => dialog.fail(&error),
                    _ => self.library_error = Some(error),
                }
                Task::none()
            }
        }
    }

    pub(crate) fn handle_settings_displays_loaded(
        &mut self,
        ticket: u64,
        result: Outcome<Vec<Display>>,
    ) -> Task<Message> {
        let Some(Modal::Theme(dialog)) = self.modal_for(ticket) else {
            return Task::none();
        };
        match &result {
            Ok(displays) => dialog.set_displays(displays),
            Err(error) => dialog.refresh_failed(error),
        }
        self.update(Message::DisplaysLoaded(result))
    }

    pub(crate) fn handle_ui_zoom(&mut self, zoom: Zoom) -> Task<Message> {
        let previous = self.settings.general.ui_scale;
        let next = match zoom {
            Zoom::In => step_ui_scale(previous, true),
            Zoom::Out => step_ui_scale(previous, false),
            Zoom::Reset => UI_SCALE_DEFAULT,
        };
        self.flash(fill(t().status.zoom, &[("percent", &next)]));
        if next == previous {
            return Task::none();
        }

        self.settings.general.ui_scale = next;
        let ratio = f32::from(previous) / f32::from(next);
        self.control_width *= ratio;
        self.control_height *= ratio;
        if let Some(Modal::Theme(dialog)) = &mut self.modal {
            dialog.sync_ui_scale(next);
        }
        self.zoom_save_serial = self.zoom_save_serial.wrapping_add(1);
        self.zoom_save_pending = Some(next);

        match self.control {
            Some(id) => window::size(id).map(move |size| Message::WindowResized(id, size)),
            None => Task::none(),
        }
    }

    pub(crate) fn save_ui_scale(&mut self, scale: u16) -> Task<Message> {
        self.update_settings(
            move |settings| settings.general.ui_scale = scale,
            Message::UiScaleSaved,
        )
    }

    pub(crate) fn update_settings(
        &mut self,
        edit: impl Fn(&mut Settings) + Send + 'static,
        on_saved: fn(Outcome<()>) -> Message,
    ) -> Task<Message> {
        edit(&mut self.settings);
        self.store.run(
            move |library| {
                let mut settings = library.settings()?;
                edit(&mut settings);
                library.save_settings(&settings)
            },
            on_saved,
        )
    }

    pub(crate) fn save_settings(
        &self,
        ticket: u64,
        settings: Box<Settings>,
        close_after_save: bool,
    ) -> Task<Message> {
        self.store.run(
            move |library| {
                library.save_settings(&settings)?;
                Ok(settings)
            },
            move |result| Message::SettingsSaved(ticket, close_after_save, result),
        )
    }

    pub(crate) fn apply_settings(&mut self, settings: Settings) -> Task<Message> {
        if self.settings.styles != settings.styles {
            self.schedule.recompile(&settings.styles);
            self.bible.set_style(&settings.styles.scripture);
        }
        style::set_shadows(settings.general.shadows);
        if !self.settings.general.telemetry && settings.general.telemetry {
            report::ping_telemetry(true);
        }
        let monitor_changed = self.settings.output.monitor != settings.output.monitor;
        let alert_font_changed =
            (self.settings.alerts.style.font_size - settings.alerts.style.font_size).abs() > 0.01;
        self.settings = settings;
        if alert_font_changed {
            self.alerts.refresh_text_width(&self.settings.alerts);
        }
        if monitor_changed {
            self.resolve_monitor();
            if self.settings.output.monitor.is_none() {
                self.selected = None;
                self.reconnected();
            }
            if self.output.is_some() {
                self.reopen_output = self.selected.is_some();
                return self.close_output();
            }
        }
        Task::none()
    }

    pub(crate) fn handle_bible_manager_message(
        &mut self,
        message: bible_manager::Message,
    ) -> Task<Message> {
        let ticket = self.modal_ticket;
        let Some(Modal::Bibles(manager)) = &mut self.modal else {
            return Task::none();
        };

        match manager.update(message) {
            bible_manager::Action::None => Task::none(),
            bible_manager::Action::Close => {
                self.modal = None;
                Task::none()
            }
            bible_manager::Action::PickFile => match self.control {
                Some(control) => files::pick_bible(control)
                    .map(|path| Message::BibleManager(bible_manager::Message::FilePicked(path))),
                None => Task::none(),
            },
            bible_manager::Action::Import { path, abbreviation } => self.store.run(
                move |library| {
                    let file = File::open(&path)?;
                    library.import_zefania(
                        BufReader::with_capacity(IMPORT_BUFFER, file),
                        &abbreviation,
                    )
                },
                move |result| Message::BibleImported(ticket, result),
            ),
            bible_manager::Action::Delete(id) => self.store.run(
                move |library| library.delete_bible(id),
                move |result| Message::BibleDeleted(ticket, result),
            ),
        }
    }

    pub(crate) fn handle_bible_imported(
        &mut self,
        ticket: u64,
        result: Outcome<ImportReport>,
    ) -> Task<Message> {
        match (self.modal_for(ticket), result) {
            (Some(Modal::Bibles(manager)), result) => manager.imported(result),
            (_, Err(error)) => self.library_error = Some(error),
            (_, Ok(_)) => {}
        }
        self.load_bibles()
    }

    pub(crate) fn handle_bible_deleted(
        &mut self,
        ticket: u64,
        result: Outcome<()>,
    ) -> Task<Message> {
        match (self.modal_for(ticket), result) {
            (Some(Modal::Bibles(manager)), result) => manager.deleted(result),
            (_, Err(error)) => self.library_error = Some(error),
            (_, Ok(())) => {}
        }
        self.load_bibles()
    }

    pub(crate) fn handle_bug_report_message(
        &mut self,
        message: bug_report::Message,
    ) -> Task<Message> {
        let ticket = self.modal_ticket;
        let Some(Modal::Report(dialog)) = &mut self.modal else {
            return Task::none();
        };

        match dialog.update(message) {
            bug_report::Action::None => Task::none(),
            bug_report::Action::Close => {
                self.modal = None;
                Task::none()
            }
            bug_report::Action::DiscardCrash => {
                self.modal = None;
                self.clear_pending_crash();
                Task::none()
            }
            bug_report::Action::Submit(payload) => {
                let is_crash = dialog.is_crash();
                work::background(move || report::submit_report(&payload))
                    .map(move |result| Message::ReportSubmitted(ticket, is_crash, result))
            }
        }
    }

    pub(crate) fn handle_report_submitted(
        &mut self,
        ticket: u64,
        is_crash: bool,
        result: Outcome<()>,
    ) {
        match result {
            Ok(()) => {
                if is_crash {
                    self.clear_pending_crash();
                }
                self.close_modal(ticket);
                self.show_toast(Toast::Done(t().report.sent.into()));
                self.flash(t().report.sent.to_owned());
            }
            Err(error) => {
                if let Some(Modal::Report(dialog)) = self.modal_for(ticket) {
                    dialog.fail(&error);
                }
            }
        }
    }
}

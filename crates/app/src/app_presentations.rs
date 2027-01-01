use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use iced::Task;
use iced::widget::operation;
use sdw_core::{MediaKind, PresentationDoc, ScheduleItem};
use sdw_library::{NewMedia, PresentationId, PresentationSummary, cas_file_path};

use crate::i18n::{Localize, fill, t};
use crate::message::Message;
use crate::presentation_editor::{self, PresentationEditor};
use crate::work::{self, Outcome};
use crate::{App, DOUBLE_CLICK, Modal, SONG_LIMIT, Toast, paths};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

fn write_cas_atomic(dest: &std::path::Path, bytes: &[u8]) -> Result<(), Box<str>> {
    if dest.is_file() {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|err| err.to_string().into_boxed_str())?;
    }
    let seq = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
    let mut name = OsString::from(dest.as_os_str());
    name.push(format!(".{}.{seq}.tmp", process::id()));
    let tmp = PathBuf::from(name);

    if let Err(err) = fs::write(&tmp, bytes) {
        let _ = fs::remove_file(&tmp);
        return Err(err.to_string().into_boxed_str());
    }
    if let Err(err) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        if dest.is_file() {
            return Ok(());
        }
        return Err(err.to_string().into_boxed_str());
    }
    Ok(())
}

impl App {
    pub(crate) fn load_presentations(&self) -> Task<Message> {
        let query = self.presentation_search.clone();
        let filter = self.presentation_filter;
        self.store.run(
            move |library| library.search_presentations(&query, filter, SONG_LIMIT),
            Message::PresentationsLoaded,
        )
    }

    pub(crate) fn handle_presentation_new_requested(&mut self) -> Task<Message> {
        self.open_modal(Modal::PresentationEditor(Box::new(
            PresentationEditor::new_deck(),
        )));
        operation::focus(presentation_editor::TITLE_INPUT)
    }

    pub(crate) fn handle_presentation_edit_requested(&self, id: PresentationId) -> Task<Message> {
        self.store.run(
            move |library| library.presentation(id),
            move |result| Message::PresentationLoadedForEdit(id, result),
        )
    }

    pub(crate) fn handle_presentation_loaded_for_edit(
        &mut self,
        id: PresentationId,
        result: Outcome<PresentationDoc>,
    ) -> Task<Message> {
        match result {
            Ok(doc) => {
                self.open_modal(Modal::PresentationEditor(Box::new(
                    PresentationEditor::edit(id, doc),
                )));
                operation::focus(presentation_editor::TITLE_INPUT)
            }
            Err(error) => {
                self.library_error = Some(error);
                Task::none()
            }
        }
    }

    pub(crate) fn handle_presentation_editor_message(
        &mut self,
        message: presentation_editor::Message,
    ) -> Task<Message> {
        let ticket = self.modal_ticket;
        let Some(Modal::PresentationEditor(editor)) = &mut self.modal else {
            return Task::none();
        };
        match editor.update(message) {
            presentation_editor::Action::None => Task::none(),
            presentation_editor::Action::Focus(id) => operation::focus(id),
            presentation_editor::Action::Close => {
                self.modal = None;
                Task::none()
            }
            presentation_editor::Action::Save { origin, doc, close } => self.store.run(
                move |library| {
                    let id = match origin {
                        Some(id) => library.update_presentation(id, &doc).map(|()| id)?,
                        None => library.insert_presentation(&doc)?,
                    };
                    Ok((id, doc))
                },
                move |result| Message::PresentationSaved(ticket, close, result),
            ),
            presentation_editor::Action::Delete(id) => {
                let title: Box<str> = editor.name().into();
                self.store.run(
                    move |library| {
                        library.delete_presentation(id)?;
                        Ok(Some(title))
                    },
                    move |result| Message::PresentationDeleted(Some(ticket), result),
                )
            }
        }
    }

    pub(crate) fn handle_presentation_saved(
        &mut self,
        ticket: u64,
        close: bool,
        result: Outcome<(PresentationId, PresentationDoc)>,
    ) -> Task<Message> {
        match result {
            Ok((id, doc)) => {
                if close {
                    self.close_modal(ticket);
                } else if ticket == self.modal_ticket
                    && let Some(Modal::PresentationEditor(editor)) = &mut self.modal
                {
                    editor.mark_applied(id, &doc);
                }
                let text = fill(t().library.presentation_updated, &[("title", &doc.title())]);
                self.show_toast(Toast::Done(text.into_boxed_str()));
                self.load_presentations()
            }
            Err(error) => {
                match self.modal_for(ticket) {
                    Some(Modal::PresentationEditor(editor)) => editor.fail(error),
                    _ => self.library_error = Some(error),
                }
                Task::none()
            }
        }
    }

    pub(crate) fn handle_presentation_import_picked(
        &mut self,
        path: Option<PathBuf>,
    ) -> Task<Message> {
        let Some(path) = path else {
            return Task::none();
        };
        self.media_imports_in_flight += 1;
        let media_dir = paths::media_dir();
        let store = self.store.clone();
        let cas_locks = self.media.cas_locks();

        work::background(move || {
            let result =
                sdw_media::import_pptx(&path).map_err(|err| err.localize().into_boxed_str())?;
            for image in &result.images {
                let dest = cas_file_path(&media_dir, &image.sha256, &image.ext);
                cas_locks.with_lock(&image.sha256, || write_cas_atomic(&dest, &image.bytes))?;
            }
            Ok(result)
        })
        .then(move |imported| match imported {
            Ok(result) => store.run(
                move |library| {
                    for image in &result.images {
                        library.upsert_media(&NewMedia {
                            sha256: image.sha256.clone(),
                            kind: MediaKind::Image,
                            title: image.title.clone(),
                            ext: image.ext.clone(),
                            width: image.width,
                            height: image.height,
                            duration_ms: None,
                            byte_size: image.bytes.len() as u64,
                        })?;
                    }
                    let id = library.insert_presentation(&result.doc)?;
                    Ok(PresentationSummary {
                        id,
                        title: result.doc.title().into(),
                        source: result.doc.source(),
                        slide_count: result.doc.slides().len(),
                    })
                },
                Message::PresentationImported,
            ),
            Err(error) => Task::done(Message::PresentationImported(Err(error))),
        })
    }

    pub(crate) fn handle_presentation_imported(
        &mut self,
        result: Outcome<PresentationSummary>,
    ) -> Task<Message> {
        self.media_imports_in_flight = self.media_imports_in_flight.saturating_sub(1);
        match result {
            Ok(summary) => {
                let text = fill(
                    t().library.presentation_imported,
                    &[("title", &summary.title)],
                );
                self.show_toast(Toast::Done(text.into_boxed_str()));
                self.load_presentations()
            }
            Err(error) => {
                self.library_error = Some(error);
                Task::none()
            }
        }
    }

    pub(crate) fn handle_presentation_previewed(&mut self, id: PresentationId) -> Task<Message> {
        let is_double = self
            .presentation_click
            .is_some_and(|(last, when)| last == id && when.elapsed() <= DOUBLE_CLICK);
        if is_double {
            self.presentation_click = None;
            return self.handle(Message::PresentationPicked(id));
        }
        self.presentation_click = Some((id, Instant::now()));
        self.preview_ticket += 1;
        let ticket = self.preview_ticket;
        self.store.run(
            move |library| library.presentation(id),
            move |result| Message::PresentationDocLoadedForPreview(ticket, result),
        )
    }

    pub(crate) fn handle_presentation_picked(&self, id: PresentationId) -> Task<Message> {
        self.store.run(
            move |library| library.presentation(id),
            Message::PresentationDocLoadedForSchedule,
        )
    }

    pub(crate) fn handle_presentation_doc_preview(
        &mut self,
        ticket: u64,
        result: Outcome<PresentationDoc>,
    ) {
        if ticket != self.preview_ticket {
            return;
        }
        match result {
            Ok(doc) => {
                self.schedule.preview_item(
                    ScheduleItem::Presentation(doc),
                    None,
                    &self.settings.styles,
                );
            }
            Err(error) => self.library_error = Some(error),
        }
    }

    pub(crate) fn handle_presentation_doc_schedule(&mut self, result: Outcome<PresentationDoc>) {
        match result {
            Ok(doc) => {
                self.preview_ticket += 1;
                self.schedule
                    .push(ScheduleItem::Presentation(doc), None, &self.settings.styles);
            }
            Err(error) => self.library_error = Some(error),
        }
    }

    pub(crate) fn handle_presentation_delete_requested(&self, id: PresentationId) -> Task<Message> {
        let title = self
            .presentation_results
            .iter()
            .find(|item| item.id == id)
            .map(|item| item.title.clone());
        self.store.run(
            move |library| {
                library.delete_presentation(id)?;
                Ok(title)
            },
            |result| Message::PresentationDeleted(None, result),
        )
    }

    pub(crate) fn handle_presentation_deleted(
        &mut self,
        ticket: Option<u64>,
        result: Outcome<Option<Box<str>>>,
    ) -> Task<Message> {
        match result {
            Ok(Some(title)) => {
                if let Some(ticket) = ticket {
                    self.close_modal(ticket);
                }
                let text = fill(t().library.presentation_deleted, &[("title", &title)]);
                self.show_toast(Toast::Done(text.into_boxed_str()));
                self.load_presentations()
            }
            Ok(None) => {
                if let Some(ticket) = ticket {
                    self.close_modal(ticket);
                }
                self.load_presentations()
            }
            Err(error) => {
                if let Some(ticket) = ticket {
                    match self.modal_for(ticket) {
                        Some(Modal::PresentationEditor(editor)) => editor.fail(error),
                        _ => self.library_error = Some(error),
                    }
                } else {
                    self.library_error = Some(error);
                }
                Task::none()
            }
        }
    }
}

use std::ffi::OsString;
use std::fs;
use std::path::PathBuf;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use iced::Task;
use sdw_core::{
    BoxFormat, MediaKind, PresentationDoc, PresentationSlide, PresentationSource, ScheduleItem,
    SlideBox, SlideElement, TextFormat,
};
use sdw_library::{NewMedia, PresentationId, PresentationSummary, cas_file_path};

use crate::i18n::{fill, t};
use crate::message::Message;
use crate::work::{self, Outcome};
use crate::{App, DOUBLE_CLICK, SONG_LIMIT, Toast, paths};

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

    pub(crate) fn handle_presentation_new_requested(&self) -> Task<Message> {
        let title = t().library.presentation_untitled;
        let doc = PresentationDoc::new(
            title,
            PresentationSource::Custom,
            vec![PresentationSlide {
                label: Some("Slide 1".into()),
                elements: vec![SlideElement::Text {
                    id: 1,
                    bounds: SlideBox::new(0.1, 0.35, 0.8, 0.3),
                    text: title.into(),
                    style: TextFormat::default(),
                    box_style: BoxFormat::default(),
                }],
                ..PresentationSlide::default()
            }],
        );
        self.store.run(
            move |library| library.insert_presentation(&doc),
            Message::PresentationCreated,
        )
    }

    pub(crate) fn handle_presentation_created(
        &mut self,
        result: Outcome<PresentationId>,
    ) -> Task<Message> {
        match result {
            Ok(_id) => {
                let text = fill(
                    t().library.presentation_created,
                    &[("title", &t().library.presentation_untitled)],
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
                sdw_media::import_pptx(&path).map_err(|err| err.to_string().into_boxed_str())?;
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
            Message::PresentationDeleted,
        )
    }

    pub(crate) fn handle_presentation_deleted(
        &mut self,
        result: Outcome<Option<Box<str>>>,
    ) -> Task<Message> {
        match result {
            Ok(Some(title)) => {
                let text = fill(t().library.presentation_deleted, &[("title", &title)]);
                self.show_toast(Toast::Done(text.into_boxed_str()));
                self.load_presentations()
            }
            Ok(None) => self.load_presentations(),
            Err(error) => {
                self.library_error = Some(error);
                Task::none()
            }
        }
    }
}

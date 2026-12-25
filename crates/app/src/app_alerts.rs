use std::time::Instant;

use iced::Task;
use sdw_core::AlertPreset;

use crate::alerts::{self, AlertDialog};
use crate::message::Message;
use crate::render::alert::ActiveAlertView;
use crate::work::Outcome;
use crate::{App, Modal};

impl App {
    pub(crate) fn active_alert_view(&self) -> Option<ActiveAlertView<'_>> {
        if !self.output_state.allows_alert(&self.settings.alerts) {
            return None;
        }
        self.alerts.view(&self.settings.alerts)
    }

    pub(crate) fn handle_alerts_requested(&mut self) -> Task<Message> {
        if self.modal.is_none() {
            self.open_modal(Modal::Alerts(Box::new(AlertDialog::open(
                &self.settings.alerts,
            ))));
        }
        Task::none()
    }

    pub(crate) fn handle_alert_dialog(&mut self, message: alerts::Message) -> Task<Message> {
        let Some(Modal::Alerts(dialog)) = &mut self.modal else {
            return Task::none();
        };
        match dialog.update(message, &self.settings.alerts) {
            alerts::Action::None => Task::none(),
            alerts::Action::Close => {
                self.modal = None;
                Task::none()
            }
            alerts::Action::Enqueue {
                text,
                position,
                motion,
                repeat,
                background,
            } => {
                self.alerts.enqueue(
                    &text,
                    position,
                    motion,
                    repeat,
                    background,
                    &self.settings.alerts,
                    Instant::now(),
                );
                Task::none()
            }
            alerts::Action::Replace {
                text,
                position,
                motion,
                repeat,
                background,
            } => {
                self.alerts.replace(
                    &text,
                    position,
                    motion,
                    repeat,
                    background,
                    &self.settings.alerts,
                    Instant::now(),
                );
                Task::none()
            }
            alerts::Action::StopActive => {
                self.alerts
                    .stop_active(&self.settings.alerts, Instant::now());
                Task::none()
            }
            alerts::Action::ClearQueue => {
                self.alerts.clear_queue();
                Task::none()
            }
            alerts::Action::RemoveQueued(id) => {
                self.alerts.remove_queued(id);
                Task::none()
            }
            alerts::Action::SaveTemplate(preset) => {
                let mut presets = self.settings.alerts.presets.clone();
                presets.push(preset);
                self.settings.alerts.presets = presets.clone();
                self.persist_alert_presets(presets)
            }
            alerts::Action::DeleteTemplate(index) => {
                if index >= self.settings.alerts.presets.len() {
                    return Task::none();
                }
                let mut presets = self.settings.alerts.presets.clone();
                presets.remove(index);
                self.settings.alerts.presets = presets.clone();
                self.persist_alert_presets(presets)
            }
        }
    }

    pub(crate) fn handle_alert_presets_saved(&mut self, result: Outcome<Vec<AlertPreset>>) {
        match result {
            Ok(presets) => self.settings.alerts.presets = presets,
            Err(error) => self.library_error = Some(error),
        }
    }

    fn persist_alert_presets(&self, presets: Vec<AlertPreset>) -> Task<Message> {
        self.store.run(
            move |library| {
                let mut settings = library.settings()?;
                settings.alerts.presets = presets.clone();
                library.save_settings(&settings)?;
                Ok(presets)
            },
            Message::AlertPresetsSaved,
        )
    }
}

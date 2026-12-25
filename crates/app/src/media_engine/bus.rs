use std::collections::VecDeque;
use std::hash::{Hash, Hasher};
use std::sync::{Arc, Mutex};

use iced::futures::channel::mpsc;
use sdw_media::{MediaSink, PlaybackStatus, VideoFrame};

use super::{MediaEvent, MediaSlot};

const BUS_PENDING_CAP: usize = 8;

pub(super) struct BusState {
    sender: Option<mpsc::Sender<MediaEvent>>,
    pub(super) pending: VecDeque<MediaEvent>,
}

pub(super) struct MediaEventBus {
    pub(super) id: u64,
    pub(super) state: Mutex<BusState>,
}

impl MediaEventBus {
    pub(super) fn new(id: u64) -> Arc<Self> {
        Arc::new(Self {
            id,
            state: Mutex::new(BusState {
                sender: None,
                pending: VecDeque::with_capacity(BUS_PENDING_CAP),
            }),
        })
    }

    pub(super) fn emit(&self, event: MediaEvent) {
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        let event = if let Some(sender) = guard.sender.as_mut() {
            match sender.try_send(event) {
                Ok(()) => return,
                Err(err) if err.is_disconnected() => {
                    guard.sender = None;
                    err.into_inner()
                }
                Err(_) => return,
            }
        } else {
            event
        };
        if guard.pending.len() >= BUS_PENDING_CAP {
            guard.pending.pop_front();
        }
        guard.pending.push_back(event);
    }

    pub(super) fn attach(&self, sender: mpsc::Sender<MediaEvent>) -> Vec<MediaEvent> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        guard.sender = Some(sender);
        guard.pending.drain(..).collect()
    }
}

#[derive(Clone)]
pub(super) struct BusHandle(pub(super) u64, pub(super) Arc<MediaEventBus>);

impl Hash for BusHandle {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

pub(super) struct SlotSink {
    pub(super) slot: MediaSlot,
    pub(super) generation: u64,
    pub(super) bus: Arc<MediaEventBus>,
}

impl MediaSink for SlotSink {
    fn on_frame(&self, frame: Arc<VideoFrame>) {
        self.bus.emit(MediaEvent::Frame {
            slot: self.slot,
            generation: self.generation,
            frame,
        });
    }

    fn on_status(&self, status: PlaybackStatus) {
        self.bus.emit(MediaEvent::Status {
            slot: self.slot,
            generation: self.generation,
            status,
        });
    }

    fn on_error(&self, message: String) {
        self.bus.emit(MediaEvent::Error {
            slot: self.slot,
            generation: self.generation,
            message: message.into_boxed_str(),
        });
    }
}

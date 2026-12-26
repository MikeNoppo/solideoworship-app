use iced::keyboard::{self, key::Named};
use iced::{event, window};
use sdw_core::OutputState;

use crate::message::{Message, Step, Zoom};

pub(crate) fn operator_shortcut(
    event: iced::Event,
    status: event::Status,
    window: window::Id,
) -> Option<Message> {
    match (event, status) {
        (
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modifiers,
                repeat: false,
                ..
            }),
            event::Status::Ignored,
        ) if modifiers == keyboard::Modifiers::ALT => match key.as_ref() {
            keyboard::Key::Character(letter) => {
                let mut characters = letter.chars();
                let character = characters.next()?;
                (character.is_ascii_alphabetic() && characters.next().is_none()).then_some(
                    Message::SectionShortcutRequested(window, character.to_ascii_uppercase()),
                )
            }
            _ => None,
        },
        (
            iced::Event::Keyboard(keyboard::Event::KeyPressed {
                key,
                modified_key,
                modifiers,
                ..
            }),
            _,
        ) if modifiers.command() => {
            zoom_shortcut(&key, &modified_key, modifiers).or_else(|| command_shortcut(key))
        }
        (
            iced::Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }),
            event::Status::Ignored,
            // WHY: iced fills `key` from key_without_modifiers, so
            // Cmd+C/Ctrl+C also arrives as Character("c"). Without this check,
            // copying text would clear the projector screen.
        ) if modifiers.is_empty() => match key {
            keyboard::Key::Named(Named::Escape) => Some(Message::EscapePressed(window)),
            key => shortcut(key),
        },
        _ => None,
    }
}

pub(crate) fn modal_shortcut(event: iced::Event, status: event::Status) -> Option<Message> {
    match event {
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key,
            modified_key,
            modifiers,
            ..
        }) if modifiers.command() => zoom_shortcut(&key, &modified_key, modifiers)
            .or_else(|| save_shortcut(key.clone()))
            .or_else(|| {
                (status == event::Status::Ignored)
                    .then(|| history_shortcut(key, modifiers))
                    .flatten()
            }),
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Escape),
            ..
        }) => Some(Message::ModalDismissed),
        iced::Event::Keyboard(keyboard::Event::KeyPressed {
            key: keyboard::Key::Named(Named::Enter),
            ..
        }) if status == event::Status::Ignored => Some(Message::ModalSubmitted),
        _ => None,
    }
}

fn zoom_shortcut(
    key: &keyboard::Key,
    modified_key: &keyboard::Key,
    modifiers: keyboard::Modifiers,
) -> Option<Message> {
    if !modifiers.command() || modifiers.alt() {
        return None;
    }

    match (key.as_ref(), modified_key.as_ref()) {
        (keyboard::Key::Character("=" | "+"), _) | (_, keyboard::Key::Character("+")) => {
            Some(Message::UiZoom(Zoom::In))
        }
        (keyboard::Key::Character("-" | "_"), _) | (_, keyboard::Key::Character("-" | "_")) => {
            Some(Message::UiZoom(Zoom::Out))
        }
        (keyboard::Key::Character("0"), _) | (_, keyboard::Key::Character("0")) => {
            Some(Message::UiZoom(Zoom::Reset))
        }
        _ => None,
    }
}

fn save_shortcut(key: keyboard::Key) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Character("s") => Some(Message::SaveShortcut),
        _ => None,
    }
}

fn history_shortcut(key: keyboard::Key, modifiers: keyboard::Modifiers) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Character("z") if modifiers.shift() => Some(Message::ModalRedo),
        keyboard::Key::Character("z") => Some(Message::ModalUndo),
        keyboard::Key::Character("y") => Some(Message::ModalRedo),
        _ => None,
    }
}

fn command_shortcut(key: keyboard::Key) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Character("o") => Some(Message::ScheduleOpenRequested),
        _ => save_shortcut(key),
    }
}

pub(crate) fn shortcut(key: keyboard::Key) -> Option<Message> {
    match key.as_ref() {
        keyboard::Key::Named(Named::ArrowRight | Named::Space | Named::PageDown) => {
            Some(Message::LiveMoved(Step::Next))
        }
        keyboard::Key::Named(Named::ArrowLeft | Named::PageUp) => {
            Some(Message::LiveMoved(Step::Previous))
        }
        keyboard::Key::Named(Named::Enter) => Some(Message::GoLive),
        keyboard::Key::Character("b") => Some(Message::OutputStateToggled(OutputState::Black)),
        keyboard::Key::Character("c") => Some(Message::OutputStateToggled(OutputState::Clear)),
        keyboard::Key::Character("l") => Some(Message::OutputStateToggled(OutputState::Logo)),
        keyboard::Key::Named(Named::F5) => Some(Message::OutputRequested),
        keyboard::Key::Named(Named::Delete | Named::Backspace) => Some(Message::SelectedRemoved),
        keyboard::Key::Character("/") => Some(Message::SearchFocused),
        _ => None,
    }
}

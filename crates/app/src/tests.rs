use std::path::PathBuf;

use iced::window;
use sdw_core::{BackgroundMedia, MediaKind, OutputState, ScheduleItem, ScheduledItem, Song};

use sdw_library::{Library, SongSummary};

use iced::{Point, Size};

use super::{App, Modal, Notice, SaveFailure};
use crate::display::Display;
use crate::editor;
use crate::foldback_dialog::Message as FoldbackMessage;
use crate::i18n::{fill, t};
use crate::message::{LibraryTab, MediaDrop, MediaView, Menu, Message, Pending, UnsavedChoice};

fn dirty_app() -> App {
    let mut app = App::default();
    app.schedule.push(
        ScheduleItem::Song(Song::new("A", "one", None)),
        None,
        &app.settings.styles,
    );
    app
}

fn pending(app: &App) -> Option<Pending> {
    match app.modal {
        Some(Modal::Unsaved(pending)) => Some(pending),
        _ => None,
    }
}

fn live_song() -> App {
    let mut app = App::default();
    app.schedule.push(
        ScheduleItem::Song(Song::new(
            "Sections",
            "[Verse 1]\nfirst\n\ncontinued\n\n[Chorus]\nchorus\n\n[Bait 2]\nsecond",
            None,
        )),
        None,
        &app.settings.styles,
    );
    let _ = app.update(Message::GoLive);
    app
}

#[test]
fn output_section_shortcuts_interrupt_a_fade_and_keep_black_or_clear() {
    use sdw_core::transition::{TransitionMode, TransitionSpec};
    use std::time::{Duration, Instant};
    for state in [OutputState::Black, OutputState::Clear] {
        let mut app = live_song();
        let output = window::Id::unique();
        app.output = Some(output);
        let _ = app.update(Message::OutputStateChanged(state));
        app.settings.transitions.slides = TransitionSpec {
            mode: TransitionMode::Fade,
            duration_ms: 1000,
        };
        let _ = app.update(Message::LiveMoved(crate::message::Step::Next));
        let _ = app.update(Message::SectionShortcutRequested(output, 'v'));
        assert_eq!(app.live.as_ref().unwrap().index(), 3);
        assert_eq!(app.output_state, state);
        assert!(app.has_animation());
        let _ = app.update(Message::AnimationFrame(
            Instant::now() + Duration::from_secs(2),
        ));
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "second");
        assert_eq!(app.live_frame().body_opacity, 0.0);
        assert!(!app.has_animation());
    }
}

#[test]
fn opening_output_and_native_close_end_an_active_fade_immediately() {
    use sdw_core::transition::{TransitionMode, TransitionSpec};
    let mut app = live_song();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
    let _ = app.update(Message::DisplaySelected(1));
    app.settings.transitions.slides = TransitionSpec {
        mode: TransitionMode::Fade,
        duration_ms: 1000,
    };
    let _ = app.update(Message::LiveSlideSelected(2));
    assert!(app.has_animation());
    let _ = app.update(Message::OutputRequested);
    assert!(!app.has_animation());
    assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "chorus");
    let _ = app.update(Message::LiveSlideSelected(3));
    assert!(app.has_animation());
    let output = app.output.unwrap();
    let _ = app.update(Message::WindowCloseRequested(output));
    assert!(!app.has_animation());
    assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "second");
    let _ = app.update(Message::WindowClosed(output));
    assert_eq!(app.live.as_ref().unwrap().index(), 3);
}

#[test]
fn ready_output_uses_applied_background_after_a_finished_mode_change() {
    let mut app = app_on_air();
    let _ = app.update(Message::OutputStateChanged(OutputState::Clear));
    let mut settings = app.settings.clone();
    let background = sdw_core::theme::Rgb::new(0.2, 0.3, 0.4);
    settings.styles.song.theme.background = background;
    let _ = app.update(Message::SettingsSaved(0, false, Ok(Box::new(settings))));
    assert_eq!(app.live_frame().background, background);
    assert!(!app.has_animation());
}

#[test]
fn native_frames_advance_live_and_local_demo_then_unsubscribe_without_refreshing_captions() {
    use crate::theme_dialog::{Message as ThemeMessage, TransitionTarget};
    use sdw_core::transition::{TransitionMode, TransitionSpec};
    use std::time::{Duration, Instant};

    let mut app = live_song();
    app.phase = super::Phase::Operator;
    let idle_subscriptions = app.subscription().units();
    app.settings.transitions.slides = TransitionSpec {
        mode: TransitionMode::Fade,
        duration_ms: 1000,
    };
    let now = Instant::now();
    let _ = app.update(Message::LiveMoved(crate::message::Step::Next));
    let _ = app.update(Message::ThemeRequested);
    let _ = app.update(Message::Theme(ThemeMessage::PreviewTransition(
        TransitionTarget::Slides,
    )));
    assert_eq!(app.subscription().units(), idle_subscriptions + 1);
    assert!(matches!(&app.modal, Some(Modal::Theme(dialog)) if dialog.has_animation()));
    app.captions.live_position = "unchanged during animation".into();
    let _ = app.update(Message::AnimationFrame(now + Duration::from_millis(250)));
    let opacity = app.live_frame().body_opacity;
    assert!(opacity > 0.45 && opacity < 0.55);
    let _ = app.update(Message::AnimationFrame(now));
    assert_eq!(app.live_frame().body_opacity, opacity);
    assert_eq!(
        app.captions.live_position.as_ref(),
        "unchanged during animation"
    );
    let _ = app.update(Message::AnimationFrame(now + Duration::from_secs(3)));
    assert!(!app.has_animation());
    assert_eq!(app.subscription().units(), idle_subscriptions);
    assert!(matches!(&app.modal, Some(Modal::Theme(dialog)) if !dialog.has_animation()));
    assert_eq!(app.live.as_ref().unwrap().index(), 1);
    assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "continued");
    let _ = app.update(Message::Theme(ThemeMessage::PreviewTransition(
        TransitionTarget::Slides,
    )));
    assert!(app.has_animation());
    let _ = app.update(Message::ModalDismissed);
    assert!(!app.has_animation());
    assert_eq!(app.live.as_ref().unwrap().index(), 1);
}

#[test]
fn applied_settings_do_not_change_active_fade_or_live_style_until_next_go_live() {
    use sdw_core::transition::{TransitionMode, TransitionSpec};
    use std::time::{Duration, Instant};
    let mut app = live_song();
    let original_theme = app.live_theme.clone();
    app.settings.transitions.slides = TransitionSpec {
        mode: TransitionMode::Fade,
        duration_ms: 1000,
    };
    let _ = app.update(Message::LiveSlideSelected(2));
    let mut settings = app.settings.clone();
    settings.transitions.slides = TransitionSpec::default();
    settings.styles.song.theme.body = sdw_core::theme::Rgb::new(0.0, 1.0, 0.0);
    let _ = app.update(Message::SettingsSaved(0, false, Ok(Box::new(settings))));
    let now = Instant::now();
    let _ = app.update(Message::AnimationFrame(now + Duration::from_millis(600)));
    assert!(app.has_animation());
    assert_eq!(app.live_frame().theme, &original_theme);
    let _ = app.update(Message::AnimationFrame(now + Duration::from_secs(2)));
    let _ = app.update(Message::LiveSlideSelected(0));
    assert!(!app.has_animation());
    assert_eq!(app.live_frame().theme, &original_theme);
    let _ = app.update(Message::GoLive);
    assert_eq!(
        app.live_frame().theme.body,
        sdw_core::theme::Rgb::new(0.0, 1.0, 0.0)
    );
}

#[test]
fn output_lifecycle_cuts_animation_without_changing_the_live_cursor_or_modes_on_move() {
    for state in [OutputState::Show, OutputState::Black, OutputState::Clear] {
        let mut app = live_with_two_songs();
        app.settings.transitions.slides = sdw_core::transition::TransitionSpec {
            mode: sdw_core::transition::TransitionMode::Fade,
            duration_ms: 1000,
        };
        let _ = app.update(Message::OutputStateChanged(state));
        let _ = app.update(Message::LiveSlideSelected(1));
        assert!(app.has_animation());
        let old_output = app.output.unwrap();
        let _ = app.update(Message::DisplaySelected(2));
        assert!(!app.has_animation());
        assert_eq!(app.live.as_ref().unwrap().index(), 1);
        assert_eq!(app.output_state, state);
        let _ = app.update(Message::WindowClosed(old_output));
        assert_eq!(app.output_state, state);
        assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "two");
        let _ = app.update(Message::LiveSlideSelected(0));
        assert!(app.has_animation());
        let output = app.output.unwrap();
        let _ = app.update(Message::OutputDismissed);
        assert!(!app.has_animation());
        let _ = app.update(Message::WindowClosed(output));
        assert_eq!(app.output_state, OutputState::Show);
        assert_eq!(app.live_frame().body_opacity, 1.0);
    }
}

#[test]
fn modes_use_destination_options_and_show_uses_the_departing_mode_option() {
    use sdw_core::transition::{TransitionMode, TransitionSpec};
    for (start, destination, toggled) in [
        (OutputState::Show, OutputState::Black, false),
        (OutputState::Show, OutputState::Clear, true),
        (OutputState::Clear, OutputState::Black, true),
        (OutputState::Black, OutputState::Clear, false),
        (OutputState::Black, OutputState::Show, true),
        (OutputState::Clear, OutputState::Show, false),
    ] {
        let mut app = live_song();
        app.output = Some(window::Id::unique());
        let _ = app.update(Message::OutputStateChanged(start));
        app.settings.transitions.black = TransitionSpec {
            mode: TransitionMode::Fade,
            duration_ms: 1000,
        };
        app.settings.transitions.clear = TransitionSpec {
            mode: TransitionMode::Fade,
            duration_ms: 2000,
        };
        let command = if toggled {
            Message::OutputStateToggled(if destination == OutputState::Show {
                start
            } else {
                destination
            })
        } else {
            Message::OutputStateChanged(destination)
        };
        let _ = app.update(command);
        assert_eq!(app.output_state, destination);
        assert!(app.has_animation(), "{start:?} to {destination:?}");
        let now = std::time::Instant::now();
        let _ = app.update(Message::AnimationFrame(
            now + std::time::Duration::from_millis(1100),
        ));
        let uses_clear = destination == OutputState::Clear
            || (destination == OutputState::Show && start == OutputState::Clear);
        assert_eq!(app.has_animation(), uses_clear);
        let _ = app.update(Message::AnimationFrame(
            now + std::time::Duration::from_secs(3),
        ));
        assert!(!app.has_animation());
        assert_eq!(
            app.live_frame().body_opacity,
            if destination == OutputState::Show {
                1.0
            } else {
                0.0
            }
        );
    }
}

#[test]
fn go_live_retargets_the_frame_to_the_latest_preview_with_saved_slide_options() {
    let mut app = live_song();
    app.settings.transitions.slides = sdw_core::transition::TransitionSpec {
        mode: sdw_core::transition::TransitionMode::Fade,
        duration_ms: 1000,
    };
    let _ = app.update(Message::PreviewSlideSelected(2));
    let _ = app.update(Message::GoLive);
    assert_eq!(app.live.as_ref().unwrap().index(), 2);
    assert!(app.has_animation());
    assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "first");
    let _ = app.update(Message::PreviewSlideSelected(3));
    let _ = app.update(Message::GoLive);
    assert_eq!(app.live.as_ref().unwrap().index(), 3);
    let _ = app.update(Message::AnimationFrame(
        std::time::Instant::now() + std::time::Duration::from_secs(2),
    ));
    assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "second");
    assert!(!app.has_animation());
}

#[test]
fn live_navigation_samples_a_shared_fade_and_ignores_duplicate_targets() {
    let mut app = live_song();
    app.settings.transitions.slides = sdw_core::transition::TransitionSpec {
        mode: sdw_core::transition::TransitionMode::Fade,
        duration_ms: 1000,
    };
    let _ = app.update(Message::LiveSlideSelected(2));
    assert_eq!(app.live.as_ref().unwrap().index(), 2);
    assert!(app.has_animation());
    assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "first");
    let now = std::time::Instant::now();
    let _ = app.update(Message::AnimationFrame(
        now + std::time::Duration::from_millis(250),
    ));
    let opacity = app.live_frame().body_opacity;
    assert!(opacity > 0.45 && opacity < 0.55);
    let _ = app.update(Message::LiveSlideSelected(2));
    assert_eq!(app.live_frame().body_opacity, opacity);
    let _ = app.update(Message::AnimationFrame(
        now + std::time::Duration::from_secs(2),
    ));
    assert!(!app.has_animation());
    assert_eq!(app.live_frame().slide.unwrap().body.as_ref(), "chorus");
    assert_eq!(app.live_frame().body_opacity, 1.0);
}

#[test]
fn logo_mode_works_when_ready_and_live_with_shortcut_l() {
    let mut app = App::default();
    let output = window::Id::unique();
    app.output = Some(output);
    app.settings.output.logo_background = sdw_core::theme::Rgb::from_rgb8(18, 24, 30);

    let Some(toggle_logo) = super::shortcut(iced::keyboard::Key::Character("l".into())) else {
        panic!("expected L shortcut");
    };
    let _ = app.update(toggle_logo.clone());
    assert_eq!(app.output_state, OutputState::Logo);
    assert_eq!(app.live_frame().logo_opacity, 1.0);
    assert_eq!(app.live_frame().body_opacity, 0.0);
    assert_eq!(
        app.live_frame().background,
        app.settings.output.logo_background
    );
    assert!(app.captions.mode_hint.contains(t().slides.logo_ready_hint));

    let _ = app.update(toggle_logo.clone());
    assert_eq!(app.output_state, OutputState::Show);
    assert_eq!(app.live_frame().logo_opacity, 0.0);

    let mut app = live_song();
    app.output = Some(window::Id::unique());
    app.settings.transitions.logo = sdw_core::transition::TransitionSpec {
        mode: sdw_core::transition::TransitionMode::Fade,
        duration_ms: 400,
    };
    let _ = app.update(toggle_logo);
    assert_eq!(app.output_state, OutputState::Logo);
    assert!(app.has_animation());
    assert!(app.captions.mode_hint.contains("1"));
    assert!(!app.captions.mode_hint.contains(t().slides.logo_ready_hint));
}

#[test]
fn confirmed_section_shortcuts_cycle_without_changing_output_or_schedule() {
    let mut app = live_song();
    app.output_state = OutputState::Black;
    let revision = app.schedule.revision();
    for expected in [3, 0] {
        let _ = app.update(Message::SectionShortcutChecked(
            'v',
            app.modal_ticket,
            app.live_generation,
            false,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), expected);
    }
    assert_eq!(app.output_state, OutputState::Black);
    assert!(app.output.is_none());
    assert_eq!(app.schedule.revision(), revision);
}

#[test]
fn section_shortcuts_ignore_focused_inputs_and_stale_focus_results() {
    let mut app = live_song();
    for (ticket, generation, focused) in [
        (app.modal_ticket, app.live_generation, true),
        (app.modal_ticket.wrapping_add(1), app.live_generation, false),
        (app.modal_ticket, app.live_generation.wrapping_sub(1), false),
    ] {
        let _ = app.update(Message::SectionShortcutChecked(
            'v', ticket, generation, focused,
        ));
        assert_eq!(app.live.as_ref().unwrap().index(), 0);
    }
    app.open_modal(Modal::Unsaved(Pending::Quit));
    let _ = app.update(Message::SectionShortcutChecked(
        'v',
        app.modal_ticket,
        app.live_generation,
        false,
    ));
    assert_eq!(app.live.as_ref().unwrap().index(), 0);
}

fn alt_key(modifiers: iced::keyboard::Modifiers, repeat: bool) -> iced::Event {
    let key = iced::keyboard::Key::Character("v".into());
    iced::Event::Keyboard(iced::keyboard::Event::KeyPressed {
        modified_key: iced::keyboard::Key::Character("√".into()),
        key,
        physical_key: iced::keyboard::key::Physical::Code(iced::keyboard::key::Code::KeyV),
        location: iced::keyboard::Location::Standard,
        modifiers,
        text: None,
        repeat,
    })
}

#[test]
fn section_shortcut_events_require_exact_alt_without_repeat_or_capture() {
    use iced::event::Status;
    use iced::keyboard::Modifiers;
    let window = window::Id::unique();
    for (modifiers, repeat, status) in [
        (Modifiers::ALT, true, Status::Ignored),
        (Modifiers::ALT, false, Status::Captured),
        (Modifiers::ALT | Modifiers::CTRL, false, Status::Ignored),
        (Modifiers::ALT | Modifiers::SHIFT, false, Status::Ignored),
        (Modifiers::ALT | Modifiers::LOGO, false, Status::Ignored),
    ] {
        assert!(super::operator_shortcut(alt_key(modifiers, repeat), status, window).is_none());
    }
    assert!(matches!(
        super::operator_shortcut(alt_key(Modifiers::ALT, false), Status::Ignored, window),
        Some(Message::SectionShortcutRequested(id, 'V')) if id == window
    ));
}

#[test]
fn output_section_shortcuts_bypass_control_input_focus_but_respect_modals() {
    let mut app = live_song();
    let output = window::Id::unique();
    app.output = Some(output);
    app.control = Some(window::Id::unique());
    let _ = app.update(Message::SectionShortcutRequested(app.control.unwrap(), 'V'));
    assert_eq!(app.live.as_ref().unwrap().index(), 0);
    let _ = app.update(Message::SectionShortcutRequested(output, 'V'));
    assert_eq!(app.live.as_ref().unwrap().index(), 3);
    assert_eq!(&*app.captions.live_position, "4 / 4");
    app.open_modal(Modal::Unsaved(Pending::Quit));
    let _ = app.update(Message::SectionShortcutRequested(output, 'V'));
    assert_eq!(app.live.as_ref().unwrap().index(), 3);
}

#[test]
fn applied_labels_refresh_operator_rules_without_recompiling_live_or_source() {
    let mut app = live_song();
    let live = app.live.as_ref().unwrap().share();
    let revision = app.schedule.revision();
    let original_theme = app.live_theme.clone();
    let mut settings = app.settings.clone();
    settings.labels.rules[0].color = sdw_core::theme::Rgb::from_rgb8(250, 230, 30);
    settings.labels.rules[0].shortcut = Some('Z');
    let _ = app.apply_settings(settings);
    for index in [0, 1, 3] {
        let rule = crate::panes::label_rule(&live, index, &app.settings.labels).unwrap();
        assert_eq!(rule.color, sdw_core::theme::Rgb::from_rgb8(250, 230, 30));
    }
    let _ = app.update(Message::SectionShortcutChecked(
        'V',
        app.modal_ticket,
        app.live_generation,
        false,
    ));
    assert_eq!(app.live.as_ref().unwrap().index(), 0);
    let _ = app.update(Message::SectionShortcutChecked(
        'Z',
        app.modal_ticket,
        app.live_generation,
        false,
    ));
    assert_eq!(app.live.as_ref().unwrap().index(), 3);
    assert!(std::sync::Arc::ptr_eq(
        &live,
        &app.live.as_ref().unwrap().share()
    ));
    assert_eq!(app.schedule.revision(), revision);
    assert_eq!(app.live_theme, original_theme);
}

#[test]
fn plain_output_keys_and_clipboard_shortcuts_keep_their_behavior() {
    use iced::event::Status;
    use iced::keyboard::{Event, Key, Modifiers};
    let window = window::Id::unique();
    for (letter, expected) in [("b", OutputState::Black), ("c", OutputState::Clear)] {
        let mut key = alt_key(Modifiers::empty(), false);
        let iced::Event::Keyboard(Event::KeyPressed { key: character, .. }) = &mut key else {
            unreachable!();
        };
        *character = Key::Character(letter.into());
        assert!(matches!(
            super::operator_shortcut(key.clone(), Status::Ignored, window),
            Some(Message::OutputStateToggled(state)) if state == expected
        ));
        for modifier in [Modifiers::CTRL, Modifiers::LOGO] {
            let iced::Event::Keyboard(Event::KeyPressed { modifiers, .. }) = &mut key else {
                unreachable!();
            };
            *modifiers = modifier;
            assert!(super::operator_shortcut(key.clone(), Status::Ignored, window).is_none());
        }
    }
}

#[test]
fn section_shortcuts_leave_scripture_and_unknown_sections_unchanged() {
    let mut app = App::default();
    let mut deck = sdw_core::compile::song(
        &Song::new("Custom", "[Custom]\none\n[Verse 1]\ntwo", None),
        4,
    );
    assert!(crate::panes::label_rule(&deck, 0, &app.settings.labels).is_none());
    deck.kind = sdw_core::slide::ContentKind::Scripture;
    assert!(crate::panes::label_rule(&deck, 1, &app.settings.labels).is_none());
    assert!(crate::panes::label_rule(&deck, 0, &app.settings.labels).is_none());
    app.live = sdw_core::Presentation::new(std::sync::Arc::new(deck));
    let _ = app.update(Message::SectionShortcutChecked(
        'V',
        app.modal_ticket,
        app.live_generation,
        false,
    ));
    assert_eq!(app.live.as_ref().unwrap().index(), 0);
}

#[test]
fn focus_results_from_previous_live_and_closed_modals_are_discarded() {
    let mut app = live_song();
    let old_generation = app.live_generation;
    let _ = app.update(Message::GoLive);
    let _ = app.update(Message::SectionShortcutChecked(
        'V',
        app.modal_ticket,
        old_generation,
        false,
    ));
    assert_eq!(app.live.as_ref().unwrap().index(), 0);
    let old_ticket = app.modal_ticket;
    let _ = app.update(Message::ThemeRequested);
    let _ = app.update(Message::ModalDismissed);
    let _ = app.update(Message::SectionShortcutChecked(
        'V',
        old_ticket,
        app.live_generation,
        false,
    ));
    assert_eq!(app.live.as_ref().unwrap().index(), 0);
}

#[test]
fn new_without_changes_does_not_ask() {
    let mut app = App::default();

    let _ = app.update(Message::ScheduleNewRequested);

    assert!(app.modal.is_none());
}

#[test]
fn new_with_unsaved_changes_asks_for_confirmation() {
    let mut app = dirty_app();

    let _ = app.update(Message::ScheduleNewRequested);

    assert_eq!(pending(&app), Some(Pending::New));
    assert!(!app.schedule.is_empty());
}

#[test]
fn discard_runs_pending_action() {
    let mut app = dirty_app();
    let _ = app.update(Message::ScheduleNewRequested);

    let _ = app.update(Message::Unsaved(UnsavedChoice::Discard));

    assert!(app.modal.is_none());
    assert!(app.schedule.is_empty());
}

#[test]
fn cancel_keeps_schedule() {
    let mut app = dirty_app();
    let _ = app.update(Message::ScheduleNewRequested);

    let _ = app.update(Message::Unsaved(UnsavedChoice::Cancel));

    assert!(app.modal.is_none());
    assert!(!app.schedule.is_empty());
}

#[test]
fn cancelling_update_confirmation_keeps_the_dirty_schedule() {
    let mut app = dirty_app();

    let _ = app.guard(Pending::Update);
    assert_eq!(pending(&app), Some(Pending::Update));

    let _ = app.update(Message::Unsaved(UnsavedChoice::Cancel));
    assert!(app.modal.is_none());
    assert!(app.schedule.is_dirty());
    assert!(app.exit_handoff.lock().unwrap().is_none());
}

#[test]
fn another_save_completion_leaves_the_confirmed_update_pending() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.request_schedule_save(false, None);
    let old_id = app.schedule_save_id;
    let _ = app.update(Message::ScheduleSavePathChosen(old_id, None));
    let _ = app.request_schedule_save(false, Some(Pending::Update));

    let _ = app.update(Message::ScheduleSaved(
        old_id,
        app.schedule.revision(),
        Ok("other.sdw".into()),
    ));

    assert!(app.schedule.is_dirty());
    assert_eq!(app.schedule_save.unwrap().pending, Some(Pending::Update));
}

#[test]
fn update_waits_for_each_media_import_result() {
    let mut app = App::default();
    let _ = app.update(Message::MediaImportPicked(Some("first.mp4".into())));
    let _ = app.update(Message::MediaImportPicked(Some("second.mp4".into())));
    assert!(app.update_work_in_flight());

    let _ = app.update(Message::MediaImported(Err("first failed".into())));
    assert!(app.update_work_in_flight());
    let _ = app.update(Message::MediaImported(Err("second failed".into())));
    assert!(!app.update_work_in_flight());
}

#[test]
fn failed_schedule_save_cancels_update_restart() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.request_schedule_save(false, Some(Pending::Update));

    let _ = app.update(Message::ScheduleSaved(
        app.schedule_save_id,
        app.schedule.revision(),
        Err(crate::files::SaveFailure::Failed("save failed".into())),
    ));

    assert!(app.schedule_save.is_none());
    assert!(app.schedule.is_dirty());
    assert!(app.exit_handoff.lock().unwrap().is_none());
}

#[test]
fn save_confirmation_attaches_action_to_running_save() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.request_schedule_save(false, None);
    let id = app.schedule_save_id;
    let _ = app.update(Message::ScheduleNewRequested);
    let _ = app.update(Message::Unsaved(UnsavedChoice::Save));

    assert!(app.modal.is_none());
    assert_eq!(app.schedule_save.unwrap().pending, Some(Pending::New));
    assert_eq!(app.schedule_save_id, id);
    let _ = app.update(Message::ScheduleSaved(
        id,
        app.schedule.revision(),
        Ok("sunday.sdw".into()),
    ));
    assert!(app.schedule.is_empty());
}

#[test]
fn attached_action_does_not_discard_edits_made_after_save_started() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.request_schedule_save(false, None);
    let revision = app.schedule.revision();
    let _ = app.update(Message::ScheduleNewRequested);
    let _ = app.update(Message::Unsaved(UnsavedChoice::Save));
    app.schedule.remove(0);
    let _ = app.update(Message::ScheduleSaved(
        app.schedule_save_id,
        revision,
        Ok("sunday.sdw".into()),
    ));
    assert!(app.schedule.is_dirty());
    assert!(app.schedule_save.is_none());
}

#[test]
fn successful_save_continues_pending_action() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.update(Message::ScheduleNewRequested);
    let _ = app.update(Message::Unsaved(UnsavedChoice::Save));
    let revision = app.schedule.revision();

    let _ = app.update(Message::ScheduleSaved(
        app.schedule_save_id,
        revision,
        Ok(PathBuf::from("sunday.sdw")),
    ));

    assert!(app.schedule.is_empty());
}

#[test]
fn failed_save_cancels_pending_action() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.update(Message::ScheduleNewRequested);
    let _ = app.update(Message::Unsaved(UnsavedChoice::Save));
    let revision = app.schedule.revision();

    let _ = app.update(Message::ScheduleSaved(
        app.schedule_save_id,
        revision,
        Err(SaveFailure::Failed("broken".into())),
    ));

    assert!(!app.schedule.is_empty());
    assert!(app.schedule_save.is_none());
    assert_eq!(app.notices, [Notice::Failure("broken".into())]);
}

#[test]
fn taken_file_name_is_explained_with_a_save_as_banner() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.request_schedule_save(false, None);
    let revision = app.schedule.revision();

    let _ = app.update(Message::ScheduleSaved(
        app.schedule_save_id,
        revision,
        Err(SaveFailure::Taken("sunday.sdw".into())),
    ));

    assert!(matches!(&app.notices[..], [Notice::Taken(title)] if title.contains("sunday.sdw")));
    assert!(app.captions.status.starts_with(t().status.not_saved));
    assert!(app.schedule.is_dirty());
}

#[test]
fn enter_saves_from_the_unsaved_prompt() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.update(Message::ScheduleNewRequested);
    assert!(app.captions.unsaved_saved.contains(t().unsaved.never_saved));

    let _ = app.update(Message::ModalSubmitted);

    assert!(app.modal.is_none());
    assert_eq!(app.schedule_save.unwrap().pending, Some(Pending::New));
}

#[test]
fn new_schedule_says_what_stays_live() {
    let mut app = live_with_two_songs();

    let _ = app.update(Message::ScheduleNewRequested);
    let _ = app.update(Message::Unsaved(UnsavedChoice::Discard));

    assert!(app.schedule.is_empty());
    assert!(app.captions.status.starts_with(t().status.new_schedule));
    assert!(app.captions.status.contains("First"));
}

#[test]
fn saving_records_when_it_happened() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.request_schedule_save(false, None);
    let revision = app.schedule.revision();

    let _ = app.update(Message::ScheduleSaved(
        app.schedule_save_id,
        revision,
        Ok(PathBuf::from("sunday.sdw")),
    ));

    assert!(app.saved_at.is_some());
}

#[test]
fn cancelling_save_location_cancels_pending_action() {
    let mut app = dirty_app();
    app.control = Some(window::Id::unique());
    let _ = app.update(Message::ScheduleNewRequested);
    let _ = app.update(Message::Unsaved(UnsavedChoice::Save));

    let _ = app.update(Message::ScheduleSavePathChosen(app.schedule_save_id, None));

    assert!(app.schedule_save.is_none());
    assert!(!app.schedule.is_empty());
}

#[test]
fn closing_control_window_with_unsaved_changes_asks_for_confirmation() {
    let mut app = dirty_app();
    let control = window::Id::unique();
    app.control = Some(control);

    let _ = app.update(Message::WindowCloseRequested(control));

    assert_eq!(pending(&app), Some(Pending::Quit));
    assert_eq!(&*app.captions.unsaved_title, t().unsaved.quit_title);
    assert!(!app.captions.unsaved_body.is_empty());
    assert!(!app.captions.unsaved_file.is_empty());
    assert_eq!(&*app.captions.unsaved_saved, t().unsaved.never_saved);
}

#[test]
fn close_request_is_ignored_while_another_dialog_is_open() {
    let mut app = dirty_app();
    let control = window::Id::unique();
    app.control = Some(control);
    let _ = app.update(Message::ThemeRequested);

    let _ = app.update(Message::WindowCloseRequested(control));

    assert!(matches!(app.modal, Some(Modal::Theme(_))));
}

fn summaries(titles: &[&str]) -> Vec<SongSummary> {
    let mut library = Library::open_in_memory().unwrap();

    for title in titles {
        library.insert_song(&Song::new(title, "one", None)).unwrap();
    }

    library.search_songs("", usize::MAX).unwrap()
}

#[test]
fn enter_with_stale_result_waits_for_current_query() {
    let mut app = App {
        song_results: summaries(&["Allah Peduli"]),
        search: "kasih".into(),
        ..App::default()
    };

    let _ = app.update(Message::SearchSubmitted);

    assert!(app.pick_first_song);
}

#[test]
fn current_query_result_fulfils_pending_enter() {
    let mut app = App {
        search: "kasih".into(),
        ..App::default()
    };
    let _ = app.update(Message::SearchSubmitted);

    let _ = app.update(Message::SongsFound(
        "kasih".into(),
        Ok(summaries(&["Kasih"])),
    ));

    assert!(!app.pick_first_song);
    assert_eq!(&*app.song_results_query, "kasih");
}

#[test]
fn typing_again_cancels_pending_enter() {
    let mut app = App {
        search: "kas".into(),
        ..App::default()
    };
    let _ = app.update(Message::SearchSubmitted);

    let _ = app.update(Message::SearchChanged("kasih".into()));

    assert!(!app.pick_first_song);
}

#[test]
fn old_query_results_are_not_used() {
    let mut app = App {
        search: "kasih".into(),
        ..App::default()
    };

    let _ = app.update(Message::SongsFound("ka".into(), Ok(summaries(&["Kami"]))));

    assert!(app.song_results.is_empty());
}

fn library_song() -> (sdw_library::SongId, Song) {
    let mut library = Library::open_in_memory().unwrap();
    let song = Song::new("A", "one", None);
    let id = library.insert_song(&song).unwrap();

    (id, song)
}

#[test]
fn stale_editor_save_does_not_close_new_editor() {
    let (id, song) = library_song();
    let mut app = App::default();
    let _ = app.open_editor(Some(id), &song);
    let old_ticket = app.modal_ticket;
    let _ = app.update(Message::Editor(editor::Message::Save));
    let _ = app.update(Message::Editor(editor::Message::Cancel));
    let _ = app.update(Message::SongCreateRequested);

    let _ = app.update(Message::SongSaved(old_ticket, true, Ok((id, song))));

    assert!(matches!(app.modal, Some(Modal::Editor(_))));
}

#[test]
fn editor_save_closes_requesting_editor() {
    let (id, song) = library_song();
    let mut app = App::default();
    let _ = app.open_editor(Some(id), &song);
    let ticket = app.modal_ticket;

    let _ = app.update(Message::SongSaved(ticket, true, Ok((id, song))));

    assert!(app.modal.is_none());
}

#[test]
fn editor_apply_keeps_editor_open_and_records_origin() {
    let (id, song) = library_song();
    let mut app = App::default();
    let _ = app.open_editor(None, &Song::new("Draft", "one", None));
    let ticket = app.modal_ticket;

    let _ = app.update(Message::SongSaved(ticket, false, Ok((id, song))));

    let Some(Modal::Editor(editor)) = &mut app.modal else {
        panic!("editor should remain open after Apply");
    };
    let editor::Action::Save { origin, close, .. } = editor.update(editor::Message::Save) else {
        panic!("expected save action");
    };
    assert_eq!(origin, Some(id));
    assert!(close);
}

#[test]
fn loaded_song_does_not_replace_other_dialog() {
    let (id, song) = library_song();
    let mut app = App::default();
    let _ = app.update(Message::ThemeRequested);

    let _ = app.update(Message::SongEditLoaded(id, Ok(song)));

    assert!(matches!(app.modal, Some(Modal::Theme(_))));
}

#[test]
fn stale_theme_save_keeps_new_dialog_open_but_still_applies() {
    let mut app = App::default();
    let _ = app.update(Message::ThemeRequested);
    let old_ticket = app.modal_ticket;
    let _ = app.update(Message::Theme(crate::theme_dialog::Message::Cancel));
    let _ = app.update(Message::ThemeRequested);
    let mut settings = app.settings.clone();
    settings.styles.song.max_lines = 7;

    let _ = app.update(Message::SettingsSaved(
        old_ticket,
        true,
        Ok(Box::new(settings)),
    ));

    assert!(matches!(app.modal, Some(Modal::Theme(_))));
    assert_eq!(app.settings.styles.song.max_lines, 7);
}

#[test]
fn stale_editor_save_failure_is_reported_in_library() {
    let mut app = App::default();
    let _ = app.update(Message::ThemeRequested);
    let ticket = app.modal_ticket;
    let _ = app.update(Message::Theme(crate::theme_dialog::Message::Cancel));

    let _ = app.update(Message::SongSaved(ticket, true, Err("broken".into())));

    assert_eq!(app.library_error.as_deref(), Some("broken"));
}

#[test]
fn library_error_survives_other_successful_operations() {
    let mut app = App {
        search: "a".into(),
        library_error: Some("import failed".into()),
        ..App::default()
    };

    let _ = app.update(Message::SongsFound("a".into(), Ok(summaries(&["A"]))));
    let _ = app.update(Message::BibleDeleted(app.modal_ticket, Ok(())));

    assert_eq!(app.library_error.as_deref(), Some("import failed"));
}

#[test]
fn library_error_can_be_dismissed() {
    let mut app = App {
        library_error: Some("import failed".into()),
        ..App::default()
    };

    let _ = app.update(Message::LibraryErrorDismissed);

    assert!(app.library_error.is_none());
}

#[test]
fn library_open_failure_is_reported_clearly() {
    let mut app = App::default();

    let _ = app.update(Message::LibraryOpened(Err("disk full".into())));
    let _ = app.update(Message::SongLoaded(
        library_song().0,
        Err("disk full".into()),
    ));

    assert_eq!(
        app.library_unavailable.as_deref(),
        Some("disk full. Songs, Bibles and saved themes are unavailable; schedules still work.")
    );
    assert_eq!(app.notices, [Notice::Library]);
}

fn numbered_summaries(count: usize) -> Vec<SongSummary> {
    let titles: Vec<String> = (0..count).map(|index| format!("Song {index:03}")).collect();
    let titles: Vec<&str> = titles.iter().map(String::as_str).collect();

    summaries(&titles)
}

#[test]
fn results_are_truncated_only_beyond_limit() {
    let mut app = App::default();

    let _ = app.update(Message::SongsFound(
        "".into(),
        Ok(numbered_summaries(super::SONG_LIMIT)),
    ));
    assert!(!app.songs_truncated);
    assert_eq!(app.song_results.len(), super::SONG_LIMIT);

    let _ = app.update(Message::SongsFound(
        "".into(),
        Ok(numbered_summaries(super::SONG_LIMIT + 1)),
    ));
    assert!(app.songs_truncated);
    assert_eq!(app.song_results.len(), super::SONG_LIMIT);
}

#[test]
fn schedule_is_restored_from_recovery_file() {
    let mut app = App::default();

    let _ = app.update(Message::RecoveryLoaded(Ok(Some(vec![ScheduledItem::new(
        ScheduleItem::Song(Song::new("Recovered", "one", None)),
    )]))));

    assert_eq!(app.schedule.entries().len(), 1);
    assert!(app.schedule.is_recovered());
}

#[test]
fn recovery_does_not_overwrite_filled_schedule() {
    let mut app = dirty_app();

    let _ = app.update(Message::RecoveryLoaded(Ok(Some(vec![ScheduledItem::new(
        ScheduleItem::Song(Song::new("Recovered", "one", None)),
    )]))));

    assert!(!app.schedule.is_recovered());
    assert_eq!(&*app.schedule.entries()[0].deck().title, "A");
}

#[test]
fn discard_on_quit_drops_recovery() {
    let mut app = dirty_app();
    let control = window::Id::unique();
    app.control = Some(control);
    let _ = app.update(Message::WindowCloseRequested(control));

    let _ = app.update(Message::Unsaved(UnsavedChoice::Discard));

    assert!(app.schedule.is_empty());
    assert!(!app.schedule.is_dirty());
}

fn screen(id: u32, name: &str) -> Display {
    Display {
        id,
        backend_name: name.into(),
        physical_width: 1920,
        physical_height: 1080,
        name: name.into(),
        title: name.into(),
        resolution: "1920×1080".into(),
        detail: "1920×1080 · External".into(),
        origin: Point::ORIGIN,
        size: Size::new(1920.0, 1080.0),
        is_primary: false,
        is_builtin: false,
    }
}

fn app_on_air() -> App {
    let mut app = App::default();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "HDMI-1"),
        screen(2, "eDP-1"),
    ])));
    app.settings.output.monitor = Some(screen(1, "HDMI-1").preference());
    app.output = Some(window::Id::unique());
    app.output_display = Some(1);
    app
}

fn live_with_two_songs() -> App {
    let mut app = app_on_air();
    for title in ["First", "Second"] {
        app.schedule.push(
            ScheduleItem::Song(Song::new(title, "one\n\ntwo", None)),
            None,
            &app.settings.styles,
        );
    }
    app.schedule.select(0);
    let _ = app.update(Message::GoLive);
    app
}

#[test]
fn status_names_the_live_item_while_another_is_previewed() {
    let mut app = live_with_two_songs();
    assert!(
        app.captions
            .status
            .starts_with(&*fill(t().status.on_air, &[("screen", &"HDMI-1")]))
    );

    app.schedule.select(1);
    let _ = app.update(Message::SearchFocused);

    let preview = fill(t().status.preview, &[("title", &"Second")]);
    assert!(app.captions.status.ends_with(&*preview));
}

#[test]
fn black_and_clear_explain_how_to_return() {
    let mut app = live_with_two_songs();

    let _ = app.update(Message::OutputStateToggled(OutputState::Black));
    assert!(app.captions.status.starts_with(t().status.black));
    assert!(app.captions.live_position.starts_with(t().toolbar.black));
    assert!(app.captions.mode_hint.starts_with(t().slides.black_body));

    let _ = app.update(Message::OutputStateToggled(OutputState::Clear));
    assert!(app.captions.status.starts_with(t().status.clear));

    let _ = app.update(Message::OutputStateToggled(OutputState::Clear));
    assert!(app.captions.mode_hint.is_empty());
    assert_eq!(
        &*app.captions.live_position,
        fill(t().slides.position, &[("position", &1), ("total", &2)])
    );
}

#[test]
fn unplugged_output_screen_is_not_replaced_silently() {
    let mut app = app_on_air();

    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "eDP-1")])));

    assert_eq!(app.disconnected.as_deref(), Some("HDMI-1"));
    assert_eq!(app.selected, None);
    assert!(app.notices.contains(&Notice::Disconnected));
}

#[test]
fn reconnected_screen_is_selected_again() {
    let mut app = app_on_air();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "eDP-1")])));

    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(7, "HDMI-1"),
        screen(2, "eDP-1"),
    ])));

    assert_eq!(app.selected, Some(7));
    assert!(app.disconnected.is_none());
    assert!(!app.notices.contains(&Notice::Disconnected));
}

#[test]
fn picking_another_screen_clears_the_disconnect() {
    let mut app = app_on_air();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "eDP-1")])));

    let _ = app.update(Message::DisplaySelected(2));

    assert_eq!(app.selected, Some(2));
    assert!(app.disconnected.is_none());
}

#[test]
fn missing_or_ambiguous_remembered_monitor_prevents_startup_output() {
    for displays in [
        vec![screen(1, "Operator")],
        vec![screen(1, "Projector"), screen(2, "Projector")],
    ] {
        let mut app = App::default();
        let mut settings = sdw_core::Settings::default();
        settings.general.open_output_on_startup = true;
        settings.output.monitor = Some(screen(9, "Projector").preference());
        let _ = app.update(Message::LibraryOpened(Ok(Box::new(settings.into()))));
        let _ = app.update(Message::DisplaysLoaded(Ok(displays)));
        let _ = app.update(Message::ControlOpened);
        assert_eq!(app.selected, None);
        assert!(app.output.is_none());

        let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(3, "Projector")])));
        assert_eq!(app.selected, Some(3));
        assert!(app.output.is_none());
    }
}

#[test]
fn settings_cancel_discards_draft_and_waits_while_saving() {
    let mut app = App::default();
    let settings = app.settings.clone();
    let _ = app.update(Message::ThemeRequested);
    let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
    let _ = app.update(Message::ModalDismissed);
    assert!(app.modal.is_none());
    assert_eq!(app.settings, settings);

    let _ = app.update(Message::ThemeRequested);
    let ticket = app.modal_ticket;
    let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
    let _ = app.update(Message::Theme(crate::theme_dialog::Message::Apply));
    let _ = app.update(Message::ModalDismissed);
    assert!(matches!(app.modal, Some(Modal::Theme(_))));
    assert_eq!(app.settings, settings);
    let _ = app.update(Message::SettingsSaved(
        ticket,
        false,
        Err("disk full".into()),
    ));
    let Some(Modal::Theme(dialog)) = &mut app.modal else {
        panic!("settings dialog stays open after a failed save");
    };
    let crate::theme_dialog::Action::SaveSettings(saved, _) =
        dialog.update(crate::theme_dialog::Message::Apply)
    else {
        panic!("failed save permits retry");
    };
    assert_eq!(saved.styles.song.max_lines, 7);
}

#[test]
fn cancelled_settings_refresh_keeps_runtime_displays_and_output() {
    for result in [Ok(vec![screen(2, "eDP-1")]), Err("unavailable".into())] {
        let mut app = app_on_air();
        let displays = app.displays.clone();
        let output = app.output;
        let selected = app.selected;
        let _ = app.update(Message::ThemeRequested);
        let ticket = app.modal_ticket;
        let _ = app.update(Message::Theme(
            crate::theme_dialog::Message::RefreshDisplays,
        ));
        let _ = app.update(Message::ModalDismissed);

        let _ = app.update(Message::SettingsDisplaysLoaded(ticket, result));

        assert_eq!(app.displays, displays);
        assert_eq!(app.selected, selected);
        assert_eq!(app.output, output);
        assert_eq!(app.output_display, Some(1));
        assert!(app.disconnected.is_none());
        assert!(app.screens_error.is_none());
        assert!(app.modal.is_none());
    }
}

#[test]
fn stale_settings_refresh_preserves_newer_monitors_output_and_draft() {
    for result in [
        Ok(vec![screen(1, "HDMI-1"), screen(2, "eDP-1")]),
        Err("unavailable".into()),
    ] {
        let mut app = live_with_two_songs();
        let _ = app.update(Message::OutputStateChanged(OutputState::Black));
        let live = app.live.as_ref().unwrap().share();
        let theme = app.live_theme.clone();
        let _ = app.update(Message::ThemeRequested);
        let old_ticket = app.modal_ticket;
        let _ = app.update(Message::Theme(
            crate::theme_dialog::Message::RefreshDisplays,
        ));
        let _ = app.update(Message::ModalDismissed);
        let _ = app.update(Message::ThemeRequested);
        let ticket = app.modal_ticket;
        let _ = app.update(Message::Theme(
            crate::theme_dialog::Message::RefreshDisplays,
        ));
        let displays = vec![
            screen(1, "HDMI-1"),
            screen(2, "eDP-1"),
            screen(3, "Projector"),
        ];
        let _ = app.update(Message::SettingsDisplaysLoaded(
            ticket,
            Ok(displays.clone()),
        ));
        let old_output = app.output.unwrap();
        let _ = app.update(Message::DisplaySelected(3));
        let _ = app.update(Message::WindowClosed(old_output));
        let output = app.output;
        let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
        let _ = app.update(Message::Theme(
            crate::theme_dialog::Message::MonitorSelected(Some(3)),
        ));

        let _ = app.update(Message::SettingsDisplaysLoaded(old_ticket, result));

        assert_eq!(app.displays, displays);
        assert_eq!(app.selected, Some(3));
        assert_eq!(app.output, output);
        assert_eq!(app.output_display, Some(3));
        assert_eq!(app.output_state, OutputState::Black);
        assert_eq!(app.live_theme, theme);
        assert!(std::sync::Arc::ptr_eq(
            &live,
            &app.live.as_ref().unwrap().share()
        ));
        assert!(app.disconnected.is_none());
        assert!(app.screens_error.is_none());
        let Some(Modal::Theme(dialog)) = &mut app.modal else {
            panic!("stale refresh keeps the newer settings dialog open");
        };
        let crate::theme_dialog::Action::SaveSettings(saved, _) =
            dialog.update(crate::theme_dialog::Message::Apply)
        else {
            panic!("newer settings draft remains editable");
        };
        assert_eq!(saved.styles.song.max_lines, 7);
        assert_eq!(
            saved.output.monitor,
            Some(screen(3, "Projector").preference())
        );
    }
}

#[test]
fn stale_settings_refresh_and_save_keep_a_newer_draft() {
    let mut app = App::default();
    let _ = app.update(Message::ThemeRequested);
    let old_ticket = app.modal_ticket;
    let _ = app.update(Message::Theme(
        crate::theme_dialog::Message::RefreshDisplays,
    ));
    let _ = app.update(Message::ModalDismissed);
    let _ = app.update(Message::ThemeRequested);
    let _ = app.update(Message::Theme(crate::theme_dialog::Message::MaxLines(7)));
    let _ = app.update(Message::SettingsDisplaysLoaded(
        old_ticket,
        Err("unavailable".into()),
    ));
    let _ = app.update(Message::SettingsSaved(
        old_ticket,
        true,
        Ok(Box::new(app.settings.clone())),
    ));
    let Some(Modal::Theme(dialog)) = &mut app.modal else {
        panic!("stale callbacks keep the newer dialog open");
    };
    let crate::theme_dialog::Action::SaveSettings(saved, _) =
        dialog.update(crate::theme_dialog::Message::Apply)
    else {
        panic!("newer settings draft remains editable");
    };
    assert_eq!(saved.styles.song.max_lines, 7);
}

#[test]
fn settings_monitor_moves_wait_for_close_and_keep_live_state() {
    let mut app = live_with_two_songs();
    let old_output = app.output.unwrap();
    let live = app.live.as_ref().unwrap().share();
    let theme = app.live_theme.clone();
    let _ = app.update(Message::OutputStateChanged(OutputState::Black));
    let mut settings = app.settings.clone();
    settings.output.monitor = Some(screen(2, "eDP-1").preference());
    let _ = app.update(Message::SettingsSaved(0, false, Ok(Box::new(settings))));
    assert_eq!(app.output, Some(old_output));
    assert_eq!(app.output_display, Some(1));
    let _ = app.update(Message::WindowClosed(old_output));
    assert_eq!(app.output_display, Some(2));
    assert_eq!(app.output_state, OutputState::Black);
    assert_eq!(app.live_theme, theme);
    assert!(std::sync::Arc::ptr_eq(
        &live,
        &app.live.as_ref().unwrap().share()
    ));
}

#[test]
fn a_missing_move_target_cancels_reopening_output() {
    let mut app = live_with_two_songs();
    let old_output = app.output.unwrap();
    let _ = app.update(Message::DisplaySelected(2));
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
    let _ = app.update(Message::WindowClosed(old_output));
    assert!(app.output.is_none());
    assert_eq!(app.selected, None);
    assert!(!app.reopen_output);
}

#[test]
fn rapid_monitor_changes_and_explicit_close_do_not_open_two_outputs() {
    let mut app = app_on_air();
    let old_output = app.output.unwrap();
    let _ = app.update(Message::DisplaySelected(2));
    let _ = app.update(Message::DisplaySelected(1));
    assert_eq!(app.output, Some(old_output));
    let _ = app.update(Message::WindowClosed(old_output));
    assert_eq!(app.output_display, Some(1));
    let output = app.output.unwrap();
    let _ = app.update(Message::DisplaySelected(2));
    let _ = app.update(Message::OutputDismissed);
    let _ = app.update(Message::WindowClosed(output));
    assert!(app.output.is_none());
}

#[test]
fn unchanged_session_keeps_an_explicit_identical_monitor_selection() {
    let mut app = App::default();
    let displays = vec![screen(1, "Projector"), screen(2, "Projector")];
    let _ = app.update(Message::DisplaysLoaded(Ok(displays.clone())));
    let _ = app.update(Message::DisplaySelected(2));

    let _ = app.update(Message::DisplaysLoaded(Ok(displays)));

    assert_eq!(app.selected, Some(2));
    assert!(app.disconnected.is_none());
}

#[test]
fn a_reused_display_id_cannot_move_live_to_another_monitor() {
    let mut app = app_on_air();
    let output = app.output.unwrap();

    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "Replacement"),
        screen(2, "eDP-1"),
    ])));
    assert_eq!(app.disconnected.as_deref(), Some("HDMI-1"));
    let _ = app.update(Message::WindowClosed(output));

    assert_eq!(app.selected, None);
    assert!(app.output.is_none());
}

#[test]
fn advance_after_go_live_copies_the_current_preview_first() {
    let mut app = live_with_two_songs();
    app.settings.general.advance_after_go_live = true;
    let _ = app.update(Message::PreviewSlideSelected(1));
    let _ = app.update(Message::GoLive);

    assert_eq!(&*app.live.as_ref().unwrap().deck().title, "First");
    assert_eq!(app.live.as_ref().unwrap().index(), 1);
    assert!(app.is_live(&app.schedule.entries()[0]));
    assert_eq!(app.schedule.selected(), Some(1));
    let _ = app.update(Message::GoLive);
    assert_eq!(&*app.live.as_ref().unwrap().deck().title, "Second");
    assert_eq!(app.schedule.selected(), Some(1));
}

#[test]
fn moving_output_preserves_live_and_black_or_clear() {
    for state in [OutputState::Black, OutputState::Clear] {
        let mut app = live_with_two_songs();
        let live = app.live.as_ref().unwrap().share();
        let theme = app.live_theme.clone();
        let old_output = app.output.unwrap();
        let _ = app.update(Message::OutputStateChanged(state));

        let _ = app.update(Message::DisplaySelected(2));
        assert_eq!(app.output, Some(old_output));
        assert_eq!(app.output_display, Some(1));
        assert_eq!(
            app.settings.output.monitor,
            Some(screen(2, "eDP-1").preference())
        );
        let _ = app.update(Message::WindowClosed(old_output));

        assert_ne!(app.output, Some(old_output));
        assert_eq!(app.output_display, Some(2));
        assert_eq!(app.output_state, state);
        assert_eq!(app.live_theme, theme);
        assert!(std::sync::Arc::ptr_eq(
            &live,
            &app.live.as_ref().unwrap().share()
        ));
    }
}

#[test]
fn settings_apply_recompiles_preview_and_keeps_live_snapshot() {
    let mut app = live_with_two_songs();
    app.schedule
        .mark_saved(PathBuf::from("service.sdw"), app.schedule.revision());
    let _ = app.update(Message::LiveSlideSelected(1));
    let live = app.live.as_ref().unwrap().share();
    let live_theme = app.live_theme.clone();
    let source = app.schedule.items();
    let _ = app.update(Message::ThemeRequested);
    let ticket = app.modal_ticket;
    let mut settings = app.settings.clone();
    settings.styles.song.license = "CCLI 123".into();
    settings.output.layout.format = sdw_core::settings::CanvasFormat::Standard;
    let settings = settings.clamped();

    let _ = app.update(Message::SettingsSaved(
        ticket,
        false,
        Ok(Box::new(settings)),
    ));

    assert!(matches!(app.modal, Some(Modal::Theme(_))));
    assert_eq!(
        app.schedule.preview().unwrap().current().footer.as_deref(),
        Some("CCLI 123")
    );
    assert!(std::sync::Arc::ptr_eq(
        &live,
        &app.live.as_ref().unwrap().share()
    ));
    assert_eq!(app.live.as_ref().unwrap().index(), 1);
    assert_eq!(app.live_theme, live_theme);
    assert_eq!(app.schedule.items(), source);
    assert!(!app.schedule.is_dirty());

    let _ = app.update(Message::ModalDismissed);
    assert!(app.modal.is_none());
    assert_eq!(&*app.settings.styles.song.license, "CCLI 123");
}

#[test]
fn startup_uses_remembered_monitor_after_both_load_orders() {
    for preferences_first in [false, true] {
        let mut app = App::default();
        let remembered = screen(7, "Projector");
        let mut settings = sdw_core::Settings::default();
        settings.output.monitor = Some(remembered.preference());
        settings.general.open_output_on_startup = true;
        let preferences = Message::LibraryOpened(Ok(Box::new(settings.into())));
        let displays = Message::DisplaysLoaded(Ok(vec![screen(2, "Operator"), remembered]));
        let (first, second) = if preferences_first {
            (preferences, displays)
        } else {
            (displays, preferences)
        };

        let _ = app.update(first);
        let _ = app.update(second);
        assert_eq!(app.selected, Some(7));
        assert!(app.output.is_none());

        let _ = app.update(Message::ControlOpened);
        assert_eq!(app.output_display, Some(7));
        assert!(app.live.is_none());
        let output = app.output.unwrap();
        let _ = app.update(Message::OutputDismissed);
        let _ = app.update(Message::WindowClosed(output));
        let _ = app.update(Message::ControlOpened);
        assert!(app.output.is_none());
    }
}

#[test]
fn saved_song_shows_a_toast_that_adds_it() {
    let (id, song) = library_song();
    let mut app = App::default();
    let _ = app.open_editor(None, &song);
    let ticket = app.modal_ticket;

    let _ = app.update(Message::SongSaved(ticket, true, Ok((id, song))));
    assert_eq!(app.toast.as_ref().and_then(super::Toast::saved), Some(id));

    let _ = app.update(Message::ToastAccepted);
    assert!(app.toast.is_none());
}

#[test]
fn escape_cancels_the_unsaved_prompt() {
    let mut app = dirty_app();
    let _ = app.update(Message::ScheduleNewRequested);

    let _ = app.update(Message::ModalDismissed);

    assert!(app.modal.is_none());
    assert!(!app.schedule.is_empty());
}

#[test]
fn unplugging_one_of_two_identical_screens_is_detected() {
    let mut app = App::default();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "DELL P2419H"),
        screen(2, "DELL P2419H"),
    ])));
    app.output = Some(window::Id::unique());
    app.output_display = Some(1);

    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(2, "DELL P2419H")])));

    assert_eq!(app.disconnected.as_deref(), Some("DELL P2419H"));
    assert_eq!(app.selected, None);
}

#[test]
fn a_new_id_for_the_same_screen_keeps_the_output_on_it() {
    let mut app = app_on_air();
    app.selected = Some(1);

    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(9, "HDMI-1"),
        screen(2, "eDP-1"),
    ])));

    assert_eq!(app.output_display, Some(9));
    assert_eq!(app.selected, Some(9));
    assert!(app.disconnected.is_none());
}

#[test]
fn dragging_a_row_reorders_the_schedule() {
    let mut app = dirty_app();
    app.schedule.push(
        ScheduleItem::Song(Song::new("B", "two", None)),
        None,
        &app.settings.styles,
    );

    let _ = app.update(Message::DragStarted(1));
    let _ = app.update(Message::DragOver(0));
    let _ = app.update(Message::DragEnded);

    assert_eq!(&*app.schedule.entries()[0].deck().title, "B");
    assert_eq!(app.schedule.selected(), Some(0));
    assert!(app.drag.is_none());
}

#[test]
fn dragging_a_song_inserts_at_drop_target_and_ignores_drops_outside() {
    let mut app = dirty_app();
    app.schedule.push(
        ScheduleItem::Song(Song::new("C", "three", None)),
        None,
        &app.settings.styles,
    );
    let (id, song) = library_song();
    app.song_results = vec![SongSummary {
        id,
        title: song.title().into(),
    }];
    let control = window::Id::unique();
    let other = window::Id::unique();
    app.control = Some(control);
    app.control_width = 1280.0;
    app.control_height = 800.0;

    let _ = app.update(Message::SongDragStarted(id, iced::Point::new(500.0, 500.0)));
    assert!(matches!(
        app.drag,
        Some(super::Drag::Song { target: None, .. })
    ));

    let _ = app.update(Message::DragMoved(other, iced::Point::new(10.0, 10.0)));
    assert!(matches!(
        app.drag,
        Some(super::Drag::Song { cursor, .. }) if cursor == iced::Point::new(500.0, 500.0)
    ));

    let _ = app.update(Message::DragMoved(control, iced::Point::new(120.0, 140.0)));
    assert!(matches!(
        app.drag,
        Some(super::Drag::Song { cursor, .. }) if cursor == iced::Point::new(120.0, 140.0)
    ));
    let _ = app.update(Message::DragEnteredSchedule);
    assert!(matches!(
        app.drag,
        Some(super::Drag::Song {
            target: Some(2),
            ..
        })
    ));

    let _ = app.update(Message::SongDropTarget(Some(1)));
    let _ = app.update(Message::DragEnteredSchedule);
    assert!(matches!(
        app.drag,
        Some(super::Drag::Song {
            target: Some(1),
            ..
        })
    ));

    let _ = crate::panes::control::view(&app);

    let _ = app.update(Message::DragExitedSchedule);
    assert!(matches!(
        app.drag,
        Some(super::Drag::Song { target: None, .. })
    ));
    let _ = app.update(Message::DragEnded);
    assert!(app.drag.is_none());
    assert_eq!(app.schedule.entries().len(), 2);

    let _ = app.update(Message::SongDragStarted(id, iced::Point::new(500.0, 500.0)));
    let _ = app.update(Message::SongDropTarget(Some(1)));
    let _ = app.update(Message::DragEnded);
    assert!(app.drag.is_none());

    let _ = app.update(Message::SongInserted(1, id, Ok(song)));
    let titles: Vec<&str> = app
        .schedule
        .entries()
        .iter()
        .map(|entry| &*entry.deck().title)
        .collect();
    assert_eq!(titles, ["A", "A", "C"]);
    assert_eq!(app.schedule.selected(), Some(1));
    assert_eq!(app.schedule.entries()[1].origin(), Some(id));

    let _ = app.update(Message::SongInserted(0, id, Err("missing".into())));
    assert_eq!(app.library_error.as_deref(), Some("missing"));
}

#[test]
fn dragging_a_song_over_empty_schedule_and_cancelling_with_escape() {
    let mut app = App::default();
    let (id, song) = library_song();
    app.song_results = vec![SongSummary {
        id,
        title: song.title().into(),
    }];
    app.control_width = 1280.0;
    app.control_height = 800.0;

    let _ = app.update(Message::SongDragStarted(id, iced::Point::new(400.0, 500.0)));
    let _ = app.update(Message::DragEnteredSchedule);
    assert!(matches!(
        app.drag,
        Some(super::Drag::Song {
            target: Some(0),
            ..
        })
    ));
    let _ = crate::panes::control::view(&app);

    let _ = app.update(Message::OutputDismissed);
    assert!(app.drag.is_none());
}

#[test]
fn removing_a_row_can_be_undone() {
    let mut app = dirty_app();
    app.schedule.push(
        ScheduleItem::Song(Song::new("B", "two", None)),
        None,
        &app.settings.styles,
    );
    app.hovered_row = Some(1);
    let _ = app.update(Message::DragStarted(0));

    let _ = app.update(Message::SelectedRemoved);

    assert_eq!(app.schedule.entries().len(), 1);
    assert!(app.hovered_row.is_none());
    assert!(app.drag.is_none());
    assert!(matches!(app.toast, Some(super::Toast::Removed { .. })));

    let _ = app.update(Message::ToastAccepted);

    assert_eq!(&*app.schedule.entries()[0].deck().title, "A");
    assert_eq!(app.schedule.selected(), Some(0));
}

#[test]
fn live_item_stays_live_after_a_recompile() {
    let mut app = live_with_two_songs();
    let styles = app.settings.styles.clone();

    app.schedule.recompile(&styles);

    assert!(app.is_live(&app.schedule.entries()[0]));
    assert!(!app.is_live(&app.schedule.entries()[1]));
}

#[test]
fn a_plain_click_selects_without_moving() {
    let mut app = dirty_app();
    app.schedule.push(
        ScheduleItem::Song(Song::new("B", "two", None)),
        None,
        &app.settings.styles,
    );

    let _ = app.update(Message::DragStarted(0));
    let _ = app.update(Message::DragEnded);

    assert_eq!(&*app.schedule.entries()[0].deck().title, "A");
    assert_eq!(app.schedule.selected(), Some(0));
}

#[test]
fn bottom_library_tabs_and_control_view_render_at_compact_and_wide_widths() {
    let mut app = live_with_two_songs();
    let _ = app.update(Message::SongsCounted(Ok(1234)));
    assert_eq!(&*app.captions.song_count, "1,234");

    for width in [1120.0, 1480.0] {
        app.control_width = width;
        for tab in crate::LibraryTab::ALL {
            let _ = app.update(Message::LibraryTabSelected(tab));
            assert_eq!(app.library_tab, tab);
            let _ = crate::panes::control::view(&app);
        }
    }

    let _ = app.update(Message::OutputStateChanged(OutputState::Black));
    let _ = crate::panes::control::view(&app);
}

#[test]
fn splitter_drag_adjusts_and_clamps_split_ratio() {
    let mut app = live_with_two_songs();

    assert_eq!(app.split_portions(), (550, 450));

    let _ = app.update(Message::SplitResized(0.65));
    assert!((app.split_ratio() - 0.65).abs() < 0.001);

    let _ = app.update(Message::SplitResized(f32::NAN));
    assert!((app.split_ratio() - 0.65).abs() < 0.001);

    let _ = app.update(Message::SplitResized(1.5));
    assert!((app.split_ratio() - super::MAX_SPLIT).abs() < 0.001);

    let _ = app.update(Message::SplitResized(0.05));
    assert!((app.split_ratio() - super::MIN_SPLIT).abs() < 0.001);

    let _ = app.update(Message::SplitReset);
    assert!((app.split_ratio() - super::DEFAULT_SPLIT).abs() < 0.001);
    assert_eq!(app.split_portions(), (550, 450));
}

#[test]
fn pane_resize_adjusts_clamps_and_resets_main_panes() {
    use crate::panes::ResizablePane;

    assert!(!Message::SplitResized(0.6).refreshes_captions());
    assert!(!Message::SplitReset.refreshes_captions());
    assert!(!Message::PaneResized(ResizablePane::Schedule, 300.0).refreshes_captions());
    assert!(!Message::PaneReset(ResizablePane::Schedule).refreshes_captions());

    let mut app = live_with_two_songs();
    app.control_width = 1480.0;
    app.control_height = 920.0;

    let _ = app.update(Message::PaneResized(ResizablePane::Schedule, 340.0));
    let _ = app.update(Message::PaneResized(ResizablePane::Live, 430.0));
    let _ = app.update(Message::PaneResized(ResizablePane::LibrarySidebar, 310.0));

    let cols = app.columns();
    assert_eq!(cols.schedule, 340.0);
    assert_eq!(cols.live, 430.0);
    assert_eq!(cols.library_sidebar, 310.0);

    for tab in crate::LibraryTab::ALL {
        let _ = app.update(Message::LibraryTabSelected(tab));
        let _ = crate::panes::control::view(&app);
    }

    let _ = app.update(Message::PaneResized(ResizablePane::LibrarySidebar, 900.0));
    assert_eq!(app.columns().library_sidebar, 440.0);

    let _ = app.update(Message::PaneReset(ResizablePane::LibrarySidebar));
    assert_eq!(app.columns().library_sidebar, 240.0);
    let _ = app.update(Message::PaneReset(ResizablePane::Schedule));
    let _ = app.update(Message::PaneReset(ResizablePane::Live));
    assert_eq!(app.columns().schedule, 270.0);
    assert_eq!(app.columns().live, 360.0);
}

#[test]
fn single_click_previews_song_without_adding_to_schedule() {
    let mut app = App::default();
    let (id, song) = library_song();

    let _ = app.update(Message::SongPreviewed(id));
    let ticket = app.preview_ticket;
    assert!(app.song_click.is_some());

    let _ = app.update(Message::SongPreviewLoaded(
        ticket.saturating_sub(1),
        id,
        Ok(Song::new("Stale", "ignored", None)),
    ));
    assert!(app.schedule.preview().is_none());

    let _ = app.update(Message::SongPreviewLoaded(ticket, id, Ok(song)));
    assert!(app.schedule.is_empty());
    assert!(!app.schedule.is_dirty());
    assert_eq!(app.schedule.previewed_song(), Some(id));
    assert_eq!(
        app.schedule.preview().map(|preview| &*preview.deck().title),
        Some("A")
    );

    let _ = crate::panes::control::view(&app);
    let _ = app.update(Message::GoLive);
    assert!(app.schedule.is_empty());
    assert_eq!(app.live.as_ref().map(|live| &*live.deck().title), Some("A"));
}

#[test]
fn double_click_within_window_triggers_add_and_resets_click() {
    let mut app = App::default();
    let mut library = Library::open_in_memory().unwrap();
    let first = library.insert_song(&Song::new("A", "one", None)).unwrap();
    let second = library.insert_song(&Song::new("B", "two", None)).unwrap();

    let _ = app.update(Message::SongPreviewed(first));
    let first_ticket = app.preview_ticket;

    let _ = app.update(Message::SongPreviewed(second));
    assert_eq!(app.song_click.map(|(id, _)| id), Some(second));
    assert_eq!(app.preview_ticket, first_ticket + 1);

    let _ = app.update(Message::SongPreviewed(second));
    assert!(app.song_click.is_none());
    assert_eq!(app.preview_ticket, first_ticket + 2);
}

#[test]
fn schedule_context_menu_selects_row_or_targets_empty_space_and_renders() {
    let mut empty = App::default();
    let pos = iced::Point::new(50.0, 140.0);
    let _ = empty.update(Message::ScheduleContextMenu(None, pos));
    assert_eq!(empty.schedule_menu.map(|m| m.target), Some(None));
    let _ = empty.update(Message::ScheduleAddSubmenu(true));
    assert_eq!(empty.schedule_menu.map(|m| m.add_open), Some(true));
    let _ = crate::panes::control::view(&empty);

    let mut app = live_with_two_songs();
    let _ = app.update(Message::ScheduleContextMenu(Some(1), pos));
    assert_eq!(app.schedule.selected(), Some(1));
    assert_eq!(app.schedule_menu.map(|m| m.target), Some(Some(1)));
    let _ = crate::panes::control::view(&app);

    let _ = app.update(Message::ScheduleAddSubmenu(true));
    let _ = crate::panes::control::view(&app);

    let _ = app.update(Message::ScheduleContextMenu(None, pos));
    assert_eq!(app.schedule.selected(), Some(1));
    assert_eq!(app.schedule_menu.map(|m| m.target), Some(None));
    let _ = crate::panes::control::view(&app);

    let _ = app.update(Message::ScheduleContextMenu(Some(99), pos));
    assert_eq!(app.schedule.selected(), Some(1));
    assert_eq!(app.schedule_menu.map(|m| m.target), Some(None));

    let (id, song) = library_song();
    app.schedule
        .push(ScheduleItem::Song(song), Some(id), &app.settings.styles);
    let _ = app.update(Message::ScheduleContextMenu(Some(2), pos));
    assert_eq!(app.schedule_menu.map(|m| m.target), Some(Some(2)));
    assert_eq!(app.schedule.entries()[2].origin(), Some(id));
    let _ = crate::panes::control::view(&app);

    let _ = app.update(Message::MenuDismissed);
    assert!(app.schedule_menu.is_none());

    let _ = app.update(Message::SongCreateRequested);
    assert!(app.modal.is_some());
    let _ = app.update(Message::ScheduleContextMenu(Some(0), pos));
    assert!(app.schedule_menu.is_none());
}

#[test]
fn schedule_context_menu_actions_update_schedule_and_dismiss_menu() {
    let mut app = live_with_two_songs();
    let pos = iced::Point::new(60.0, 90.0);
    let original_live_key = app.live_entry;
    assert_eq!(original_live_key, Some(app.schedule.entries()[0].key()));

    let _ = app.update(Message::ScheduleContextMenu(Some(0), pos));
    let _ = app.update(Message::ScheduleDuplicated(0));
    assert!(app.schedule_menu.is_none());
    assert_eq!(app.schedule.entries().len(), 3);
    assert_eq!(app.schedule.selected(), Some(1));
    assert_eq!(&*app.schedule.entries()[1].deck().title, "First");
    assert_eq!(app.live_entry, original_live_key);
    assert_ne!(Some(app.schedule.entries()[1].key()), app.live_entry);

    let _ = app.update(Message::ScheduleContextMenu(Some(2), pos));
    let _ = app.update(Message::ScheduleMoved(2, 1));
    assert!(app.schedule_menu.is_none());
    assert_eq!(&*app.schedule.entries()[1].deck().title, "Second");
    assert_eq!(app.schedule.selected(), Some(1));

    let _ = app.update(Message::ScheduleContextMenu(Some(1), pos));
    let _ = app.update(Message::GoLive);
    assert!(app.schedule_menu.is_none());
    assert_eq!(
        app.live.as_ref().map(|live| &*live.deck().title),
        Some("Second")
    );

    let _ = app.update(Message::ScheduleContextMenu(Some(0), pos));
    let _ = app.update(Message::ScheduleRemoved(0));
    assert!(app.schedule_menu.is_none());
    assert_eq!(app.schedule.entries().len(), 2);

    let _ = app.update(Message::ScheduleContextMenu(None, pos));
    let _ = app.update(Message::ScheduleScriptureRequested);
    assert!(app.schedule_menu.is_none());
    assert_eq!(app.library_tab, crate::LibraryTab::Scripture);

    let _ = app.update(Message::ScheduleContextMenu(None, pos));
    let _ = app.update(Message::SearchFocused);
    assert!(app.schedule_menu.is_none());
    assert_eq!(app.library_tab, crate::LibraryTab::Songs);

    let _ = app.update(Message::ScheduleContextMenu(None, pos));
    let _ = app.update(Message::ScheduleSaveRequested);
    assert!(app.schedule_menu.is_none());

    let _ = app.update(Message::ScheduleContextMenu(None, pos));
    let _ = app.update(Message::MenuToggled(crate::Menu::Schedule));
    assert!(app.schedule_menu.is_none());
    assert_eq!(app.menu, Some(crate::Menu::Schedule));
}

#[test]
fn zoom_shortcuts_handle_layouts_and_ignore_alt() {
    use iced::event::Status;
    use iced::keyboard::{Event, Key, Location, Modifiers, key::Physical};

    use crate::Zoom;

    let window = window::Id::unique();
    let press = |key: &str, modified: &str, modifiers: Modifiers| {
        iced::Event::Keyboard(Event::KeyPressed {
            key: Key::Character(key.into()),
            modified_key: Key::Character(modified.into()),
            physical_key: Physical::Code(iced::keyboard::key::Code::Equal),
            location: Location::Standard,
            modifiers,
            text: None,
            repeat: false,
        })
    };

    assert!(matches!(
        super::operator_shortcut(
            press("=", "+", Modifiers::COMMAND | Modifiers::SHIFT),
            Status::Captured,
            window
        ),
        Some(Message::UiZoom(Zoom::In))
    ));
    assert!(matches!(
        super::operator_shortcut(press("=", "=", Modifiers::COMMAND), Status::Ignored, window),
        Some(Message::UiZoom(Zoom::In))
    ));
    assert!(matches!(
        super::operator_shortcut(
            press("-", "-", Modifiers::COMMAND),
            Status::Captured,
            window
        ),
        Some(Message::UiZoom(Zoom::Out))
    ));
    assert!(matches!(
        super::operator_shortcut(press("0", "0", Modifiers::COMMAND), Status::Ignored, window),
        Some(Message::UiZoom(Zoom::Reset))
    ));
    assert!(
        super::operator_shortcut(
            press("=", "+", Modifiers::COMMAND | Modifiers::ALT),
            Status::Ignored,
            window
        )
        .is_none()
    );
    assert!(matches!(
        super::modal_shortcut(
            press("=", "+", Modifiers::COMMAND | Modifiers::SHIFT),
            Status::Captured
        ),
        Some(Message::UiZoom(Zoom::In))
    ));
    assert!(matches!(
        super::modal_shortcut(press("s", "s", Modifiers::COMMAND), Status::Captured),
        Some(Message::SaveShortcut)
    ));
}

#[test]
fn ui_zoom_scales_only_control_window_and_debounces_save() {
    use crate::Zoom;

    let mut app = App::default();
    let control = window::Id::unique();
    let output = window::Id::unique();
    let splash = window::Id::unique();
    app.control = Some(control);
    app.control_width = 1480.0;
    app.control_height = 920.0;
    app.output = Some(output);
    app.splash = Some(splash);

    assert_eq!(app.scale_factor(control), 1.0);
    assert_eq!(app.scale_factor(output), 1.0);
    assert_eq!(app.scale_factor(splash), 1.0);

    let _ = app.update(Message::UiZoom(Zoom::In));
    assert_eq!(app.settings.general.ui_scale, 110);
    assert!((app.scale_factor(control) - 1.1).abs() < 0.001);
    assert!((app.control_width - 1480.0 / 1.1).abs() < 0.05);
    assert!((app.control_height - 920.0 / 1.1).abs() < 0.05);
    assert_eq!(app.scale_factor(output), 1.0);
    assert_eq!(app.scale_factor(splash), 1.0);
    assert_eq!(app.zoom_save_pending, Some(110));
    let stale_serial = app.zoom_save_serial;
    assert!(app.captions.status.contains("110"));

    let _ = app.update(Message::UiZoom(Zoom::In));
    assert_eq!(app.settings.general.ui_scale, 120);
    assert!((app.control_width - 1480.0 / 1.2).abs() < 0.05);
    assert!((app.control_height - 920.0 / 1.2).abs() < 0.05);
    assert_eq!(app.zoom_save_pending, Some(120));
    assert_ne!(app.zoom_save_serial, stale_serial);

    let _ = app.update(Message::ZoomSaveDue(stale_serial));
    assert_eq!(app.zoom_save_pending, Some(120));

    let _ = app.update(Message::ZoomSaveDue(app.zoom_save_serial));
    assert_eq!(app.zoom_save_pending, None);

    let _ = app.update(Message::UiZoom(Zoom::Reset));
    assert_eq!(app.settings.general.ui_scale, 100);
    assert_eq!(app.scale_factor(control), 1.0);
    assert_eq!(app.zoom_save_pending, Some(100));

    let _ = app.update(Message::ZoomSaveDue(app.zoom_save_serial));
    assert_eq!(app.zoom_save_pending, None);
    let serial_before_noop = app.zoom_save_serial;
    let _ = app.update(Message::UiZoom(Zoom::Reset));
    assert_eq!(app.zoom_save_pending, None);
    assert_eq!(app.zoom_save_serial, serial_before_noop);
}

#[test]
fn quitting_flushes_pending_ui_zoom_to_store() {
    use crate::{Store, Zoom};
    use std::fs;

    let dir = std::env::temp_dir().join(format!("sdw-quit-zoom-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let db = dir.join("library.db");

    let mut app = App {
        store: Store::spawn(db.clone()),
        ..App::default()
    };
    let control = window::Id::unique();
    app.control = Some(control);

    let _ = app.update(Message::UiZoom(Zoom::In));
    assert_eq!(app.zoom_save_pending, Some(110));

    let _ = app.update(Message::WindowCloseRequested(control));
    assert_eq!(app.zoom_save_pending, None);

    let library = Library::open(&db).unwrap();
    assert_eq!(library.settings().unwrap().general.ui_scale, 110);
    drop(library);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn settings_saved_preserves_newer_pending_zoom_and_syncs_theme_dialog() {
    use crate::{ThemeDialog, Zoom, theme_dialog};

    let mut app = App::default();
    app.open_modal(Modal::Theme(Box::new(ThemeDialog::settings(
        &app.settings,
        None,
        &app.displays,
    ))));
    let inflight = Box::new(app.settings.clone());

    let _ = app.update(Message::UiZoom(Zoom::In));
    assert_eq!(app.settings.general.ui_scale, 110);
    assert_eq!(app.zoom_save_pending, Some(110));

    let _ = app.update(Message::ZoomSaveDue(app.zoom_save_serial));
    assert_eq!(app.zoom_save_pending, None);

    let _ = app.update(Message::SettingsSaved(
        app.modal_ticket,
        false,
        Ok(inflight),
    ));
    assert_eq!(app.settings.general.ui_scale, 110);
    let Some(Modal::Theme(dialog)) = &mut app.modal else {
        panic!("expected settings dialog");
    };
    assert_eq!(
        dialog.update(theme_dialog::Message::CategorySelected(
            theme_dialog::Category::General,
        )),
        theme_dialog::Action::None
    );
    let theme_dialog::Action::SaveSettings(saved, false) =
        dialog.update(theme_dialog::Message::Apply)
    else {
        panic!("expected SaveSettings");
    };
    assert_eq!(saved.general.ui_scale, 110);
}

#[test]
fn splash_steps_advance_from_one_to_three_even_when_preloads_finish_early() {
    use super::Phase;

    let mut app = App::default();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
    let _ = app.update(Message::LibraryOpened(Ok(Box::default())));
    let _ = app.update(Message::RecoveryLoaded(Ok(None)));
    let _ = app.update(Message::FontsLoaded);
    let _ = app.update(Message::SplashOpened);

    assert_eq!(app.phase, Phase::Splash);
    assert_eq!(app.splash_status(), (t().app.checking_screens, 0));

    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.phase, Phase::Splash);
    assert_eq!(app.splash_status(), (t().app.opening_library, 1));

    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.phase, Phase::Splash);
    assert_eq!(app.splash_status(), (t().app.preparing_window, 2));

    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.phase, Phase::Operator);
    assert!(app.control.is_some());
}

#[test]
fn splash_waits_for_displays_library_snapshot_recovery_and_fonts_before_leaving() {
    use super::{Phase, startup_library};

    let mut library = Library::open_in_memory().unwrap();
    for index in 0..=super::SONG_LIMIT {
        library
            .insert_song(&Song::new(&format!("Song {index:03}"), "one", None))
            .unwrap();
    }
    let report = library
        .import_zefania(
            b"<XMLBIBLE><BIBLEBOOK bnumber=\"43\"><CHAPTER cnumber=\"3\">\
            <VERS vnumber=\"16\">one</VERS></CHAPTER></BIBLEBOOK></XMLBIBLE>"
                .as_slice(),
            "TB",
        )
        .unwrap();
    let snapshot = startup_library(&mut library).unwrap();

    let mut app = App::default();
    let _ = app.update(Message::SplashOpened);
    assert_eq!(app.splash_status(), (t().app.checking_screens, 0));

    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.splash_status(), (t().app.checking_screens, 0));

    let _ = app.update(Message::DisplaysLoaded(Ok(vec![screen(1, "HDMI-1")])));
    assert_eq!(app.splash_status(), (t().app.opening_library, 1));

    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.splash_status(), (t().app.opening_library, 1));

    let _ = app.update(Message::LibraryOpened(Ok(snapshot)));
    assert_eq!(app.splash_status(), (t().app.preparing_window, 2));
    assert!(app.songs_truncated);
    assert_eq!(app.song_results.len(), super::SONG_LIMIT);
    assert_eq!(app.song_count, Some(super::SONG_LIMIT + 1));
    assert_eq!(app.bible.bibles(), &[report.bible]);
    assert!(app.bible.index_target().is_none());

    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.phase, Phase::Splash);

    let _ = app.update(Message::RecoveryLoaded(Ok(None)));
    assert_eq!(app.phase, Phase::Splash);

    let _ = app.update(Message::FontsLoaded);
    assert_eq!(app.phase, Phase::Operator);
    assert!(app.control.is_some());
}

#[test]
fn unavailable_library_does_not_block_splash_progression() {
    use super::Phase;

    let mut app = App::default();
    let _ = app.update(Message::SplashOpened);
    let _ = app.update(Message::DisplaysLoaded(Err("no displays".into())));
    let _ = app.update(Message::LibraryOpened(Err("corrupt".into())));
    let _ = app.update(Message::RecoveryLoaded(Ok(None)));
    let _ = app.update(Message::FontsLoaded);

    assert_eq!(app.splash_status(), (t().app.checking_screens, 0));
    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.splash_status(), (t().app.opening_library, 1));
    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.splash_status(), (t().app.preparing_window, 2));
    let _ = app.update(Message::SplashElapsed);
    assert_eq!(app.phase, Phase::Operator);
}

#[test]
fn crash_notice_opens_report_dialog_and_clears_after_submission() {
    let mut app = App::default();
    let crash = super::CrashRecord {
        app_version: "0.1.0-beta.2".into(),
        os: "linux".into(),
        arch: "x86_64".into(),
        thread: "main".into(),
        location: Some("crates/app/src/main.rs:99:1".into()),
        panic_message: "panic in operator".into(),
        occurred_at: 1_700_000_000,
    };

    let _ = app.update(Message::CrashLoaded(Ok(Some(crash))));
    assert!(app.notices.contains(&Notice::Crash));
    assert!(app.pending_crash.is_some());

    let _ = app.update(Message::CrashReportRequested);
    assert!(matches!(&app.modal, Some(Modal::Report(report)) if report.is_crash()));
    let ticket = app.modal_ticket;

    let _ = app.update(Message::ReportSubmitted(ticket, true, Ok(())));
    assert!(app.modal.is_none());
    assert!(app.pending_crash.is_none());
    assert!(!app.notices.contains(&Notice::Crash));
    assert!(app.toast.is_some());
}

#[test]
fn media_preview_and_double_click_pick_update_preview_and_schedule() {
    let mut app = App::default();
    let sha = sdw_core::MediaHash::parse(
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
    )
    .unwrap();
    let ext = sdw_core::MediaExt::parse("mp4").unwrap();
    let summary = sdw_library::MediaSummary {
        id: sdw_library::MediaId(7),
        sha256: sha.clone(),
        kind: sdw_core::MediaKind::Video,
        title: std::sync::Arc::from("Motion Wave"),
        ext,
        width: Some(1920),
        height: Some(1080),
        duration_ms: Some(15_000),
        byte_size: 4096,
    };
    app.media_results.push(summary);

    let _ = app.update(Message::MediaPreviewed(sdw_library::MediaId(7)));
    assert_eq!(
        app.schedule.preview().map(|preview| preview.deck().kind),
        Some(sdw_core::slide::ContentKind::Media)
    );
    assert!(app.schedule.entries().is_empty());
    assert!(app.preview_media_missing);

    let _ = app.update(Message::MediaPreviewed(sdw_library::MediaId(7)));
    assert_eq!(app.schedule.entries().len(), 1);
    assert_eq!(
        app.schedule.entries()[0].deck().title.as_ref(),
        "Motion Wave"
    );
}

fn media_summary(id: i64, kind: MediaKind, digit: char) -> sdw_library::MediaSummary {
    sdw_library::MediaSummary {
        id: sdw_library::MediaId(id),
        sha256: sdw_core::MediaHash::parse(&digit.to_string().repeat(64)).unwrap(),
        kind,
        title: std::sync::Arc::from(format!("Media {id}")),
        ext: sdw_core::MediaExt::parse("png").unwrap(),
        width: None,
        height: None,
        duration_ms: None,
        byte_size: 1,
    }
}

fn background_of(summary: &sdw_library::MediaSummary) -> BackgroundMedia {
    BackgroundMedia::for_media(crate::media_engine::media_ref(summary)).unwrap()
}

#[test]
fn go_live_snapshots_the_item_background_before_the_theme_background() {
    let mut app = App::default();
    let global = background_of(&media_summary(1, MediaKind::Video, 'a'));
    let own = background_of(&media_summary(2, MediaKind::Image, 'b'));
    app.settings.styles.song.theme.background_media = Some(global.clone());
    app.schedule.load(
        PathBuf::from("bg.sdw"),
        vec![
            ScheduledItem::with_background(
                ScheduleItem::Song(Song::new("Own", "one", None)),
                Some(own.clone()),
            ),
            ScheduledItem::new(ScheduleItem::Song(Song::new("Global", "one", None))),
        ],
        &app.settings.styles,
    );

    app.schedule.select(0);
    let _ = app.update(Message::GoLive);
    assert_eq!(app.live_theme.background_media.as_ref(), Some(&own));
    assert_eq!(
        app.settings.styles.song.theme.background_media.as_ref(),
        Some(&global)
    );

    app.schedule.select(1);
    let _ = app.update(Message::GoLive);
    assert_eq!(app.live_theme.background_media.as_ref(), Some(&global));
}

fn media_drag_app() -> App {
    let mut app = dirty_app();
    app.schedule.push(
        ScheduleItem::Song(Song::new("B", "two", None)),
        None,
        &app.settings.styles,
    );
    app.media_results = vec![
        media_summary(1, MediaKind::Image, 'a'),
        media_summary(2, MediaKind::Video, 'b'),
        media_summary(3, MediaKind::Audio, 'c'),
    ];
    app.control = Some(window::Id::unique());
    app.control_width = 1280.0;
    app.control_height = 800.0;
    app
}

fn drag_media_onto(app: &mut App, id: i64, drop: Option<MediaDrop>) {
    let _ = app.update(Message::MediaDragStarted(
        sdw_library::MediaId(id),
        iced::Point::new(500.0, 500.0),
    ));
    let _ = app.update(Message::DragEnteredSchedule);
    let _ = app.update(Message::MediaDropTarget(drop));
    let _ = crate::panes::control::view(app);
    let _ = app.update(Message::DragEnded);
    assert!(app.drag.is_none());
}

#[test]
fn dropping_media_onto_an_item_sets_only_that_item_background() {
    let mut app = media_drag_app();
    let image = background_of(&app.media_results[0]);
    app.schedule.select(0);

    drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));

    assert_eq!(app.schedule.entries().len(), 2);
    assert_eq!(app.schedule.entries()[0].background(), None);
    assert_eq!(app.schedule.entries()[1].background(), Some(&image));
    assert_eq!(app.schedule.selected(), Some(1));
    assert_eq!(
        app.schedule.preview().unwrap().deck().background.as_ref(),
        Some(&image)
    );
    assert!(app.schedule.is_dirty());
    assert!(app.settings.styles.song.theme.background_media.is_none());
    assert!(matches!(app.toast, Some(super::Toast::Done(_))));
}

#[test]
fn dropping_media_between_items_inserts_a_media_item() {
    let mut app = media_drag_app();

    let _ = app.update(Message::MediaDragStarted(
        sdw_library::MediaId(2),
        iced::Point::new(500.0, 500.0),
    ));
    let _ = app.update(Message::DragEnteredSchedule);
    assert!(matches!(
        app.drag,
        Some(super::Drag::Media {
            target: Some(MediaDrop::Insert(2)),
            ..
        })
    ));
    let _ = app.update(Message::MediaDropTarget(Some(MediaDrop::Insert(1))));
    let _ = app.update(Message::DragEnded);

    let kinds: Vec<_> = app
        .schedule
        .entries()
        .iter()
        .map(|entry| entry.deck().kind)
        .collect();
    assert_eq!(
        kinds,
        [
            sdw_core::slide::ContentKind::Song,
            sdw_core::slide::ContentKind::Media,
            sdw_core::slide::ContentKind::Song,
        ]
    );
    assert!(
        app.schedule
            .entries()
            .iter()
            .all(|entry| entry.background().is_none())
    );
}

#[test]
fn media_drops_outside_the_schedule_or_onto_media_items_change_nothing() {
    let mut app = media_drag_app();

    let _ = app.update(Message::MediaDragStarted(
        sdw_library::MediaId(1),
        iced::Point::new(500.0, 500.0),
    ));
    let _ = app.update(Message::DragEnteredSchedule);
    let _ = app.update(Message::DragExitedSchedule);
    let _ = app.update(Message::DragEnded);
    assert_eq!(app.schedule.entries().len(), 2);
    assert!(
        !app.schedule
            .entries()
            .iter()
            .any(|entry| entry.background().is_some())
    );

    drag_media_onto(&mut app, 3, Some(MediaDrop::Background(0)));
    assert_eq!(app.schedule.entries()[0].background(), None);

    drag_media_onto(&mut app, 2, Some(MediaDrop::Insert(0)));
    drag_media_onto(&mut app, 1, Some(MediaDrop::Background(0)));
    assert_eq!(app.schedule.entries()[0].background(), None);
    assert_eq!(app.schedule.entries().len(), 3);
}

#[test]
fn clearing_an_item_background_falls_back_to_the_global_background() {
    let mut app = media_drag_app();
    let global = background_of(&app.media_results[1]);
    app.settings.styles.song.theme.background_media = Some(global.clone());
    drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));

    let _ = app.update(Message::ScheduleContextMenu(
        Some(1),
        iced::Point::new(40.0, 40.0),
    ));
    let _ = crate::panes::control::view(&app);
    let _ = app.update(Message::ScheduleBackgroundCleared(1));

    assert!(app.schedule_menu.is_none());
    assert_eq!(app.schedule.entries()[1].background(), None);
    let preview = app.schedule.preview().unwrap().deck();
    assert_eq!(
        preview.background_or(&app.settings.styles.song.theme),
        Some(&global)
    );

    let _ = app.update(Message::ScheduleBackgroundCleared(0));
    let _ = app.update(Message::ScheduleBackgroundCleared(99));
    assert!(
        app.schedule
            .entries()
            .iter()
            .all(|entry| entry.background().is_none())
    );
}

#[test]
fn dropping_the_same_background_again_still_selects_the_item() {
    let mut app = media_drag_app();
    let image = background_of(&app.media_results[0]);
    drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));
    app.schedule.select(0);
    app.toast = None;
    let revision = app.schedule.revision();

    drag_media_onto(&mut app, 1, Some(MediaDrop::Background(1)));

    assert_eq!(app.schedule.selected(), Some(1));
    assert_eq!(app.schedule.entries()[1].background(), Some(&image));
    assert_eq!(app.schedule.revision(), revision);
    assert!(matches!(app.toast, Some(super::Toast::Done(_))));

    app.schedule.select(0);
    app.toast = None;
    drag_media_onto(&mut app, 3, Some(MediaDrop::Background(1)));

    assert_eq!(app.schedule.selected(), Some(0));
    assert_eq!(app.schedule.entries()[1].background(), Some(&image));
    assert!(app.toast.is_none());
}

#[test]
fn deleting_media_from_the_library_clears_item_backgrounds_that_use_it() {
    let mut app = media_drag_app();
    drag_media_onto(&mut app, 1, Some(MediaDrop::Background(0)));
    drag_media_onto(&mut app, 2, Some(MediaDrop::Background(1)));
    let video = background_of(&app.media_results[1]);
    let deleted = app.media_results[0].clone();

    let _ = app.update(Message::MediaDeleted(Ok(Some(deleted))));

    assert_eq!(app.schedule.entries()[0].background(), None);
    assert_eq!(app.schedule.entries()[0].deck().background, None);
    assert_eq!(app.schedule.entries()[1].background(), Some(&video));
}

#[test]
fn a_new_item_background_reaches_the_projector_only_on_the_next_go_live() {
    let mut app = media_drag_app();
    let global = background_of(&app.media_results[1]);
    app.settings.styles.song.theme.background_media = Some(global.clone());
    app.schedule.select(0);
    let _ = app.update(Message::GoLive);
    assert_eq!(app.live_theme.background_media.as_ref(), Some(&global));

    drag_media_onto(&mut app, 1, Some(MediaDrop::Background(0)));
    assert_eq!(app.live_theme.background_media.as_ref(), Some(&global));
    assert_eq!(app.live.as_ref().unwrap().deck().background, None);

    let _ = app.update(Message::GoLive);
    let image = background_of(&app.media_results[0]);
    assert_eq!(app.live_theme.background_media.as_ref(), Some(&image));
}

#[test]
fn prepare_media_import_hashes_stores_cas_and_writes_webp_thumbnail() {
    let dir = std::env::temp_dir().join(format!("sdw-app-media-import-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let src = dir.join("AppIcon.png");
    let media_dir = dir.join("cas");
    let thumb_dir = dir.join("thumbs");
    std::fs::write(
        &src,
        include_bytes!("../../../assets/logo/png/app-icon-32.png"),
    )
    .unwrap();

    let prepared = crate::media_engine::prepare_media_import(
        &src,
        &media_dir,
        &thumb_dir,
        &Default::default(),
    )
    .unwrap();
    assert_eq!(prepared.kind, sdw_core::MediaKind::Image);
    assert_eq!(prepared.title.as_ref(), "AppIcon");
    assert_eq!(prepared.ext.as_str(), "png");
    assert_eq!((prepared.width, prepared.height), (Some(32), Some(32)));
    assert!(prepared.byte_size > 0);
    assert!(sdw_library::cas_file_path(&media_dir, &prepared.sha256, &prepared.ext).is_file());
    assert!(sdw_library::thumb_file_path(&thumb_dir, &prepared.sha256).is_file());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn media_view_menu_and_modes_render_cleanly_and_bible_empty_cta_opens_manager() {
    let mut app = App {
        control_width: 1280.0,
        ..App::default()
    };
    assert_eq!(app.media_view, MediaView::List);

    let all_modes = [
        MediaView::LargeIcons,
        MediaView::MediumIcons,
        MediaView::SmallIcons,
        MediaView::List,
        MediaView::Details,
    ];

    let _ = app.update(Message::LibraryTabSelected(LibraryTab::Media));

    for mode in all_modes {
        assert!(!Message::MediaViewChanged(mode).refreshes_captions());
        let _ = app.update(Message::MenuToggled(Menu::MediaView));
        assert_eq!(app.menu, Some(Menu::MediaView));
        let _ = crate::panes::control::view(&app);

        let _ = app.update(Message::MediaViewChanged(mode));
        assert_eq!(app.media_view, mode);
        assert!(app.menu.is_none());
        let _ = crate::panes::control::view(&app);
    }

    app.media_results = vec![
        media_summary(1, MediaKind::Image, 'a'),
        media_summary(2, MediaKind::Video, 'b'),
        media_summary(3, MediaKind::Audio, 'c'),
    ];
    for mode in all_modes {
        let _ = app.update(Message::MediaViewChanged(mode));
        let _ = crate::panes::control::view(&app);
    }

    let _ = app.update(Message::MenuToggled(Menu::MediaView));
    assert_eq!(app.menu, Some(Menu::MediaView));
    let _ = app.update(Message::LibraryTabSelected(LibraryTab::Songs));
    assert!(app.menu.is_none());

    assert!(app.modal.is_none());
    let _ = app.update(Message::Bible(crate::bible_tab::Message::ManageRequested));
    assert!(matches!(app.modal, Some(Modal::Bibles(_))));
}

#[test]
fn alerts_queue_visibility_modal_and_rendering() {
    use std::time::{Duration, Instant};

    use sdw_core::alert::{AlertMotion, AlertRepeat};

    let mut app = App {
        control_width: 1440.0,
        control_height: 900.0,
        ..App::default()
    };

    let _ = app.update(Message::AlertsRequested);
    assert!(matches!(app.modal, Some(Modal::Alerts(_))));

    let _ = app.update(Message::AlertDialog(
        crate::alerts::Message::BackgroundPicked(sdw_core::theme::Rgb::from_rgb8(153, 27, 27)),
    ));
    let _ = app.update(Message::AlertDialog(crate::alerts::Message::TextChanged(
        "First announcement".into(),
    )));
    let _ = app.update(Message::AlertDialog(crate::alerts::Message::Enqueue));
    assert!(app.alerts.is_active());
    assert_eq!(app.alerts.queued_len(), 0);
    assert_eq!(
        app.alerts.active().unwrap().background,
        Some(sdw_core::theme::Rgb::from_rgb8(153, 27, 27))
    );
    assert!(app.has_animation());

    let _ = app.update(Message::AlertDialog(
        crate::alerts::Message::MotionSelected(AlertMotion::Static),
    ));
    let _ = app.update(Message::AlertDialog(
        crate::alerts::Message::RepeatSelected(AlertRepeat::Times(1)),
    ));
    let _ = app.update(Message::AlertDialog(crate::alerts::Message::TextChanged(
        "Second static".into(),
    )));
    let _ = app.update(Message::AlertDialog(crate::alerts::Message::Enqueue));
    assert_eq!(app.alerts.queued_len(), 1);
    assert_eq!(
        app.alerts.active().unwrap().text.as_ref(),
        "First announcement"
    );

    let _ = app.update(Message::ModalDismissed);
    assert!(app.modal.is_none());
    assert!(app.alerts.is_active());

    for state in [
        OutputState::Show,
        OutputState::Clear,
        OutputState::Black,
        OutputState::Logo,
    ] {
        app.output_state = state;
        assert!(
            app.active_alert_view().is_some(),
            "alert should remain visible on {state:?}"
        );
    }

    let _ = crate::panes::control::view(&app);
    let _ = crate::render::output::view(
        app.live_frame(),
        app.live_backdrop(crate::media_engine::ViewportSlot::OutputWindow),
        app.active_alert_view(),
        app.scene_theme().layout,
    );

    app.settings.alerts.show_on_black = false;
    app.output_state = OutputState::Black;
    assert!(app.active_alert_view().is_none());
    app.output_state = OutputState::Logo;
    assert!(app.active_alert_view().is_some());

    let _ = app.update(Message::AlertStopped);
    assert_eq!(app.alerts.active().unwrap().text.as_ref(), "Second static");
    assert_eq!(app.alerts.queued_len(), 0);

    let _ = app.update(Message::AnimationFrame(
        Instant::now() + Duration::from_secs(1),
    ));
    assert!(!app.alerts.needs_frame(&app.settings.alerts));
    assert!(app.alerts.needs_hold_timer(&app.settings.alerts));

    let _ = app.update(Message::AlertStopped);
    assert!(!app.alerts.is_active());
    assert!(!app.has_animation());
    assert!(!app.alerts.needs_hold_timer(&app.settings.alerts));
}

fn app_with_foldback() -> (App, window::Id, window::Id) {
    let mut app = live_with_two_songs();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "HDMI-1"),
        screen(2, "eDP-1"),
        screen(3, "Stage TV"),
    ])));
    foldback(&mut app, FoldbackMessage::ScreenSelected(3));
    foldback(&mut app, FoldbackMessage::Open);
    let _ = app.update(Message::ModalDismissed);
    let output = app.output.unwrap();
    let stage = app.foldback.window.unwrap();
    (app, output, stage)
}

fn foldback(app: &mut App, message: FoldbackMessage) {
    let _ = app.update(Message::FoldbackRequested);
    let _ = app.update(Message::FoldbackDialog(message));
}

fn has_foldback_notice(app: &App) -> bool {
    app.notices.iter().any(|notice| {
        matches!(
            notice,
            Notice::FoldbackDisconnected(_) | Notice::FoldbackDisplaced
        )
    })
}

fn press_escape(app: &mut App, window: window::Id) {
    use iced::keyboard::{Event, Key, key::Named};
    let mut event = alt_key(iced::keyboard::Modifiers::empty(), false);
    let iced::Event::Keyboard(Event::KeyPressed { key, .. }) = &mut event else {
        unreachable!();
    };
    *key = Key::Named(Named::Escape);
    let message = super::operator_shortcut(event, iced::event::Status::Ignored, window).unwrap();
    let _ = app.update(message);
}

#[test]
fn stage_display_opens_next_to_the_projector_and_closes_on_its_own() {
    let (mut app, output, stage) = app_with_foldback();
    assert_ne!(output, stage);
    assert_eq!(app.foldback.display, Some(3));
    assert_eq!(app.output_display, Some(1));

    let _ = app.update(Message::WindowClosed(stage));
    assert!(app.foldback.window.is_none());
    assert_eq!(app.output, Some(output));

    foldback(&mut app, FoldbackMessage::Open);
    let stage = app.foldback.window.unwrap();
    let _ = app.update(Message::WindowClosed(output));
    assert!(app.output.is_none());
    assert_eq!(app.foldback.window, Some(stage));
    assert!(app.is_presenting());

    let _ = app.update(Message::WindowClosed(stage));
    assert!(!app.is_presenting());
}

#[test]
fn moving_the_stage_display_reopens_it_only_after_the_old_window_closed() {
    let (mut app, output, stage) = app_with_foldback();
    foldback(&mut app, FoldbackMessage::ScreenSelected(2));
    assert_eq!(app.foldback.window, Some(stage));
    let _ = app.update(Message::WindowClosed(stage));
    assert_eq!(app.foldback.display, Some(2));
    assert_ne!(app.foldback.window, Some(stage));
    assert_eq!(app.output, Some(output));
}

#[test]
fn the_projector_wins_a_shared_screen() {
    let (mut app, output, stage) = app_with_foldback();
    foldback(&mut app, FoldbackMessage::ScreenSelected(1));
    assert_eq!(app.foldback.selected, Some(3));

    let _ = app.update(Message::DisplaySelected(3));
    let _ = app.update(Message::WindowClosed(output));
    assert_eq!(app.output_display, Some(3));
    assert!(has_foldback_notice(&app));
    let _ = app.update(Message::WindowClosed(stage));
    assert!(app.foldback.window.is_none());

    foldback(&mut app, FoldbackMessage::Open);
    assert!(app.foldback.window.is_none());
}

#[test]
fn losing_one_screen_leaves_the_other_window_open() {
    let (mut app, output, stage) = app_with_foldback();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "HDMI-1"),
        screen(2, "eDP-1"),
    ])));
    assert!(has_foldback_notice(&app));
    assert!(app.disconnected.is_none());
    let _ = app.update(Message::WindowClosed(stage));
    assert!(app.foldback.window.is_none());
    assert_eq!(app.foldback.selected, None);
    assert_eq!(app.output, Some(output));

    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "HDMI-1"),
        screen(8, "Stage TV"),
    ])));
    assert_eq!(app.foldback.selected, Some(8));

    let (mut app, output, stage) = app_with_foldback();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(2, "eDP-1"),
        screen(3, "Stage TV"),
    ])));
    let _ = app.update(Message::WindowClosed(output));
    assert!(app.output.is_none());
    assert!(!has_foldback_notice(&app));
    assert_eq!(app.foldback.window, Some(stage));
}

#[test]
fn a_stage_display_can_follow_its_screen_to_a_new_id() {
    let (mut app, _, stage) = app_with_foldback();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "HDMI-1"),
        screen(9, "Stage TV"),
    ])));
    assert_eq!(app.foldback.window, Some(stage));
    assert_eq!(app.foldback.display, Some(9));
    assert_eq!(app.foldback.selected, Some(9));
}

#[test]
fn another_screen_with_the_same_id_does_not_become_the_stage_screen() {
    let (mut app, _, stage) = app_with_foldback();
    let _ = app.update(Message::DisplaysLoaded(Ok(vec![
        screen(1, "HDMI-1"),
        screen(3, "Spare monitor"),
    ])));
    let _ = app.update(Message::WindowClosed(stage));
    assert_eq!(app.foldback.selected, None);

    foldback(&mut app, FoldbackMessage::Open);
    assert!(app.foldback.window.is_none());
}

#[test]
fn a_settings_save_queued_earlier_keeps_the_newer_stage_screen() {
    let (mut app, _, _) = app_with_foldback();
    let inflight = Box::new(app.settings.clone());
    foldback(&mut app, FoldbackMessage::ScreenSelected(2));
    let picked = app.settings.foldback.clone();
    assert_ne!(inflight.foldback, picked);

    let _ = app.update(Message::SettingsSaved(
        app.modal_ticket,
        false,
        Ok(inflight),
    ));
    assert_eq!(app.settings.foldback, picked);
}

#[test]
fn escape_closes_only_the_window_it_was_pressed_in() {
    let (mut app, output, stage) = app_with_foldback();
    app.reopen_output = true;
    app.foldback.reopen = true;
    press_escape(&mut app, stage);
    assert!(app.reopen_output);
    assert!(!app.foldback.reopen);

    app.foldback.reopen = true;
    press_escape(&mut app, output);
    assert!(!app.reopen_output);
    assert!(app.foldback.reopen);
}

#[test]
fn section_shortcuts_work_from_the_stage_window() {
    let (mut app, _, stage) = app_with_foldback();
    app.schedule.push(
        ScheduleItem::Song(Song::new("S", "[Verse 1]\none\n\n[Chorus]\ntwo", None)),
        None,
        &app.settings.styles,
    );
    let last = app.schedule.entries().len() - 1;
    app.schedule.select(last);
    let _ = app.update(Message::GoLive);
    let _ = app.update(Message::SectionShortcutRequested(stage, 'c'));
    assert_eq!(app.foldback_view().slide.unwrap().body.as_ref(), "two");
}

#[test]
fn stage_lyrics_stay_visible_while_the_projector_hides_them() {
    let (mut app, output, _) = app_with_foldback();
    let body = app.foldback_view().slide.unwrap().body.clone();
    assert_eq!(app.foldback_view().projector_mode, None);
    for state in [OutputState::Black, OutputState::Clear, OutputState::Logo] {
        let _ = app.update(Message::OutputStateChanged(state));
        assert_eq!(app.foldback_view().slide.unwrap().body, body);
        assert!(app.foldback_view().projector_mode.is_some());
    }
    let _ = app.update(Message::WindowClosed(output));
    assert_eq!(app.foldback_view().projector_mode, None);
}

#[test]
fn stage_messages_replace_each_other_and_never_reach_the_projector() {
    let (mut app, _, _) = app_with_foldback();
    let fitted = app.foldback_view().fit;
    for text in ["  Ulangi   chorus ", "Lagu terakhir"] {
        foldback(&mut app, FoldbackMessage::TextChanged(text.into()));
        foldback(&mut app, FoldbackMessage::TextSent);
    }
    assert_eq!(app.foldback_view().message, Some("Lagu terakhir"));
    assert_ne!(app.foldback_view().fit, fitted);
    assert!(app.active_alert_view().is_none());

    foldback(&mut app, FoldbackMessage::TextCleared);
    assert_eq!(app.foldback_view().message, None);
    assert_eq!(app.foldback_view().fit, fitted);
}

#[test]
fn repeated_enter_in_the_minutes_field_never_pauses_or_resumes_the_timer() {
    use std::time::{Duration, Instant};

    let mut app = App::default();
    foldback(&mut app, FoldbackMessage::MinutesChanged("5".into()));
    for _ in 0..2 {
        let _ = app.update(Message::FoldbackDialog(FoldbackMessage::MinutesSubmitted));
        assert!(app.foldback.timer.is_running());
    }

    app.foldback.timer.reset();
    app.foldback
        .timer
        .start(Instant::now() - Duration::from_secs(3));
    let _ = app.update(Message::FoldbackDialog(FoldbackMessage::TimerToggled));
    let _ = app.update(Message::FoldbackDialog(FoldbackMessage::MinutesSubmitted));
    assert!(!app.foldback.timer.is_running());
}

#[test]
fn stage_timer_starts_only_with_valid_minutes_and_ticks_only_when_needed() {
    let mut app = App {
        phase: super::Phase::Operator,
        ..App::default()
    };
    let idle = app.subscription().units();

    foldback(&mut app, FoldbackMessage::MinutesChanged("0".into()));
    let _ = app.update(Message::FoldbackDialog(FoldbackMessage::TimerToggled));
    assert!(!app.foldback.timer.is_running());
    assert_eq!(app.subscription().units(), idle);
    assert_eq!(app.foldback_view().timer, None);

    foldback(&mut app, FoldbackMessage::MinutesChanged("5".into()));
    let _ = app.update(Message::FoldbackDialog(FoldbackMessage::TimerToggled));
    assert_eq!(app.foldback_view().timer, Some(("05:00", false)));
    assert_eq!(app.subscription().units(), idle + 1);
    let _ = app.update(Message::ModalDismissed);
    assert!(app.foldback.timer.is_running());
    assert_eq!(app.subscription().units(), idle);

    foldback(&mut app, FoldbackMessage::TimerReset);
    assert_eq!(app.subscription().units(), idle);

    let (mut app, _, stage) = app_with_foldback();
    app.phase = super::Phase::Operator;
    let open = app.subscription().units();
    let _ = app.update(Message::WindowClosed(stage));
    assert_eq!(app.subscription().units(), open - 1);
}

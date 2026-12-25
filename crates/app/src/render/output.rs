use iced::widget::{center, container};
use iced::{Color, Element};
use sdw_core::settings::OutputLayout;

use crate::message::Message;
use crate::render::alert::{self, ActiveAlertView};
use crate::render::slide::MediaBackdrop;
use crate::render::transition::{self, Frame};

pub fn view<'a>(
    frame: Frame<'a>,
    backdrop: MediaBackdrop<'a>,
    active_alert: Option<ActiveAlertView<'a>>,
    layout: OutputLayout,
) -> Element<'a, Message> {
    let stage = transition::stage_with_media(frame, backdrop);
    center(alert::layer(stage, active_alert, layout))
        .style(|_theme| container::Style {
            background: Some(Color::BLACK.into()),
            ..container::Style::default()
        })
        .into()
}

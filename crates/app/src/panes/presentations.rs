use iced::widget::{Column, button, column, container, row, space, text_input};
use iced::{Center, Element, Fill, Padding, Pixels};
use sdw_core::PresentationSource;
use sdw_library::PresentationSummary;

use crate::i18n::{Label, count, fill, t};
use crate::illustration::Illustration;
use crate::message::Message;
use crate::style::{self, Tone};
use crate::ui::{self, icon_button, label};
use crate::{App, icon};

pub const SEARCH: &str = "presentation-search";

pub fn sidebar(app: &App, enabled: bool) -> Element<'_, Message> {
    let all = filter_row(
        icon::FILE_TEXT,
        t().library.presentations_all,
        app.presentation_filter.is_none(),
        enabled.then_some(Message::PresentationFilterSelected(None)),
    );
    let custom = filter_row(
        icon::PENCIL,
        t().library.presentation_source_custom,
        app.presentation_filter == Some(PresentationSource::Custom),
        enabled.then_some(Message::PresentationFilterSelected(Some(
            PresentationSource::Custom,
        ))),
    );
    let pdf = filter_row(
        icon::FILE_TEXT,
        t().library.presentation_source_pdf,
        app.presentation_filter == Some(PresentationSource::Pdf),
        enabled.then_some(Message::PresentationFilterSelected(Some(
            PresentationSource::Pdf,
        ))),
    );
    let pptx = filter_row(
        icon::ROWS_3,
        t().library.presentation_source_pptx,
        app.presentation_filter == Some(PresentationSource::Pptx),
        enabled.then_some(Message::PresentationFilterSelected(Some(
            PresentationSource::Pptx,
        ))),
    );

    column![
        ui::eyebrow(t().library.presentations_heading),
        all,
        custom,
        pdf,
        pptx,
    ]
    .spacing(4)
    .width(Fill)
    .into()
}

fn filter_row<'a>(
    glyph: &'a str,
    text: &'a str,
    active: bool,
    on_press: Option<Message>,
) -> Element<'a, Message> {
    let color = if active { style::TEXT } else { style::TEXT_2 };
    button(
        row![
            icon::view(glyph, 13.0, color),
            label(
                text,
                12.5,
                if active {
                    style::SEMIBOLD
                } else {
                    style::MEDIUM
                },
                color,
            ),
        ]
        .spacing(8)
        .align_y(Center),
    )
    .width(Fill)
    .padding([6, 10])
    .on_press_maybe(on_press)
    .style(style::pressable(
        if active { Tone::Selected } else { Tone::Row },
        6.0,
    ))
    .into()
}

pub fn body(app: &App, enabled: bool) -> Element<'_, Message> {
    if !enabled {
        return container(ui::empty(
            icon::DATABASE,
            false,
            t().library.unavailable_title,
            Some(t().library.unavailable_body),
        ))
        .center(Fill)
        .into();
    }

    let search = text_input(t().library.presentation_search, &app.presentation_search)
        .id(SEARCH)
        .size(Pixels(13.0))
        .on_input(Message::PresentationSearchChanged)
        .on_submit(Message::PresentationSearchChanged(
            app.presentation_search.clone(),
        ))
        .padding([6, 10])
        .style(style::field);

    let list: Element<'_, Message> = if app.presentation_results.is_empty() {
        let query = app.presentation_search.trim();
        if !query.is_empty() {
            let title = fill(t().library.presentation_no_match, &[("query", &query)]);
            container(
                column![
                    Illustration::Search.view(112.0, 70.0),
                    iced::widget::text(title)
                        .size(14.0)
                        .font(style::SEMIBOLD)
                        .color(style::TEXT),
                    label(
                        t().library.presentations_empty_body,
                        12.5,
                        style::INTER,
                        style::TEXT_3,
                    ),
                ]
                .spacing(8)
                .align_x(Center),
            )
            .center(Fill)
            .into()
        } else {
            ui::empty_state(
                Illustration::Media.view(112.0, 70.0),
                t().library.presentations_empty_title,
                Some(t().library.presentations_empty_body),
                None,
            )
        }
    } else {
        let rows = app
            .presentation_results
            .iter()
            .fold(Column::new().spacing(2), |col, item| {
                col.push(presentation_row(item))
            });
        ui::scroll(rows).height(Fill).into()
    };

    let hint = label(
        t().library.presentation_hint,
        11.5,
        style::INTER,
        style::TEXT_3,
    );

    column![search, list, hint].spacing(10).height(Fill).into()
}

fn presentation_row(item: &PresentationSummary) -> Element<'_, Message> {
    let slides = count(
        item.slide_count,
        t().slides.count_one,
        t().slides.count_other,
    );
    let meta = format!("{} · {slides}", item.source.label());

    let content = row![
        icon::view(icon::FILE_TEXT, 14.0, style::TEXT_3),
        column![
            label(&item.title, 13.0, style::MEDIUM, style::TEXT),
            iced::widget::text(meta)
                .size(11.5)
                .font(style::INTER)
                .color(style::TEXT_3),
        ]
        .spacing(2)
        .width(Fill),
        space::horizontal(),
        ui::hint(
            icon_button(
                icon::PLUS,
                style::TEXT_2,
                26.0,
                Some(Message::PresentationPicked(item.id)),
            ),
            t().library.add,
        ),
        ui::hint(
            icon_button(
                icon::TRASH_2,
                style::TEXT_3,
                26.0,
                Some(Message::PresentationDeleteRequested(item.id)),
            ),
            t().common.delete,
        ),
    ]
    .spacing(10)
    .align_y(Center);

    button(content)
        .width(Fill)
        .padding(Padding {
            top: 7.0,
            right: 8.0,
            bottom: 7.0,
            left: 10.0,
        })
        .on_press(Message::PresentationPreviewed(item.id))
        .style(style::pressable(Tone::Row, 6.0))
        .into()
}

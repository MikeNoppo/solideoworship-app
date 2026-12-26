use iced::widget::{Column, button, column, container, row};
use iced::{Center, Element, Fill, Padding};
use sdw_core::bible::{Reference, ReferenceError};
use sdw_library::VerseHit;

use super::{Message, centered};
use crate::i18n::{count, fill, t};
use crate::icon;
use crate::illustration::Illustration;
use crate::style::{self, Tone};
use crate::ui::{self, action, label};
use crate::work::Outcome;

pub const SEARCH_LIMIT: usize = 100;

const MIN_LETTERS: usize = 3;
const QUOTES: &[char] = &['"', '\u{201c}', '\u{201d}'];

pub(super) struct Search {
    pub query: Box<str>,
    pub is_pending: bool,
    pub open_when_found: bool,
    pub hits: Vec<Hit>,
    pub total: Box<str>,
    is_truncated: bool,
    no_hits_title: Box<str>,
    no_hits_body: Box<str>,
    failed: Option<Box<str>>,
}

pub(super) struct Hit {
    pub reference: Box<str>,
    text: Box<str>,
}

pub(super) fn is_quoted(input: &str) -> bool {
    input.trim_start().starts_with(QUOTES)
}

pub(super) fn can_search(text: &str) -> bool {
    text.chars()
        .filter(|character| character.is_alphabetic())
        .count()
        >= MIN_LETTERS
}

pub(super) fn text_query<'a>(
    input: &'a str,
    reference: &Result<Reference, ReferenceError>,
) -> Option<&'a str> {
    let is_text = is_quoted(input) || matches!(reference, Err(ReferenceError::UnknownBook(_)));
    let query = input.trim().trim_matches(QUOTES).trim();

    (is_text && can_search(query)).then_some(query)
}

impl Search {
    pub fn new(query: &str, previous: Option<Self>) -> Self {
        let (hits, total, is_truncated) = previous
            .map(|previous| (previous.hits, previous.total, previous.is_truncated))
            .unwrap_or_default();

        Self {
            query: query.into(),
            is_pending: true,
            open_when_found: false,
            hits,
            total,
            is_truncated,
            no_hits_title: Box::default(),
            no_hits_body: Box::default(),
            failed: None,
        }
    }

    pub fn has_failed(&self) -> bool {
        self.failed.is_some()
    }

    pub fn finish(&mut self, result: Outcome<Vec<VerseHit>>, bible: &str) {
        self.is_pending = false;
        self.failed = None;
        self.hits.clear();
        self.is_truncated = false;

        match result {
            Ok(mut hits) => {
                self.is_truncated = hits.len() > SEARCH_LIMIT;
                hits.truncate(SEARCH_LIMIT);
                self.hits = hits
                    .into_iter()
                    .map(|hit| Hit {
                        reference: hit.reference.to_string().into_boxed_str(),
                        text: hit.text,
                    })
                    .collect();
            }
            Err(error) => self.failed = Some(error),
        }

        self.total = count(
            self.hits.len(),
            t().common.verses_one,
            t().common.verses_other,
        );

        if self.hits.is_empty() {
            self.no_hits_title =
                fill(t().bible.no_hits_title, &[("query", &self.query)]).into_boxed_str();
            self.no_hits_body = fill(t().bible.no_hits_body, &[("bible", &bible)]).into_boxed_str();
        }
    }

    pub fn view(&self) -> Element<'_, Message> {
        if let Some(error) = &self.failed {
            return centered(ui::empty_with(
                ui::error_badge(icon::CIRCLE_ALERT),
                t().bible.search_failed,
                Some(error),
            ));
        }

        if self.hits.is_empty() {
            let title = if self.is_pending {
                t().status.looking_up
            } else {
                &self.no_hits_title
            };
            let body = (!self.is_pending).then_some(&*self.no_hits_body);

            return centered(ui::empty_state(
                Illustration::Search.view(98.0, 62.0),
                title,
                body,
                Some(
                    action(
                        Tone::Secondary,
                        None,
                        t().library.clear,
                        None,
                        Some(Message::InputChanged(String::new())),
                    )
                    .into(),
                ),
            ));
        }

        let rows = self
            .hits
            .iter()
            .enumerate()
            .fold(Column::new().spacing(2), |list, (index, hit)| {
                list.push(hit_row(index, hit))
            });

        let (glyph, footer) = if self.is_truncated {
            (icon::INFO, t().bible.hits_truncated)
        } else {
            (icon::CORNER_DOWN_LEFT, t().bible.hits_hint)
        };

        column![
            ui::scroll(rows).height(Fill),
            container(ui::note(glyph, footer, style::TEXT_3)).padding(Padding::ZERO.left(10)),
        ]
        .spacing(8)
        .height(Fill)
        .into()
    }
}

fn hit_row(index: usize, hit: &Hit) -> Element<'_, Message> {
    let is_top = index == 0;

    button(
        column![
            row![label(&hit.reference, 12.0, style::SEMIBOLD, style::TEXT).width(Fill)]
                .push(is_top.then(|| icon::view(icon::CORNER_DOWN_LEFT, 12.0, style::TEXT_3)))
                .align_y(Center),
            label(&hit.text, 13.0, style::INTER, style::TEXT_2)
                .line_height(1.45)
                .width(Fill),
        ]
        .spacing(2),
    )
    .width(Fill)
    .padding([7, 12])
    .on_press(Message::HitSelected(index))
    .style(style::pressable(
        if is_top { Tone::Highlighted } else { Tone::Row },
        6.0,
    ))
    .into()
}

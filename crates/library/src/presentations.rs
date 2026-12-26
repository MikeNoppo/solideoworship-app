use rusqlite::{OptionalExtension, Row};
use sdw_core::theme::Rgb;
use sdw_core::{
    MediaFit, PresentationDoc, PresentationSlide, PresentationSource, ShapeKind, SlideElement,
};
use serde::{Deserialize, Serialize};

use crate::settings::{BackgroundMediaDto, MediaRefDto};
use crate::songs::{
    SlideBoxDto, SlideFormatDto, decode_box_format, decode_format, decode_text_format,
    encode_box_format, encode_format, encode_text_format, match_expression,
};
use crate::{Error, Library};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct PresentationId(pub i64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresentationSummary {
    pub id: PresentationId,
    pub title: Box<str>,
    pub source: PresentationSource,
    pub slide_count: usize,
}

impl Library {
    pub fn search_presentations(
        &self,
        query: &str,
        source: Option<PresentationSource>,
        limit: usize,
    ) -> Result<Vec<PresentationSummary>, Error> {
        let limit = i64::try_from(limit).unwrap_or(i64::MAX);
        let source_str = source.map(PresentationSource::as_str);

        let summaries = match match_expression(query) {
            Some(expression) => match source_str {
                Some(kind) => self
                    .conn
                    .prepare_cached(
                        "SELECT p.id, p.title, p.source_kind, p.slide_count
                         FROM presentations_fts
                         JOIN presentations p ON p.id = presentations_fts.rowid
                         WHERE presentations_fts MATCH ?1 AND p.source_kind = ?2
                         ORDER BY bm25(presentations_fts), p.title COLLATE NOCASE
                         LIMIT ?3",
                    )?
                    .query_map((expression, kind, limit), read_summary)?
                    .collect::<Result<_, _>>()?,
                None => self
                    .conn
                    .prepare_cached(
                        "SELECT p.id, p.title, p.source_kind, p.slide_count
                         FROM presentations_fts
                         JOIN presentations p ON p.id = presentations_fts.rowid
                         WHERE presentations_fts MATCH ?1
                         ORDER BY bm25(presentations_fts), p.title COLLATE NOCASE
                         LIMIT ?2",
                    )?
                    .query_map((expression, limit), read_summary)?
                    .collect::<Result<_, _>>()?,
            },
            None => match source_str {
                Some(kind) => self
                    .conn
                    .prepare_cached(
                        "SELECT id, title, source_kind, slide_count
                         FROM presentations
                         WHERE source_kind = ?1
                         ORDER BY title COLLATE NOCASE
                         LIMIT ?2",
                    )?
                    .query_map((kind, limit), read_summary)?
                    .collect::<Result<_, _>>()?,
                None => self
                    .conn
                    .prepare_cached(
                        "SELECT id, title, source_kind, slide_count
                         FROM presentations
                         ORDER BY title COLLATE NOCASE
                         LIMIT ?1",
                    )?
                    .query_map([limit], read_summary)?
                    .collect::<Result<_, _>>()?,
            },
        };

        Ok(summaries)
    }

    pub fn presentation_count(&self) -> Result<usize, Error> {
        let count: i64 = self
            .conn
            .prepare_cached("SELECT COUNT(*) FROM presentations")?
            .query_row([], |row| row.get(0))?;

        Ok(usize::try_from(count).unwrap_or(0))
    }

    pub fn presentation(&self, id: PresentationId) -> Result<PresentationDoc, Error> {
        self.conn
            .query_row(
                "SELECT title, source_kind, slides_json, format
                 FROM presentations
                 WHERE id = ?1",
                [id.0],
                |row| {
                    let title: String = row.get(0)?;
                    let source_kind: String = row.get(1)?;
                    let slides_json: String = row.get(2)?;
                    let format_json: Option<String> = row.get(3)?;

                    let source = PresentationSource::parse(&source_kind)
                        .unwrap_or(PresentationSource::Custom);
                    let slides = serde_json::from_str::<Vec<PresentationSlideDto>>(&slides_json)
                        .map(decode_presentation_slides)
                        .unwrap_or_default();
                    let doc = PresentationDoc::new(&title, source, slides);
                    Ok(
                        match format_json
                            .as_deref()
                            .and_then(|json| serde_json::from_str::<SlideFormatDto>(json).ok())
                            .map(decode_format)
                        {
                            Some(format) => doc.with_format(format),
                            None => doc,
                        },
                    )
                },
            )
            .optional()?
            .ok_or(Error::NotFound)
    }

    pub fn insert_presentation(&mut self, doc: &PresentationDoc) -> Result<PresentationId, Error> {
        if doc.title().is_empty() {
            return Err(Error::EmptyTitle);
        }
        let slides_dto = encode_presentation_slides(doc.slides());
        let slides_json = serde_json::to_string(&slides_dto)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
        let format_json = doc
            .format()
            .and_then(encode_format)
            .and_then(|dto| serde_json::to_string(&dto).ok());
        let slide_count = i64::try_from(doc.slides().len()).unwrap_or(i64::MAX);

        self.conn.execute(
            "INSERT INTO presentations (title, source_kind, slide_count, slides_json, format)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            (
                doc.title(),
                doc.source().as_str(),
                slide_count,
                &slides_json,
                format_json.as_deref(),
            ),
        )?;

        Ok(PresentationId(self.conn.last_insert_rowid()))
    }

    pub fn update_presentation(
        &mut self,
        id: PresentationId,
        doc: &PresentationDoc,
    ) -> Result<(), Error> {
        if doc.title().is_empty() {
            return Err(Error::EmptyTitle);
        }
        let slides_dto = encode_presentation_slides(doc.slides());
        let slides_json = serde_json::to_string(&slides_dto)
            .map_err(|err| rusqlite::Error::ToSqlConversionFailure(Box::new(err)))?;
        let format_json = doc
            .format()
            .and_then(encode_format)
            .and_then(|dto| serde_json::to_string(&dto).ok());
        let slide_count = i64::try_from(doc.slides().len()).unwrap_or(i64::MAX);

        let changed = self.conn.execute(
            "UPDATE presentations
             SET title = ?2, source_kind = ?3, slide_count = ?4, slides_json = ?5,
                 format = ?6, updated_at = unixepoch()
             WHERE id = ?1",
            (
                id.0,
                doc.title(),
                doc.source().as_str(),
                slide_count,
                &slides_json,
                format_json.as_deref(),
            ),
        )?;

        if changed == 0 {
            return Err(Error::NotFound);
        }

        Ok(())
    }

    pub fn delete_presentation(&mut self, id: PresentationId) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM presentations WHERE id = ?1", [id.0])?;

        Ok(())
    }
}

fn read_summary(row: &Row<'_>) -> rusqlite::Result<PresentationSummary> {
    let source_raw: String = row.get(2)?;
    let count_raw: i64 = row.get(3)?;
    Ok(PresentationSummary {
        id: PresentationId(row.get(0)?),
        title: row.get::<_, String>(1)?.into_boxed_str(),
        source: PresentationSource::parse(&source_raw).unwrap_or(PresentationSource::Custom),
        slide_count: usize::try_from(count_raw.max(0)).unwrap_or(0),
    })
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum SlideElementDto {
    Text {
        id: u32,
        bounds: SlideBoxDto,
        text: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        style: Option<crate::songs::TextFormatDto>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        box_style: Option<Box<crate::songs::BoxFormatDto>>,
    },
    Image {
        id: u32,
        bounds: SlideBoxDto,
        media: MediaRefDto,
        fit: String,
        opacity: f32,
    },
    Shape {
        id: u32,
        bounds: SlideBoxDto,
        shape: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        box_style: Option<crate::songs::BoxFormatDto>,
    },
}

#[derive(Serialize, Deserialize)]
pub(crate) struct PresentationSlideDto {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<BackgroundMediaDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background_color: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<SlideElementDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full_media: Option<MediaRefDto>,
}

fn fit_name(fit: MediaFit) -> &'static str {
    match fit {
        MediaFit::Cover => "cover",
        MediaFit::Contain => "contain",
        MediaFit::Fill => "fill",
    }
}

fn fit_from_name(name: &str) -> MediaFit {
    match name {
        "contain" => MediaFit::Contain,
        "fill" => MediaFit::Fill,
        _ => MediaFit::Cover,
    }
}

fn shape_name(kind: ShapeKind) -> &'static str {
    match kind {
        ShapeKind::Rectangle => "rectangle",
        ShapeKind::RoundedRectangle => "rounded_rectangle",
        ShapeKind::Ellipse => "ellipse",
        ShapeKind::Line => "line",
    }
}

fn shape_from_name(name: &str) -> ShapeKind {
    match name {
        "rounded_rectangle" => ShapeKind::RoundedRectangle,
        "ellipse" => ShapeKind::Ellipse,
        "line" => ShapeKind::Line,
        _ => ShapeKind::Rectangle,
    }
}

pub(crate) fn encode_presentation_slides(
    slides: &[PresentationSlide],
) -> Vec<PresentationSlideDto> {
    slides
        .iter()
        .map(|slide| PresentationSlideDto {
            label: slide.label.as_deref().map(str::to_owned),
            background: slide.background.as_ref().map(BackgroundMediaDto::from),
            background_color: slide.background_color.map(|c| c.to_hex()),
            elements: slide.elements.iter().map(encode_element).collect(),
            full_media: slide.full_media.as_ref().map(MediaRefDto::from),
        })
        .collect()
}

pub(crate) fn decode_presentation_slides(
    dtos: Vec<PresentationSlideDto>,
) -> Vec<PresentationSlide> {
    dtos.into_iter()
        .map(|dto| PresentationSlide {
            label: dto.label.map(String::into_boxed_str),
            background: dto.background.and_then(BackgroundMediaDto::into_media),
            background_color: dto.background_color.as_deref().and_then(Rgb::from_hex),
            elements: dto
                .elements
                .into_iter()
                .filter_map(decode_element)
                .collect(),
            full_media: dto.full_media.and_then(MediaRefDto::into_media_ref),
        })
        .collect()
}

fn encode_element(element: &SlideElement) -> SlideElementDto {
    match element {
        SlideElement::Text {
            id,
            bounds,
            text,
            style,
            box_style,
        } => SlideElementDto::Text {
            id: *id,
            bounds: (*bounds).into(),
            text: text.to_string(),
            style: (style != &sdw_core::TextFormat::default()).then(|| encode_text_format(style)),
            box_style: (!box_style.is_default()).then(|| Box::new(encode_box_format(box_style))),
        },
        SlideElement::Image {
            id,
            bounds,
            media,
            fit,
            opacity,
        } => SlideElementDto::Image {
            id: *id,
            bounds: (*bounds).into(),
            media: MediaRefDto::from(media),
            fit: fit_name(*fit).to_owned(),
            opacity: *opacity,
        },
        SlideElement::Shape {
            id,
            bounds,
            kind,
            box_style,
        } => SlideElementDto::Shape {
            id: *id,
            bounds: (*bounds).into(),
            shape: shape_name(*kind).to_owned(),
            box_style: (!box_style.is_default()).then(|| encode_box_format(box_style)),
        },
    }
}

fn decode_element(dto: SlideElementDto) -> Option<SlideElement> {
    Some(match dto {
        SlideElementDto::Text {
            id,
            bounds,
            text,
            style,
            box_style,
        } => SlideElement::Text {
            id,
            bounds: bounds.into(),
            text: text.into_boxed_str(),
            style: style.map(decode_text_format).unwrap_or_default(),
            box_style: box_style.map(|b| decode_box_format(*b)).unwrap_or_default(),
        },
        SlideElementDto::Image {
            id,
            bounds,
            media,
            fit,
            opacity,
        } => SlideElement::Image {
            id,
            bounds: bounds.into(),
            media: media.into_media_ref()?,
            fit: fit_from_name(&fit),
            opacity,
        },
        SlideElementDto::Shape {
            id,
            bounds,
            shape,
            box_style,
        } => SlideElement::Shape {
            id,
            bounds: bounds.into(),
            kind: shape_from_name(&shape),
            box_style: box_style.map(decode_box_format).unwrap_or_default(),
        },
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use sdw_core::{BoxFormat, MediaExt, MediaHash, MediaKind, MediaRef, SlideBox, TextFormat};

    use super::*;

    fn sample_doc(title: &str) -> PresentationDoc {
        let media = MediaRef {
            sha256: MediaHash::parse(&"b".repeat(64)).unwrap(),
            ext: MediaExt::parse("png").unwrap(),
            title: Arc::from("Slide BG"),
            kind: MediaKind::Image,
            width: Some(1920),
            height: Some(1080),
            duration_ms: None,
        };
        PresentationDoc::new(
            title,
            PresentationSource::Custom,
            vec![
                PresentationSlide {
                    label: Some("Welcome".into()),
                    background_color: Some(Rgb::from_rgb8(10, 20, 30)),
                    elements: vec![
                        SlideElement::Shape {
                            id: 1,
                            bounds: SlideBox::new(0.05, 0.05, 0.9, 0.9),
                            kind: ShapeKind::RoundedRectangle,
                            box_style: BoxFormat::default(),
                        },
                        SlideElement::Text {
                            id: 2,
                            bounds: SlideBox::new(0.1, 0.2, 0.8, 0.3),
                            text: "Selamat Datang".into(),
                            style: TextFormat::default(),
                            box_style: BoxFormat::default(),
                        },
                    ],
                    ..PresentationSlide::default()
                },
                PresentationSlide {
                    label: Some("Page 2".into()),
                    full_media: Some(media),
                    ..PresentationSlide::default()
                },
            ],
        )
    }

    #[test]
    fn presentation_crud_and_fts_search() {
        let mut library = Library::open_in_memory().unwrap();
        let doc = sample_doc("Pengumuman Minggu");

        let id = library.insert_presentation(&doc).unwrap();
        assert_eq!(library.presentation_count().unwrap(), 1);
        assert_eq!(library.presentation(id).unwrap(), doc);

        let hits = library
            .search_presentations("pengumuman", Some(PresentationSource::Custom), 20)
            .unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].slide_count, 2);
        assert_eq!(
            library
                .search_presentations("pengumuman", Some(PresentationSource::Pdf), 20)
                .unwrap()
                .len(),
            0
        );

        let updated = sample_doc("Warta Jemaat");
        library.update_presentation(id, &updated).unwrap();
        assert_eq!(
            library
                .search_presentations("warta", None, 20)
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            library
                .search_presentations("pengumuman", None, 20)
                .unwrap()
                .len(),
            0
        );

        library.delete_presentation(id).unwrap();
        assert_eq!(library.presentation_count().unwrap(), 0);
    }
}

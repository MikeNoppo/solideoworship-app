use crate::bible::Passage;
use crate::compile;
use crate::media::{BackgroundMedia, MediaRef};
use crate::presentation::PresentationDoc;
use crate::slide::{ContentKind, Slide, SlideDeck};
use crate::song::Song;
use crate::theme::Styles;

#[derive(Debug, Clone, PartialEq)]
pub enum ScheduleItem {
    Song(Song),
    Passage(Passage),
    Media(MediaRef),
    Presentation(PresentationDoc),
}

impl ScheduleItem {
    pub fn kind(&self) -> ContentKind {
        match self {
            Self::Song(_) => ContentKind::Song,
            Self::Passage(_) => ContentKind::Scripture,
            Self::Media(_) => ContentKind::Media,
            Self::Presentation(_) => ContentKind::Presentation,
        }
    }

    pub fn compile(&self, styles: &Styles) -> SlideDeck {
        match self {
            Self::Song(song) => compile::song_with_style(song, &styles.song),
            Self::Passage(passage) => compile::scripture_with_style(passage, &styles.scripture),
            Self::Media(media) => SlideDeck {
                title: Box::from(&*media.title),
                kind: ContentKind::Media,
                slides: vec![Slide {
                    body: "".into(),
                    label: Some(Box::from(&*media.title)),
                    media: Some(media.clone()),
                    ..Slide::default()
                }],
                sections: Vec::new(),
                background: None,
            },
            Self::Presentation(doc) => compile::presentation(doc),
        }
    }

    pub fn accepts_background(&self) -> bool {
        self.kind() != ContentKind::Media
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScheduledItem {
    item: ScheduleItem,
    background: Option<BackgroundMedia>,
}

impl ScheduledItem {
    pub fn new(item: ScheduleItem) -> Self {
        Self {
            item,
            background: None,
        }
    }

    pub fn with_background(item: ScheduleItem, background: Option<BackgroundMedia>) -> Self {
        let mut scheduled = Self::new(item);
        scheduled.set_background(background);
        scheduled
    }

    pub fn item(&self) -> &ScheduleItem {
        &self.item
    }

    pub fn background(&self) -> Option<&BackgroundMedia> {
        self.background.as_ref()
    }

    pub fn set_background(&mut self, background: Option<BackgroundMedia>) -> bool {
        if !self.item.accepts_background() || self.background == background {
            return false;
        }
        self.background = background;
        true
    }

    pub fn compile(&self, styles: &Styles) -> SlideDeck {
        SlideDeck {
            background: self.background.clone(),
            ..self.item.compile(styles)
        }
    }
}

impl From<ScheduleItem> for ScheduledItem {
    fn from(item: ScheduleItem) -> Self {
        Self::new(item)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{ScheduleItem, ScheduledItem};
    use crate::bible::{Book, Passage, Reference, Verse};
    use crate::media::{BackgroundMedia, MediaExt, MediaHash, MediaKind, MediaRef};
    use crate::slide::ContentKind;
    use crate::song::Song;
    use crate::theme::Styles;

    fn media(kind: MediaKind) -> MediaRef {
        MediaRef {
            sha256: MediaHash::parse(&"a".repeat(64)).unwrap(),
            ext: MediaExt::parse("png").unwrap(),
            title: Arc::from("Mountains"),
            kind,
            width: None,
            height: None,
            duration_ms: None,
        }
    }

    #[test]
    fn item_background_overrides_the_theme_background() {
        let mut styles = Styles::default();
        let global = BackgroundMedia::for_media(media(MediaKind::Video)).unwrap();
        styles.song.theme.background_media = Some(global.clone());
        let item = ScheduleItem::Song(Song::new("Test", "one", None));

        let plain = ScheduledItem::new(item.clone()).compile(&styles);
        assert_eq!(plain.background, None);
        assert_eq!(plain.background_or(&styles.song.theme), Some(&global));

        let own = BackgroundMedia::for_media(media(MediaKind::Image)).unwrap();
        let deck = ScheduledItem::with_background(item, Some(own.clone())).compile(&styles);
        assert_eq!(deck.background.as_ref(), Some(&own));
        assert_eq!(deck.background_or(&styles.song.theme), Some(&own));
    }

    #[test]
    fn media_items_never_carry_a_background() {
        let image = BackgroundMedia::for_media(media(MediaKind::Image)).unwrap();
        let item = ScheduleItem::Media(media(MediaKind::Video));

        assert!(!item.accepts_background());
        assert!(ScheduleItem::Passage(passage()).accepts_background());
        let mut scheduled = ScheduledItem::with_background(item, Some(image.clone()));
        assert_eq!(scheduled.background(), None);
        assert!(!scheduled.set_background(Some(image)));
        assert_eq!(scheduled.compile(&Styles::default()).background, None);
    }

    #[test]
    fn set_background_reports_only_real_changes() {
        let image = BackgroundMedia::for_media(media(MediaKind::Image)).unwrap();
        let mut scheduled = ScheduledItem::new(ScheduleItem::Passage(passage()));

        assert!(scheduled.set_background(Some(image.clone())));
        assert!(!scheduled.set_background(Some(image.clone())));
        assert_eq!(scheduled.background(), Some(&image));
        assert!(scheduled.set_background(None));
        assert!(!scheduled.set_background(None));
    }

    fn passage() -> Passage {
        let reference = Reference::new(Book::from_number(19).unwrap(), 23, None).unwrap();
        let verses = (1..=3)
            .map(|number| Verse {
                chapter: 23,
                number,
                text: "word ".repeat(10).into_boxed_str(),
            })
            .collect();

        Passage::new(reference, "TB", verses).unwrap()
    }

    #[test]
    fn kind_follows_source() {
        let song = ScheduleItem::Song(Song::new("Test", "one", None));

        assert_eq!(song.kind(), ContentKind::Song);
        assert_eq!(
            ScheduleItem::Passage(passage()).kind(),
            ContentKind::Scripture
        );
    }

    #[test]
    fn song_is_compiled_with_line_limit_from_style() {
        let item = ScheduleItem::Song(Song::new("Test", "one\ntwo\nthree\nfour", None));
        let mut styles = Styles::default();

        styles.song.max_lines = 4;
        assert_eq!(item.compile(&styles).len(), 1);

        styles.song.max_lines = 2;
        assert_eq!(item.compile(&styles).len(), 2);
    }

    #[test]
    fn song_footer_options_keep_source_and_operator_labels() {
        let song = Song::new("Test", "[Verse 1]\none\n\ntwo", Some("© Example"));
        let item = ScheduleItem::Song(song.clone());
        let mut styles = Styles::default();
        styles.song.license = "  CCLI 123  ".into();

        let deck = item.compile(&styles);
        assert!(
            deck.slides
                .iter()
                .all(|slide| { slide.footer.as_deref() == Some("© Example · CCLI 123") })
        );

        styles.song.show_copyright = false;
        let deck = item.compile(&styles);
        assert!(deck.slides.iter().all(|slide| slide.footer.is_none()));
        assert_eq!(deck.slides[0].label.as_deref(), Some("Verse 1"));
        assert_eq!(deck.slides[1].label.as_deref(), Some("Verse 1 (2)"));
        assert_eq!(item, ScheduleItem::Song(song));
    }

    #[test]
    fn scripture_is_compiled_with_char_limit_from_style() {
        let item = ScheduleItem::Passage(passage());
        let mut styles = Styles::default();

        styles.scripture.max_chars = 1000;
        assert_eq!(item.compile(&styles).len(), 1);

        styles.scripture.max_chars = 50;
        assert_eq!(item.compile(&styles).len(), 3);
    }

    #[test]
    fn scripture_visibility_keeps_source_and_operator_references() {
        let reference = Reference::new(Book::from_number(43).unwrap(), 3, Some((16, 17))).unwrap();
        let passage = Passage::new(
            reference,
            "TB",
            vec![
                Verse {
                    chapter: 3,
                    number: 16,
                    text: "Kasih Allah".into(),
                },
                Verse {
                    chapter: 3,
                    number: 17,
                    text: "Dunia diselamatkan".into(),
                },
            ],
        )
        .unwrap();
        let item = ScheduleItem::Passage(passage.clone());
        let mut styles = Styles::default();
        styles.scripture.show_verse_numbers = false;
        styles.scripture.show_reference = false;
        styles.scripture.show_translation = false;

        let deck = item.compile(&styles);

        assert_eq!(&*deck.slides[0].body, "Kasih Allah Dunia diselamatkan");
        assert_eq!(deck.slides[0].label.as_deref(), Some("Yohanes 3:16-17"));
        assert!(deck.slides[0].footer.is_none());
        assert_eq!(&*deck.title, "Yohanes 3:16-17 (TB)");
        assert_eq!(item, ScheduleItem::Passage(passage));
    }

    #[test]
    fn one_verse_per_slide_keeps_each_complete_verse() {
        let item = ScheduleItem::Passage(passage());
        let mut styles = Styles::default();
        styles.scripture.max_chars = 1000;
        styles.scripture.one_verse_per_slide = true;

        let deck = item.compile(&styles);

        assert_eq!(deck.len(), 3);
        assert_eq!(deck.slides[1].label.as_deref(), Some("Mazmur 23:2"));
        assert_eq!(
            &*deck.slides[1].body,
            "2 word word word word word word word word word word "
        );
    }
}

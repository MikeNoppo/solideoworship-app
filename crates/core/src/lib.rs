pub mod alert;
pub mod bible;
pub mod compile;
pub mod foldback;
pub mod format;
pub mod labels;
pub mod live;
pub mod media;
pub mod presentation;
pub mod schedule;
pub mod settings;
pub mod slide;
pub mod song;
pub mod theme;
pub mod transition;

pub use alert::{
    AlertMotion, AlertPosition, AlertPreset, AlertQueue, AlertRepeat, AlertSample, AlertSettings,
    AlertSpec, AlertStyle,
};
pub use format::{
    BoxBorder, BoxFill, BoxFormat, BoxPadding, BoxShadow, BulletStyle, SlideFormat, TextFormat,
    TextOutline, TextShadow, TextShadowOverride, TextSize, VerticalAlign,
};
pub use live::{OutputState, Presentation};
pub use media::{BackgroundMedia, MediaExt, MediaFit, MediaHash, MediaKind, MediaRef};
pub use presentation::{
    PresentationDoc, PresentationSlide, PresentationSource, ShapeKind, SlideElement, ZOrderAction,
};
pub use schedule::{ScheduleItem, ScheduledItem};
pub use settings::Settings;
pub use slide::{ContentKind, ParallelBody, Slide, SlideBox, SlideDeck, SlideSection};
pub use song::{Song, SongSlide};
pub use theme::{ParallelLayout, ReferenceFormat, ReferencePosition, SlideTheme, Styles};

use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use iced::window;
use sdw_core::bible::Passage;
use sdw_core::slide::ContentKind;
use sdw_core::{
    MediaKind, OutputState, Presentation, PresentationDoc, PresentationSource, ScheduledItem,
    Settings, Song,
};
use sdw_library::{
    BibleBook, BibleId, BibleSummary, ImportReport, MediaId, MediaSummary, ParallelMatch,
    PresentationId, PresentationSummary, SongId, SongSummary, VerseHit,
};
use sdw_media::ImageCacheKey;

use crate::display::Display;
use crate::files::{SaveFailure, SaveTarget};
use crate::media_engine::{DecodedImage, MediaEvent, MediaSlot, OpenedPlayer};
use crate::panes::ResizablePane;
use crate::report::CrashRecord;
use crate::theme_dialog;
use crate::work::Outcome;
use crate::{bible_manager, bible_tab, bug_report, editor, presentation_editor};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Zoom {
    In,
    Out,
    Reset,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Next,
    Previous,
}

impl Step {
    pub fn target_index(self, show: &Presentation) -> Option<usize> {
        match self {
            Self::Next => show.index().checked_add(1),
            Self::Previous => show.index().checked_sub(1),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LibraryTab {
    #[default]
    Songs,
    Scripture,
    Media,
    Presentations,
}

impl LibraryTab {
    pub const ALL: [Self; 4] = [
        Self::Songs,
        Self::Scripture,
        Self::Media,
        Self::Presentations,
    ];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaView {
    LargeIcons,
    MediumIcons,
    SmallIcons,
    #[default]
    List,
    Details,
}

impl MediaView {
    pub const GRID_MODES: [Self; 3] = [Self::LargeIcons, Self::MediumIcons, Self::SmallIcons];
    pub const LIST_MODES: [Self; 2] = [Self::List, Self::Details];
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Notice {
    Recovered,
    Crash,
    Library,
    Screens,
    Disconnected,
    FoldbackDisconnected(Box<str>),
    FoldbackDisplaced,
    Taken(Box<str>),
    Failure(Box<str>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Menu {
    Schedule,
    Screens,
    MediaView,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pending {
    New,
    Open,
    Quit,
    Update,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaDrop {
    Insert(usize),
    Background(usize),
}

impl MediaDrop {
    pub fn insertion(self) -> Option<usize> {
        match self {
            Self::Insert(index) => Some(index),
            Self::Background(_) => None,
        }
    }

    pub fn background(self) -> Option<usize> {
        match self {
            Self::Background(index) => Some(index),
            Self::Insert(_) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnsavedChoice {
    Save,
    Discard,
    Cancel,
}

#[derive(Debug, Clone, Default)]
pub struct StartupLibrary {
    pub settings: Settings,
    pub songs: Vec<SongSummary>,
    pub song_count: usize,
    pub bibles: Vec<BibleSummary>,
    pub bible_index: Option<(BibleId, Vec<BibleBook>)>,
    pub media: Vec<MediaSummary>,
}

impl From<Settings> for StartupLibrary {
    fn from(settings: Settings) -> Self {
        Self {
            settings,
            ..Self::default()
        }
    }
}

pub type OpenedSchedule = (PathBuf, Vec<ScheduledItem>, Option<SystemTime>);

#[derive(Debug, Clone)]
pub enum Message {
    AnimationFrame(Instant),
    SplashOpened,
    SplashElapsed,
    ControlOpened,
    LibraryOpened(Outcome<Box<StartupLibrary>>),
    RecoveryLoaded(Outcome<Option<Vec<ScheduledItem>>>),
    CrashLoaded(Outcome<Option<CrashRecord>>),
    FontsLoaded,
    Update(crate::app_update::Event),
    UpdateScheduleOpened(Outcome<OpenedSchedule>),

    DisplaysRequested,
    DisplaysLoaded(Result<Vec<Display>, Box<str>>),
    DisplaySelected(u32),
    MenuToggled(Menu),
    MenuDismissed,
    NoticeDismissed(Notice),

    OutputRequested,
    OutputOpened(window::Id),
    OutputDismissed,
    EscapePressed(window::Id),
    OutputStateChanged(OutputState),
    OutputStateToggled(OutputState),

    WindowCloseRequested(window::Id),
    WindowClosed(window::Id),
    WindowResized(window::Id, iced::Size),
    SplitResized(f32),
    SplitReset,
    PaneResized(ResizablePane, f32),
    PaneReset(ResizablePane),

    SelectedRemoved,
    ScheduleRemoved(usize),
    ScheduleMoved(usize, usize),
    ScheduleDuplicated(usize),
    ScheduleBackgroundCleared(usize),
    ScheduleContextMenu(Option<usize>, iced::Point),
    ScheduleAddSubmenu(bool),
    ScheduleScriptureRequested,
    RowHovered(Option<usize>),
    DragStarted(usize),
    DragOver(usize),
    SongDragStarted(SongId, iced::Point),
    MediaDragStarted(MediaId, iced::Point),
    DragMoved(window::Id, iced::Point),
    DragEnteredSchedule,
    DragExitedSchedule,
    SongDropTarget(Option<usize>),
    MediaDropTarget(Option<MediaDrop>),
    DragEnded,
    PreviewSlideSelected(usize),
    LiveSlideSelected(usize),
    LiveMoved(Step),
    SectionShortcutRequested(window::Id, char),
    SectionShortcutChecked(char, u64, u64, bool),
    GoLive,

    LibraryTabSelected(LibraryTab),
    SearchChanged(String),
    SearchSubmitted,
    SearchFocused,
    SongsCounted(Outcome<usize>),
    SongsFound(Box<str>, Outcome<Vec<SongSummary>>),
    LibraryErrorDismissed,
    SongPreviewed(SongId),
    SongPreviewLoaded(u64, SongId, Outcome<Song>),
    SongPicked(SongId),
    SongLoaded(SongId, Outcome<Song>),
    SongInserted(usize, SongId, Outcome<Song>),
    SongCreateRequested,
    SongEditRequested(SongId),
    SongEditLoaded(SongId, Outcome<Song>),
    SongSaved(u64, bool, Outcome<(SongId, Song)>),
    SongDeleted(u64, SongId, Box<str>, Outcome<()>),
    ToastDismissed,
    ToastExpired(u64),
    FlashExpired(u64),
    ModalSubmitted,
    ToastAccepted,
    ModalDismissed,
    ModalUndo,
    ModalRedo,
    Editor(editor::Message),
    ThemeRequested,
    Theme(theme_dialog::Message),
    SettingsSaved(u64, bool, Outcome<Box<Settings>>),
    SettingsDisplaysLoaded(u64, Result<Vec<Display>, Box<str>>),
    MonitorSaved(Outcome<()>),
    UiZoom(Zoom),
    ZoomSaveDue(u64),
    UiScaleSaved(Outcome<()>),
    SaveShortcut,
    ScheduleNewRequested,
    ScheduleOpenRequested,
    ScheduleFilePicked(Option<PathBuf>),
    ScheduleOpened(Outcome<OpenedSchedule>),
    ScheduleSaveRequested,
    ScheduleSaveAsRequested,
    ScheduleSavePathChosen(u64, Option<SaveTarget>),
    ScheduleSaved(u64, u64, Result<PathBuf, SaveFailure>),
    Unsaved(UnsavedChoice),
    Bible(bible_tab::Message),
    BiblesLoaded(Outcome<Vec<BibleSummary>>),
    BibleIndexLoaded(BibleId, Outcome<Vec<BibleBook>>),
    PassageFound(bible_tab::Lookup, Outcome<Option<(Passage, ParallelMatch)>>),
    VersesFound(BibleId, Box<str>, Outcome<Vec<VerseHit>>),
    BibleManagerRequested,
    BibleManager(bible_manager::Message),
    BibleImported(u64, Outcome<ImportReport>),
    BibleDeleted(u64, Outcome<()>),
    BugReportRequested,
    CrashReportRequested,
    BugReport(bug_report::Message),
    ReportSubmitted(u64, bool, Outcome<()>),

    AlertsRequested,
    AlertDialog(crate::alerts::Message),
    AlertStopped,
    AlertTimer,
    AlertPresetsSaved(Outcome<Vec<sdw_core::AlertPreset>>),

    FoldbackRequested,
    FoldbackDialog(crate::foldback_dialog::Message),
    FoldbackOpened(window::Id),
    FoldbackTick,

    MediaLoaded(Outcome<Vec<MediaSummary>>),
    MediaFilterSelected(Option<MediaKind>),
    MediaViewChanged(MediaView),
    MediaSearchChanged(String),
    MediaImportRequested,
    MediaImportPicked(Option<PathBuf>),
    MediaImported(Outcome<MediaSummary>),
    MediaPreviewed(MediaId),
    MediaPicked(MediaId),
    MediaDeleteRequested(MediaId),
    MediaDeleted(Outcome<Option<MediaSummary>>),
    MediaSetBackground(ContentKind, MediaId),
    MediaClearBackground(ContentKind),
    MediaImageDecoded(ImageCacheKey, Outcome<DecodedImage>),
    MediaPlayerOpened(MediaSlot, u64, Outcome<OpenedPlayer>),
    MediaEngineEvent(MediaEvent),
    MediaPlayToggle(MediaSlot),
    MediaStop(MediaSlot),
    MediaSeekChanged(MediaSlot, u64),
    MediaSeekCommitted(MediaSlot),
    MediaMuteToggle(MediaSlot),
    MediaLoopToggle(MediaSlot),

    PresentationsLoaded(Outcome<Vec<PresentationSummary>>),
    PresentationFilterSelected(Option<PresentationSource>),
    PresentationSearchChanged(String),
    PresentationNewRequested,
    PresentationEditRequested(PresentationId),
    PresentationLoadedForEdit(PresentationId, Outcome<PresentationDoc>),
    PresentationEditor(presentation_editor::Message),
    PresentationSaved(u64, bool, Outcome<(PresentationId, PresentationDoc)>),
    PresentationImportRequested,
    PresentationImportPicked(Option<PathBuf>),
    PresentationImported(Outcome<PresentationSummary>),
    PresentationPreviewed(PresentationId),
    PresentationPicked(PresentationId),
    PresentationDocLoadedForPreview(u64, Outcome<PresentationDoc>),
    PresentationDocLoadedForSchedule(Outcome<PresentationDoc>),
    PresentationDeleteRequested(PresentationId),
    PresentationDeleted(Option<u64>, Outcome<Option<Box<str>>>),
}
impl Message {
    pub fn refreshes_captions(&self) -> bool {
        match self {
            Self::AnimationFrame(..)
            | Self::WindowResized(..)
            | Self::SplitResized(..)
            | Self::SplitReset
            | Self::PaneResized(..)
            | Self::PaneReset(..)
            | Self::BibleIndexLoaded(..)
            | Self::FontsLoaded
            | Self::RowHovered(..)
            | Self::ScheduleAddSubmenu(..)
            | Self::DragOver(..)
            | Self::SongDragStarted(..)
            | Self::MediaDragStarted(..)
            | Self::DragMoved(..)
            | Self::DragEnteredSchedule
            | Self::DragExitedSchedule
            | Self::SongDropTarget(..)
            | Self::MediaDropTarget(..)
            | Self::ToastDismissed
            | Self::ToastExpired(..)
            | Self::ModalDismissed
            | Self::ModalSubmitted
            | Self::ModalUndo
            | Self::ModalRedo
            | Self::Editor(..)
            | Self::Theme(..)
            | Self::ZoomSaveDue(..)
            | Self::UiScaleSaved(..)
            | Self::SaveShortcut
            | Self::BibleManager(..)
            | Self::BugReport(..)
            | Self::AlertsRequested
            | Self::AlertDialog(..)
            | Self::AlertStopped
            | Self::AlertTimer
            | Self::AlertPresetsSaved(..)
            | Self::FoldbackRequested
            | Self::FoldbackDialog(..)
            | Self::FoldbackOpened(..)
            | Self::FoldbackTick
            | Self::MediaImageDecoded(..)
            | Self::MediaPlayerOpened(..)
            | Self::MediaEngineEvent(..)
            | Self::MediaViewChanged(..) => false,
            Self::SplashOpened
            | Self::SplashElapsed
            | Self::ControlOpened
            | Self::LibraryOpened(..)
            | Self::UiZoom(..)
            | Self::FlashExpired(..)
            | Self::MenuToggled(..)
            | Self::MenuDismissed
            | Self::RecoveryLoaded(..)
            | Self::Update(..)
            | Self::UpdateScheduleOpened(..)
            | Self::CrashLoaded(..)
            | Self::DisplaysRequested
            | Self::DisplaysLoaded(..)
            | Self::DisplaySelected(..)
            | Self::NoticeDismissed(..)
            | Self::OutputRequested
            | Self::OutputOpened(..)
            | Self::OutputDismissed
            | Self::EscapePressed(..)
            | Self::OutputStateChanged(..)
            | Self::OutputStateToggled(..)
            | Self::WindowCloseRequested(..)
            | Self::WindowClosed(..)
            | Self::SelectedRemoved
            | Self::ScheduleRemoved(..)
            | Self::ScheduleMoved(..)
            | Self::ScheduleDuplicated(..)
            | Self::ScheduleBackgroundCleared(..)
            | Self::ScheduleContextMenu(..)
            | Self::ScheduleScriptureRequested
            | Self::DragStarted(..)
            | Self::DragEnded
            | Self::PreviewSlideSelected(..)
            | Self::LiveSlideSelected(..)
            | Self::LiveMoved(..)
            | Self::SectionShortcutRequested(..)
            | Self::SectionShortcutChecked(..)
            | Self::GoLive
            | Self::LibraryTabSelected(..)
            | Self::SearchChanged(..)
            | Self::SearchSubmitted
            | Self::SearchFocused
            | Self::SongsCounted(..)
            | Self::SongsFound(..)
            | Self::LibraryErrorDismissed
            | Self::SongPreviewed(..)
            | Self::SongPreviewLoaded(..)
            | Self::SongPicked(..)
            | Self::SongLoaded(..)
            | Self::SongInserted(..)
            | Self::SongCreateRequested
            | Self::SongEditRequested(..)
            | Self::SongEditLoaded(..)
            | Self::SongSaved(..)
            | Self::SongDeleted(..)
            | Self::ToastAccepted
            | Self::ThemeRequested
            | Self::SettingsSaved(..)
            | Self::SettingsDisplaysLoaded(..)
            | Self::MonitorSaved(..)
            | Self::ScheduleNewRequested
            | Self::ScheduleOpenRequested
            | Self::ScheduleFilePicked(..)
            | Self::ScheduleOpened(..)
            | Self::ScheduleSaveRequested
            | Self::ScheduleSaveAsRequested
            | Self::ScheduleSavePathChosen(..)
            | Self::ScheduleSaved(..)
            | Self::Unsaved(..)
            | Self::Bible(..)
            | Self::BiblesLoaded(..)
            | Self::PassageFound(..)
            | Self::VersesFound(..)
            | Self::BibleManagerRequested
            | Self::BibleImported(..)
            | Self::BibleDeleted(..)
            | Self::BugReportRequested
            | Self::CrashReportRequested
            | Self::ReportSubmitted(..)
            | Self::MediaLoaded(..)
            | Self::MediaFilterSelected(..)
            | Self::MediaSearchChanged(..)
            | Self::MediaImportRequested
            | Self::MediaImportPicked(..)
            | Self::MediaImported(..)
            | Self::MediaPreviewed(..)
            | Self::MediaPicked(..)
            | Self::MediaDeleteRequested(..)
            | Self::MediaDeleted(..)
            | Self::MediaSetBackground(..)
            | Self::MediaClearBackground(..)
            | Self::MediaPlayToggle(..)
            | Self::MediaStop(..)
            | Self::MediaSeekChanged(..)
            | Self::MediaSeekCommitted(..)
            | Self::MediaMuteToggle(..)
            | Self::MediaLoopToggle(..)
            | Self::PresentationsLoaded(..)
            | Self::PresentationFilterSelected(..)
            | Self::PresentationSearchChanged(..)
            | Self::PresentationNewRequested
            | Self::PresentationEditRequested(..)
            | Self::PresentationLoadedForEdit(..)
            | Self::PresentationEditor(..)
            | Self::PresentationSaved(..)
            | Self::PresentationImportRequested
            | Self::PresentationImportPicked(..)
            | Self::PresentationImported(..)
            | Self::PresentationPreviewed(..)
            | Self::PresentationPicked(..)
            | Self::PresentationDocLoadedForPreview(..)
            | Self::PresentationDocLoadedForSchedule(..)
            | Self::PresentationDeleteRequested(..)
            | Self::PresentationDeleted(..) => true,
        }
    }
}

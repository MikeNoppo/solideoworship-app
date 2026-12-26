use std::path::{Path, PathBuf};

use iced::{Task, window};
use rfd::AsyncFileDialog;

use crate::i18n::t;

const EXTENSION: &str = "sdw";
const MEDIA_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "webp", "mp4", "mov", "mkv", "webm", "m4v", "avi", "mp3", "wav", "ogg",
    "flac", "aac", "m4a",
];

pub fn pick_schedule(parent: window::Id) -> Task<Option<PathBuf>> {
    pick(
        parent,
        t().files.open_schedule,
        t().files.schedule_filter,
        &[EXTENSION],
    )
}

pub fn pick_bible(parent: window::Id) -> Task<Option<PathBuf>> {
    pick(
        parent,
        t().files.pick_bible,
        t().files.bible_filter,
        &["xml"],
    )
}

pub fn pick_media(parent: window::Id) -> Task<Option<PathBuf>> {
    pick(
        parent,
        t().files.pick_media,
        t().files.media_filter,
        MEDIA_EXTENSIONS,
    )
}

pub fn pick_presentation(parent: window::Id) -> Task<Option<PathBuf>> {
    pick(
        parent,
        t().files.pick_presentation,
        t().files.presentation_filter,
        &["pptx", "ppt"],
    )
}

fn pick(
    parent: window::Id,
    title: &'static str,
    filter: &'static str,
    extensions: &'static [&'static str],
) -> Task<Option<PathBuf>> {
    window::run(parent, move |window| {
        AsyncFileDialog::new()
            .set_title(title)
            .add_filter(filter, extensions)
            .set_parent(window)
            .pick_file()
    })
    .then(|dialog| Task::perform(dialog, |file| file.map(PathBuf::from)))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveFailure {
    Taken(Box<str>),
    Failed(Box<str>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveTarget {
    pub path: PathBuf,
    pub extension_added: bool,
}

impl SaveTarget {
    pub fn existing(path: PathBuf) -> Self {
        Self {
            path,
            extension_added: false,
        }
    }

    fn chosen(path: PathBuf) -> Self {
        if path
            .extension()
            .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
        {
            return Self::existing(path);
        }

        let mut name = path.file_name().unwrap_or_default().to_owned();
        name.push(".");
        name.push(EXTENSION);

        Self {
            path: path.with_file_name(name),
            extension_added: true,
        }
    }

    pub fn is_taken(&self) -> bool {
        self.extension_added && self.path.exists()
    }
}

pub fn choose_schedule_path(
    parent: window::Id,
    current: Option<&Path>,
) -> Task<Option<SaveTarget>> {
    let directory = current.and_then(Path::parent).map(Path::to_path_buf);
    let name = current.and_then(Path::file_name).map_or_else(
        || t().files.schedule_default_name.to_owned(),
        |name| name.to_string_lossy().into_owned(),
    );

    window::run(parent, move |window| {
        let dialog = AsyncFileDialog::new()
            .set_title(t().files.save_schedule)
            .add_filter(t().files.schedule_filter, &[EXTENSION])
            .set_file_name(name)
            .set_parent(window);

        match directory {
            Some(directory) => dialog.set_directory(directory),
            None => dialog,
        }
        .save_file()
    })
    .then(|dialog| {
        Task::perform(dialog, |file| {
            file.map(|file| SaveTarget::chosen(PathBuf::from(file)))
        })
    })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::{env, fs, process};

    use super::SaveTarget;

    fn chosen(path: &str) -> SaveTarget {
        SaveTarget::chosen(PathBuf::from(path))
    }

    #[test]
    fn sdw_extension_is_added_when_missing() {
        assert_eq!(chosen("/tmp/sunday").path, Path::new("/tmp/sunday.sdw"));
        assert!(chosen("/tmp/sunday").extension_added);
    }

    #[test]
    fn dot_in_file_name_is_not_sdw_extension() {
        assert_eq!(
            chosen("/tmp/Sunday 1.5").path,
            Path::new("/tmp/Sunday 1.5.sdw")
        );
        assert_eq!(
            chosen("/tmp/Service 12.11").path,
            Path::new("/tmp/Service 12.11.sdw")
        );
    }

    #[test]
    fn sdw_extension_is_kept_case_insensitively() {
        for name in ["/tmp/sunday.sdw", "/tmp/sunday.SDW"] {
            let target = chosen(name);

            assert_eq!(target.path, Path::new(name));
            assert!(!target.extension_added);
        }
    }

    #[test]
    fn does_not_silently_overwrite_completed_file_name() {
        let dir = env::temp_dir().join(format!("sdw-files-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("sunday.sdw"), "old").unwrap();

        let completed = SaveTarget::chosen(dir.join("sunday"));
        let explicit = SaveTarget::chosen(dir.join("sunday.sdw"));
        let fresh = SaveTarget::chosen(dir.join("new"));

        assert!(completed.is_taken());
        assert!(!explicit.is_taken());
        assert!(!fresh.is_taken());

        let _ = fs::remove_dir_all(&dir);
    }
}

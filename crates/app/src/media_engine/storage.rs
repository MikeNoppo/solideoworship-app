use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, Weak};

use sdw_core::slide::Slide;
use sdw_core::{BackgroundMedia, MediaExt, MediaFit, MediaHash, MediaKind, MediaRef};
use sdw_library::{
    Library, MediaId, MediaSummary, NewMedia, cas_file_path, store_file_in_cas, thumb_file_path,
};
use sdw_media::{ImageTier, decode_image_capped};

use crate::i18n::t;
use crate::work::{Outcome, describe};

const STAGE_MAX_WIDTH: u32 = 1920;
const STAGE_MAX_HEIGHT: u32 = 1080;

#[derive(Clone, Default)]
pub struct CasLocks(Arc<Mutex<HashMap<MediaHash, Weak<Mutex<()>>>>>);

impl CasLocks {
    pub fn with_lock<R>(&self, sha256: &MediaHash, f: impl FnOnce() -> R) -> R {
        let entry = {
            let mut map = self.0.lock().unwrap_or_else(|e| e.into_inner());
            map.retain(|_, weak| weak.strong_count() > 0);
            if let Some(existing) = map.get(sha256).and_then(Weak::upgrade) {
                existing
            } else {
                let arc = Arc::new(Mutex::new(()));
                map.insert(sha256.clone(), Arc::downgrade(&arc));
                arc
            }
        };
        let _guard = entry.lock().unwrap_or_else(|e| e.into_inner());
        f()
    }
}

pub(super) fn load_or_generate_image(
    media_dir: &Path,
    thumb_dir: &Path,
    sha256: &MediaHash,
    ext: &MediaExt,
    kind: MediaKind,
    tier: ImageTier,
) -> Outcome<sdw_media::DecodedRgba> {
    match tier {
        ImageTier::Stage => {
            if kind != MediaKind::Image {
                return Err("stage image requested for non-image media".into());
            }
            let cas = cas_file_path(media_dir, sha256, ext);
            decode_image_capped(&cas, STAGE_MAX_WIDTH, STAGE_MAX_HEIGHT)
                .map_err(|err| err.to_string().into_boxed_str())
        }
        ImageTier::Thumb => {
            let thumb = thumb_file_path(thumb_dir, sha256);
            if thumb.is_file() {
                return decode_image_capped(&thumb, 320, 320)
                    .map_err(|err| err.to_string().into_boxed_str());
            }
            let cas = cas_file_path(media_dir, sha256, ext);
            match kind {
                MediaKind::Image => decode_image_capped(&cas, 320, 320)
                    .map_err(|err| err.to_string().into_boxed_str()),
                MediaKind::Video => {
                    sdw_media::generate_video_thumbnail(&cas, &thumb, 320)
                        .map_err(|err| err.to_string().into_boxed_str())?;
                    decode_image_capped(&thumb, 320, 320)
                        .map_err(|err| err.to_string().into_boxed_str())
                }
                MediaKind::Audio => Err("audio media has no thumbnail".into()),
            }
        }
    }
}

pub fn resolve_slide_media_config<'a>(
    slide: Option<&'a Slide>,
    background: Option<&'a BackgroundMedia>,
) -> Option<(&'a MediaRef, MediaFit, bool, bool)> {
    if let Some(media) = slide.and_then(|s| s.media.as_ref()) {
        return Some((media, MediaFit::Contain, false, false));
    }
    match background? {
        BackgroundMedia::Image { media, fit } => Some((media, *fit, true, true)),
        BackgroundMedia::Video {
            media,
            fit,
            loop_playback,
            muted,
        } => Some((media, *fit, *loop_playback, *muted)),
    }
}

pub fn media_ref(summary: &MediaSummary) -> MediaRef {
    MediaRef {
        sha256: summary.sha256.clone(),
        ext: summary.ext.clone(),
        title: Arc::clone(&summary.title),
        kind: summary.kind,
        width: summary.width,
        height: summary.height,
        duration_ms: summary.duration_ms,
    }
}

pub fn prepare_media_import(
    src: &Path,
    media_dir: &Path,
    thumb_dir: &Path,
    cas_locks: &CasLocks,
) -> Outcome<NewMedia> {
    let ext_str = src
        .extension()
        .and_then(OsStr::to_str)
        .ok_or_else(|| Box::<str>::from(t().library.unavailable_body))?;
    let ext =
        MediaExt::parse(ext_str).ok_or_else(|| Box::<str>::from(t().library.unavailable_body))?;
    let title_str = src
        .file_stem()
        .and_then(OsStr::to_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(t().schedule.media);
    let title: Arc<str> = Arc::from(title_str);

    let (sha256, byte_size) =
        sdw_media::sha256_file(src).map_err(|err| err.to_string().into_boxed_str())?;

    let (kind, width, height, duration_ms) = cas_locks.with_lock(&sha256, || {
        let thumb_dest = thumb_file_path(thumb_dir, &sha256);
        let probed = match ext.as_str() {
            "png" | "jpg" | "jpeg" | "webp" => {
                let (w, h) = sdw_media::generate_image_thumbnail(src, &thumb_dest, 320)
                    .map_err(|err| err.to_string().into_boxed_str())?;
                (MediaKind::Image, Some(w), Some(h), None)
            }
            _ => {
                let probe =
                    sdw_media::probe_media(src).map_err(|err| err.to_string().into_boxed_str())?;
                let probe = if probe.kind == MediaKind::Video {
                    sdw_media::generate_video_thumbnail(src, &thumb_dest, 320)
                        .map_err(|err| err.to_string().into_boxed_str())?
                } else {
                    probe
                };
                (probe.kind, probe.width, probe.height, probe.duration_ms)
            }
        };

        store_file_in_cas(src, media_dir, &sha256, &ext).map_err(describe)?;
        Ok::<_, Box<str>>(probed)
    })?;

    Ok(NewMedia {
        sha256,
        kind,
        title,
        ext,
        width,
        height,
        duration_ms,
        byte_size,
    })
}

pub fn commit_media_import(
    library: &Library,
    src: &Path,
    media_dir: &Path,
    thumb_dir: &Path,
    new_media: &NewMedia,
    cas_locks: &CasLocks,
) -> Result<MediaSummary, sdw_library::Error> {
    cas_locks.with_lock(&new_media.sha256, || {
        let cas_path = store_file_in_cas(src, media_dir, &new_media.sha256, &new_media.ext)?;
        let thumb_dest = thumb_file_path(thumb_dir, &new_media.sha256);
        if !thumb_dest.is_file() {
            match new_media.kind {
                MediaKind::Image => {
                    sdw_media::generate_image_thumbnail(&cas_path, &thumb_dest, 320)
                        .map_err(io::Error::other)?;
                }
                MediaKind::Video => {
                    sdw_media::generate_video_thumbnail(&cas_path, &thumb_dest, 320)
                        .map_err(io::Error::other)?;
                }
                MediaKind::Audio => {}
            }
        }
        let id = library.upsert_media(new_media)?;
        library.media(id)
    })
}

pub fn delete_media_with_files(
    library: &Library,
    id: MediaId,
    media_dir: &Path,
    thumb_dir: &Path,
    cas_locks: &CasLocks,
) -> Result<Option<MediaSummary>, sdw_library::Error> {
    let existing = match library.media(id) {
        Ok(summary) => summary,
        Err(sdw_library::Error::NotFound) => return Ok(None),
        Err(error) => return Err(error),
    };

    cas_locks.with_lock(&existing.sha256, || {
        let deleted = library.delete_media(id)?;
        if let Some(ref removed) = deleted {
            let _ = fs::remove_file(cas_file_path(media_dir, &removed.sha256, &removed.ext));
            let _ = fs::remove_file(thumb_file_path(thumb_dir, &removed.sha256));
        }
        Ok(deleted)
    })
}

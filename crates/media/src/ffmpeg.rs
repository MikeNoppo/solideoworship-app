mod player;
#[cfg(test)]
mod tests;

use std::fmt;
use std::fs::{self, File};
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::thread::{self, JoinHandle};

use ac_ffmpeg::codec::video::filter::VideoFilter;
use ac_ffmpeg::codec::video::{VideoDecoder, VideoFrame as FfVideoFrame};
use ac_ffmpeg::codec::{Decoder, Filter};
use ac_ffmpeg::format::demuxer::{Demuxer, DemuxerWithStreamInfo, SeekTarget};
use ac_ffmpeg::format::io::IO;
use ac_ffmpeg::time::Timestamp;
use image::ImageEncoder;
use image::codecs::webp::WebPEncoder;
use sdw_core::MediaKind;

use crate::MediaError;
use crate::audio::{AudioConsumer, AudioOutput, AudioRingBuffer};
use crate::image::{fit_within, temp_thumb_path};
use crate::video::{PlaybackStatus, VideoFrame};

const AUDIO_RING_SAMPLES: usize = 65_536;
const TARGET_AUDIO_CHANNELS: u32 = 2;
const FALLBACK_AUDIO_RATE: u32 = 48_000;
const FRAME_POOL_SLOTS: usize = 5;
const VIDEO_LOOKAHEAD: usize = 3;
const MAX_VIDEO_AHEAD_ON_AUDIO_SEARCH: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaProbe {
    pub kind: MediaKind,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub duration_ms: Option<u64>,
}

pub fn probe_media(path: &Path) -> Result<MediaProbe, MediaError> {
    let demuxer = open_demuxer(path)?;
    Ok(inspect_streams(&demuxer).probe)
}

pub fn generate_video_thumbnail(
    src: &Path,
    dest_webp: &Path,
    max_width: u32,
) -> Result<MediaProbe, MediaError> {
    if max_width == 0 {
        return Err(MediaError::EmptyDimensions);
    }

    let mut demuxer = open_demuxer(src)?;
    let info = inspect_streams(&demuxer);
    let video_idx = info.video_index.ok_or(MediaError::NoVideoStream)?;

    let seek_ms = info
        .probe
        .duration_ms
        .filter(|&dur| dur > 1_000)
        .map(|dur| (dur / 10).min(5_000));
    if let Some(ms) = seek_ms {
        let _ = demuxer.seek_to_timestamp(
            Timestamp::from_millis(i64::try_from(ms).unwrap_or(0)),
            SeekTarget::UpTo,
        );
    }

    let mut frame = decode_first_video_frame(&mut demuxer, video_idx)?;
    if frame.is_none() && seek_ms.is_some() {
        let mut fresh = open_demuxer(src)?;
        frame = decode_first_video_frame(&mut fresh, video_idx)?;
    }

    let frame = frame.ok_or(MediaError::NoVideoStream)?;
    let src_w = u32::try_from(frame.width()).unwrap_or(0);
    let src_h = u32::try_from(frame.height()).unwrap_or(0);
    if src_w == 0 || src_h == 0 {
        return Err(MediaError::EmptyDimensions);
    }

    let (dst_w, dst_h) = fit_within(src_w, src_h, max_width, max_width);
    let mut scaler = VideoFilter::builder(frame.width(), frame.height(), frame.pixel_format())
        .build(&format!(
            "scale={dst_w}:{dst_h}:flags=bilinear:in_color_matrix=auto,format=rgba"
        ))
        .map_err(decoder_error)?;
    scaler.try_push(frame).map_err(decoder_error)?;
    let scaled = scaler
        .take()
        .map_err(decoder_error)?
        .ok_or(MediaError::NoVideoStream)?;
    let planes = scaled.planes();
    let plane = &planes[0];
    let row_bytes = (dst_w as usize) * 4;
    let line_size = plane.line_size();
    let raw_plane = plane.data();

    let rgba = if line_size == row_bytes {
        raw_plane[..row_bytes * dst_h as usize].to_vec()
    } else {
        let mut compact = Vec::with_capacity(row_bytes * dst_h as usize);
        for row in 0..dst_h as usize {
            let offset = row * line_size;
            compact.extend_from_slice(&raw_plane[offset..offset + row_bytes]);
        }
        compact
    };

    if let Some(parent) = dest_webp.parent() {
        fs::create_dir_all(parent)?;
    }

    let tmp = temp_thumb_path(dest_webp);
    let write_result = (|| -> Result<(), MediaError> {
        let file = File::create(&tmp)?;
        let writer = BufWriter::new(file);
        WebPEncoder::new_lossless(writer)
            .write_image(&rgba, dst_w, dst_h, image::ExtendedColorType::Rgba8)
            .map_err(|err| MediaError::ImageDecode(err.to_string()))?;
        Ok(())
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }

    if let Err(err) = fs::rename(&tmp, dest_webp) {
        let _ = fs::remove_file(&tmp);
        if !dest_webp.is_file() {
            return Err(err.into());
        }
    }

    Ok(info.probe)
}

pub trait MediaSink: Send + 'static {
    fn on_frame(&self, frame: Arc<VideoFrame>);
    fn on_status(&self, status: PlaybackStatus);
    fn on_error(&self, message: String);
}

#[derive(Clone, Copy)]
struct PlaybackOptions {
    looping: bool,
    muted: bool,
    auto_play: bool,
}

enum PlayerCommand {
    Play,
    Pause,
    Stop,
    Seek(u64),
    SetMuted(bool),
    SetLooping(bool),
    Shutdown,
}

pub struct MediaPlayer {
    tx: Sender<PlayerCommand>,
    silence: Arc<AtomicBool>,
    worker: Option<JoinHandle<()>>,
    probe: MediaProbe,
}

impl fmt::Debug for MediaPlayer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MediaPlayer")
            .field("probe", &self.probe)
            .finish_non_exhaustive()
    }
}

impl MediaPlayer {
    pub fn open(
        path: PathBuf,
        looping: bool,
        muted: bool,
        auto_play: bool,
        sink: impl MediaSink,
    ) -> Result<Self, MediaError> {
        Self::open_with_audio_output(path, looping, muted, auto_play, sink, |consumer| {
            let output = AudioOutput::open(consumer)?;
            Some((output.sample_rate, u32::from(output.channels), output))
        })
    }

    fn open_with_audio_output<Output>(
        path: PathBuf,
        looping: bool,
        muted: bool,
        auto_play: bool,
        sink: impl MediaSink,
        open_audio: impl FnOnce(AudioConsumer) -> Option<(u32, u32, Output)> + Send + 'static,
    ) -> Result<Self, MediaError> {
        let demuxer = open_demuxer(&path)?;
        let info = inspect_streams(&demuxer);
        let probe = info.probe;
        let (audio_ring, audio_consumer) = AudioRingBuffer::channel(AUDIO_RING_SAMPLES);
        let silence = audio_ring.silence_signal();
        let options = PlaybackOptions {
            looping,
            muted,
            auto_play,
        };

        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("sdw-media-player".to_owned())
            .spawn(move || {
                let audio_output = info.audio_index.and_then(|_| open_audio(audio_consumer));
                player::run_player(
                    demuxer,
                    info,
                    options,
                    audio_output
                        .as_ref()
                        .map(|(rate, channels, _)| (*rate, *channels)),
                    audio_ring,
                    rx,
                    sink,
                );
            })?;

        Ok(Self {
            tx,
            silence,
            worker: Some(worker),
            probe,
        })
    }

    pub fn probe(&self) -> MediaProbe {
        self.probe
    }

    pub fn play(&self) {
        let _ = self.tx.send(PlayerCommand::Play);
    }

    pub fn pause(&self) {
        let _ = self.tx.send(PlayerCommand::Pause);
    }

    pub fn stop(&self) {
        let _ = self.tx.send(PlayerCommand::Stop);
    }

    pub fn seek(&self, target_ms: u64) {
        let _ = self.tx.send(PlayerCommand::Seek(target_ms));
    }

    pub fn set_muted(&self, muted: bool) {
        let _ = self.tx.send(PlayerCommand::SetMuted(muted));
    }

    pub fn set_looping(&self, looping: bool) {
        let _ = self.tx.send(PlayerCommand::SetLooping(looping));
    }

    pub fn silence_for_close(&self) {
        self.silence.store(true, Ordering::Release);
        let _ = self.tx.send(PlayerCommand::Shutdown);
    }
}

impl Drop for MediaPlayer {
    fn drop(&mut self) {
        self.silence.store(true, Ordering::Release);
        let _ = self.tx.send(PlayerCommand::Shutdown);
        if let Some(handle) = self.worker.take() {
            let _ = handle.join();
        }
    }
}

struct StreamInfo {
    probe: MediaProbe,
    video_index: Option<usize>,
    audio_index: Option<usize>,
}

fn decoder_error(err: impl fmt::Display) -> MediaError {
    MediaError::Decoder(err.to_string())
}

fn open_demuxer(path: &Path) -> Result<DemuxerWithStreamInfo<File>, MediaError> {
    let file = File::open(path)?;
    let io = IO::from_seekable_read_stream(file);
    Demuxer::builder()
        .build(io)
        .map_err(decoder_error)?
        .find_stream_info(None)
        .map_err(|(_, err)| decoder_error(err))
}

fn inspect_streams(demuxer: &DemuxerWithStreamInfo<File>) -> StreamInfo {
    let mut video_index = None;
    let mut audio_index = None;
    let mut width = None;
    let mut height = None;
    let mut duration_ms = None;

    for (idx, stream) in demuxer.streams().iter().enumerate() {
        let params = stream.codec_parameters();
        let stream_dur = stream
            .duration()
            .as_millis()
            .and_then(|ms| u64::try_from(ms).ok());

        if video_index.is_none() && params.is_video_codec() {
            if let Some(vparams) = params.into_video_codec_parameters() {
                let is_still = matches!(
                    vparams.decoder_name(),
                    Some("png" | "mjpeg" | "webp" | "bmp" | "gif")
                ) && stream.frames() == Some(1);
                if !is_still {
                    video_index = Some(idx);
                    width = u32::try_from(vparams.width()).ok().filter(|&w| w > 0);
                    height = u32::try_from(vparams.height()).ok().filter(|&h| h > 0);
                    duration_ms = stream_dur;
                }
            }
        } else if audio_index.is_none() && params.is_audio_codec() {
            audio_index = Some(idx);
            if duration_ms.is_none() {
                duration_ms = stream_dur;
            }
        }
    }

    let kind = if video_index.is_some() {
        MediaKind::Video
    } else if audio_index.is_some() {
        MediaKind::Audio
    } else {
        MediaKind::Image
    };

    StreamInfo {
        probe: MediaProbe {
            kind,
            width,
            height,
            duration_ms,
        },
        video_index,
        audio_index,
    }
}

fn decode_first_video_frame(
    demuxer: &mut DemuxerWithStreamInfo<File>,
    video_idx: usize,
) -> Result<Option<FfVideoFrame>, MediaError> {
    let mut decoder = VideoDecoder::from_stream(&demuxer.streams()[video_idx])
        .map_err(decoder_error)?
        .build()
        .map_err(decoder_error)?;

    while let Some(packet) = demuxer.take().map_err(decoder_error)? {
        if packet.stream_index() != video_idx {
            continue;
        }
        decoder.push(packet).map_err(decoder_error)?;
        if let Some(frame) = decoder.take().map_err(decoder_error)? {
            return Ok(Some(frame));
        }
    }

    decoder.flush().map_err(decoder_error)?;
    decoder.take().map_err(decoder_error)
}

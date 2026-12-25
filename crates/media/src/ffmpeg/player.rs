use std::collections::VecDeque;
use std::fs::File;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use ac_ffmpeg::codec::audio::{AudioDecoder, AudioResampler, ChannelLayout, SampleFormat};
use ac_ffmpeg::codec::video::filter::VideoFilter;
use ac_ffmpeg::codec::video::{
    PixelFormat as FfPixelFormat, VideoDecoder, VideoFrame as FfVideoFrame,
};
use ac_ffmpeg::codec::{AudioCodecParameters, Decoder, Filter};
use ac_ffmpeg::format::demuxer::{DemuxerWithStreamInfo, SeekTarget};
use ac_ffmpeg::packet::Packet;
use ac_ffmpeg::time::Timestamp;

use super::{
    FALLBACK_AUDIO_RATE, FRAME_POOL_SLOTS, MAX_VIDEO_AHEAD_ON_AUDIO_SEARCH, PlaybackOptions,
    PlayerCommand, StreamInfo, TARGET_AUDIO_CHANNELS, VIDEO_LOOKAHEAD, decoder_error,
};
use crate::MediaError;
use crate::audio::AudioProducer;
use crate::video::{FramePool, PixelFormat, PlaybackState, PlaybackStatus, VideoFrame};

use super::MediaSink;

pub(super) struct PlayerDecoders {
    video: Option<VideoDecoder>,
    audio: Option<AudioDecoder>,
    resampler: Option<AudioResampler>,
    scaler: Option<(FfPixelFormat, usize, usize, VideoFilter)>,
    sample_rate: u32,
    channels: u32,
}

impl PlayerDecoders {
    fn new(
        demuxer: &DemuxerWithStreamInfo<File>,
        info: &StreamInfo,
        output_rate: u32,
        output_channels: u32,
    ) -> Result<Self, MediaError> {
        let video = info
            .video_index
            .map(|idx| {
                VideoDecoder::from_stream(&demuxer.streams()[idx])
                    .map_err(decoder_error)?
                    .set_option("threads", "4")
                    .build()
                    .map_err(decoder_error)
            })
            .transpose()?;

        let (audio, resampler) = if let Some(idx) = info.audio_index {
            let params: AudioCodecParameters = demuxer.streams()[idx]
                .codec_parameters()
                .into_audio_codec_parameters()
                .ok_or_else(|| MediaError::Decoder("missing audio codec parameters".to_owned()))?;
            let decoder = AudioDecoder::from_stream(&demuxer.streams()[idx])
                .map_err(decoder_error)?
                .build()
                .map_err(decoder_error)?;
            let target_layout = ChannelLayout::from_channels(output_channels)
                .ok_or_else(|| MediaError::Decoder("invalid output channel layout".to_owned()))?;
            let target_fmt: SampleFormat = "flt"
                .parse()
                .map_err(|_| MediaError::Decoder("unsupported flt sample format".to_owned()))?;
            let resampler = AudioResampler::builder()
                .source_channel_layout(params.channel_layout().to_owned())
                .source_sample_format(params.sample_format())
                .source_sample_rate(params.sample_rate())
                .target_channel_layout(target_layout)
                .target_sample_format(target_fmt)
                .target_sample_rate(output_rate)
                .build()
                .map_err(decoder_error)?;
            (Some(decoder), Some(resampler))
        } else {
            (None, None)
        };

        Ok(Self {
            video,
            audio,
            resampler,
            scaler: None,
            sample_rate: output_rate,
            channels: output_channels,
        })
    }

    fn rebuild(
        &mut self,
        demuxer: &DemuxerWithStreamInfo<File>,
        info: &StreamInfo,
    ) -> Result<(), MediaError> {
        *self = Self::new(demuxer, info, self.sample_rate, self.channels)?;
        Ok(())
    }
}

struct PlayerContext<S: MediaSink> {
    demuxer: DemuxerWithStreamInfo<File>,
    info: StreamInfo,
    decoders: PlayerDecoders,
    audio_ring: AudioProducer,
    use_audio_clock: bool,
    audio_start_ms: Option<u64>,
    paused_seeked: bool,
    output_rate: u32,
    pool: Arc<FramePool>,
    video_queue: VecDeque<Arc<VideoFrame>>,
    audio_backlog: Vec<f32>,
    audio_backlog_offset: usize,
    eof: bool,
    finished: bool,
    state: PlaybackState,
    muted: bool,
    looping: bool,
    seek_origin_ms: u64,
    clock_origin_ms: u64,
    current_pos_ms: u64,
    play_started_at: Instant,
    sink: S,
}

impl<S: MediaSink> PlayerContext<S> {
    fn emit_status(&self) {
        self.sink.on_status(PlaybackStatus {
            state: self.state,
            position_ms: self.current_pos_ms,
            duration_ms: self.info.probe.duration_ms,
            muted: self.muted,
            looping: self.looping,
        });
    }

    fn apply_command(&mut self, cmd: PlayerCommand, last_status_at: &mut Instant) -> bool {
        if !self.handle_command(cmd) {
            return false;
        }
        self.emit_status();
        *last_status_at = Instant::now();
        true
    }

    fn needs_video(&self) -> bool {
        self.info.video_index.is_some() && self.video_queue.len() < VIDEO_LOOKAHEAD
    }

    fn needs_audio(&self) -> bool {
        self.info.audio_index.is_some()
            && self.audio_backlog.is_empty()
            && self.audio_ring.available_read() < self.audio_ring.capacity() / 2
            && (self.info.video_index.is_none()
                || self.video_queue.len() < MAX_VIDEO_AHEAD_ON_AUDIO_SEARCH)
    }

    fn clock_ms(&self) -> u64 {
        if self.use_audio_clock {
            self.clock_origin_ms.saturating_add(
                self.audio_ring.played_frames().saturating_mul(1_000)
                    / u64::from(self.output_rate.max(1)),
            )
        } else {
            self.clock_origin_ms.saturating_add(
                u64::try_from(self.play_started_at.elapsed().as_millis()).unwrap_or(u64::MAX),
            )
        }
    }

    fn rebase_clock(&mut self, position_ms: u64) {
        self.clock_origin_ms = position_ms;
        self.play_started_at = Instant::now();
        self.audio_ring.reset_clock(0);
    }

    fn update_clock(&mut self) -> u64 {
        let now_ms = self.clock_ms();
        let audio_empty = self.audio_backlog.is_empty() && self.audio_ring.available_read() == 0;
        if self.use_audio_clock {
            let video_stalled = self.video_queue.len() >= VIDEO_LOOKAHEAD
                && (self.video_queue.len() >= MAX_VIDEO_AHEAD_ON_AUDIO_SEARCH
                    || self
                        .video_queue
                        .back()
                        .is_some_and(|frame| frame.pts_ms() > now_ms.saturating_add(1_000)));
            if (audio_empty && (self.eof || video_stalled)) || self.info.audio_index.is_none() {
                self.audio_ring.set_paused(true);
                self.use_audio_clock = false;
                self.audio_start_ms = None;
                self.rebase_clock(now_ms);
            }
        } else if !audio_empty && self.audio_start_ms.is_some_and(|start| now_ms >= start) {
            self.rebase_clock(now_ms);
            self.use_audio_clock = true;
            self.audio_ring.set_paused(false);
        }
        now_ms
    }

    fn disable_disconnected_audio(&mut self) {
        if self.info.audio_index.is_some() && !self.audio_ring.is_consumer_active() {
            self.info.audio_index = None;
            self.decoders.audio = None;
            self.decoders.resampler = None;
            self.eof |= self.info.video_index.is_none();
            self.audio_ring.flush();
            self.audio_backlog.clear();
            self.audio_backlog_offset = 0;
        }
    }

    fn flush_audio_backlog(&mut self) {
        while self.audio_backlog_offset < self.audio_backlog.len() {
            let pushed = self
                .audio_ring
                .push(&self.audio_backlog[self.audio_backlog_offset..]);
            self.audio_backlog_offset += pushed;
            if self.audio_backlog_offset == self.audio_backlog.len() {
                self.audio_backlog.clear();
                self.audio_backlog_offset = 0;
            }
            if pushed == 0 {
                break;
            }
        }
    }

    fn reset_playback(&mut self, target_ms: u64) -> Result<(), MediaError> {
        self.audio_ring.set_paused(true);
        self.audio_ring.flush();
        self.video_queue.clear();
        self.audio_backlog.clear();
        self.audio_backlog_offset = 0;
        self.eof = self.info.video_index.is_none() && self.info.audio_index.is_none();
        self.finished = false;
        self.paused_seeked = false;
        self.audio_start_ms = None;
        self.use_audio_clock = self.info.audio_index.is_some() && self.info.video_index.is_none();
        self.seek_origin_ms = target_ms;
        self.current_pos_ms = target_ms;

        let ts = Timestamp::from_millis(i64::try_from(target_ms).unwrap_or(0));
        let result = self
            .demuxer
            .seek_to_timestamp(ts, SeekTarget::UpTo)
            .map_err(decoder_error)
            .and_then(|()| self.decoders.rebuild(&self.demuxer, &self.info));
        self.rebase_clock(target_ms);
        self.audio_ring
            .set_paused(self.state != PlaybackState::Playing || !self.use_audio_clock);
        result
    }

    fn handle_command(&mut self, cmd: PlayerCommand) -> bool {
        match cmd {
            PlayerCommand::Shutdown => return false,
            PlayerCommand::Play => {
                if self.state == PlaybackState::Playing {
                    return true;
                }
                let restart_at = if self.state == PlaybackState::Stopped || self.paused_seeked {
                    Some(self.current_pos_ms)
                } else if self.finished {
                    Some(0)
                } else {
                    None
                };
                if let Some(target) = restart_at {
                    if let Err(err) = self.reset_playback(target) {
                        self.sink.on_error(err.to_string());
                        return true;
                    }
                } else {
                    self.rebase_clock(self.current_pos_ms);
                }
                self.state = PlaybackState::Playing;
                self.audio_ring.set_paused(!self.use_audio_clock);
            }
            PlayerCommand::Pause => {
                self.state = PlaybackState::Paused;
                self.audio_ring.set_paused(true);
            }
            PlayerCommand::Stop => {
                self.state = PlaybackState::Stopped;
                self.audio_ring.set_paused(true);
                let _ = self.reset_playback(0);
                if self.info.video_index.is_some()
                    && let Some(frame) = self.decode_until_video_target(0)
                {
                    self.sink.on_frame(frame);
                }
            }
            PlayerCommand::Seek(target_ms) => {
                let clamped = self
                    .info
                    .probe
                    .duration_ms
                    .map_or(target_ms, |dur| target_ms.min(dur));
                if let Err(err) = self.reset_playback(clamped) {
                    self.sink.on_error(err.to_string());
                    return true;
                }
                if self.state != PlaybackState::Playing && self.info.video_index.is_some() {
                    if let Some(frame) = self.decode_until_video_target(clamped) {
                        self.sink.on_frame(frame);
                    }
                    self.paused_seeked = true;
                }
            }
            PlayerCommand::SetMuted(value) => {
                self.muted = value;
                self.audio_ring.set_muted(value);
            }
            PlayerCommand::SetLooping(value) => {
                self.looping = value;
            }
        }
        true
    }

    fn decode_until_video_target(&mut self, target_ms: u64) -> Option<Arc<VideoFrame>> {
        let video_idx = self.info.video_index?;
        let mut last_frame = None;

        while let Ok(Some(packet)) = self.demuxer.take() {
            if packet.stream_index() != video_idx {
                continue;
            }
            let Some(vdec) = self.decoders.video.as_mut() else {
                break;
            };
            if vdec.push(packet).is_err() {
                break;
            }
            while let Ok(Some(raw)) = vdec.take() {
                let pts_ms = frame_pts_ms(&raw);
                if let Some(frame) = copy_video_frame(raw, &mut self.decoders.scaler, &self.pool) {
                    last_frame = Some(frame);
                }
                if pts_ms >= target_ms {
                    return last_frame;
                }
            }
        }

        if let Some(vdec) = self.decoders.video.as_mut() {
            let _ = vdec.flush();
            while let Ok(Some(raw)) = vdec.take() {
                let pts_ms = frame_pts_ms(&raw);
                if let Some(frame) = copy_video_frame(raw, &mut self.decoders.scaler, &self.pool) {
                    last_frame = Some(frame);
                }
                if pts_ms >= target_ms {
                    break;
                }
            }
        }

        self.eof = true;
        last_frame
    }

    fn pump_packets(&mut self) -> Result<(), MediaError> {
        let min_pts_ms = self.seek_origin_ms;
        for _ in 0..128 {
            if !self.needs_video() && !self.needs_audio() {
                break;
            }
            match self.demuxer.take().map_err(decoder_error)? {
                Some(packet) => {
                    let idx = packet.stream_index();
                    if Some(idx) == self.info.video_index {
                        self.decode_video_packet(packet, min_pts_ms)?;
                    } else if Some(idx) == self.info.audio_index {
                        self.decode_audio_packet(packet, min_pts_ms)?;
                    }
                }
                None => {
                    self.flush_eof()?;
                    break;
                }
            }
        }
        Ok(())
    }

    fn decode_video_packet(&mut self, packet: Packet, min_pts_ms: u64) -> Result<(), MediaError> {
        let Some(vdec) = self.decoders.video.as_mut() else {
            return Ok(());
        };
        vdec.push(packet).map_err(decoder_error)?;
        while let Some(raw) = vdec.take().map_err(decoder_error)? {
            if is_before_seek_origin(raw.pts(), min_pts_ms) {
                continue;
            }
            if let Some(frame) = copy_video_frame(raw, &mut self.decoders.scaler, &self.pool) {
                self.video_queue.push_back(frame);
            }
        }
        Ok(())
    }

    fn decode_audio_packet(&mut self, packet: Packet, min_pts_ms: u64) -> Result<(), MediaError> {
        let (Some(adec), Some(resampler)) = (
            self.decoders.audio.as_mut(),
            self.decoders.resampler.as_mut(),
        ) else {
            return Ok(());
        };
        let channels = self.decoders.channels as usize;
        adec.push(packet).map_err(decoder_error)?;
        while let Some(raw) = adec.take().map_err(decoder_error)? {
            if is_before_seek_origin(raw.pts(), min_pts_ms) {
                continue;
            }
            resampler.push(raw).map_err(decoder_error)?;
            drain_resampled_audio(
                resampler,
                channels,
                &mut self.audio_ring,
                &mut self.audio_backlog,
                &mut self.audio_backlog_offset,
                &mut self.audio_start_ms,
            )?;
        }
        Ok(())
    }

    fn flush_eof(&mut self) -> Result<(), MediaError> {
        self.eof = true;
        if let Some(vdec) = self.decoders.video.as_mut() {
            let _ = vdec.flush();
            while let Ok(Some(raw)) = vdec.take() {
                if let Some(frame) = copy_video_frame(raw, &mut self.decoders.scaler, &self.pool) {
                    self.video_queue.push_back(frame);
                }
            }
        }
        if let (Some(adec), Some(resampler)) = (
            self.decoders.audio.as_mut(),
            self.decoders.resampler.as_mut(),
        ) {
            let channels = self.decoders.channels as usize;
            let _ = adec.flush();
            while let Ok(Some(raw)) = adec.take() {
                let _ = resampler.push(raw);
            }
            let _ = resampler.flush();
            drain_resampled_audio(
                resampler,
                channels,
                &mut self.audio_ring,
                &mut self.audio_backlog,
                &mut self.audio_backlog_offset,
                &mut self.audio_start_ms,
            )?;
        }
        Ok(())
    }
}

pub(super) fn run_player(
    demuxer: DemuxerWithStreamInfo<File>,
    mut info: StreamInfo,
    options: PlaybackOptions,
    audio_config: Option<(u32, u32)>,
    audio_ring: AudioProducer,
    rx: Receiver<PlayerCommand>,
    sink: impl MediaSink,
) {
    audio_ring.set_muted(options.muted);
    if audio_config.is_none() {
        info.audio_index = None;
    }
    let (output_rate, output_channels) =
        audio_config.unwrap_or((FALLBACK_AUDIO_RATE, TARGET_AUDIO_CHANNELS));
    let use_audio_clock = info.audio_index.is_some() && info.video_index.is_none();
    let initial_eof = info.video_index.is_none() && info.audio_index.is_none();

    let decoders = match PlayerDecoders::new(&demuxer, &info, output_rate, output_channels) {
        Ok(dec) => dec,
        Err(err) => {
            sink.on_error(err.to_string());
            return;
        }
    };

    let state = if options.auto_play {
        PlaybackState::Playing
    } else {
        PlaybackState::Paused
    };
    audio_ring.set_paused(state != PlaybackState::Playing || !use_audio_clock);

    let mut ctx = PlayerContext {
        demuxer,
        info,
        decoders,
        audio_ring,
        use_audio_clock,
        audio_start_ms: None,
        paused_seeked: false,
        output_rate,
        pool: FramePool::new(FRAME_POOL_SLOTS),
        video_queue: VecDeque::with_capacity(VIDEO_LOOKAHEAD + 2),
        audio_backlog: Vec::new(),
        audio_backlog_offset: 0,
        eof: initial_eof,
        finished: false,
        state,
        muted: options.muted,
        looping: options.looping,
        seek_origin_ms: 0,
        clock_origin_ms: 0,
        current_pos_ms: 0,
        play_started_at: Instant::now(),
        sink,
    };

    if !options.auto_play && ctx.info.video_index.is_some() {
        if let Some(frame) = ctx.decode_until_video_target(0) {
            ctx.sink.on_frame(frame);
        }
        ctx.paused_seeked = true;
    }

    ctx.emit_status();
    let mut last_status_at = Instant::now();

    loop {
        while let Ok(cmd) = rx.try_recv() {
            if !ctx.apply_command(cmd, &mut last_status_at) {
                return;
            }
        }

        if ctx.state != PlaybackState::Playing {
            match rx.recv() {
                Ok(cmd) => {
                    if !ctx.apply_command(cmd, &mut last_status_at) {
                        return;
                    }
                }
                Err(_) => return,
            }
            continue;
        }

        ctx.disable_disconnected_audio();
        ctx.flush_audio_backlog();

        if !ctx.eof
            && (ctx.needs_video() || ctx.needs_audio())
            && let Err(err) = ctx.pump_packets()
        {
            ctx.sink.on_error(err.to_string());
            ctx.state = PlaybackState::Stopped;
            ctx.audio_ring.set_paused(true);
            ctx.emit_status();
            continue;
        }

        let clock_ms = ctx.update_clock();
        ctx.current_pos_ms = ctx
            .info
            .probe
            .duration_ms
            .map_or(clock_ms, |dur| clock_ms.min(dur));

        let mut frame_to_emit = None;
        while let Some(front) = ctx.video_queue.front() {
            if front.pts_ms() <= clock_ms.saturating_add(4) {
                frame_to_emit = ctx.video_queue.pop_front();
            } else {
                break;
            }
        }
        if let Some(frame) = frame_to_emit {
            ctx.sink.on_frame(frame);
        }

        let silent_audio_only_pending = ctx.info.video_index.is_none()
            && ctx.info.audio_index.is_none()
            && ctx.info.probe.duration_ms.is_some_and(|dur| clock_ms < dur);
        if ctx.eof
            && !silent_audio_only_pending
            && ctx.video_queue.is_empty()
            && ctx.audio_backlog.is_empty()
            && ctx.audio_ring.available_read() == 0
        {
            if ctx.looping {
                if let Err(err) = ctx.reset_playback(0) {
                    ctx.sink.on_error(err.to_string());
                    ctx.state = PlaybackState::Stopped;
                    ctx.audio_ring.set_paused(true);
                }
            } else {
                ctx.finished = true;
                ctx.state = PlaybackState::Paused;
                ctx.audio_ring.set_paused(true);
                if let Some(dur) = ctx.info.probe.duration_ms {
                    ctx.current_pos_ms = dur;
                }
                ctx.emit_status();
                last_status_at = Instant::now();
                continue;
            }
        }

        if last_status_at.elapsed() >= Duration::from_millis(100) {
            ctx.emit_status();
            last_status_at = Instant::now();
        }

        let wait_ms = ctx.video_queue.front().map_or(15, |front| {
            front.pts_ms().saturating_sub(clock_ms).clamp(1, 20)
        });
        match rx.recv_timeout(Duration::from_millis(wait_ms)) {
            Ok(cmd) => {
                if !ctx.apply_command(cmd, &mut last_status_at) {
                    return;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn is_before_seek_origin(pts: Timestamp, min_pts_ms: u64) -> bool {
    pts.as_millis()
        .is_some_and(|ms| u64::try_from(ms).is_ok_and(|u| u + 30 < min_pts_ms))
}

fn drain_resampled_audio(
    resampler: &mut AudioResampler,
    channels: usize,
    audio_ring: &mut AudioProducer,
    audio_backlog: &mut Vec<f32>,
    audio_backlog_offset: &mut usize,
    audio_start_ms: &mut Option<u64>,
) -> Result<(), MediaError> {
    while let Some(resampled) = resampler.take().map_err(decoder_error)? {
        let valid_bytes = resampled
            .samples()
            .saturating_mul(channels)
            .saturating_mul(std::mem::size_of::<f32>());
        let planes = resampled.planes();
        let plane = planes[0].data();
        let clamped = &plane[..valid_bytes.min(plane.len())];
        if !clamped.is_empty() {
            audio_start_ms.get_or_insert_with(|| {
                resampled
                    .pts()
                    .as_millis()
                    .and_then(|ms| u64::try_from(ms).ok())
                    .unwrap_or(0)
            });
        }
        push_f32_samples(clamped, audio_ring, audio_backlog, audio_backlog_offset);
    }
    Ok(())
}

fn push_f32_samples(
    bytes: &[u8],
    audio_ring: &mut AudioProducer,
    audio_backlog: &mut Vec<f32>,
    audio_backlog_offset: &mut usize,
) {
    let (head, aligned, tail) = unsafe { bytes.align_to::<f32>() };
    if head.is_empty() && tail.is_empty() {
        let pushed = audio_ring.push(aligned);
        if pushed < aligned.len() {
            if *audio_backlog_offset > 0 {
                audio_backlog.drain(..*audio_backlog_offset);
                *audio_backlog_offset = 0;
            }
            audio_backlog.extend_from_slice(&aligned[pushed..]);
        }
        return;
    }

    if *audio_backlog_offset > 0 {
        audio_backlog.drain(..*audio_backlog_offset);
        *audio_backlog_offset = 0;
    }
    let start = audio_backlog.len();
    let (chunks, _) = bytes.as_chunks::<4>();
    for chunk in chunks {
        audio_backlog.push(f32::from_ne_bytes(*chunk));
    }
    if start == 0 {
        let pushed = audio_ring.push(audio_backlog);
        *audio_backlog_offset = pushed;
        if pushed == audio_backlog.len() {
            audio_backlog.clear();
            *audio_backlog_offset = 0;
        }
    }
}

fn frame_pts_ms(frame: &FfVideoFrame) -> u64 {
    frame
        .pts()
        .as_millis()
        .and_then(|ms| u64::try_from(ms).ok())
        .unwrap_or(0)
}

pub(super) fn copy_video_frame(
    raw: FfVideoFrame,
    scaler_slot: &mut Option<(FfPixelFormat, usize, usize, VideoFilter)>,
    pool: &Arc<FramePool>,
) -> Option<Arc<VideoFrame>> {
    let w = raw.width();
    let h = raw.height();
    if w == 0 || h == 0 {
        return None;
    }

    let pts_ms = frame_pts_ms(&raw);
    let src_fmt = raw.pixel_format();
    let (target_fmt, format_name) = if src_fmt.name() == "nv12" {
        (PixelFormat::Nv12, "nv12")
    } else {
        (PixelFormat::Yuv420p, "yuv420p")
    };
    if scaler_slot
        .as_ref()
        .is_none_or(|(fmt, sw, sh, _)| (*fmt, *sw, *sh) != (src_fmt, w, h))
    {
        let scaler = VideoFilter::builder(w, h, src_fmt)
            .build(&format!("scale=flags=fast_bilinear:in_color_matrix=auto:out_color_matrix=bt709:out_range=tv,format={format_name}"))
            .ok()?;
        *scaler_slot = Some((src_fmt, w, h, scaler));
    }
    let (_, _, _, scaler) = scaler_slot.as_mut()?;
    scaler.try_push(raw).ok()?;
    let frame = scaler.take().ok()??;

    let width_u32 = u32::try_from(w).ok()?;
    let height_u32 = u32::try_from(h).ok()?;
    let mut writer = pool.acquire(target_fmt, width_u32, height_u32)?;
    let (dst_y, dst_u, dst_v) = writer.planes_mut();
    let planes = frame.planes();

    copy_plane(&planes[0], w, h, dst_y);
    match target_fmt {
        PixelFormat::Nv12 => {
            let chroma_w = w.div_ceil(2) * 2;
            let chroma_h = h.div_ceil(2);
            copy_plane(&planes[1], chroma_w, chroma_h, dst_u);
        }
        PixelFormat::Yuv420p => {
            let chroma_w = w.div_ceil(2);
            let chroma_h = h.div_ceil(2);
            copy_plane(&planes[1], chroma_w, chroma_h, dst_u);
            copy_plane(&planes[2], chroma_w, chroma_h, dst_v);
        }
    }

    Some(writer.finish(pts_ms))
}

fn copy_plane(
    plane: &ac_ffmpeg::codec::video::frame::Plane<'_>,
    row_bytes: usize,
    rows: usize,
    dst: &mut [u8],
) {
    let line_size = plane.line_size();
    let src = plane.data();
    let actual_rows = rows.min(plane.line_count());
    if line_size == row_bytes
        && dst.len() >= row_bytes * actual_rows
        && src.len() >= row_bytes * actual_rows
    {
        dst[..row_bytes * actual_rows].copy_from_slice(&src[..row_bytes * actual_rows]);
        return;
    }

    for row in 0..actual_rows {
        let src_start = row * line_size;
        let dst_start = row * row_bytes;
        if src_start + row_bytes <= src.len() && dst_start + row_bytes <= dst.len() {
            dst[dst_start..dst_start + row_bytes]
                .copy_from_slice(&src[src_start..src_start + row_bytes]);
        }
    }
}

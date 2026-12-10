use std::collections::VecDeque;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread::JoinHandle;

const DEFAULT_FPS: f64 = 30.0;
const BRIGHTNESS_EPSILON: f64 = 0.005;
const MIN_EFFECTIVE_DURATION_SECS: f64 = 0.5;
const STDERR_TAIL_LIMIT: usize = 25;
const PASS1_PROGRESS_WEIGHT: f64 = 0.45;
const PASS2_PROGRESS_WEIGHT: f64 = 0.55;
const MPV_PIPE_BUF_SIZE: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputCodec {
    WebmVp8,
    WebmVp9,
    Mp4H264,
}

impl OutputCodec {
    pub fn label(&self) -> &'static str {
        match self {
            Self::WebmVp8 => "WebM (VP8 + Vorbis)",
            Self::WebmVp9 => "WebM (VP9 + Opus)",
            Self::Mp4H264 => "MP4 (H.264 + AAC)",
        }
    }

    pub fn extension(&self) -> &'static str {
        match self {
            Self::WebmVp8 | Self::WebmVp9 => "webm",
            Self::Mp4H264 => "mp4",
        }
    }

    pub fn all() -> &'static [Self] {
        &[Self::WebmVp8, Self::WebmVp9, Self::Mp4H264]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaxResolution {
    Original,
    P1080,
    P720,
    P480,
    P360,
}

impl MaxResolution {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Original => "Original",
            Self::P1080 => "1080p",
            Self::P720 => "720p",
            Self::P480 => "480p",
            Self::P360 => "360p",
        }
    }

    pub fn max_height(&self) -> Option<u32> {
        match self {
            Self::Original => None,
            Self::P1080 => Some(1080),
            Self::P720 => Some(720),
            Self::P480 => Some(480),
            Self::P360 => Some(360),
        }
    }

    pub fn all() -> &'static [Self] {
        &[
            Self::Original,
            Self::P1080,
            Self::P720,
            Self::P480,
            Self::P360,
        ]
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DynamicRange {
    Sdr,
    Hdr10,
    Hlg,
    DolbyVisionHdr10,
    DolbyVision,
}

impl DynamicRange {
    pub fn label(self) -> &'static str {
        match self {
            DynamicRange::Sdr => "SDR",
            DynamicRange::Hdr10 => "HDR10",
            DynamicRange::Hlg => "HLG",
            DynamicRange::DolbyVisionHdr10 => "Dolby Vision (HDR10)",
            DynamicRange::DolbyVision => "Dolby Vision",
        }
    }
}

#[derive(Debug, Clone)]
pub struct MediaInfo {
    pub duration_secs: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
    pub has_subtitles: bool,
    pub video_codec: String,
    pub file_size_bytes: u64,
    pub container_format: String,
    pub audio_codec: Option<String>,
    pub audio_sample_rate: Option<u32>,
    pub audio_channels: Option<u32>,
    pub audio_channel_layout: Option<String>,
    pub dynamic_range: DynamicRange,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone)]
pub struct EncodeOptions {
    pub input_path: PathBuf,
    pub output_path: PathBuf,
    pub codec: OutputCodec,
    pub target_size_mb: f64,
    pub include_audio: bool,
    pub include_subtitles: bool,
    pub two_pass: bool,
    pub extra_quality: bool,
    pub max_resolution: MaxResolution,
    pub start_secs: Option<f64>,
    pub end_secs: Option<f64>,
    pub crop: Option<CropRect>,
    pub brightness: f64,
}

#[derive(Debug, Clone)]
pub enum EncodeProgress {
    Stage {
        fraction: f64,
        message: String,
    },
    Log(String),
    Finished {
        output_path: PathBuf,
        final_size_bytes: u64,
        target_size_bytes: u64,
    },
    Error(String),
    Cancelled,
}

struct StreamState {
    kind: String,
    codec: String,
    width: u32,
    height: u32,
    fps: f64,
    sample_rate: Option<u32>,
    channels: Option<u32>,
    channel_layout: Option<String>,
    color_transfer: String,
    has_dovi: bool,
}

impl Default for StreamState {
    fn default() -> Self {
        Self {
            kind: String::new(),
            codec: String::new(),
            width: 0,
            height: 0,
            fps: DEFAULT_FPS,
            sample_rate: None,
            channels: None,
            channel_layout: None,
            color_transfer: String::new(),
            has_dovi: false,
        }
    }
}

impl StreamState {
    fn reset(&mut self) {
        self.kind.clear();
        self.codec.clear();
        self.width = 0;
        self.height = 0;
        self.fps = DEFAULT_FPS;
        self.sample_rate = None;
        self.channels = None;
        self.channel_layout = None;
        self.color_transfer.clear();
        self.has_dovi = false;
    }

    fn dynamic_range(&self) -> DynamicRange {
        if self.has_dovi && self.color_transfer == "smpte2084" {
            DynamicRange::DolbyVisionHdr10
        } else if self.has_dovi {
            DynamicRange::DolbyVision
        } else if self.color_transfer == "smpte2084" {
            DynamicRange::Hdr10
        } else if self.color_transfer == "arib-std-b67" {
            DynamicRange::Hlg
        } else {
            DynamicRange::Sdr
        }
    }
}

pub fn probe_media(path: &Path) -> Result<MediaInfo, String> {
    let file_size_bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);

    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration,format_name,format_long_name:stream=codec_type,codec_name,width,height,r_frame_rate,sample_rate,channels,channel_layout,color_transfer,color_primaries,color_space:stream_side_data=side_data_type",
            "-of",
            "default=noprint_wrappers=0",
        ])
        .arg(path)
        .output()
        .map_err(|e| format!("Failed to run ffprobe: {e}"))?;

    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffprobe failed: {}", err.trim()));
    }

    let text = String::from_utf8_lossy(&output.stdout);
    let mut duration_secs = 0.0_f64;
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut fps = DEFAULT_FPS;
    let mut has_audio = false;
    let mut has_subtitles = false;
    let mut video_codec = String::new();
    let mut format_name = String::new();
    let mut format_long_name = String::new();
    let mut audio_codec: Option<String> = None;
    let mut audio_sample_rate: Option<u32> = None;
    let mut audio_channels: Option<u32> = None;
    let mut audio_channel_layout: Option<String> = None;
    let mut dynamic_range = DynamicRange::Sdr;

    let mut cur = StreamState::default();

    for line in text.lines() {
        let line = line.trim();
        if line == "[STREAM]" {
            cur.reset();
        } else if line == "[/STREAM]" {
            if cur.kind == "audio" {
                has_audio = true;
                if audio_codec.is_none() && !cur.codec.is_empty() {
                    audio_codec = Some(cur.codec.clone());
                    audio_sample_rate = cur.sample_rate;
                    audio_channels = cur.channels;
                    audio_channel_layout = cur.channel_layout.clone();
                }
            } else if cur.kind == "subtitle" {
                has_subtitles = true;
            } else if cur.kind == "video" && video_codec.is_empty() {
                video_codec = cur.codec.clone();
                width = cur.width;
                height = cur.height;
                fps = cur.fps;
                dynamic_range = cur.dynamic_range();
            }
        } else if let Some((k, v)) = line.split_once('=') {
            match k {
                "codec_type" => cur.kind = v.to_string(),
                "codec_name" => cur.codec = v.to_string(),
                "width" => cur.width = v.parse().unwrap_or(0),
                "height" => cur.height = v.parse().unwrap_or(0),
                "color_transfer" => cur.color_transfer = v.to_ascii_lowercase(),
                "side_data_type" => {
                    let lower = v.to_ascii_lowercase();
                    if lower.contains("dovi") || lower.contains("dolby vision") {
                        cur.has_dovi = true;
                    }
                }
                "sample_rate" => {
                    if let Ok(sr) = v.parse::<u32>()
                        && sr > 0
                    {
                        cur.sample_rate = Some(sr);
                    }
                }
                "channels" => {
                    if let Ok(ch) = v.parse::<u32>()
                        && ch > 0
                    {
                        cur.channels = Some(ch);
                    }
                }
                "channel_layout" => {
                    if !v.is_empty() && v != "unknown" {
                        cur.channel_layout = Some(v.to_string());
                    }
                }
                "format_name" => format_name = v.to_string(),
                "format_long_name" => format_long_name = v.to_string(),
                "r_frame_rate" => {
                    if let Some((num_s, den_s)) = v.split_once('/')
                        && let (Ok(num), Ok(den)) = (num_s.parse::<f64>(), den_s.parse::<f64>())
                        && den > 0.0
                        && num > 0.0
                    {
                        let parsed = num / den;
                        if parsed.is_finite() && (1.0..=240.0).contains(&parsed) {
                            cur.fps = parsed;
                        }
                    }
                }
                "duration" => {
                    if let Ok(d) = v.parse::<f64>()
                        && d > duration_secs
                    {
                        duration_secs = d;
                    }
                }
                _ => {}
            }
        }
    }

    if video_codec.is_empty() || width == 0 || height == 0 {
        return Err("No video stream found in file.".to_string());
    }
    if duration_secs <= 0.0 {
        return Err("Could not determine video duration.".to_string());
    }

    let container_format = format_container_name(path, &format_name, &format_long_name);

    Ok(MediaInfo {
        duration_secs,
        width,
        height,
        fps,
        has_audio,
        has_subtitles,
        video_codec,
        file_size_bytes,
        container_format,
        audio_codec,
        audio_sample_rate,
        audio_channels,
        audio_channel_layout,
        dynamic_range,
    })
}

fn format_container_name(path: &Path, format_name: &str, format_long_name: &str) -> String {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let lower = format_name.to_ascii_lowercase();
    if lower.contains("webm") || ext == "webm" {
        "WebM".to_string()
    } else if lower.contains("matroska") {
        "Matroska".to_string()
    } else if lower.contains("mp4") || lower.contains("mov") {
        if ext == "mov" {
            "QuickTime".to_string()
        } else {
            "MP4".to_string()
        }
    } else if lower == "avi" {
        "AVI".to_string()
    } else if lower == "ogg" {
        "Ogg".to_string()
    } else if lower == "mpegts" {
        "MPEG-TS".to_string()
    } else if !format_long_name.is_empty() {
        format_long_name.to_string()
    } else if !format_name.is_empty() {
        format_name.to_uppercase()
    } else {
        "Unknown".to_string()
    }
}

fn supports_libplacebo() -> bool {
    static AVAILABLE: OnceLock<bool> = OnceLock::new();
    *AVAILABLE.get_or_init(|| {
        Command::new("ffmpeg")
            .args([
                "-hide_banner",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=64x64:d=0.05",
                "-vf",
                "libplacebo=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=tv:tonemapping=bt.2390,format=yuv420p",
                "-frames:v",
                "1",
                "-f",
                "null",
                "-",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    })
}

fn brightness_to_gamma(brightness: f64) -> f64 {
    let b = brightness.clamp(-1.0, 1.0);
    // Match mpv's post-tonemap gamma formula: 2^(gamma_opt / 100) where gamma_opt = b * 50
    2.0_f64.powf(b * 0.5)
}

/// Returns an FFmpeg filter chain that tone-maps HDR10/HLG/Dolby Vision and applies
/// post-tonemap RGB gamma (matching the libmpv preview) without BT.601 matrix shifts.
pub fn build_color_filter(dr: DynamicRange, brightness: f64) -> Option<String> {
    let has_brightness = brightness.abs() > BRIGHTNESS_EPSILON;
    let gamma = brightness_to_gamma(brightness);
    let mut parts = Vec::new();

    if supports_libplacebo() {
        let range = if has_brightness { "full" } else { "tv" };
        let out_fmt = if has_brightness { "rgb24" } else { "yuv420p" };

        match dr {
            DynamicRange::Sdr => {
                if has_brightness {
                    parts.push(
                        "libplacebo=colorspace=bt709:color_primaries=bt709:color_trc=bt709:range=full,format=rgb24"
                            .to_string(),
                    );
                }
            }
            DynamicRange::Hdr10
            | DynamicRange::Hlg
            | DynamicRange::DolbyVisionHdr10
            | DynamicRange::DolbyVision => {
                // Profile 7/8 (DV + HDR10 base layer) matches mpv's vo_gpu preview when
                // tone-mapping the HDR10 base layer directly (apply_dolbyvision=false).
                // Profile 5 (no HDR10 base layer) requires apply_dolbyvision=true.
                let apply_dovi = if dr == DynamicRange::DolbyVision {
                    "true"
                } else {
                    "false"
                };
                parts.push(format!(
                    "libplacebo=apply_dolbyvision={apply_dovi}:colorspace=bt709:color_primaries=bt709:color_trc=bt709:range={range}:tonemapping=bt.2390:gamut_mode=desaturate:contrast_recovery=0,format={out_fmt}"
                ));
            }
        }
    } else if dr != DynamicRange::Sdr {
        let trc = if dr == DynamicRange::Hlg {
            "arib-std-b67"
        } else {
            "smpte2084"
        };
        let out_fmt = if has_brightness { "rgb24" } else { "yuv420p" };
        parts.push(format!(
            "setparams=color_primaries=bt2020:color_trc={trc}:colorspace=bt2020nc:range=tv,zscale=t=linear:npl=203,format=gbrpf32le,zscale=p=bt709,tonemap=tonemap=mobius:desat=2,zscale=t=bt709:m=bt709:r=tv,format={out_fmt}"
        ));
    } else if has_brightness {
        parts.push("zscale=m=bt709:r=full,format=rgb24".to_string());
    }

    if has_brightness {
        let inv_g = 1.0 / gamma;
        parts.push(format!(
            "lutrgb=r='255*pow(val/255\\,{inv_g:.4})':g='255*pow(val/255\\,{inv_g:.4})':b='255*pow(val/255\\,{inv_g:.4})',zscale=m=bt709:r=tv,format=yuv420p"
        ));
    }

    if parts.is_empty() {
        None
    } else {
        Some(parts.join(","))
    }
}

#[cfg(test)]
pub fn extract_frame_jpeg(
    path: &Path,
    timestamp_secs: f64,
    dynamic_range: DynamicRange,
) -> Result<Vec<u8>, String> {
    let ts = format!("{:.3}", timestamp_secs.max(0.0));
    let mut vf_parts = vec!["scale='min(960,iw)':-2".to_string()];
    if let Some(hdr_vf) = build_color_filter(dynamic_range, 0.0) {
        vf_parts.push(hdr_vf);
    }
    let vf = vf_parts.join(",");

    let output = Command::new("ffmpeg")
        .args(["-v", "error", "-ss", &ts, "-i"])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            &vf,
            "-q:v",
            "5",
            "-f",
            "image2pipe",
            "-vcodec",
            "mjpeg",
            "pipe:1",
        ])
        .output()
        .map_err(|e| format!("Failed to run ffmpeg frame extract: {e}"))?;

    if !output.status.success() || output.stdout.is_empty() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!("Frame extraction failed: {}", err.trim()));
    }
    Ok(output.stdout)
}

fn build_subtitle_filter(input_path: &Path, start_secs: f64) -> String {
    let raw = input_path.to_string_lossy();
    let escaped = raw
        .replace('\\', "\\\\")
        .replace('\'', "\\'")
        .replace(':', "\\:")
        .replace('[', "\\[")
        .replace(']', "\\]");
    if start_secs > 0.05 {
        format!("setpts=PTS+{start_secs:.3}/TB,subtitles='{escaped}',setpts=PTS-STARTPTS")
    } else {
        format!("subtitles='{escaped}'")
    }
}

pub fn calculate_bitrates(target_size_mb: f64, duration_secs: f64, with_audio: bool) -> (u64, u64) {
    // Use 94% of MiB target to account for container muxing overhead and VBR variance
    let safe_bytes = target_size_mb * 1024.0 * 1024.0 * 0.94;
    let total_bps = (safe_bytes * 8.0) / duration_secs.max(0.5);

    let audio_bps = if with_audio {
        if total_bps > 500_000.0 {
            96_000.0
        } else if total_bps > 220_000.0 {
            64_000.0
        } else {
            48_000.0
        }
    } else {
        0.0
    };

    let video_bps = (total_bps - audio_bps).max(40_000.0);
    (video_bps.round() as u64, audio_bps.round() as u64)
}

fn build_filter_args(opts: &EncodeOptions, info: &MediaInfo, start: f64) -> Vec<String> {
    let mut vf_parts: Vec<String> = Vec::new();
    // Tone-map HDR / Dolby Vision and apply brightness first in RGB shader space so
    // crop/scale never strip DOVI/HDR10 side-data and colors match the libmpv preview.
    if let Some(color_vf) = build_color_filter(info.dynamic_range, opts.brightness) {
        vf_parts.push(color_vf);
    }

    if let Some(c) = opts.crop
        && c.width > 0
        && c.height > 0
    {
        let cw = (c.width / 2) * 2;
        let ch = (c.height / 2) * 2;
        if cw > 0 && ch > 0 {
            vf_parts.push(format!("crop={cw}:{ch}:{}:{}", c.x, c.y));
        }
    }

    let source_h = opts
        .crop
        .map(|c| c.height)
        .filter(|&h| h > 0)
        .unwrap_or(info.height);

    if let Some(max_h) = opts.max_resolution.max_height() {
        if source_h > max_h {
            vf_parts.push(format!("scale=-2:'min({max_h},ih)'"));
        } else if opts.codec == OutputCodec::Mp4H264 {
            vf_parts.push("scale=trunc(iw/2)*2:trunc(ih/2)*2".into());
        }
    } else if opts.codec == OutputCodec::Mp4H264 {
        vf_parts.push("scale=trunc(iw/2)*2:trunc(ih/2)*2".into());
    }

    let mut sub_has_setpts = false;
    if opts.include_subtitles && info.has_subtitles {
        let sub_vf = build_subtitle_filter(&opts.input_path, start);
        sub_has_setpts = sub_vf.contains("setpts=PTS-STARTPTS");
        vf_parts.push(sub_vf);
    }

    if start > 0.0 && !sub_has_setpts {
        vf_parts.push("setpts=PTS-STARTPTS".into());
    }

    if vf_parts.is_empty() {
        Vec::new()
    } else {
        vec!["-vf".into(), vf_parts.join(",")]
    }
}

fn build_video_codec_args(
    opts: &EncodeOptions,
    info: &MediaInfo,
    video_bps: u64,
    pass: Option<u8>,
    passlog_prefix: &Path,
) -> Vec<String> {
    let mut args = Vec::new();
    match opts.codec {
        OutputCodec::WebmVp8 => {
            let cpu_used = if pass == Some(1) {
                "4"
            } else if opts.extra_quality {
                "0"
            } else {
                "1"
            };
            args.extend([
                "-c:v".into(),
                "libvpx".into(),
                "-b:v".into(),
                format!("{video_bps}"),
                "-deadline".into(),
                "good".into(),
                "-cpu-used".into(),
                cpu_used.into(),
                "-lag-in-frames".into(),
                "25".into(),
                "-auto-alt-ref".into(),
                "1".into(),
                "-arnr-maxframes".into(),
                "7".into(),
                "-arnr-strength".into(),
                "5".into(),
                "-arnr-type".into(),
                "backward".into(),
                "-qmin".into(),
                "4".into(),
                "-qmax".into(),
                "56".into(),
                "-slices".into(),
                "4".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-threads".into(),
                "0".into(),
            ]);
        }
        OutputCodec::WebmVp9 => {
            let cpu_used = if pass == Some(1) {
                "4"
            } else if opts.extra_quality {
                "1"
            } else {
                "2"
            };
            args.extend([
                "-c:v".into(),
                "libvpx-vp9".into(),
                "-b:v".into(),
                format!("{video_bps}"),
                "-deadline".into(),
                "good".into(),
                "-cpu-used".into(),
                cpu_used.into(),
                "-lag-in-frames".into(),
                "25".into(),
                "-auto-alt-ref".into(),
                "1".into(),
                "-arnr-maxframes".into(),
                "7".into(),
                "-arnr-strength".into(),
                "4".into(),
                "-tile-columns".into(),
                "2".into(),
                "-row-mt".into(),
                "1".into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
                "-threads".into(),
                "0".into(),
            ]);
        }
        OutputCodec::Mp4H264 => {
            let preset = if opts.extra_quality { "slow" } else { "medium" };
            args.extend([
                "-c:v".into(),
                "libx264".into(),
                "-b:v".into(),
                format!("{video_bps}"),
                "-preset".into(),
                preset.into(),
                "-pix_fmt".into(),
                "yuv420p".into(),
            ]);
        }
    }
    if info.dynamic_range != DynamicRange::Sdr || opts.brightness.abs() > BRIGHTNESS_EPSILON {
        args.extend([
            "-colorspace".into(),
            "bt709".into(),
            "-color_primaries".into(),
            "bt709".into(),
            "-color_trc".into(),
            "bt709".into(),
            "-color_range".into(),
            "tv".into(),
        ]);
    }
    if let Some(p) = pass {
        args.extend([
            "-pass".into(),
            p.to_string(),
            "-passlogfile".into(),
            passlog_prefix.to_string_lossy().into_owned(),
        ]);
    }
    args
}

fn build_audio_args(
    codec: OutputCodec,
    with_audio: bool,
    audio_bps: u64,
    start: f64,
) -> Vec<String> {
    if with_audio {
        let acodec = match codec {
            OutputCodec::WebmVp8 => "libvorbis",
            OutputCodec::WebmVp9 => "libopus",
            OutputCodec::Mp4H264 => "aac",
        };
        let mut args = vec!["-sn".into()];
        if start > 0.0 {
            args.extend(["-af".into(), "asetpts=PTS-STARTPTS".into()]);
        }
        args.extend([
            "-c:a".into(),
            acodec.into(),
            "-ac".into(),
            "2".into(),
            "-b:a".into(),
            format!("{audio_bps}"),
        ]);
        args
    } else {
        vec!["-sn".into(), "-an".into()]
    }
}

fn emit_encode_result<F: FnMut(EncodeProgress)>(
    res: Result<(), FfmpegError>,
    output_path: &Path,
    target_size_bytes: u64,
    on_progress: &mut F,
) {
    match res {
        Ok(()) => {
            let final_size_bytes = std::fs::metadata(output_path).map(|m| m.len()).unwrap_or(0);
            on_progress(EncodeProgress::Finished {
                output_path: output_path.to_path_buf(),
                final_size_bytes,
                target_size_bytes,
            });
        }
        Err(FfmpegError::Cancelled) => {
            let _ = std::fs::remove_file(output_path);
            on_progress(EncodeProgress::Cancelled);
        }
        Err(FfmpegError::Failed(msg)) => {
            on_progress(EncodeProgress::Error(msg));
        }
        Err(FfmpegError::EglUnavailable) => {}
    }
}

pub fn run_encode<F>(
    opts: &EncodeOptions,
    info: &MediaInfo,
    cancel_flag: Arc<AtomicBool>,
    mut on_progress: F,
) where
    F: FnMut(EncodeProgress),
{
    let start = opts.start_secs.unwrap_or(0.0).max(0.0);
    let end = opts
        .end_secs
        .unwrap_or(info.duration_secs)
        .min(info.duration_secs);
    let effective_duration = (end - start).max(MIN_EFFECTIVE_DURATION_SECS);

    let with_audio = opts.include_audio && info.has_audio;
    let (video_bps, audio_bps) =
        calculate_bitrates(opts.target_size_mb, effective_duration, with_audio);

    let target_size_bytes = (opts.target_size_mb * 1024.0 * 1024.0) as u64;

    let passlog_dir = std::env::temp_dir();
    let unique_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let passlog_prefix = passlog_dir.join(format!("webm_conv_pass_{unique_id}"));

    let mut common_input_args: Vec<String> = Vec::new();
    if start > 0.0 {
        common_input_args.push("-ss".into());
        common_input_args.push(format!("{start:.3}"));
    }
    common_input_args.push("-i".into());
    common_input_args.push(opts.input_path.to_string_lossy().into_owned());
    if opts.end_secs.is_some() && end < info.duration_secs {
        common_input_args.push("-t".into());
        common_input_args.push(format!("{effective_duration:.3}"));
    }

    let filter_args = build_filter_args(opts, info, start);
    let audio_args = build_audio_args(opts.codec, with_audio, audio_bps, start);

    let container_format = match opts.codec {
        OutputCodec::WebmVp8 | OutputCodec::WebmVp9 => "webm",
        OutputCodec::Mp4H264 => "mp4",
    };

    // For HDR / Dolby Vision or Brightness-adjusted clips, render through the exact same
    // libmpv OpenGL shader pipeline (vo_gpu) as the preview so output colors match 100%.
    if info.dynamic_range != DynamicRange::Sdr || opts.brightness.abs() > BRIGHTNESS_EPSILON {
        let (out_w, out_h) = compute_output_dimensions(opts, info);
        let cfg = crate::mpv_player::MpvEncodeConfig {
            input_path: &opts.input_path,
            start_secs: start,
            end_secs: end,
            width: out_w as i32,
            height: out_h as i32,
            crop: opts.crop.map(|c| (c.width, c.height, c.x, c.y)),
            brightness: opts.brightness,
            include_subtitles: opts.include_subtitles && info.has_subtitles,
        };

        let mut mpv_audio_input: Vec<String> = Vec::new();
        if with_audio {
            if start > 0.0 {
                mpv_audio_input.push("-ss".into());
                mpv_audio_input.push(format!("{start:.3}"));
            }
            mpv_audio_input.push("-t".into());
            mpv_audio_input.push(format!("{effective_duration:.3}"));
            mpv_audio_input.push("-i".into());
            mpv_audio_input.push(opts.input_path.to_string_lossy().into_owned());
        }

        let mpv_result: Result<(), FfmpegError> = if opts.two_pass {
            on_progress(EncodeProgress::Stage {
                fraction: 0.0,
                message: format!(
                    "Pass 1/2: Analyzing via mpv preview pipeline ({} kbps)...",
                    video_bps / 1000
                ),
            });
            on_progress(EncodeProgress::Log(
                "=== Pass 1/2 (libmpv OpenGL -> FFmpeg) ===".to_string(),
            ));

            let mut pass1_args =
                build_video_codec_args(opts, info, video_bps, Some(1), &passlog_prefix);
            pass1_args.extend([
                "-an".into(),
                "-f".into(),
                container_format.into(),
                "/dev/null".into(),
            ]);

            match run_mpv_pipe_pass(&cfg, info.fps, &[], &pass1_args, &cancel_flag, |ev| {
                match ev {
                    FfmpegEvent::Progress(p) => on_progress(EncodeProgress::Stage {
                        fraction: p * PASS1_PROGRESS_WEIGHT,
                        message: format!("Pass 1/2: Analyzing ({:.0}%)...", p * 100.0),
                    }),
                    FfmpegEvent::Log(line) => on_progress(EncodeProgress::Log(line)),
                }
            }) {
                Ok(()) => {
                    on_progress(EncodeProgress::Stage {
                        fraction: PASS1_PROGRESS_WEIGHT,
                        message: "Pass 2/2: Encoding final video...".into(),
                    });
                    on_progress(EncodeProgress::Log(
                        "=== Pass 2/2 (libmpv OpenGL -> FFmpeg) ===".to_string(),
                    ));

                    let mut pass2_args =
                        build_video_codec_args(opts, info, video_bps, Some(2), &passlog_prefix);
                    pass2_args.extend(audio_args.clone());
                    pass2_args.extend(["-avoid_negative_ts".into(), "make_zero".into()]);
                    if opts.codec == OutputCodec::Mp4H264 {
                        pass2_args.extend(["-movflags".into(), "+faststart".into()]);
                    }
                    pass2_args.push(opts.output_path.to_string_lossy().into_owned());

                    run_mpv_pipe_pass(
                        &cfg,
                        info.fps,
                        &mpv_audio_input,
                        &pass2_args,
                        &cancel_flag,
                        |ev| match ev {
                            FfmpegEvent::Progress(p) => on_progress(EncodeProgress::Stage {
                                fraction: PASS1_PROGRESS_WEIGHT + p * PASS2_PROGRESS_WEIGHT,
                                message: format!("Pass 2/2: Encoding ({:.0}%)...", p * 100.0),
                            }),
                            FfmpegEvent::Log(line) => on_progress(EncodeProgress::Log(line)),
                        },
                    )
                }
                Err(e) => Err(e),
            }
        } else {
            on_progress(EncodeProgress::Stage {
                fraction: 0.0,
                message: format!(
                    "Encoding via mpv preview pipeline ({} kbps)...",
                    video_bps / 1000
                ),
            });
            on_progress(EncodeProgress::Log(
                "=== Encode (libmpv OpenGL -> FFmpeg) ===".to_string(),
            ));

            let mut single_args =
                build_video_codec_args(opts, info, video_bps, None, &passlog_prefix);
            single_args.extend(audio_args.clone());
            single_args.extend(["-avoid_negative_ts".into(), "make_zero".into()]);
            if opts.codec == OutputCodec::Mp4H264 {
                single_args.extend(["-movflags".into(), "+faststart".into()]);
            }
            single_args.push(opts.output_path.to_string_lossy().into_owned());

            run_mpv_pipe_pass(
                &cfg,
                info.fps,
                &mpv_audio_input,
                &single_args,
                &cancel_flag,
                |ev| match ev {
                    FfmpegEvent::Progress(p) => on_progress(EncodeProgress::Stage {
                        fraction: p,
                        message: format!("Encoding ({:.0}%)...", p * 100.0),
                    }),
                    FfmpegEvent::Log(line) => on_progress(EncodeProgress::Log(line)),
                },
            )
        };

        cleanup_passlogs(&passlog_prefix);

        if let Err(FfmpegError::EglUnavailable) = mpv_result {
            on_progress(EncodeProgress::Log(
                "Offscreen EGL unavailable; falling back to FFmpeg libplacebo filter.".to_string(),
            ));
        } else {
            emit_encode_result(
                mpv_result,
                &opts.output_path,
                target_size_bytes,
                &mut on_progress,
            );
            return;
        }
    }

    if opts.two_pass {
        // Pass 1
        on_progress(EncodeProgress::Stage {
            fraction: 0.0,
            message: format!(
                "Pass 1/2: Analyzing video ({} kbps video)...",
                video_bps / 1000
            ),
        });

        let mut args1 = vec!["-y".into()];
        args1.extend(common_input_args.clone());
        args1.extend(filter_args.clone());
        args1.extend(build_video_codec_args(
            opts,
            info,
            video_bps,
            Some(1),
            &passlog_prefix,
        ));
        args1.extend([
            "-an".into(),
            "-f".into(),
            container_format.into(),
            "/dev/null".into(),
        ]);

        on_progress(EncodeProgress::Log(format!(
            "=== Pass 1/2 ===\nffmpeg {}",
            args1.join(" ")
        )));

        match run_ffmpeg_with_progress(&args1, effective_duration, &cancel_flag, |ev| match ev {
            FfmpegEvent::Progress(p) => on_progress(EncodeProgress::Stage {
                fraction: p * PASS1_PROGRESS_WEIGHT,
                message: format!("Pass 1/2: Analyzing ({:.0}%)...", p * 100.0),
            }),
            FfmpegEvent::Log(line) => on_progress(EncodeProgress::Log(line)),
        }) {
            Ok(()) => {}
            Err(FfmpegError::Cancelled) => {
                cleanup_passlogs(&passlog_prefix);
                on_progress(EncodeProgress::Cancelled);
                return;
            }
            Err(FfmpegError::Failed(msg)) => {
                cleanup_passlogs(&passlog_prefix);
                on_progress(EncodeProgress::Error(msg));
                return;
            }
            Err(FfmpegError::EglUnavailable) => {}
        }

        // Pass 2
        on_progress(EncodeProgress::Stage {
            fraction: PASS1_PROGRESS_WEIGHT,
            message: "Pass 2/2: Encoding final video...".into(),
        });

        let mut args2 = vec!["-y".into()];
        args2.extend(common_input_args);
        args2.extend(filter_args);
        args2.extend(build_video_codec_args(
            opts,
            info,
            video_bps,
            Some(2),
            &passlog_prefix,
        ));
        args2.extend(audio_args);
        args2.extend(["-avoid_negative_ts".into(), "make_zero".into()]);
        if opts.codec == OutputCodec::Mp4H264 {
            args2.extend(["-movflags".into(), "+faststart".into()]);
        }
        args2.push(opts.output_path.to_string_lossy().into_owned());

        on_progress(EncodeProgress::Log(format!(
            "=== Pass 2/2 ===\nffmpeg {}",
            args2.join(" ")
        )));

        let res2 =
            run_ffmpeg_with_progress(&args2, effective_duration, &cancel_flag, |ev| match ev {
                FfmpegEvent::Progress(p) => on_progress(EncodeProgress::Stage {
                    fraction: PASS1_PROGRESS_WEIGHT + p * PASS2_PROGRESS_WEIGHT,
                    message: format!("Pass 2/2: Encoding ({:.0}%)...", p * 100.0),
                }),
                FfmpegEvent::Log(line) => on_progress(EncodeProgress::Log(line)),
            });

        cleanup_passlogs(&passlog_prefix);
        emit_encode_result(res2, &opts.output_path, target_size_bytes, &mut on_progress);
    } else {
        // Single-pass
        on_progress(EncodeProgress::Stage {
            fraction: 0.0,
            message: format!("Encoding ({} kbps video)...", video_bps / 1000),
        });

        let mut args = vec!["-y".into()];
        args.extend(common_input_args);
        args.extend(filter_args);
        args.extend(build_video_codec_args(
            opts,
            info,
            video_bps,
            None,
            &passlog_prefix,
        ));
        args.extend(audio_args);
        args.extend(["-avoid_negative_ts".into(), "make_zero".into()]);
        if opts.codec == OutputCodec::Mp4H264 {
            args.extend(["-movflags".into(), "+faststart".into()]);
        }
        args.push(opts.output_path.to_string_lossy().into_owned());

        on_progress(EncodeProgress::Log(format!(
            "=== Encode ===\nffmpeg {}",
            args.join(" ")
        )));

        let res = run_ffmpeg_with_progress(&args, effective_duration, &cancel_flag, |ev| match ev {
            FfmpegEvent::Progress(p) => on_progress(EncodeProgress::Stage {
                fraction: p,
                message: format!("Encoding ({:.0}%)...", p * 100.0),
            }),
            FfmpegEvent::Log(line) => on_progress(EncodeProgress::Log(line)),
        });
        emit_encode_result(res, &opts.output_path, target_size_bytes, &mut on_progress);
    }
}

enum FfmpegEvent {
    Progress(f64),
    Log(String),
}

enum FfmpegError {
    Cancelled,
    EglUnavailable,
    Failed(String),
}

fn compute_output_dimensions(opts: &EncodeOptions, info: &MediaInfo) -> (u32, u32) {
    let (base_w, base_h) = match opts.crop {
        Some(c) if c.width > 0 && c.height > 0 => ((c.width / 2) * 2, (c.height / 2) * 2),
        _ => ((info.width / 2) * 2, (info.height / 2) * 2),
    };
    let base_w = base_w.max(2);
    let base_h = base_h.max(2);
    if let Some(max_h) = opts.max_resolution.max_height()
        && base_h > max_h
    {
        let w = ((base_w as f64 * (max_h as f64 / base_h as f64)).round() as u32 / 2) * 2;
        return (w.max(2), (max_h / 2) * 2);
    }
    (base_w, base_h)
}

fn is_progress_line(line: &str) -> bool {
    line.starts_with("frame=")
        || line.starts_with("fps=")
        || line.starts_with("stream_")
        || line.starts_with("bitrate=")
        || line.starts_with("total_size=")
        || line.starts_with("out_time")
        || line.starts_with("dup_frames=")
        || line.starts_with("drop_frames=")
        || line.starts_with("speed=")
        || line.starts_with("progress=")
}

fn spawn_stderr_reader(
    stderr: Option<ChildStderr>,
    log_tx: std::sync::mpsc::Sender<String>,
    filter_progress: bool,
) -> JoinHandle<String> {
    std::thread::spawn(move || {
        let mut tail = VecDeque::with_capacity(STDERR_TAIL_LIMIT);
        if let Some(err) = stderr {
            let reader = BufReader::new(err);
            for line in reader.lines().map_while(Result::ok) {
                if filter_progress && is_progress_line(&line) {
                    continue;
                }
                let _ = log_tx.send(line.clone());
                if tail.len() == STDERR_TAIL_LIMIT {
                    tail.pop_front();
                }
                tail.push_back(line);
            }
        }
        tail.into_iter().collect::<Vec<_>>().join("\n")
    })
}

fn run_mpv_pipe_pass<F>(
    cfg: &crate::mpv_player::MpvEncodeConfig<'_>,
    fps: f64,
    audio_input_args: &[String],
    codec_and_out_args: &[String],
    cancel_flag: &AtomicBool,
    mut on_event: F,
) -> Result<(), FfmpegError>
where
    F: FnMut(FfmpegEvent),
{
    let mut pre_args: Vec<String> = vec![
        "-progress".into(),
        "pipe:2".into(),
        "-nostats".into(),
        "-loglevel".into(),
        "info".into(),
        "-y".into(),
        "-f".into(),
        "rawvideo".into(),
        "-pix_fmt".into(),
        "bgra".into(),
        "-s".into(),
        format!("{}x{}", cfg.width, cfg.height),
        "-r".into(),
        format!("{fps:.3}"),
        "-i".into(),
        "pipe:0".into(),
    ];
    pre_args.extend(audio_input_args.iter().cloned());
    if !audio_input_args.is_empty() {
        pre_args.extend(["-map".into(), "0:v:0".into(), "-map".into(), "1:a?".into()]);
    }
    pre_args.extend(["-vf".into(), "zscale=m=bt709:r=tv,format=yuv420p".into()]);
    pre_args.extend(codec_and_out_args.iter().cloned());

    let mut child = Command::new("ffmpeg")
        .args(&pre_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| FfmpegError::Failed(format!("Failed to start ffmpeg: {e}")))?;

    let stderr = child.stderr.take();
    let (log_tx, log_rx) = std::sync::mpsc::channel::<String>();
    let stderr_handle = spawn_stderr_reader(stderr, log_tx, true);

    let pipe_res = {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| FfmpegError::Failed("Missing ffmpeg stdin".into()))?;
        let mut buf_writer = std::io::BufWriter::with_capacity(MPV_PIPE_BUF_SIZE, &mut stdin);
        let res = crate::mpv_player::render_mpv_frames(cfg, &mut buf_writer, cancel_flag, |p| {
            while let Ok(l) = log_rx.try_recv() {
                on_event(FfmpegEvent::Log(l));
            }
            on_event(FfmpegEvent::Progress(p));
        });
        let _ = std::io::Write::flush(&mut buf_writer);
        res
    };

    match pipe_res {
        Ok(false) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_handle.join();
            return Err(FfmpegError::EglUnavailable);
        }
        Err(e) => {
            let _ = child.kill();
            let _ = child.wait();
            let _ = stderr_handle.join();
            if e == "Cancelled" || cancel_flag.load(Ordering::Relaxed) {
                return Err(FfmpegError::Cancelled);
            }
            return Err(FfmpegError::Failed(e));
        }
        Ok(true) => {}
    }

    let status = child
        .wait()
        .map_err(|e| FfmpegError::Failed(format!("Failed waiting for ffmpeg: {e}")))?;
    let stderr_text = stderr_handle.join().unwrap_or_default();
    while let Ok(l) = log_rx.try_recv() {
        on_event(FfmpegEvent::Log(l));
    }

    if status.success() {
        on_event(FfmpegEvent::Progress(1.0));
        Ok(())
    } else {
        Err(FfmpegError::Failed(if stderr_text.trim().is_empty() {
            format!("ffmpeg exited with status {status}")
        } else {
            stderr_text.trim().to_string()
        }))
    }
}

fn run_ffmpeg_with_progress<F>(
    args: &[String],
    total_duration_secs: f64,
    cancel_flag: &AtomicBool,
    mut on_event: F,
) -> Result<(), FfmpegError>
where
    F: FnMut(FfmpegEvent),
{
    let mut child = Command::new("ffmpeg")
        .args(["-progress", "pipe:1", "-nostats", "-loglevel", "info"])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| FfmpegError::Failed(format!("Failed to start ffmpeg: {e}")))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (log_tx, log_rx) = std::sync::mpsc::channel::<String>();
    let stderr_handle = spawn_stderr_reader(stderr, log_tx, false);

    if let Some(out) = stdout {
        let reader = BufReader::new(out);
        for line in reader.lines().map_while(Result::ok) {
            while let Ok(log_line) = log_rx.try_recv() {
                on_event(FfmpegEvent::Log(log_line));
            }
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FfmpegError::Cancelled);
            }
            if let Some(val) = line.strip_prefix("out_time_us=")
                && let Ok(us) = val.trim().parse::<i64>()
                && us >= 0
            {
                let secs = us as f64 / 1_000_000.0;
                let frac = (secs / total_duration_secs).clamp(0.0, 1.0);
                on_event(FfmpegEvent::Progress(frac));
            }
        }
    }

    if cancel_flag.load(Ordering::Relaxed) {
        let _ = child.kill();
        let _ = child.wait();
        return Err(FfmpegError::Cancelled);
    }

    let status = child
        .wait()
        .map_err(|e| FfmpegError::Failed(format!("Failed waiting for ffmpeg: {e}")))?;

    let stderr_text = stderr_handle.join().unwrap_or_default();
    while let Ok(log_line) = log_rx.try_recv() {
        on_event(FfmpegEvent::Log(log_line));
    }

    if status.success() {
        on_event(FfmpegEvent::Progress(1.0));
        Ok(())
    } else {
        let msg = if stderr_text.trim().is_empty() {
            format!("ffmpeg exited with status {status}")
        } else {
            stderr_text.trim().to_string()
        };
        Err(FfmpegError::Failed(msg))
    }
}

fn cleanup_passlogs(prefix: &Path) {
    if let Some(dir) = prefix.parent()
        && let Some(stem) = prefix.file_name().and_then(|s| s.to_str())
        && let Ok(entries) = std::fs::read_dir(dir)
    {
        for entry in entries.flatten() {
            if let Some(name) = entry.file_name().to_str()
                && name.starts_with(stem)
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_calculate_bitrates_fits_under_4mb() {
        let (v_bps, a_bps) = calculate_bitrates(4.0, 30.0, true);
        let total_bytes = ((v_bps + a_bps) as f64 / 8.0) * 30.0;
        assert!(total_bytes < 4.0 * 1024.0 * 1024.0);
        assert!(a_bps > 0);
        assert!(v_bps > a_bps);
    }

    #[test]
    fn test_calculate_bitrates_no_audio() {
        let (v_bps, a_bps) = calculate_bitrates(4.0, 60.0, false);
        assert_eq!(a_bps, 0);
        let total_bytes = (v_bps as f64 / 8.0) * 60.0;
        assert!(total_bytes < 4.0 * 1024.0 * 1024.0);
    }

    #[test]
    fn test_probe_and_two_pass_encode_vp8_vp9_mp4() {
        let tmp = std::env::temp_dir();
        let sample_in = tmp.join("webm_conv_test_input.mp4");

        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc=duration=2:size=640x360:rate=24",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-shortest",
            ])
            .arg(&sample_in)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("ffmpeg must be installed");
        assert!(status.success(), "failed to generate sample video");

        let info = probe_media(&sample_in).expect("probe_media failed");
        assert_eq!(info.width, 640);
        assert_eq!(info.height, 360);
        assert!(info.has_audio);
        assert!(info.duration_secs >= 1.5);

        let cases = [
            (
                OutputCodec::WebmVp8,
                false,
                None,
                "webm_conv_test_out_vp8.webm",
            ),
            (
                OutputCodec::WebmVp9,
                true,
                Some(CropRect {
                    x: 40,
                    y: 20,
                    width: 320,
                    height: 180,
                }),
                "webm_conv_test_out_vp9.webm",
            ),
            (
                OutputCodec::Mp4H264,
                true,
                None,
                "webm_conv_test_out_mp4.mp4",
            ),
        ];

        let frame_bytes = extract_frame_jpeg(&sample_in, 0.5, info.dynamic_range)
            .expect("extract_frame_jpeg failed");
        assert!(frame_bytes.len() > 100, "extracted jpeg frame too small");

        for (codec, include_audio, crop, out_name) in cases {
            let out_path = tmp.join(out_name);
            let opts = EncodeOptions {
                input_path: sample_in.clone(),
                output_path: out_path.clone(),
                codec,
                target_size_mb: 1.0,
                include_audio,
                include_subtitles: false,
                two_pass: true,
                extra_quality: true,
                max_resolution: MaxResolution::Original,
                start_secs: None,
                end_secs: None,
                crop,
                brightness: 0.0,
            };

            let cancel = Arc::new(AtomicBool::new(false));
            let mut finished_bytes: Option<(u64, u64)> = None;
            let mut error_msg: Option<String> = None;

            run_encode(&opts, &info, cancel, |prog| match prog {
                EncodeProgress::Finished {
                    final_size_bytes,
                    target_size_bytes,
                    ..
                } => {
                    finished_bytes = Some((final_size_bytes, target_size_bytes));
                }
                EncodeProgress::Error(e) => error_msg = Some(e),
                _ => {}
            });

            assert!(
                error_msg.is_none(),
                "encode error for {codec:?}: {error_msg:?}"
            );
            let (final_bytes, target_bytes) =
                finished_bytes.expect("did not receive Finished event");
            assert!(final_bytes > 0, "output file empty for {codec:?}");
            assert!(
                final_bytes <= target_bytes,
                "output {final_bytes} exceeded target {target_bytes} for {codec:?}"
            );

            let out_info = probe_media(&out_path).expect("probe output failed");
            assert_eq!(out_info.has_audio, include_audio);
            if let Some(c) = crop {
                assert_eq!(out_info.width, c.width);
                assert_eq!(out_info.height, c.height);
            }

            let _ = std::fs::remove_file(&out_path);
        }

        let _ = std::fs::remove_file(&sample_in);
    }

    #[test]
    fn test_hdr10_probe_and_tonemap_to_sdr() {
        let tmp = std::env::temp_dir();
        let sample_hdr = tmp.join("webm_conv_test_hdr10.mp4");
        let out_sdr = tmp.join("webm_conv_test_hdr10_out.webm");

        let status = Command::new("ffmpeg")
            .args([
                "-y",
                "-f",
                "lavfi",
                "-i",
                "testsrc2=s=320x180:d=1:r=24",
                "-pix_fmt",
                "yuv420p10le",
                "-color_primaries",
                "bt2020",
                "-color_trc",
                "smpte2084",
                "-colorspace",
                "bt2020nc",
                "-c:v",
                "libx264",
                "-profile:v",
                "high10",
                "-x264-params",
                "colorprim=bt2020:transfer=smpte2084:colormatrix=bt2020nc",
            ])
            .arg(&sample_hdr)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .expect("ffmpeg must be installed");
        assert!(status.success(), "failed to generate sample HDR10 video");

        let info = probe_media(&sample_hdr).expect("probe_media failed on HDR10");
        assert_eq!(info.dynamic_range, DynamicRange::Hdr10);

        let frame_bytes = extract_frame_jpeg(&sample_hdr, 0.2, info.dynamic_range)
            .expect("HDR frame extract failed");
        assert!(frame_bytes.len() > 100);

        let opts = EncodeOptions {
            input_path: sample_hdr.clone(),
            output_path: out_sdr.clone(),
            codec: OutputCodec::WebmVp9,
            target_size_mb: 1.0,
            include_audio: false,
            include_subtitles: false,
            two_pass: false,
            extra_quality: false,
            max_resolution: MaxResolution::Original,
            start_secs: None,
            end_secs: None,
            crop: None,
            brightness: 0.0,
        };
        let cancel = Arc::new(AtomicBool::new(false));
        let mut finished = false;
        let mut err_msg = None;
        run_encode(&opts, &info, cancel, |prog| match prog {
            EncodeProgress::Finished { .. } => finished = true,
            EncodeProgress::Error(e) => err_msg = Some(e),
            _ => {}
        });

        assert!(err_msg.is_none(), "HDR encode error: {err_msg:?}");
        assert!(finished, "HDR encode did not finish");

        let out_info = probe_media(&out_sdr).expect("probe SDR output failed");
        assert_eq!(out_info.dynamic_range, DynamicRange::Sdr);

        let _ = std::fs::remove_file(&sample_hdr);
        let _ = std::fs::remove_file(&out_sdr);
    }
}

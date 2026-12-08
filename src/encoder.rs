use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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
}

#[derive(Debug, Clone)]
pub enum EncodeProgress {
    Stage {
        fraction: f64,
        message: String,
    },
    Finished {
        output_path: PathBuf,
        final_size_bytes: u64,
        target_size_bytes: u64,
    },
    Error(String),
    Cancelled,
}

pub fn probe_media(path: &Path) -> Result<MediaInfo, String> {
    let file_size_bytes = std::fs::metadata(path)
        .map(|m| m.len())
        .unwrap_or(0);

    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration:stream=codec_type,codec_name,width,height,r_frame_rate",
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
    let mut fps = 30.0_f64;
    let mut has_audio = false;
    let mut has_subtitles = false;
    let mut video_codec = String::new();

    let mut current_type = String::new();
    let mut current_codec = String::new();
    let mut current_w = 0_u32;
    let mut current_h = 0_u32;
    let mut current_fps = 30.0_f64;

    for line in text.lines() {
        let line = line.trim();
        if line == "[STREAM]" {
            current_type.clear();
            current_codec.clear();
            current_w = 0;
            current_h = 0;
            current_fps = 30.0;
        } else if line == "[/STREAM]" {
            if current_type == "audio" {
                has_audio = true;
            } else if current_type == "subtitle" {
                has_subtitles = true;
            } else if current_type == "video" && video_codec.is_empty() {
                video_codec = current_codec.clone();
                width = current_w;
                height = current_h;
                fps = current_fps;
            }
        } else if let Some((k, v)) = line.split_once('=') {
            match k {
                "codec_type" => current_type = v.to_string(),
                "codec_name" => current_codec = v.to_string(),
                "width" => current_w = v.parse().unwrap_or(0),
                "height" => current_h = v.parse().unwrap_or(0),
                "r_frame_rate" => {
                    if let Some((num_s, den_s)) = v.split_once('/') {
                        if let (Ok(num), Ok(den)) = (num_s.parse::<f64>(), den_s.parse::<f64>()) {
                            if den > 0.0 && num > 0.0 {
                                let parsed = num / den;
                                if parsed.is_finite() && parsed >= 1.0 && parsed <= 240.0 {
                                    current_fps = parsed;
                                }
                            }
                        }
                    }
                }
                "duration" => {
                    if let Ok(d) = v.parse::<f64>() {
                        if d > duration_secs {
                            duration_secs = d;
                        }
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

    Ok(MediaInfo {
        duration_secs,
        width,
        height,
        fps,
        has_audio,
        has_subtitles,
        video_codec,
        file_size_bytes,
    })
}

pub fn extract_frame_jpeg(path: &Path, timestamp_secs: f64) -> Result<Vec<u8>, String> {
    let ts = format!("{:.3}", timestamp_secs.max(0.0));
    let output = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            &ts,
            "-i",
        ])
        .arg(path)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale='min(960,iw)':-2",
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

pub fn preview_dimensions(src_w: u32, src_h: u32, crop: Option<CropRect>) -> (i32, i32) {
    let (cw, ch) = match crop {
        Some(c) if c.width > 0 && c.height > 0 => (c.width, c.height),
        _ => (src_w, src_h),
    };
    let max_h = 360_u32;
    if ch <= max_h {
        (((cw / 2) * 2).max(2) as i32, ((ch / 2) * 2).max(2) as i32)
    } else {
        let scaled_w = ((cw as f64 * (max_h as f64 / ch as f64)).round() as u32 / 2) * 2;
        (scaled_w.max(2) as i32, max_h as i32)
    }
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

/// Streams raw BGRA frames for the trimmed + cropped segment at ~24 fps until `stop_flag` or EOF.
pub fn stream_preview_frames<F>(
    path: &Path,
    info: &MediaInfo,
    start_secs: f64,
    end_secs: f64,
    crop: Option<CropRect>,
    include_subtitles: bool,
    stop_flag: &AtomicBool,
    mut on_frame: F,
) where
    F: FnMut(Vec<u8>, i32, i32, f64),
{
    use std::io::Read;
    use std::time::{Duration, Instant};

    let dur = (end_secs - start_secs).max(0.1);
    let (out_w, out_h) = preview_dimensions(info.width, info.height, crop);
    let frame_byte_len = (out_w as usize) * (out_h as usize) * 4;
    let preview_fps = 24.0_f64;

    let mut vf_parts: Vec<String> = Vec::new();
    if include_subtitles && info.has_subtitles {
        vf_parts.push(build_subtitle_filter(path, start_secs));
    }
    if let Some(c) = crop {
        if c.width > 0 && c.height > 0 {
            let cw = (c.width / 2) * 2;
            let ch = (c.height / 2) * 2;
            if cw > 0 && ch > 0 {
                vf_parts.push(format!("crop={cw}:{ch}:{}:{}", c.x, c.y));
            }
        }
    }
    vf_parts.push(format!("scale={out_w}:{out_h}"));

    let mut child = match Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-ss",
            &format!("{start_secs:.3}"),
            "-i",
        ])
        .arg(path)
        .args([
            "-t",
            &format!("{dur:.3}"),
            "-vf",
            &vf_parts.join(","),
            "-r",
            "24",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "bgra",
            "pipe:1",
        ])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c) => c,
        Err(_) => return,
    };

    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };

    let start_instant = Instant::now();
    let mut frame_idx = 0_u64;

    loop {
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }
        let mut buf = vec![0u8; frame_byte_len];
        let mut read_total = 0;
        while read_total < frame_byte_len {
            if stop_flag.load(Ordering::Relaxed) {
                break;
            }
            match stdout.read(&mut buf[read_total..]) {
                Ok(0) => break,
                Ok(n) => read_total += n,
                Err(_) => break,
            }
        }
        if read_total < frame_byte_len || stop_flag.load(Ordering::Relaxed) {
            break;
        }

        let target_elapsed = Duration::from_secs_f64(frame_idx as f64 / preview_fps);
        let actual_elapsed = start_instant.elapsed();
        if target_elapsed > actual_elapsed {
            std::thread::sleep(target_elapsed - actual_elapsed);
        }
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }

        let ts = (start_secs + (frame_idx as f64 / preview_fps)).min(end_secs);
        on_frame(buf, out_w, out_h, ts);
        frame_idx += 1;
    }

    let _ = child.kill();
    let _ = child.wait();
}

pub fn calculate_bitrates(
    target_size_mb: f64,
    duration_secs: f64,
    with_audio: bool,
) -> (u64, u64) {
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
    let effective_duration = (end - start).max(0.5);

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

    let mut vf_parts: Vec<String> = Vec::new();
    if opts.include_subtitles && info.has_subtitles {
        vf_parts.push(build_subtitle_filter(&opts.input_path, start));
    }
    if let Some(c) = opts.crop {
        if c.width > 0 && c.height > 0 {
            let cw = (c.width / 2) * 2;
            let ch = (c.height / 2) * 2;
            if cw > 0 && ch > 0 {
                vf_parts.push(format!("crop={cw}:{ch}:{}:{}", c.x, c.y));
            }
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

    let mut filter_args: Vec<String> = Vec::new();
    if !vf_parts.is_empty() {
        filter_args.push("-vf".into());
        filter_args.push(vf_parts.join(","));
    }

    let video_codec_args = |pass: Option<u8>| -> Vec<String> {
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
        if let Some(p) = pass {
            args.extend([
                "-pass".into(),
                p.to_string(),
                "-passlogfile".into(),
                passlog_prefix.to_string_lossy().into_owned(),
            ]);
        }
        args
    };

    let audio_args: Vec<String> = if with_audio {
        let acodec = match opts.codec {
            OutputCodec::WebmVp8 => "libvorbis",
            OutputCodec::WebmVp9 => "libopus",
            OutputCodec::Mp4H264 => "aac",
        };
        vec![
            "-sn".into(),
            "-c:a".into(),
            acodec.into(),
            "-ac".into(),
            "2".into(),
            "-b:a".into(),
            format!("{audio_bps}"),
        ]
    } else {
        vec!["-sn".into(), "-an".into()]
    };

    let container_format = match opts.codec {
        OutputCodec::WebmVp8 | OutputCodec::WebmVp9 => "webm",
        OutputCodec::Mp4H264 => "mp4",
    };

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
        args1.extend(video_codec_args(Some(1)));
        args1.extend(["-an".into(), "-f".into(), container_format.into(), "/dev/null".into()]);

        match run_ffmpeg_with_progress(
            &args1,
            effective_duration,
            &cancel_flag,
            |p| {
                on_progress(EncodeProgress::Stage {
                    fraction: p * 0.45,
                    message: format!("Pass 1/2: Analyzing ({:.0}%)...", p * 100.0),
                });
            },
        ) {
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
        }

        // Pass 2
        on_progress(EncodeProgress::Stage {
            fraction: 0.45,
            message: "Pass 2/2: Encoding final video...".into(),
        });

        let mut args2 = vec!["-y".into()];
        args2.extend(common_input_args);
        args2.extend(filter_args);
        args2.extend(video_codec_args(Some(2)));
        args2.extend(audio_args);
        if opts.codec == OutputCodec::Mp4H264 {
            args2.extend(["-movflags".into(), "+faststart".into()]);
        }
        args2.push(opts.output_path.to_string_lossy().into_owned());

        let res2 = run_ffmpeg_with_progress(&args2, effective_duration, &cancel_flag, |p| {
            on_progress(EncodeProgress::Stage {
                fraction: 0.45 + p * 0.55,
                message: format!("Pass 2/2: Encoding ({:.0}%)...", p * 100.0),
            });
        });

        cleanup_passlogs(&passlog_prefix);

        match res2 {
            Ok(()) => {
                let final_size_bytes = std::fs::metadata(&opts.output_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                on_progress(EncodeProgress::Finished {
                    output_path: opts.output_path.clone(),
                    final_size_bytes,
                    target_size_bytes,
                });
            }
            Err(FfmpegError::Cancelled) => {
                let _ = std::fs::remove_file(&opts.output_path);
                on_progress(EncodeProgress::Cancelled);
            }
            Err(FfmpegError::Failed(msg)) => {
                on_progress(EncodeProgress::Error(msg));
            }
        }
    } else {
        // Single-pass
        on_progress(EncodeProgress::Stage {
            fraction: 0.0,
            message: format!("Encoding ({} kbps video)...", video_bps / 1000),
        });

        let mut args = vec!["-y".into()];
        args.extend(common_input_args);
        args.extend(filter_args);
        args.extend(video_codec_args(None));
        args.extend(audio_args);
        if opts.codec == OutputCodec::Mp4H264 {
            args.extend(["-movflags".into(), "+faststart".into()]);
        }
        args.push(opts.output_path.to_string_lossy().into_owned());

        match run_ffmpeg_with_progress(&args, effective_duration, &cancel_flag, |p| {
            on_progress(EncodeProgress::Stage {
                fraction: p,
                message: format!("Encoding ({:.0}%)...", p * 100.0),
            });
        }) {
            Ok(()) => {
                let final_size_bytes = std::fs::metadata(&opts.output_path)
                    .map(|m| m.len())
                    .unwrap_or(0);
                on_progress(EncodeProgress::Finished {
                    output_path: opts.output_path.clone(),
                    final_size_bytes,
                    target_size_bytes,
                });
            }
            Err(FfmpegError::Cancelled) => {
                let _ = std::fs::remove_file(&opts.output_path);
                on_progress(EncodeProgress::Cancelled);
            }
            Err(FfmpegError::Failed(msg)) => {
                on_progress(EncodeProgress::Error(msg));
            }
        }
    }
}

enum FfmpegError {
    Cancelled,
    Failed(String),
}

fn run_ffmpeg_with_progress<F>(
    args: &[String],
    total_duration_secs: f64,
    cancel_flag: &AtomicBool,
    mut on_progress: F,
) -> Result<(), FfmpegError>
where
    F: FnMut(f64),
{
    let mut child = Command::new("ffmpeg")
        .args(["-progress", "pipe:1", "-nostats", "-loglevel", "error"])
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| FfmpegError::Failed(format!("Failed to start ffmpeg: {e}")))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let stderr_handle = std::thread::spawn(move || {
        let mut buf = String::new();
        if let Some(err) = stderr {
            let mut reader = BufReader::new(err);
            let _ = std::io::Read::read_to_string(&mut reader, &mut buf);
        }
        buf
    });

    if let Some(out) = stdout {
        let reader = BufReader::new(out);
        for line in reader.lines().map_while(Result::ok) {
            if cancel_flag.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(FfmpegError::Cancelled);
            }
            if let Some(val) = line.strip_prefix("out_time_us=") {
                if let Ok(us) = val.trim().parse::<i64>() {
                    if us >= 0 {
                        let secs = us as f64 / 1_000_000.0;
                        let frac = (secs / total_duration_secs).clamp(0.0, 1.0);
                        on_progress(frac);
                    }
                }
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

    if status.success() {
        on_progress(1.0);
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
    if let Some(dir) = prefix.parent() {
        if let Some(stem) = prefix.file_name().and_then(|s| s.to_str()) {
            if let Ok(entries) = std::fs::read_dir(dir) {
                for entry in entries.flatten() {
                    if let Some(name) = entry.file_name().to_str() {
                        if name.starts_with(stem) {
                            let _ = std::fs::remove_file(entry.path());
                        }
                    }
                }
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
            (OutputCodec::WebmVp8, false, None, "webm_conv_test_out_vp8.webm"),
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
            (OutputCodec::Mp4H264, true, None, "webm_conv_test_out_mp4.mp4"),
        ];

        let frame_bytes = extract_frame_jpeg(&sample_in, 0.5).expect("extract_frame_jpeg failed");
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

            assert!(error_msg.is_none(), "encode error for {codec:?}: {error_msg:?}");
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
}

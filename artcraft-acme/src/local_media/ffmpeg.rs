//! The local media tools share the same file-only FFmpeg invocation and timestamps.

use std::fmt::Write as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use tempfile::TempPath;

// Accept standalone video containers and keep playlists out of the local-file workflow.
const VIDEO_FORMATS: &str =
  "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm,avi,flv,mpeg,mpegts,mpegvideo,ogg,asf,mxf,rm,dv,nut";
const PREVIEW_EDGE: u32 = 640;
// The requested seek position has PTS zero. Round earlier frames up to zero and later
// frames up to the next tick, so fps selects the last displayed frame with bounded memory.
const DISPLAYED_FRAME: &str = "fps=1:start_time=0:round=up:eof_action=pass";
const EXPORT_FPS: u32 = 30;
const AUDIO_RATE: u32 = 48_000;
const BRIEF_CLIP_MS: u64 = 100;
const BRIEF_PREROLL_MS: u64 = 1_000;

#[derive(Clone, Copy, Debug)]
pub(super) struct Probe {
  pub(super) duration_ms: u64,
  pub(super) width: u32,
  pub(super) height: u32,
  pub(super) audio: bool,
}

#[derive(Clone, Debug)]
pub(super) struct Piece {
  pub(super) source: PathBuf,
  pub(super) start_ms: u64,
  pub(super) end_ms: u64,
  pub(super) probe: Probe,
}

pub(super) struct Frame {
  pub(super) width: u32,
  pub(super) height: u32,
  pub(super) rgba: Vec<u8>,
}

pub(super) fn probe(source: &Path) -> Result<Probe, String> {
  let source = video_path(source)?;
  let mut probe = command("ffprobe");
  probe.args([
    "-v", "error", "-show_entries",
    "format=duration:stream=codec_type,width,height,duration,sample_aspect_ratio:stream_disposition=attached_pic:stream_side_data=rotation",
    "-of", "json",
  ]);
  input(&mut probe, &source);
  let output = run("ffprobe", &mut probe)?;
  let data: Value =
    serde_json::from_slice(&output.stdout).map_err(|_| "ffprobe did not return valid video metadata.".to_owned())?;
  read_probe(&data)
}

pub(super) fn preview_frame(source: &Path, at_ms: u64) -> Result<Frame, String> {
  let source = video_path(source)?;
  let edge = PREVIEW_EDGE;
  let filters = format!(
    "{DISPLAYED_FRAME},scale=w='max(1,round(min({edge},min(iw*sar,{edge}*dar))))':\
     h='max(1,round(min({edge},min(ih,{edge}/dar))))',setsar=1"
  );
  let read = |seek| {
    let mut ffmpeg = frame_command(&source, seek);
    ffmpeg.args(["-vf", &filters, "-f", "image2pipe", "pipe:1"]);
    let output = run("ffmpeg", &mut ffmpeg)?;
    Ok((!output.stdout.is_empty()).then_some(output.stdout))
  };
  let bytes = frame_at(&source, at_ms, read)?;
  let rgba = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
    .map_err(|_| "Couldn't read the PNG frame from FFmpeg.".to_owned())?
    .into_rgba8();
  Ok(Frame { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

pub(super) fn save_png(source: &Path, at_ms: u64, output: &Path) -> Result<(), String> {
  let source = video_path(source)?;
  let (destination, temporary) = output_path(output, std::slice::from_ref(&source))?;
  frame_at(&source, at_ms, |seek| {
    let mut ffmpeg = frame_command(&source, seek);
    ffmpeg.args(["-vf", DISPLAYED_FRAME, "-f", "image2", "-update", "1", "-y"]).arg(temporary.as_os_str());
    run("ffmpeg", &mut ffmpeg)?;
    Ok(has_output(&temporary).then_some(()))
  })?;
  save_output(temporary, &destination)
}

pub(super) fn export(pieces: &[Piece], output: &Path) -> Result<(), String> {
  let Some(first) = pieces.first() else {
    return Err("Add a clip before exporting.".to_owned());
  };
  for piece in pieces {
    if piece.start_ms >= piece.end_ms || piece.end_ms > piece.probe.duration_ms {
      return Err("Each clip must keep a positive duration within its source video.".to_owned());
    }
  }
  let sources = pieces.iter().map(|piece| video_path(&piece.source)).collect::<Result<Vec<_>, _>>()?;
  let (destination, temporary) = output_path(output, &sources)?;

  let mut ffmpeg = render_command();
  for (piece, source) in pieces.iter().zip(sources) {
    // Accurate input seeks skip unnecessary decoding before the trim when transcoding.
    let seek = piece.start_ms - preroll(piece);
    ffmpeg.args(["-ss", &seconds(seek), "-t", &seconds(piece.end_ms - seek)]);
    input(&mut ffmpeg, &source);
  }
  let audio = pieces.iter().any(|piece| piece.probe.audio);
  let filters = export_filters(pieces, first.probe, audio);
  ffmpeg.args([
    "-filter_complex_threads",
    "1",
    "-filter_complex",
    &filters,
    "-map",
    "[v]",
    "-c:v",
    "libx264",
    "-preset",
    "fast",
    "-crf",
    "18",
    "-pix_fmt",
    "yuv420p",
  ]);
  if audio {
    ffmpeg.args(["-map", "[a]", "-c:a", "aac", "-b:a", "192k"]);
  }
  ffmpeg
    .args(["-abort_on", "empty_output+empty_output_stream", "-movflags", "+faststart", "-f", "mp4", "-y"])
    .arg(temporary.as_os_str());
  run("ffmpeg", &mut ffmpeg)?;
  save_output(temporary, &destination)
}

fn read_probe(data: &Value) -> Result<Probe, String> {
  let streams = data["streams"].as_array().ok_or("No readable video streams were found.")?;
  let video = streams
    .iter()
    .find(|stream| stream["codec_type"] == "video" && stream["disposition"]["attached_pic"].as_u64() != Some(1))
    .ok_or("No video track was found in this file.")?;
  let width = dimension(&video["width"]).ok_or("The source video has no usable width.")?;
  let height = dimension(&video["height"]).ok_or("The source video has no usable height.")?;
  let duration_ms = duration(&video["duration"])
    .or_else(|| duration(&data["format"]["duration"]))
    .ok_or("The source video has no usable duration.")?;
  let width = video["sample_aspect_ratio"]
    .as_str()
    .and_then(|ratio| {
      let (numerator, denominator) = ratio.split_once(':')?;
      let numerator: u64 = numerator.parse().ok()?;
      let denominator: u64 = denominator.parse().ok()?;
      let scaled = u64::from(width).checked_mul(numerator)?.checked_div(denominator)?;
      u32::try_from(scaled).ok().filter(|&scaled| scaled > 0)
    })
    .unwrap_or(width);
  let rotated = video["side_data_list"].as_array().is_some_and(|entries| {
    entries
      .iter()
      .any(|entry| entry["rotation"].as_i64().is_some_and(|rotation| rotation.rem_euclid(180) == 90))
  });
  let (width, height) = if rotated { (height, width) } else { (width, height) };
  let audio = streams.iter().any(|stream| stream["codec_type"] == "audio");
  Ok(Probe { duration_ms, width, height, audio })
}

fn frame_at<T>(source: &Path, at_ms: u64, capture: impl Fn(u64) -> Result<Option<T>, String>) -> Result<T, String> {
  if let Some(frame) = capture(at_ms)? {
    return Ok(frame);
  }
  if at_ms > 0 && at_ms <= probe(source)?.duration_ms {
    // EOF can fall after the last frame timestamp. Find a nearby decodable frame.
    for back in [16, 34, 50, 67, 100, 300, 1_000] {
      let seek = at_ms.saturating_sub(back);
      if let Some(frame) = capture(seek)? {
        return Ok(frame);
      }
      if seek == 0 {
        break;
      }
    }
  }
  Err("There is no video frame at the requested time.".to_owned())
}

fn export_filters(pieces: &[Piece], size: Probe, audio: bool) -> String {
  let (width, height) = ((size.width & !1).max(2), (size.height & !1).max(2));
  let rate = EXPORT_FPS;
  let sample_rate = AUDIO_RATE;
  let mut filters = String::new();
  for (index, piece) in pieces.iter().enumerate() {
    let duration_ms = piece.end_ms - piece.start_ms;
    let duration = seconds(duration_ms);
    let preroll_ms = preroll(piece);
    let (rebase, fps, trim) = if duration_ms >= BRIEF_CLIP_MS {
      ("setpts=PTS-STARTPTS,", format!("fps={rate}"), format!("trim=duration={duration}"))
    } else {
      // A short interval can lie inside one source frame, including the last frame's hold time.
      // Keep the displayed frame at the interval start, rounded down to the export frame grid.
      let first_frame = preroll_ms * u64::from(rate) / 1_000;
      let frames = (duration_ms * u64::from(rate)).div_ceil(1_000);
      let end_frame = first_frame + frames;
      (
        "",
        format!("fps={rate}:start_time=0:round=up"),
        format!("trim=start_frame={first_frame}:end_frame={end_frame},setpts=PTS-STARTPTS"),
      )
    };
    let _ = write!(
      filters,
      "[{index}:V:0]{rebase}\
       scale=w='max(2,trunc(min({width},{height}*dar)/2)*2)':h='max(2,trunc(min({height},{width}/dar)/2)*2)',\
       setsar=1,pad={width}:{height}:(ow-iw)/2:(oh-ih)/2,\
       {fps},format=yuv420p,tpad=stop_mode=clone:stop_duration=1,{trim}[v{index}];"
    );
    if audio {
      if piece.probe.audio {
        let start = seconds(preroll_ms);
        let end = seconds(duration_ms + preroll_ms);
        let _ = write!(
          filters,
          "[{index}:a:0]aresample={sample_rate}:async=1:first_pts=0,\
           aformat=sample_fmts=fltp:channel_layouts=stereo,apad,atrim=start={start}:end={end},asetpts=PTS-STARTPTS[a{index}];"
        );
      } else {
        let _ = write!(
          filters,
          "anullsrc=r={sample_rate}:cl=stereo,atrim=duration={duration},asetpts=PTS-STARTPTS[a{index}];"
        );
      }
    }
  }
  for index in 0..pieces.len() {
    let _ = write!(filters, "[v{index}]");
    if audio {
      let _ = write!(filters, "[a{index}]");
    }
  }
  let _ = write!(filters, "concat=n={}:v=1:a={}[v]", pieces.len(), u8::from(audio));
  if audio {
    filters.push_str("[a]");
  }
  filters
}

fn preroll(piece: &Piece) -> u64 {
  if piece.end_ms - piece.start_ms < BRIEF_CLIP_MS {
    piece.start_ms.min(BRIEF_PREROLL_MS)
  } else {
    0
  }
}

fn frame_command(source: &Path, seek_ms: u64) -> Command {
  let mut ffmpeg = render_command();
  ffmpeg.args(["-ss", &seconds(seek_ms), "-noaccurate_seek"]);
  input(&mut ffmpeg, source);
  ffmpeg.args(["-map", "0:V:0", "-frames:v", "1", "-c:v", "png", "-threads:v", "1"]);
  ffmpeg
}

fn render_command() -> Command {
  let mut ffmpeg = command("ffmpeg");
  ffmpeg.args(["-nostdin", "-hide_banner", "-loglevel", "error"]);
  ffmpeg
}

fn command(tool: &str) -> Command {
  let mut command = Command::new(tool);
  command.stdin(Stdio::null());
  #[cfg(windows)]
  {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    command.creation_flags(CREATE_NO_WINDOW);
  }
  command
}

fn input(command: &mut Command, path: &Path) {
  command.args(["-protocol_whitelist", "file", "-format_whitelist", VIDEO_FORMATS, "-i"]).arg(path);
}

fn run(tool: &str, command: &mut Command) -> Result<Output, String> {
  let output = command.output().map_err(|error| {
    if error.kind() == io::ErrorKind::NotFound {
      format!("{tool} was not found. Install FFmpeg and add ffmpeg and ffprobe to PATH.")
    } else {
      format!("Couldn't start {tool}. {error}")
    }
  })?;
  if output.status.success() {
    return Ok(output);
  }
  let stderr = String::from_utf8_lossy(&output.stderr);
  let detail: String = stderr
    .lines()
    .rev()
    .find(|line| !line.trim().is_empty())
    .unwrap_or_default()
    .trim()
    .chars()
    .take(340)
    .collect();
  if detail.is_empty() {
    Err(format!("{tool} exited with {}.", output.status))
  } else {
    Err(format!("{tool} could not process the video. {detail}"))
  }
}

fn video_path(path: &Path) -> Result<PathBuf, String> {
  let source = std::path::absolute(path).map_err(|error| format!("Couldn't resolve the video file. {error}"))?;
  let metadata = fs::metadata(&source).map_err(|error| format!("Couldn't open the video file. {error}"))?;
  if metadata.is_file() {
    Ok(source)
  } else {
    Err("Choose a local video file.".to_owned())
  }
}

fn output_path(path: &Path, sources: &[PathBuf]) -> Result<(PathBuf, TempPath), String> {
  let output = std::path::absolute(path).map_err(|error| format!("Couldn't resolve the destination. {error}"))?;
  if let Ok(existing) = output.canonicalize()
    && sources.iter().any(|source| source.canonicalize().is_ok_and(|source| source == existing))
  {
    return Err("Choose a destination different from the source video.".to_owned());
  }
  let parent = output.parent().ok_or("Choose a destination file.")?;
  let temp = tempfile::Builder::new()
    .prefix(".artcraft-")
    .tempfile_in(parent)
    .map_err(|error| format!("Couldn't create an export file in the selected folder. {error}"))?;
  Ok((output, temp.into_temp_path()))
}

fn save_output(temporary: TempPath, destination: &Path) -> Result<(), String> {
  if !has_output(&temporary) {
    return Err("FFmpeg produced an empty file.".to_owned());
  }
  temporary
    .persist(destination)
    .map_err(|error| format!("Couldn't save the output file. {}", error.error))
}

fn has_output(path: &Path) -> bool {
  fs::metadata(path).is_ok_and(|metadata| metadata.len() > 0)
}

fn seconds(ms: u64) -> String {
  format!("{}.{:03}", ms / 1_000, ms % 1_000)
}

fn dimension(value: &Value) -> Option<u32> {
  u32::try_from(value.as_u64()?).ok().filter(|value| *value > 0)
}

fn duration(value: &Value) -> Option<u64> {
  let seconds = value.as_str()?.parse::<f64>().ok()?;
  let ms = (seconds * 1_000.0).round();
  (ms.is_finite() && ms >= 1.0 && ms < u64::MAX as f64).then_some(ms as u64)
}

#[cfg(test)]
mod tests {
  use super::*;
  use serde_json::json;

  #[test]
  fn metadata_ignores_cover_art_and_accounts_for_display_geometry() {
    let metadata = json!({
      "format": {"duration":"4.01"},
      "streams":[
        {"codec_type":"video", "width":800, "height":800, "disposition":{"attached_pic":1}},
        {"codec_type":"video", "width":360, "height":480, "sample_aspect_ratio":"2:1", "duration":"4.001", "side_data_list":[{"rotation":-90}]},
        {"codec_type":"audio"}
      ]
    });
    let video = read_probe(&metadata).unwrap();
    assert_eq!((video.width, video.height), (480, 720));
    assert_eq!(video.duration_ms, 4_001);
    assert!(video.audio);
  }

  #[test]
  fn rejects_empty_ranges_before_opening_video() {
    let file = std::env::current_dir().unwrap().join("unused.mp4");
    let piece = Piece {
      source: file.clone(),
      start_ms: 1_000,
      end_ms: 1_000,
      probe: Probe { duration_ms: 1_000, width: 320, height: 240, audio: false },
    };
    let result = export(&[piece], &file);
    assert!(result.unwrap_err().contains("positive duration"));
  }
}

use super::*;
use super::ffmpeg::Probe;

#[test]
fn timeline_maps_output_time_back_to_each_trimmed_source() {
  let mut timeline =
    Timeline { pieces: vec![piece("a.mp4", 500, 1500), piece("b.mp4", 150, 850)], ..Timeline::default() };
  timeline.seek(750);
  let (source, time, _) = timeline.position().unwrap();
  assert_eq!(source.source, PathBuf::from("a.mp4"));
  assert_eq!(time, source.start_ms + timeline.head);
  timeline.seek(timeline.start(1));
  let (source, time, _) = timeline.position().unwrap();
  assert_eq!(source.source, PathBuf::from("b.mp4"));
  assert_eq!(time, source.start_ms);
  timeline.seek(u64::MAX);
  let (source, time, _) = timeline.position().unwrap();
  assert!(time < source.end_ms);
}

#[test]
fn splitting_and_reordering_keeps_duration_and_can_be_undone() {
  let mut tool = Tool::new();
  tool.clips.pieces = vec![piece("a.mp4", 100, 2000), piece("b.mp4", 0, 400)];
  let before = tool.clips.duration();
  tool.seek(900);
  tool.edit(LocalAction::Split);
  assert_eq!(tool.clips.pieces.len(), 3);
  assert_eq!(tool.clips.pieces[0].end_ms, tool.clips.pieces[1].start_ms);
  assert_eq!(tool.clips.duration(), before);
  tool.edit(LocalAction::MoveLater);
  assert_eq!(tool.clips.pieces[1].source, PathBuf::from("b.mp4"));
  tool.undo(false);
  assert_eq!(tool.clips.pieces[1].source, PathBuf::from("a.mp4"));
  tool.undo(true);
  assert_eq!(tool.clips.pieces[1].source, PathBuf::from("b.mp4"));
  assert_eq!(tool.clips.duration(), before);
}

#[test]
fn marking_in_and_out_shortens_the_exported_timeline() {
  let mut tool = Tool::new();
  tool.clips.pieces.push(piece("source.mp4", 0, 2000));
  let before = tool.clips.duration();
  tool.seek(250);
  tool.edit(LocalAction::MarkIn);
  assert!(tool.clips.duration() < before);
  let after_in = tool.clips.duration();
  tool.seek(after_in / 2);
  tool.edit(LocalAction::MarkOut);
  assert_eq!(tool.clips.duration(), after_in / 2);
  assert!(tool.clips.pieces[0].start_ms > 0);
  assert!(tool.clips.pieces[0].end_ms < before);
}

#[test]
fn extracted_sequence_is_ordered_and_stops_before_the_source_ends() {
  let interval = 125;
  let last = 1340;
  let values = extraction_times(900, last, interval, 12);
  assert!(values.len() < 12);
  assert!(values.windows(2).all(|pair| pair[1] - pair[0] == interval));
  assert!(values.last().is_some_and(|&value| value < last));
  assert!(values.last().is_some_and(|&value| value + interval >= last));
}

fn piece(path: &str, start_ms: u64, end_ms: u64) -> Piece {
  Piece {
    source: path.into(),
    start_ms,
    end_ms,
    probe: Probe { duration_ms: end_ms, width: 640, height: 480, audio: true },
  }
}

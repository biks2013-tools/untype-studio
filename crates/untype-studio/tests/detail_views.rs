//! What the open recording's left half computes, against Swift and by
//! itself: the speaker colours, the inspector's width, the player's clock,
//! the speed titles and the waveform's times (`swiftref detail-format`),
//! and the geometry the lanes and the scroller draw.
//!
//! Expected results: `tests/fixtures/detail-format.json`, written by
//! `swiftref detail-format tests/fixtures/detail-format.cases.json …`
//! (test_scripts/swift-reference). With `SWIFTREF_BIN` set, the cases are
//! also run through the harness live.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Value, json};
use untype_studio::views::recording_detail_view::{
    EchoSettingsView, LANE_CORNER_RADIUS, LaneGesture, RecordingDetailView, clipped_rect, menu_label_title, peak_polygons,
};
use untype_studio::views::transcript_pane::SpeakerColor;
use untype_studio::widgets::legacy_scroller;
use untype_studio_kit::cutting::cut_plan::CutRange;
use untype_studio_kit::library::recording::AudioTrackRole;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn read(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))).expect("JSON")
}

fn numbers(value: &Value) -> Vec<f64> {
    value.as_array().expect("an array").iter().map(|v| v.as_f64().expect("a number")).collect()
}

fn results(cases: &Value) -> Value {
    let rows = |key: &str| cases[key].as_array().expect("an array").iter().map(numbers).collect::<Vec<_>>();
    json!({
        "speakerColors": cases["speakerKeys"].as_array().expect("keys").iter()
            .map(|k| SpeakerColor::index(k.as_str().expect("a key"))).collect::<Vec<_>>(),
        "widths": rows("widths").iter().map(|r| RecordingDetailView::clamped_inspector_width(r[0], r[1])).collect::<Vec<_>>(),
        "clocks": rows("clocks").iter().map(|r| RecordingDetailView::player_clock(r[0], r[1])).collect::<Vec<_>>(),
        "rates": numbers(&cases["rates"]).iter().map(|r| RecordingDetailView::rate_title(*r as f32)).collect::<Vec<_>>(),
        "times": rows("times").iter().map(|r| LaneGesture::time_at(r[0], r[1], r[2])).collect::<Vec<_>>(),
    })
}

/// The same strings, and the same numbers (JSON writes `390` and `390.0`).
fn same(ours: &Value, theirs: &Value, what: &str) {
    for key in ["clocks", "rates"] {
        assert_eq!(ours[key], theirs[key], "{key}: {what}");
    }
    for key in ["speakerColors", "widths", "times"] {
        assert_eq!(numbers(&ours[key]), numbers(&theirs[key]), "{key}: {what}");
    }
}

#[test]
fn speaker_colours_widths_clock_rates_and_times_are_swifts() {
    let cases_path = fixtures().join("detail-format.cases.json");
    let cases = read(&cases_path);
    let ours = results(&cases);
    let committed = read(&fixtures().join("detail-format.json"));
    same(&ours, &committed, "the committed fixture");
    match std::env::var("SWIFTREF_BIN") {
        Ok(bin) => {
            let dir = tempfile::tempdir().expect("a temp folder");
            let out_file = dir.path().join("out.json");
            let status = Command::new(&bin).arg("detail-format").arg(&cases_path).arg(&out_file).status().expect("swiftref runs");
            assert!(status.success(), "swiftref detail-format failed");
            let live = read(&out_file);
            same(&ours, &live, "swiftref live");
        }
        Err(_) => eprintln!("detail_views: SWIFTREF_BIN is not set; compared with the committed fixture only"),
    }
}

#[test]
fn the_speaker_palette_is_swifts_order() {
    use native_look::prelude::Fg;
    assert_eq!(
        SpeakerColor::PALETTE,
        [Fg::Blue, Fg::Orange, Fg::Green, Fg::Purple, Fg::Pink, Fg::Teal, Fg::Brown, Fg::Indigo, Fg::Mint, Fg::Red]
    );
    assert_eq!(SpeakerColor::color("source:microphone"), Fg::Blue);
    assert_eq!(SpeakerColor::color("source:system"), Fg::Orange);
    assert_eq!(SpeakerColor::color("a"), SpeakerColor::PALETTE[97 % 10]);
}

#[test]
fn a_lane_gesture_is_a_click_within_three_points() {
    let gesture = LaneGesture { start_x: 100., width: 600., duration: 3. };
    assert_eq!(gesture.drag_start(), 0.5);
    assert_eq!(gesture.changed(103.), None, "3 pt: not yet a drag");
    assert_eq!(gesture.changed(97.), None);
    assert_eq!(gesture.changed(103.5), Some(CutRange::new(0.5, 0.5175)));
    assert_eq!(gesture.changed(40.), Some(CutRange::new(0.2, 0.5)), "backwards: the range is ordered");
    assert_eq!(gesture.changed(-10.), Some(CutRange::new(0., 0.5)));
    assert_eq!(gesture.changed(10_000.), Some(CutRange::new(0.5, 3.)));
    assert_eq!(gesture.ended(103.), Some(0.515), "a click seeks to where it was released");
    assert_eq!(gesture.ended(104.), None, "a drag does not seek");
    // A recording without a duration: nothing.
    let empty = LaneGesture { start_x: 100., width: 600., duration: 0. };
    assert_eq!((empty.changed(300.), empty.ended(100.)), (None, None));
}

#[test]
fn the_peaks_outline_is_the_union_of_the_columns() {
    let span = |polygon: &Vec<(f32, f32)>| {
        polygon.iter().fold((f32::MAX, f32::MIN, f32::MAX, f32::MIN), |(x0, x1, y0, y1), p| {
            (x0.min(p.0), x1.max(p.0), y0.min(p.1), y1.max(p.1))
        })
    };
    // Four buckets over 8 pt: columns `max(1, step * 0.8)` = 1.6 pt wide,
    // 2 pt apart, each `max(1, peak * h * 0.9)` high around the middle.
    let polygons = peak_polygons(&[0.5, 1.0, 0.0, 0.25], 8., 40.);
    assert_eq!(polygons.len(), 4, "the columns do not touch");
    let mut spans: Vec<_> = polygons.iter().map(span).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let close = |a: f32, b: f32| (a - b).abs() < 1e-4;
    for (index, (x0, x1, y0, y1)) in spans.iter().enumerate() {
        let (top, bottom) = [(11., 29.), (2., 38.), (19.5, 20.5), (15.5, 24.5)][index];
        assert!(close(*x1 - *x0, 1.6), "column {index} is 1.6 pt wide: {x0}..{x1}");
        assert!(close(*y0, top) && close(*y1, bottom), "column {index}: {y0}..{y1}");
    }
    // More buckets than points: the columns overlap into one outline.
    let dense = peak_polygons(&[0.5; 16], 8., 40.);
    assert_eq!(dense.len(), 1);
    let (x0, x1, y0, y1) = span(&dense[0]);
    assert!(close(x0, spans[0].0) && x1 > 7.9 && close(y0, 11.) && close(y1, 29.), "{x0}..{x1} {y0}..{y1}");
    assert!(peak_polygons(&[], 8., 40.).is_empty());
}

#[test]
fn a_mark_is_clipped_to_the_lanes_rounded_corners() {
    // In the middle of the lane: the plain rectangle.
    let middle = clipped_rect(100., 200., 0., 54., 780., 54., LANE_CORNER_RADIUS);
    assert_eq!(middle.len(), 4);
    for corner in [(100., 0.), (200., 0.), (200., 54.), (100., 54.)] {
        assert!(middle.contains(&corner), "{corner:?} in {middle:?}");
    }
    // At the leading edge the corners are cut along the lane's arc.
    let edge = clipped_rect(0., 30., 0., 54., 780., 54., LANE_CORNER_RADIUS);
    assert!(edge.len() > 4);
    assert!(!edge.contains(&(0., 0.)) && !edge.contains(&(0., 54.)), "the square corners are gone: {edge:?}");
    assert!(edge.iter().all(|(x, y)| (0. ..=30.).contains(x) && (0. ..=54.).contains(y)));
}

#[test]
fn the_legacy_scrollers_knob() {
    // Nothing to scroll: no knob.
    assert_eq!(legacy_scroller::knob(400., 400., 0., 0.), None);
    // Half the content in view: half the track, moving with the offset.
    let (top, length) = legacy_scroller::knob(400., 400., 0., 400.).expect("a knob");
    assert_eq!((top, length), (0., 200.));
    let (bottom, _) = legacy_scroller::knob(400., 400., 400., 400.).expect("a knob");
    assert_eq!(bottom, 200.);
    // And back: the knob's place gives the offset.
    assert_eq!(legacy_scroller::offset_for_knob(100., 200., 400., 400.), 200.);
    assert_eq!(legacy_scroller::offset_for_knob(-20., 200., 400., 400.), 0.);
    assert_eq!(legacy_scroller::offset_for_knob(900., 200., 400., 400.), 400.);
    assert_eq!(legacy_scroller::offset_for_knob(0., 400., 400., 0.), 0.);
}

#[test]
fn header_player_and_echo_texts() {
    assert_eq!(RecordingDetailView::header_lines(1), "1 lines");
    assert_eq!(RecordingDetailView::header_lines(33), "33 lines");
    assert_eq!(RecordingDetailView::join_parts_title(3), "Join the 3 Parts…");
    assert_eq!(RecordingDetailView::channel_name(AudioTrackRole::Microphone), "Mic");
    assert_eq!(RecordingDetailView::channel_name(AudioTrackRole::System), "System");
    assert_eq!(RecordingDetailView::waveform_strip_height(true), 112.);
    assert_eq!(RecordingDetailView::waveform_strip_height(false), 72.);
    assert_eq!(EchoSettingsView::strength_text(1.), "100 %");
    assert_eq!(EchoSettingsView::strength_text(0.35), "35 %");
    assert_eq!(EchoSettingsView::delay_text(0.05), "50 ms");
    assert_eq!(EchoSettingsView::delay_override_for_toggle(false, Some(0.04)), None);
    assert_eq!(EchoSettingsView::delay_override_for_toggle(true, Some(0.04)), Some(40.), "in milliseconds");
    assert_eq!(EchoSettingsView::delay_override_for_toggle(true, None), Some(120.), "not measured yet: 120 ms");
    assert!(menu_label_title("All speakers").ends_with("All speakers"));
}

/// The lines of the detail library's transcript (`examples/detail_library.rs`)
/// with their heights, and what the Swift app did with them on 2026-12-27:
/// speaker 1 hidden and shown again while the line of 01:19 is centred.
#[test]
fn a_scrolled_transcript_keeps_the_first_line_it_had_built() {
    use untype_studio::views::transcript_pane::kept_scroll;
    // (time, height, speaker 1)
    let all: Vec<(u32, f32, bool)> = vec![
        (0, 59., false), (1, 59., true), (6, 43., false), (9, 43., false), (12, 43., true), (16, 91., false),
        (22, 43., false), (26, 43., false), (31, 43., false), (38, 59., true), (44, 59., false), (52, 43., false),
        (57, 43., false), (104, 59., false), (113, 43., true), (119, 59., false), (126, 59., false), (136, 43., false),
        (142, 43., true), (147, 59., false), (155, 43., false),
    ];
    let shown: Vec<(u32, f32)> = all.iter().map(|(id, h, _)| (*id, *h)).collect();
    let without: Vec<(u32, f32)> = all.iter().filter(|(_, _, one)| !one).map(|(id, h, _)| (*id, *h)).collect();
    // The y of a line's top under the top edge of the list.
    let y = |lines: &[(u32, f32)], top: (usize, f32), id: u32| {
        let at = lines.iter().position(|(line, _)| *line == id).expect("the line");
        let sum = |to: usize| lines[..to].iter().map(|(_, h)| h).sum::<f32>();
        sum(at) - sum(top.0) - top.1
    };
    let before = (11, 11.); // 00:52 is cut by 11 pt at the top edge
    let y119 = y(&shown, before, 119);
    let hidden = kept_scroll(&shown, before, &without).expect("a place");
    assert_eq!(y(&without, hidden, 119) - y119, -102., "01:19 went up by the hidden lines 00:38 and 01:13");
    assert_eq!(y(&without, hidden, 104) - y(&shown, before, 104), -59., "01:04 by 00:38 alone");
    let again = kept_scroll(&without, hidden, &shown).expect("a place");
    assert_eq!(y(&shown, again, 104) - y(&without, hidden, 104), 102., "and down by 00:12 and 00:38");
    // Nothing built is left; an empty list.
    assert_eq!(kept_scroll(&shown, before, &[(999, 43.)]), None);
    assert_eq!(kept_scroll(&[], (0, 0.), &shown), None);
}

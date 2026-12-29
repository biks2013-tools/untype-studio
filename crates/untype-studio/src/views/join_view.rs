//! Port of `Sources/untype-studio/Views/JoinView.swift` — plan-024 T9.
//!
//! Shown when several recordings are selected in the library: the parts
//! in the order they were recorded, the pauses between them, and Join,
//! which writes one recording from them (`RecordingJoiner`).
//!
//! `@Environment(LibraryStore.self)` is the entity the view is made over;
//! whoever shows the view observes the library (`ContentView` does).

use std::path::PathBuf;

use gpui::{App, Div, Entity, IntoElement, ParentElement, RenderOnce, Styled, Window, div, prelude::*, px};
use native_look::prelude::*;
use untype_studio_kit::ask::studio_ask::StudioAsk;
use untype_studio_kit::joining::recording_joiner::{JoinPart, JoinPlan};
use untype_studio_kit::library::recording::TranscriptFile;

use crate::model::library_store::LibraryStore;
use crate::views::inspector_pane::dates;
use crate::views::truncation_tooltip::truncation_tooltip;
use crate::widgets::scroll_area::ScrollArea;

/// `JoinView()`.
#[derive(IntoElement)]
pub struct JoinView {
    library: Entity<LibraryStore>,
}

impl JoinView {
    pub const INTRODUCTION: &'static str = "Makes one recording from the selected ones, in the order they were recorded: the audio end to end (pauses between them are left out) and every transcript re-timed onto it. The originals are not changed.";
    pub const PREPARING: &'static str = "Reading the recordings…";
    pub const WRITING: &'static str = "Writing the joined recording…";
    pub const OFFSET_HELP: &'static str = "Where this part begins in the joined recording";

    pub fn new(library: Entity<LibraryStore>) -> Self {
        JoinView { library }
    }

    /// `"Join \(library.selection.count) recordings"`.
    pub fn title(count: usize) -> String {
        format!("Join {count} recordings")
    }

    /// The first line of `summary(_:)`.
    pub fn summary_line(plan: &JoinPlan) -> String {
        format!(
            "The joined recording: {} long, starting {}, named {}.",
            StudioAsk::timecode(plan.duration(), true),
            dates::abbreviated_date_shortened_time(plan.audio_start()),
            plan.stem
        )
    }

    /// The second line of `summary(_:)`.
    pub fn transcripts_line(plan: &JoinPlan) -> String {
        let labels: Vec<String> = plan
            .transcript_labels()
            .into_iter()
            .map(|label| TranscriptFile::new(PathBuf::from("/"), label).display_name())
            .collect();
        if labels.is_empty() {
            "No transcripts to carry over.".to_string()
        } else {
            format!(
                "Transcripts: {}. Minutes and notes are not carried over; make them again on the joined recording.",
                labels.join(", ")
            )
        }
    }

    /// `lineCount(_:)`.
    pub fn line_count(part: &JoinPart) -> usize {
        part.entries_by_transcript.values().map(Vec::len).sum()
    }

    /// The caption under a part's name.
    pub fn part_detail(part: &JoinPart) -> String {
        let lines = Self::line_count(part);
        format!(
            "{} · {} · {}",
            dates::standard_time(part.audio_start),
            StudioAsk::timecode(part.duration, true),
            if lines == 1 { "1 line".to_string() } else { format!("{lines} lines") }
        )
    }

    /// `"at \(timecode(item.offset, longForm: plan.duration >= 3600))"`.
    pub fn offset_text(offset: f64, plan_duration: f64) -> String {
        format!("at {}", StudioAsk::timecode(offset, plan_duration >= 3600.0))
    }

    /// `pauseRow(_:)`'s text, and whether it is the warning (an overlap).
    pub fn pause_text(pause: f64) -> (String, bool) {
        if pause < -1.0 {
            (
                format!(
                    "starts {} before the previous part ends — are these parts of the same session?",
                    StudioAsk::timecode(-pause, false)
                ),
                true,
            )
        } else if pause < 1.0 {
            ("no pause".to_string(), false)
        } else {
            (format!("paused {} (left out)", StudioAsk::timecode(pause, pause >= 3600.0)), false)
        }
    }

    /// Every text of the view as it stands, top to bottom (tests).
    pub fn lines(library: &LibraryStore) -> Vec<String> {
        let mut lines = vec![Self::title(library.selection().len()), Self::INTRODUCTION.to_string()];
        if library.join_preparing() {
            lines.push(Self::PREPARING.to_string());
        } else if let Some(error) = library.join_plan_error() {
            lines.push(error.to_string());
        } else if let Some(plan) = library.join_plan() {
            for (i, item) in plan.items.iter().enumerate() {
                if let Some(pause) = item.pause_before {
                    lines.push(Self::pause_text(pause).0);
                }
                lines.push(format!("{}", i + 1));
                lines.push(item.part.recording.display_name());
                lines.push(Self::part_detail(&item.part));
                lines.push(Self::offset_text(item.offset, plan.duration()));
            }
            lines.push(Self::summary_line(plan));
            lines.push(Self::transcripts_line(plan));
            if library.join_progress().is_some() {
                lines.push(Self::WRITING.to_string());
            } else {
                lines.push("Clear Selection".to_string());
                lines.push("Join".to_string());
            }
        }
        if let Some(error) = library.join_error() {
            lines.push(error.to_string());
        }
        lines
    }

    /// `Label(text, systemImage:)` in one colour, the text wrapping.
    fn label(symbol: &'static str, content: String, color: Fg) -> Div {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(7.5))
            .child(
                div()
                    .flex_none()
                    .h(Font::BODY.line_height())
                    .flex()
                    .items_center()
                    .child(sf_symbol(symbol).fg(color)),
            )
            .child(div().flex_1().min_w_0().child(text(content).fg(color)))
    }

    fn pause_row(pause: f64) -> Div {
        let (content, warning) = Self::pause_text(pause);
        let symbol = if warning {
            sf_symbol("exclamationmark.triangle.fill").font(Font::CAPTION).fg(Fg::Orange)
        } else {
            sf_symbol("pause.circle").font(Font::CAPTION).fg(Fg::Secondary)
        };
        hstack()
            .gap(px(6.))
            .pl(px(28.))
            .py(px(2.))
            .child(symbol)
            .child(text(content).font(Font::CAPTION).fg(Fg::Secondary))
    }

    /// `PlanTable(plan:)`.
    fn plan_table(plan: &JoinPlan) -> GroupBox {
        let mut column = div().w_full().flex().flex_col().items_start();
        for (i, item) in plan.items.iter().enumerate() {
            if let Some(pause) = item.pause_before {
                column = column.child(Self::pause_row(pause));
            }
            let name = item.part.recording.display_name();
            column = column.child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .items_baseline()
                    .gap(px(10.))
                    .py(px(5.))
                    .child(
                        div().flex_none().w(px(18.)).flex().justify_end().child(
                            text(format!("{}", i + 1)).font(Font::CALLOUT.monospaced_digit()).fg(Fg::Secondary),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .items_start()
                            .gap(px(2.))
                            .child(div().w_full().child(truncation_tooltip(name, ("join-part", i), 1)))
                            .child(text(Self::part_detail(&item.part)).font(Font::CAPTION).fg(Fg::Secondary)),
                    )
                    .child(
                        div().id(("join-offset", i)).flex_none().help(Self::OFFSET_HELP).child(
                            text(Self::offset_text(item.offset, plan.duration()))
                                .font(Font::CAPTION.monospaced_digit())
                                .fg(Fg::Secondary),
                        ),
                    ),
            );
        }
        GroupBox::new().child(column)
    }
}

impl RenderOnce for JoinView {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // `ScrollView { … }`: the scroller this Mac shows, kept between frames.
        let scroll = window.use_keyed_state("join-scroll-area", cx, |_, _| ScrollArea::new()).read(cx).clone();
        let library = self.library.read(cx);
        let mut column = div()
            .w_full()
            .max_w(px(720.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(14.))
            .child(text(Self::title(library.selection().len())).font(Font::TITLE2.bold()))
            .child(text(Self::INTRODUCTION).fg(Fg::Secondary));
        if library.join_preparing() {
            column = column.child(
                hstack()
                    .child(ProgressView::spinner().control_size(ControlSize::Small))
                    .child(text(Self::PREPARING).fg(Fg::Secondary)),
            );
        } else if let Some(error) = library.join_plan_error() {
            column = column.child(Self::label("exclamationmark.triangle.fill", error.to_string(), Fg::Orange));
        } else if let Some(plan) = library.join_plan() {
            column = column.child(Self::plan_table(plan)).child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap(px(4.))
                    .child(text(Self::summary_line(plan)).font(Font::CALLOUT))
                    .child(text(Self::transcripts_line(plan)).font(Font::CALLOUT).fg(Fg::Secondary)),
            );
            let mut actions = hstack().w_full();
            if let Some(p) = library.join_progress() {
                actions = actions
                    .child(div().flex_1().min_w_0().max_w(px(220.)).child(ProgressView::linear(Some(p as f32))))
                    .child(text(Self::WRITING).fg(Fg::Secondary));
            } else {
                let (clear, join) = (self.library.clone(), self.library.clone());
                actions = actions
                    .child(Button::new("join-clear", "Clear Selection").on_click(move |_, _, cx| {
                        clear.update(cx, |library, cx| library.set_selection(Default::default(), cx))
                    }))
                    .child(spacer())
                    .child(
                        Button::new("join-join", "Join")
                            .style(ButtonStyle::BorderedProminent)
                            .on_click(move |_, _, cx| join.update(cx, |library, cx| library.join(cx))),
                    );
            }
            column = column.child(actions);
        }
        if let Some(error) = library.join_error() {
            column = column.child(Self::label("xmark.octagon.fill", error.to_string(), Fg::Red));
        }
        div().size_full().native_font(Font::BODY).fg(Fg::Primary, cx).child(scroll.view(
            "join-scroll",
            div().w_full().px(px(24.)).pt(px(23.)).pb(px(24.)).child(column),
            cx,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pause_rows() {
        assert_eq!(JoinView::pause_text(0.4), ("no pause".to_string(), false));
        assert_eq!(JoinView::pause_text(-0.9), ("no pause".to_string(), false));
        assert_eq!(JoinView::pause_text(75.0), ("paused 01:15 (left out)".to_string(), false));
        assert_eq!(JoinView::pause_text(3700.0), ("paused 01:01:40 (left out)".to_string(), false));
        assert_eq!(
            JoinView::pause_text(-65.0),
            ("starts 01:05 before the previous part ends — are these parts of the same session?".to_string(), true)
        );
    }

    #[test]
    fn offsets_take_the_long_form_from_an_hour() {
        assert_eq!(JoinView::offset_text(61.0, 3599.0), "at 01:01");
        assert_eq!(JoinView::offset_text(61.0, 3600.0), "at 00:01:01");
        assert_eq!(JoinView::title(3), "Join 3 recordings");
    }
}

// SPDX-License-Identifier: MIT

//! Repeating a file, and looping between two marks on the timeline.

use std::time::Duration;

use super::{LoopMark, MediaIntent, MediaState, time};

impl MediaState {
    /// Repeat the file at its end, or stop there. The host keeps the choice.
    pub fn toggle_repeat(&mut self) -> bool {
        self.repeat = !self.repeat;
        self.outbox.push(MediaIntent::SetRepeat(self.repeat));
        true
    }

    /// The repeat button: it clears an A-B repeat that is set, and otherwise turns repeat on or off.
    pub fn press_repeat(&mut self) {
        if self.loop_span().is_some() {
            self.clear_loop();
        } else {
            self.toggle_repeat();
        }
    }

    /// The A-B repeat, once both of its marks are set.
    pub fn loop_span(&self) -> Option<(Duration, Duration)> {
        self.loop_start.zip(self.loop_end)
    }

    pub fn loop_marks(&self) -> (Option<Duration>, Option<Duration>) {
        (self.loop_start, self.loop_end)
    }

    /// Hands the marks to whatever plays ahead of them, unless a drag still holds one.
    pub fn share_marks(&self, take: impl FnOnce((Option<Duration>, Option<Duration>))) {
        if self.mark_drag.is_none() {
            take(self.loop_marks());
        }
    }

    /// Marks the playhead as the start or end of the A-B repeat. A mark that would leave
    /// the span shorter than the least it takes forgets the other one instead.
    pub fn mark_loop(&mut self, mark: LoopMark) -> bool {
        let Some(last) = self.duration.filter(|d| !d.is_zero()).map(time::last_frame) else {
            return false;
        };
        let at = self.position.min(last);
        let ahead = mark == LoopMark::End;
        match mark {
            LoopMark::Start => {
                if self.loop_end.is_some_and(|end| at + time::MIN_LOOP > end) {
                    self.loop_end = None;
                }
                self.loop_start = Some(at);
            }
            LoopMark::End => {
                if self
                    .loop_start
                    .is_some_and(|start| at < start + time::MIN_LOOP)
                {
                    self.loop_start = None;
                }
                self.loop_end = Some(at);
            }
        }
        self.marks_changed(ahead || self.loop_due);
        true
    }

    pub fn clear_loop(&mut self) {
        self.loop_start = None;
        self.loop_end = None;
        self.loop_prev = None;
        self.loop_due = false;
        self.mark_drag = None;
    }

    /// Moves one mark to `to`, stopping against the other mark and the ends of the file.
    pub fn move_mark(&mut self, mark: LoopMark, to: Duration) {
        let Some(last) = self.duration.filter(|d| !d.is_zero()).map(time::last_frame) else {
            return;
        };
        let ahead = self.end_ahead();
        match mark {
            LoopMark::Start => {
                let most = self
                    .loop_end
                    .map_or(last, |end| end.saturating_sub(time::MIN_LOOP));
                self.loop_start = Some(to.min(most));
            }
            LoopMark::End => {
                let least = self
                    .loop_start
                    .map_or(Duration::ZERO, |start| start + time::MIN_LOOP);
                self.loop_end = Some(to.max(least).min(last));
            }
        }
        // A drag acts on its release (`end_mark_drag`).
        if self.mark_drag.is_none() {
            self.marks_changed(ahead);
        }
    }

    /// Whether the playhead has yet to reach the end mark, or is already due back at A.
    fn end_ahead(&self) -> bool {
        self.loop_due || self.loop_end.is_some_and(|end| self.position < end)
    }

    /// After a mark moved: if that put the playhead at or past the end mark (`ahead` is
    /// whether it could have), playing jumps to A now and paused playback does on play.
    fn marks_changed(&mut self, ahead: bool) {
        // Kept, not forgotten: the end mark may be crossed before the next look.
        self.loop_prev = Some(self.position);
        self.loop_due = ahead
            && self
                .loop_span()
                .is_some_and(|(_, end)| self.position >= end);
        if self.playing() {
            self.start_due_loop();
        }
    }

    /// Takes the jump to A a mark change left owing.
    pub(super) fn start_due_loop(&mut self) {
        if !std::mem::take(&mut self.loop_due) {
            return;
        }
        if let Some((start, end)) = self.loop_span()
            && self.position >= end
        {
            self.seek_to(start);
            self.loop_prev = None;
        }
    }

    /// A mark's step by the keyboard or an assistive tool: `steps` of the seek step.
    pub fn step_mark(&mut self, mark: LoopMark, steps: i32) {
        let at = match mark {
            LoopMark::Start => self.loop_start,
            LoopMark::End => self.loop_end,
        };
        let Some(at) = at else { return };
        let by = time::SEEK_STEP * steps.unsigned_abs();
        self.move_mark(
            mark,
            if steps < 0 {
                at.saturating_sub(by)
            } else {
                at + by
            },
        );
    }

    /// A drag of a mark, `dx` points from where it was pressed, along a timeline `width` wide.
    pub(crate) fn drag_mark(&mut self, mark: LoopMark, dx: f32) {
        let Some(total) = self.duration else { return };
        let width = self.timeline_w.get();
        let ahead = self.end_ahead();
        let held = self.mark_drag.get_or_insert((
            mark,
            match mark {
                LoopMark::Start => self.loop_start,
                LoopMark::End => self.loop_end,
            }
            .unwrap_or_default(),
            ahead,
        ));
        if width <= 0.0 || held.0 != mark {
            return;
        }
        let from = held.1.as_secs_f64();
        let to = (from + f64::from(dx) / f64::from(width) * total.as_secs_f64()).max(0.0);
        self.move_mark(mark, Duration::from_secs_f64(to));
        self.place();
    }

    pub(crate) fn end_mark_drag(&mut self) {
        if let Some((mark, _, ahead)) = self.mark_drag.take() {
            self.marks_changed(mark == LoopMark::End && ahead || self.loop_due);
        }
    }

    /// Seeks back to the start mark when playback reaches the end mark. A seek past
    /// the end mark does not: the repeat waits for playback to reach it again.
    pub(super) fn loop_back(&mut self) {
        let Some((start, end)) = self.loop_span() else {
            self.loop_prev = None;
            return;
        };
        if self.playing() {
            self.start_due_loop();
        }
        // The end mark under a drag is not where it will be: the release decides.
        if matches!(self.mark_drag, Some((LoopMark::End, ..))) {
            return;
        }
        let before = self.loop_prev.replace(self.position);
        let reached = before.is_some_and(|before| before < end) && self.position >= end;
        if reached && self.playing() && self.pending_seek.is_none() {
            self.seek_to(start);
            self.loop_prev = None;
        }
    }
}

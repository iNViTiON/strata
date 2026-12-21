// SPDX-License-Identifier: MIT

//! The A-B repeat's span and its two handles on the timeline.

use std::time::Duration;

use rune::{Cursor, Drag, El, Phase, Tx, el};
use strata_kit::look::Look;
use strata_kit::slots::media as slot;

use super::super::state::{LoopMark, MediaState};
use super::super::{Emit, commit_after, time};

/// The handle's width, so it is easy to take hold of.
const HANDLE: f32 = 12.0;
const BAR: f32 = 2.0;
const CAP: [f32; 2] = [4.0, 2.0];

fn at(t: Duration, total: Duration, w: f32) -> f32 {
    ((t.as_secs_f64() / total.as_secs_f64()) as f32 * w).clamp(0.0, w)
}

/// The span between the marks, and a handle on each mark that is set.
pub(super) fn marks<S: 'static>(
    st: &MediaState,
    access: fn(&mut S) -> &mut MediaState,
    emit: &Emit<S>,
    key: &str,
    (w, h): (f32, f32),
    look: &Look,
) -> Vec<El> {
    let Some(total) = st.duration().filter(|d| !d.is_zero()) else {
        return Vec::new();
    };
    if w <= 0.0 {
        return Vec::new();
    }
    let (start, end) = st.loop_marks();
    let mut parts = Vec::new();
    if let Some((a, b)) = start.zip(end) {
        let (x, to) = (at(a, total, w), at(b, total, w));
        parts.push(
            el().key(format!("{key}-loop-span"))
                .pin(Some(x), Some(0.0), None, None)
                .size((to - x).max(0.0), h)
                .fill(slot::loop_span(look))
                .a11y_hidden(),
        );
    }
    for (mark, t) in [(LoopMark::Start, start), (LoopMark::End, end)] {
        if let Some(t) = t {
            parts.push(handle(
                st,
                access,
                emit,
                key,
                mark,
                (at(t, total, w), w, h),
                look,
            ));
        }
    }
    parts
}

fn handle<S: 'static>(
    st: &MediaState,
    access: fn(&mut S) -> &mut MediaState,
    emit: &Emit<S>,
    key: &str,
    mark: LoopMark,
    (x, w, h): (f32, f32, f32),
    look: &Look,
) -> El {
    let labels = st.labels();
    let (name, suffix, cap_x) = match mark {
        LoopMark::Start => (&labels.loop_start, "start", HANDLE / 2.0 + BAR / 2.0),
        LoopMark::End => (&labels.loop_end, "end", HANDLE / 2.0 - BAR / 2.0 - CAP[0]),
    };
    let total = st.duration().unwrap_or_default();
    let at_secs = match mark {
        LoopMark::Start => st.loop_marks().0,
        LoopMark::End => st.loop_marks().1,
    }
    .unwrap_or_default();
    let color = slot::loop_mark(look);
    let cap = |y: f32| {
        el().pin(Some(cap_x), Some(y), None, None)
            .size(CAP[0], CAP[1])
            .fill(color)
            .a11y_hidden()
    };
    let left = (x - HANDLE / 2.0).clamp(0.0, (w - HANDLE).max(0.0));
    el().key(format!("{key}-loop-{suffix}"))
        .label(name.clone())
        .range_value(at_secs.as_secs() as f64, 0.0, total.as_secs() as f64)
        .range_step(time::SEEK_STEP.as_secs_f64())
        .a11y_value(time::clock(at_secs))
        .pin(Some(left), Some(0.0), None, None)
        .size(HANDLE, h)
        .cursor(Cursor::ResizeColumn)
        .on_drag({
            let emit = emit.clone();
            move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
                let st = access(s);
                match d.phase {
                    Phase::Up => st.end_mark_drag(),
                    _ => st.drag_mark(mark, d.dx),
                }
                commit_after(s, access, &emit, tx);
            }
        })
        .on_step({
            let emit = emit.clone();
            move |s: &mut S, steps: i32, tx: &mut Tx| {
                access(s).step_mark(mark, steps);
                commit_after(s, access, &emit, tx);
            }
        })
        .child(
            el().pin(Some((HANDLE - BAR) / 2.0), Some(0.0), None, None)
                .size(BAR, h)
                .fill(color)
                .a11y_hidden(),
        )
        .child(cap(0.0))
        .child(cap((h - CAP[1]).max(0.0)))
}

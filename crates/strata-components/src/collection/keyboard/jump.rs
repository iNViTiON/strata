// SPDX-License-Identifier: MIT

//! Jump to a name: a typed prefix selects the first entry whose name begins with it. Time arrives as data.
//!
//! A jump is a session on the [`KeyHandle`](super::KeyHandle). While one is open it takes Escape (ends it, keeping the
//! selection), Backspace (drops a character, or ends an empty prefix), Ctrl+N and Ctrl+P (step through the matches) and
//! every printable key but Space; Space and modifier keys pass on and keep it open, and any other key ends it and then
//! acts as usual. A session begun by a letter ends after the idle timeout; one begun by `/` does not.

use rune::{Chord, ChordKey, ChordMod, Key};
use unicode_normalization::UnicodeNormalization;

use super::machine::printable;
use super::settings::JumpStatus;
use crate::collection::element::KeyInput;
use crate::contract::EntrySource;

/// An open jump.
#[derive(Clone, Debug)]
pub(super) struct Session {
    pub(super) prefix: String,
    sticky: bool,
    last: f64,
    pub(super) matched: bool,
}

impl Session {
    pub(super) fn new(sticky: bool, now: f64) -> Self {
        Self {
            prefix: String::new(),
            sticky,
            last: now,
            matched: true,
        }
    }

    pub(super) fn status(&self) -> JumpStatus {
        JumpStatus {
            prefix: self.prefix.clone(),
            matched: self.matched,
        }
    }

    pub(super) fn times_out(&self) -> bool {
        !self.sticky
    }

    pub(super) fn touch(&mut self, now: f64) {
        self.last = now;
    }

    /// How long a timed session still has at `now`, or none when it has ended or never ends.
    pub(super) fn remaining(&self, now: f64, timeout: f64) -> Option<f64> {
        (!self.sticky).then_some(timeout - (now - self.last))
    }

    pub(super) fn expired(&self, now: f64, timeout: f64) -> bool {
        self.remaining(now, timeout).is_some_and(|left| left < 0.0)
    }
}

/// What a key means to an open jump.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Keyed {
    Escape,
    Backspace,
    /// Ctrl+N is 1, Ctrl+P is -1.
    Step(i32),
    Type(char),
    /// Space and the modifier keys: the jump stays open and the key goes on.
    Keep,
    Other,
}

pub(super) fn keyed(input: &KeyInput<'_>) -> Keyed {
    let shifted = |key: ChordKey| [Chord::new(key), Chord::new(key).with(ChordMod::Shift)];
    let any = |chords: [Chord; 2]| chords.iter().any(|c| input.matches(c));
    if any(shifted(ChordKey::Escape)) {
        return Keyed::Escape;
    }
    if any(shifted(ChordKey::Backspace)) {
        return Keyed::Backspace;
    }
    if input.matches(&ctrl('n')) {
        return Keyed::Step(1);
    }
    if input.matches(&ctrl('p')) {
        return Keyed::Step(-1);
    }
    if matches!(input.event.key, Key::Modifier { .. }) {
        return Keyed::Keep;
    }
    match printable(input.event) {
        Some(' ') => Keyed::Keep,
        Some(c) => Keyed::Type(c),
        None => Keyed::Other,
    }
}

fn ctrl(c: char) -> Chord {
    Chord::new(ChordKey::Char(c)).with(ChordMod::Ctrl)
}

/// Lowercased and composed: what names and prefixes are compared as.
pub(super) fn fold(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.to_lowercase().nfc().collect()
}

fn begins_with(name: &str, folded_prefix: &str) -> bool {
    if name.is_ascii() && folded_prefix.is_ascii() {
        return name.len() >= folded_prefix.len()
            && name.as_bytes()[..folded_prefix.len()]
                .eq_ignore_ascii_case(folded_prefix.as_bytes());
    }
    fold(name).starts_with(folded_prefix)
}

/// The first entry from the top whose name begins with `folded_prefix`.
pub(super) fn first_match(source: &dyn EntrySource, folded_prefix: &str) -> Option<usize> {
    (0..source.len()).find(|&i| begins_with(source.entry(i).name, folded_prefix))
}

/// The next (or previous) match after `current`, wrapping; from the top (or the end) with no cursor.
pub(super) fn step_match(
    source: &dyn EntrySource,
    folded_prefix: &str,
    current: Option<usize>,
    backward: bool,
) -> Option<usize> {
    let len = source.len();
    (1..=len)
        .map(|offset| cycle_index(len, current, backward, offset))
        .find(|&i| begins_with(source.entry(i).name, folded_prefix))
}

/// The `offset`-th candidate (1-based) after `current`, wrapping. Without a current entry a forward walk starts at the top and a backward one at the end.
pub(super) fn cycle_index(
    len: usize,
    current: Option<usize>,
    backward: bool,
    offset: usize,
) -> usize {
    match (current, backward) {
        (Some(i), false) => (i + offset) % len,
        (Some(i), true) => (i + len - offset % len) % len,
        (None, false) => offset - 1,
        (None, true) => len - offset,
    }
}

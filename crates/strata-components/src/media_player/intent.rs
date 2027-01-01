// SPDX-License-Identifier: MIT

//! What the player asks of its host.

use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MediaIntent {
    Play,
    Pause,
    /// Seek to this position, already clamped to the last frame.
    Seek(Duration),
    SetVolume {
        volume: f32,
        muted: bool,
    },
    /// Repeat the whole file when it ends, or stop: the host keeps the choice.
    SetRepeat(bool),
    Step(i8),
    HandOff {
        at: Option<Duration>,
    },
    StoryboardWanted,
    /// Decode at this size in device pixels, within the drawer's limit.
    DecodeSize([u32; 2]),
    /// Decode at this size in device pixels, up to the expanded preview's limit.
    DecodeExpandedSize([u32; 2]),
}

// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Chord, ChordKey, ChordMod};
use strata_components::media_player::{
    KeyScope, MediaCommand, MediaKeys, Seek,
    time::{SEEK_PAGE, SEEK_STEP},
};
use strata_desktop::keys::{
    Active, Binding, Command, Keymap, Map, Modifiers,
    bindings::{
        MEDIA_LOOP_CLEAR, MEDIA_LOOP_END, MEDIA_LOOP_START, MEDIA_MUTE, MEDIA_NEXT,
        MEDIA_PLAY_PAUSE, MEDIA_PREVIOUS, MEDIA_REPEAT, MEDIA_SEEK_BACK, MEDIA_SEEK_BACK_PAGE,
        MEDIA_SEEK_END, MEDIA_SEEK_FORWARD, MEDIA_SEEK_FORWARD_PAGE, MEDIA_SEEK_START,
        MEDIA_VOLUME_DOWN, MEDIA_VOLUME_STEP_DOWN, MEDIA_VOLUME_STEP_UP, MEDIA_VOLUME_UP,
        TENXER_MEDIA_MUTE, TENXER_MEDIA_NEXT, TENXER_MEDIA_PREVIOUS,
    },
    conflicts, registry,
};

use crate::{App, shell, shortcuts};

/// Snapshot of the live keymap inputs used to build a player's `MediaKeys`.
#[derive(Clone)]
pub(super) struct Source {
    keymap: Rc<Keymap>,
    map: Map,
}

impl PartialEq for Source {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.keymap, &other.keymap) && self.map == other.map
    }
}

impl Source {
    pub(super) fn current(app: &App) -> Self {
        let live = shell::live_keys(app);
        let map = if live.tenxer_mode() {
            Map::Tenxer
        } else {
            Map::Default
        };
        Self {
            keymap: live.keymap(),
            map,
        }
    }

    pub(super) fn build(&self) -> MediaKeys {
        media_keys(&self.keymap, self.map)
    }
}

enum Entry {
    Command(Command, MediaCommand),
    Fixed(Chord, MediaCommand),
}

const WINDOW_ENTRIES: &[(Command, MediaCommand)] = &[
    (MEDIA_PLAY_PAUSE, MediaCommand::PlayPause),
    (MEDIA_SEEK_BACK, MediaCommand::Seek(Seek::Back(SEEK_STEP))),
    (
        MEDIA_SEEK_FORWARD,
        MediaCommand::Seek(Seek::Forward(SEEK_STEP)),
    ),
    (MEDIA_VOLUME_UP, MediaCommand::VolumeUp),
    (MEDIA_VOLUME_DOWN, MediaCommand::VolumeDown),
    (MEDIA_MUTE, MediaCommand::Mute),
    (MEDIA_PREVIOUS, MediaCommand::Previous),
    (MEDIA_NEXT, MediaCommand::Next),
];

const TENXER_WINDOW_ENTRIES: &[(Command, MediaCommand)] = &[
    (TENXER_MEDIA_PREVIOUS, MediaCommand::Previous),
    (TENXER_MEDIA_NEXT, MediaCommand::Next),
];

const FOCUSED_ENTRIES: &[Entry] = &[
    Entry::Fixed(
        Chord::new(ChordKey::Left),
        MediaCommand::Seek(Seek::Back(SEEK_STEP)),
    ),
    Entry::Fixed(
        Chord::new(ChordKey::Right),
        MediaCommand::Seek(Seek::Forward(SEEK_STEP)),
    ),
    Entry::Command(
        MEDIA_SEEK_BACK_PAGE,
        MediaCommand::Seek(Seek::Back(SEEK_PAGE)),
    ),
    Entry::Command(
        MEDIA_SEEK_FORWARD_PAGE,
        MediaCommand::Seek(Seek::Forward(SEEK_PAGE)),
    ),
    // Slider fallback keys stay active even when listing `page_up`/`page_down`/
    // `first_item`/`last_item` commands are rebound.
    Entry::Fixed(
        Chord::new(ChordKey::PageDown),
        MediaCommand::Seek(Seek::Back(SEEK_PAGE)),
    ),
    Entry::Fixed(
        Chord::new(ChordKey::PageUp),
        MediaCommand::Seek(Seek::Forward(SEEK_PAGE)),
    ),
    Entry::Command(MEDIA_SEEK_START, MediaCommand::Seek(Seek::Start)),
    Entry::Fixed(Chord::new(ChordKey::Home), MediaCommand::Seek(Seek::Start)),
    Entry::Command(MEDIA_SEEK_END, MediaCommand::Seek(Seek::End)),
    Entry::Fixed(Chord::new(ChordKey::End), MediaCommand::Seek(Seek::End)),
    Entry::Command(MEDIA_VOLUME_STEP_UP, MediaCommand::VolumeUp),
    Entry::Command(MEDIA_VOLUME_STEP_DOWN, MediaCommand::VolumeDown),
    Entry::Fixed(Chord::new(ChordKey::Char(' ')), MediaCommand::PlayPause),
    Entry::Fixed(Chord::new(ChordKey::Up), MediaCommand::VolumeUp),
    Entry::Fixed(Chord::new(ChordKey::Down), MediaCommand::VolumeDown),
    Entry::Fixed(Chord::new(ChordKey::Enter), MediaCommand::HandOff),
    Entry::Command(TENXER_MEDIA_MUTE, MediaCommand::Mute),
    Entry::Command(TENXER_MEDIA_PREVIOUS, MediaCommand::Previous),
    Entry::Command(TENXER_MEDIA_NEXT, MediaCommand::Next),
];

/// Bound last, and only on keys no other command holds: they give way to any other media
/// command and to a key rebound to anything else, as `conflicts::yields_to` reports.
const REPEAT_ENTRIES: &[(Command, MediaCommand)] = &[
    (MEDIA_REPEAT, MediaCommand::ToggleRepeat),
    (MEDIA_LOOP_START, MediaCommand::MarkLoopStart),
    (MEDIA_LOOP_END, MediaCommand::MarkLoopEnd),
    (MEDIA_LOOP_CLEAR, MediaCommand::ClearLoop),
];

fn media_keys(keymap: &Keymap, map: Map) -> MediaKeys {
    let mut keys = MediaKeys::new();
    for &(command, media_command) in WINDOW_ENTRIES {
        bind_command(
            &mut keys,
            (keymap, map),
            KeyScope::Window,
            (command, media_command),
        );
    }
    for entry in FOCUSED_ENTRIES {
        match *entry {
            Entry::Command(command, media_command) => {
                bind_command(
                    &mut keys,
                    (keymap, map),
                    KeyScope::Focused,
                    (command, media_command),
                );
            }
            Entry::Fixed(chord, media_command) => {
                keys.bind(KeyScope::Focused, chord, media_command);
            }
        }
    }
    for &(command, media_command) in TENXER_WINDOW_ENTRIES {
        bind_command(
            &mut keys,
            (keymap, map),
            KeyScope::Window,
            (command, media_command),
        );
    }
    for &(command, media_command) in REPEAT_ENTRIES {
        for &binding in keymap.bindings(map, command) {
            if !held_by_other(keymap, map, (command, binding)) {
                bind_binding(&mut keys, KeyScope::Focused, binding, media_command);
            }
        }
    }
    keys
}

fn held_by_other(keymap: &Keymap, map: Map, mine: (Command, Binding)) -> bool {
    registry().any(|other| {
        keymap
            .bindings(map, other)
            .iter()
            .any(|&theirs| conflicts::yields_to(map, mine, (other, theirs)))
    })
}

fn bind_command(
    keys: &mut MediaKeys,
    (keymap, map): (&Keymap, Map),
    scope: KeyScope,
    (command, media_command): (Command, MediaCommand),
) {
    for &binding in keymap.bindings(map, command) {
        bind_binding(keys, scope, binding, media_command);
    }
}

fn bind_binding(keys: &mut MediaKeys, scope: KeyScope, binding: Binding, command: MediaCommand) {
    if let Some(chord) = shortcuts::binding_chord(binding) {
        keys.bind_tolerating(scope, chord, &tolerated_mods(binding), command);
    }
}

fn tolerated_mods(binding: Binding) -> Vec<ChordMod> {
    [
        (Modifiers::CONTROL_MASK, ChordMod::Ctrl),
        (Modifiers::ALT_MASK, ChordMod::Alt),
        (Modifiers::SHIFT_MASK, ChordMod::Shift),
        (Modifiers::SUPER_MASK, ChordMod::Super),
    ]
    .into_iter()
    .filter(|(mask, _)| binding.ignored.contains(*mask))
    .map(|(_, modifier)| modifier)
    .collect()
}

#[cfg(test)]
mod tests;

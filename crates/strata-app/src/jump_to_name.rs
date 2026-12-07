// SPDX-License-Identifier: MIT

//! Jump to a name: the saved typing mode sets what the file list's keyboard machine does with letters and `/`, and this
//! part claims the keys of an open jump ahead of the commands that would take them, ends it when it can no longer be
//! used, and draws its indicator.

use rune::{El, Tx};
use strata_components::{
    collection::keyboard::{Jump, KeyHandle, KeySettings, Letters},
    jump_indicator::JumpIndicator,
};
use strata_core::i18n::tr;
use strata_desktop::{
    keys::{
        KeyPress, Modifiers,
        bindings::{BACKSPACE, ESCAPE_ANY_SHIFT, NEXT_NAME, PREVIOUS_NAME},
    },
    settings::{Preferences, TypingMode},
};

use crate::{
    App,
    commands::{Action, Call, Keys, Outcome, Reads, Situation, Stage},
    shell,
    slots::{Frame, Part, Place, Scope, Setup},
    tenxer,
};

const INDICATOR: &str = "jump-to-name";

pub(crate) struct JumpToName;

impl Part for JumpToName {
    const PLACE: Place<App> = Place::Overlays(build);
    const SCOPE: Scope = Scope::Window;
    const COMMANDS: &'static [Action<App>] =
        &[Action::new("jump-to-name", claimed).keys(&[Keys {
            stage: Stage::TextInput,
            reads: Reads::Press(|_| true),
            when: |app, _| open(app),
        }])];

    fn new(_: &Setup<'_>) -> Self {
        Self
    }

    fn poll(app: &mut App, _: f64, tx: &mut Tx) -> bool {
        let handles = tenxer::all_key_handles(app);
        if handles.iter().all(|handle| handle.jump().is_none()) {
            return false;
        }
        let usable = available(shell::preferences(app)) && Situation::of(app, tx).in_view();
        let shown = tenxer::active_key_handle(app);
        let mut ended = false;
        for handle in &handles {
            let keeps = usable && shown.as_ref().is_some_and(|shown| shown.same_as(handle));
            ended |= !keeps && handle.end_jump();
        }
        ended
    }
}

/// Whether the saved settings let letters or `/` start a jump.
pub(crate) fn available(settings: &Preferences) -> bool {
    !settings.tenxer_mode && !settings.type_to_search
}

/// The keyboard settings of a file list while Type to search is off, for the saved typing mode.
/// `jumps` is false where a jump is not offered (search results).
pub(crate) fn untyped_keys(settings: &Preferences, jumps: bool) -> KeySettings {
    let keys = KeySettings::default();
    match (settings.typing_mode, jumps) {
        (TypingMode::VimKeys, true) => keys.letters(Letters::Arrows).jump(Jump::Slash),
        (TypingMode::VimKeys, false) => keys.letters(Letters::Arrows),
        (TypingMode::JumpToName, true) => keys.jump(Jump::Letters),
        (TypingMode::JumpToName, false) => keys,
    }
}

/// Whether the shown list has a jump open.
pub(crate) fn open(app: &App) -> bool {
    tenxer::active_key_handle(app).is_some_and(|handle| handle.jump().is_some())
}

const BACKSPACE_ANY_SHIFT: strata_desktop::keys::Binding =
    BACKSPACE.ignoring(Modifiers::SHIFT_MASK);

/// What an open jump does with a press.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    /// The jump's own key: the list's keyboard machine takes it.
    Takes,
    /// Space and modifier keys: the jump stays open and the key goes on.
    Keeps,
    /// Any other key ends the jump and acts as usual.
    Ends,
}

fn held(press: &KeyPress) -> Held {
    if press.is(ESCAPE_ANY_SHIFT)
        || press.is(BACKSPACE_ANY_SHIFT)
        || press.is(NEXT_NAME)
        || press.is(PREVIOUS_NAME)
    {
        return Held::Takes;
    }
    if press.is_modifier() {
        return Held::Keeps;
    }
    match press.text() {
        Some(' ') => Held::Keeps,
        Some(_) => Held::Takes,
        None => Held::Ends,
    }
}

fn claimed(app: &mut App, call: &Call<'_>, tx: &mut Tx) -> Outcome {
    let (Some(press), Some(handle)) = (call.press, tenxer::active_key_handle(app)) else {
        return Outcome::Declined;
    };
    let ends = |handle: &KeyHandle| {
        handle.end_jump();
        Outcome::Declined
    };
    if !Situation::of(app, tx).in_view() {
        return ends(&handle);
    }
    match held(press) {
        Held::Takes => Outcome::Left,
        Held::Keeps => Outcome::Declined,
        Held::Ends => ends(&handle),
    }
}

fn build(app: &App, frame: &mut Frame<'_, App>) -> Option<El> {
    let status = tenxer::active_key_handle(app)?.jump()?;
    let placeholder = status.prefix.is_empty();
    let shown = if placeholder {
        tr("Type a name")
    } else {
        status.prefix
    };
    let label = tr("Jump to name");
    frame.layer.push(
        JumpIndicator {
            key: INDICATOR,
            shown: &shown,
            placeholder,
            matched: status.matched,
            label: &label,
        }
        .build(&app.look),
    );
    None
}

#[cfg(test)]
mod tests;

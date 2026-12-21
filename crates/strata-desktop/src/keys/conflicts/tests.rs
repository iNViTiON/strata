// SPDX-License-Identifier: MIT

use super::{Kind, Outcome, Policy, check, duplicate_outcome, yields_to};
use crate::keys::{
    Binding, Key, Keymap, Map,
    bindings::{
        HISTORY_BACK, MEDIA_LOOP_START, MEDIA_NEXT, MEDIA_REPEAT, PARENT_FOLDER, REFRESH, RENAME,
        SETTINGS, TENXER_MEDIA_NEXT,
    },
};

const OFF: Policy = Policy {
    type_to_search: false,
};

#[test]
fn nav_jump_shift_overlap_applies_only_to_shipped_defaults() {
    crate::keys::install(&crate::keys::Table, super::never_fires);
    let defaults = Keymap::defaults();
    for (map, cmd, shipped) in [
        (Map::Default, HISTORY_BACK, Binding::alt(Key::Left)),
        (Map::Default, PARENT_FOLDER, Binding::alt(Key::Up)),
        (Map::Tenxer, PARENT_FOLDER, Binding::alt(Key::Up)),
    ] {
        let shifted = Binding::new(shipped.key(), shipped.modifiers() | super::SHIFT);
        assert!(
            check(&defaults, map, RENAME, shifted, OFF)
                .iter()
                .any(|f| f.kind == Kind::ContextOverlap(cmd))
        );
    }

    let rebound = Keymap::defaults()
        .with(Map::Default, PARENT_FOLDER, vec![Binding::ctrl(Key::j)])
        .with(Map::Default, HISTORY_BACK, vec![Binding::ctrl(Key::g)])
        .with(Map::Default, SETTINGS, vec![Binding::ctrl_shift(Key::j)])
        .with(Map::Tenxer, PARENT_FOLDER, vec![Binding::ctrl(Key::j)]);
    for (map, cmd, binding) in [
        (Map::Default, SETTINGS, Binding::ctrl_shift(Key::j)),
        (Map::Default, PARENT_FOLDER, Binding::ctrl(Key::j)),
        (Map::Default, RENAME, Binding::ctrl_shift(Key::g)),
        (Map::Tenxer, RENAME, Binding::ctrl_shift(Key::j)),
    ] {
        assert!(check(&rebound, map, cmd, binding, OFF).is_empty());
    }

    let mixed = Keymap::defaults().with(
        Map::Default,
        PARENT_FOLDER,
        vec![Binding::alt(Key::Up), Binding::ctrl(Key::j)],
    );
    let default_shifted = Binding::new(Key::Up, super::Modifiers::ALT_MASK | super::SHIFT);
    assert!(
        check(&mixed, Map::Default, RENAME, default_shifted, OFF)
            .iter()
            .any(|f| f.kind == Kind::ContextOverlap(PARENT_FOLDER))
    );
    assert!(
        check(
            &mixed,
            Map::Default,
            SETTINGS,
            Binding::ctrl_shift(Key::j),
            OFF
        )
        .is_empty()
    );
}

#[test]
fn repeat_commands_yield_to_media_commands_and_to_rebound_keys() {
    crate::keys::install(&crate::keys::Table, super::never_fires);
    let (open, r) = (Binding::plain(Key::bracketleft), Binding::plain(Key::r));
    for (map, command, binding, other, outcome) in [
        (
            Map::Tenxer,
            MEDIA_LOOP_START,
            open,
            TENXER_MEDIA_NEXT,
            Outcome::Loses,
        ),
        (
            Map::Tenxer,
            TENXER_MEDIA_NEXT,
            open,
            MEDIA_LOOP_START,
            Outcome::Wins,
        ),
        (
            Map::Default,
            MEDIA_NEXT,
            open,
            MEDIA_LOOP_START,
            Outcome::Wins,
        ),
        (Map::Default, MEDIA_REPEAT, r, MEDIA_NEXT, Outcome::Loses),
    ] {
        assert_eq!(duplicate_outcome(map, command, binding, other), outcome);
    }

    let (repeat, refresh) = ((MEDIA_REPEAT, r), (REFRESH, r));
    assert!(yields_to(Map::Default, repeat, refresh), "a rebound key");
    assert!(
        !yields_to(
            Map::Default,
            (MEDIA_REPEAT, Binding::plain(Key::x)),
            (REFRESH, Binding::plain(Key::x))
        ),
        "an explicit repeat key"
    );
    assert!(
        !yields_to(Map::Tenxer, repeat, (RENAME, r)),
        "a shipped key"
    );
    assert!(!yields_to(Map::Default, refresh, repeat));
}

// SPDX-License-Identifier: MIT

use rune::{Key, KeyEvent, KeyPlatform, Mods};
use strata_components::media_player::{KeyScope, MediaCommand};
use strata_desktop::keys::{
    Binding, Command, Key as Dk, Keymap, Map, Table,
    bindings::{
        MEDIA_LOOP_START, MEDIA_NEXT, MEDIA_PREVIOUS, MEDIA_REPEAT, REFRESH, TENXER_MEDIA_MUTE,
        TENXER_MEDIA_NEXT, TENXER_MEDIA_PREVIOUS,
    },
    conflicts, install,
};

use super::media_keys;

fn plain(key: Dk) -> Vec<Binding> {
    vec![Binding::plain(key)]
}

fn press(
    keys: &strata_components::media_player::MediaKeys,
    scope: KeyScope,
    text: &str,
) -> Option<MediaCommand> {
    let event = KeyEvent {
        key: Key::Text(text.into()),
        mods: Mods::default(),
    };
    keys.command_on(scope, &event, KeyPlatform::Linux)
}

type Rebind = (Command, Dk);

/// The keymap, the key pressed, and the focused and window commands it runs.
type Case = (
    Map,
    &'static [Rebind],
    &'static str,
    Option<MediaCommand>,
    Option<MediaCommand>,
);

/// The repeat keys give way to a key the user bound to another command, in either keymap and
/// whichever scope that command reads: it keeps working where the player has focus.
#[test]
fn repeat_keys_yield_to_other_commands_bound_to_the_same_key() {
    use KeyScope::{Focused, Window};
    install(&Table, conflicts::never_fires);
    use MediaCommand::{MarkLoopStart, Mute, Next, Previous, ToggleRepeat};
    let cases: &[Case] = &[
        (Map::Default, &[], "[", Some(MarkLoopStart), None),
        (Map::Tenxer, &[], "r", Some(ToggleRepeat), None),
        // Focused-scope media commands.
        (
            Map::Tenxer,
            &[(TENXER_MEDIA_PREVIOUS, Dk::bracketleft)],
            "[",
            Some(Previous),
            Some(Previous),
        ),
        (
            Map::Tenxer,
            &[(TENXER_MEDIA_NEXT, Dk::bracketright)],
            "]",
            Some(Next),
            Some(Next),
        ),
        (
            Map::Tenxer,
            &[(TENXER_MEDIA_MUTE, Dk::r)],
            "r",
            Some(Mute),
            None,
        ),
        // Window-scope media commands, which the focused scope would otherwise pre-empt.
        (
            Map::Default,
            &[(MEDIA_NEXT, Dk::bracketleft)],
            "[",
            None,
            Some(Next),
        ),
        (
            Map::Default,
            &[(MEDIA_PREVIOUS, Dk::r)],
            "r",
            None,
            Some(Previous),
        ),
        (
            Map::Tenxer,
            &[(MEDIA_PREVIOUS, Dk::backslash)],
            "\\",
            None,
            Some(Previous),
        ),
        // Any other command the user bound there.
        (Map::Default, &[(REFRESH, Dk::r)], "r", None, None),
        (Map::Tenxer, &[(REFRESH, Dk::bracketright)], "]", None, None),
        // An explicit repeat binding keeps a key another command holds by default or explicitly,
        // but still yields to a media command.
        (
            Map::Default,
            &[(REFRESH, Dk::x), (MEDIA_REPEAT, Dk::x)],
            "x",
            Some(ToggleRepeat),
            None,
        ),
        (
            Map::Tenxer,
            &[(TENXER_MEDIA_MUTE, Dk::x), (MEDIA_REPEAT, Dk::x)],
            "x",
            Some(Mute),
            None,
        ),
        (
            Map::Default,
            &[
                (MEDIA_LOOP_START, Dk::bracketright),
                (MEDIA_NEXT, Dk::bracketright),
            ],
            "]",
            None,
            Some(Next),
        ),
    ];
    for (map, rebound, pressed, focused, window) in cases {
        let mut keymap = Keymap::defaults();
        for &(command, key) in *rebound {
            keymap = keymap.with(*map, command, plain(key));
        }
        let keys = media_keys(&keymap, *map);
        assert_eq!(
            (
                press(&keys, Focused, pressed),
                press(&keys, Window, pressed)
            ),
            (*focused, *window),
            "{map:?} {rebound:?} pressing {pressed:?}"
        );
    }
}

// SPDX-License-Identifier: MIT

use std::time::Duration;

use rune::{Key, Mods, Tx};
use strata_core::model::Location;
use strata_desktop::settings::{Preferences, TypingMode};

use super::{available, open, untyped_keys};
use crate::{
    App,
    host::offscreen::Offscreen,
    shell,
    test_support::{
        PATIENCE, folder_of,
        view::{browser_holds, hosted_with, idle, press},
    },
};

const MODULE: &str = "jump_to_name::tests";
const JUMPING: &str =
    "type_to_search = false\nshow_hidden = true\ntyping_mode = \"jump_to_name\"\n";
const VIM: &str = "type_to_search = false\nshow_hidden = true\n";
const NAMES: [&str; 6] = [
    ".bashrc",
    "alpha.txt",
    "Beta.txt",
    "bravo.txt",
    "brown.txt",
    "yak.txt",
];

fn none() -> Mods {
    Mods::default()
}

fn ctrl() -> Mods {
    Mods {
        ctrl: true,
        cmd: true,
        ..none()
    }
}

fn typed(host: &mut Offscreen, text: &str) {
    for c in text.chars() {
        press(host, Key::Text(c.to_string()), none());
    }
}

fn selected(host: &Offscreen) -> Vec<String> {
    browser_holds(host).0
}

fn status(host: &Offscreen) -> Option<(String, bool)> {
    let handle = crate::tenxer::active_key_handle(host.app())?;
    handle.jump().map(|jump| (jump.prefix, jump.matched))
}

fn show(host: &mut Offscreen) -> tempfile::TempDir {
    let folder = folder_of(&NAMES);
    host.app().open(Location::local(folder.path()));
    assert!(host.run_until(PATIENCE, |h| {
        h.app()
            .browser()
            .column_entry_counts(0)
            .is_some_and(|counts| counts.total == NAMES.len())
    }));
    idle(host);
    host.runtime().update(|app: &mut App, tx: &mut Tx| {
        tx.focus(shell::view_focus(app).unwrap().to_owned(), true)
    });
    idle(host);
    folder
}

fn pause(host: &mut Offscreen, wait: Duration) {
    assert!(!host.run_until(wait, |_| false));
}

fn letters_jump_by_prefix(host: &mut Offscreen) {
    typed(host, "b");
    assert_eq!(selected(host), ["Beta.txt"]);
    assert_eq!(status(host), Some(("b".into(), true)));
    typed(host, "ra");
    assert_eq!(selected(host), ["bravo.txt"]);
    typed(host, "z");
    assert_eq!(selected(host), ["bravo.txt"]);
    assert_eq!(status(host), Some(("braz".into(), false)));
    press(host, Key::Backspace, none());
    press(host, Key::Backspace, none());
    assert_eq!(status(host), Some(("br".into(), true)));
    press(host, Key::Backspace, none());
    assert_eq!(
        (selected(host), status(host)),
        (vec!["Beta.txt".into()], Some(("b".into(), true)))
    );
    press(host, Key::Command('n'), ctrl());
    assert_eq!(selected(host), ["bravo.txt"]);
    press(host, Key::Command('p'), ctrl());
    assert_eq!(selected(host), ["Beta.txt"]);
    typed(host, "b");
    assert_eq!(selected(host), ["bravo.txt"]);

    press(host, Key::Escape, none());
    assert_eq!(
        (selected(host), status(host)),
        (vec!["bravo.txt".into()], None)
    );

    typed(host, ".b");
    assert_eq!(selected(host), [".bashrc"]);
    press(host, Key::Escape, none());
    typed(host, "y");
    assert_eq!(selected(host), ["yak.txt"]);
    press(host, Key::Down, none());
    assert_eq!(status(host), None);
}

fn timed_jump_ends_and_keeps_selection(host: &mut Offscreen) {
    typed(host, "al");
    assert_eq!(
        (selected(host), open(host.app())),
        (vec!["alpha.txt".into()], true)
    );
    assert!(host.run_until(PATIENCE, |h| !open(h.app())));
    assert_eq!(selected(host), ["alpha.txt"]);
}

fn other_keys_end_the_jump_and_act(host: &mut Offscreen) {
    typed(host, "b");
    assert_eq!(selected(host), ["Beta.txt"]);
    press(host, Key::End, none());
    assert_eq!(
        (selected(host), status(host)),
        (vec!["yak.txt".into()], None)
    );
    typed(host, "b");
    press(host, Key::Text(" ".into()), none());
    assert_eq!(status(host), Some(("b".into(), true)));
    assert_eq!(selected(host), ["Beta.txt"]);
}

fn vim_keys_jump_after_a_slash(host: &mut Offscreen) {
    typed(host, "y");
    assert_eq!(
        (selected(host), status(host)),
        (vec![".bashrc".into()], None)
    );
    press(host, Key::Text("j".into()), none());
    assert_eq!(selected(host), ["alpha.txt"]);
    typed(host, "/");
    assert_eq!(status(host), Some((String::new(), true)));
    typed(host, "y");
    assert_eq!(
        (selected(host), status(host)),
        (vec!["yak.txt".into()], Some(("y".into(), true)))
    );
    pause(host, Duration::from_millis(1300));
    assert!(open(host.app()));
    typed(host, "z");
    assert_eq!(status(host), Some(("yz".into(), false)));
    typed(host, "j");
    assert_eq!(status(host), Some(("yzj".into(), false)));
    assert_eq!(selected(host), ["yak.txt"]);
    press(host, Key::Escape, none());
    assert_eq!(
        (selected(host), status(host)),
        (vec!["yak.txt".into()], None)
    );
    typed(host, "k");
    assert_eq!(selected(host), ["brown.txt"]);
    typed(host, "j");
    assert_eq!(selected(host), ["yak.txt"]);
}

macro_rules! per_view {
    ($($name:ident: $mode:literal, $settings:expr, $scenario:ident;)*) => {$(
        #[test]
        fn $name() {
            hosted_with(MODULE, $mode, $settings.into(), stringify!($name), |mut host| {
                let _folder = show(&mut host);
                $scenario(&mut host);
            });
        }
    )*};
}

per_view! {
    columns_letters_jump_by_prefix_and_cycle: "columns", JUMPING, letters_jump_by_prefix;
    icons_letters_jump_by_prefix_and_cycle: "icons", JUMPING, letters_jump_by_prefix;
    list_letters_jump_by_prefix_and_cycle: "list", JUMPING, letters_jump_by_prefix;
    columns_a_jump_begun_by_a_letter_ends_after_a_pause: "columns", JUMPING, timed_jump_ends_and_keeps_selection;
    list_a_jump_begun_by_a_letter_ends_after_a_pause: "list", JUMPING, timed_jump_ends_and_keeps_selection;
    columns_other_keys_end_the_jump_and_act: "columns", JUMPING, other_keys_end_the_jump_and_act;
    icons_other_keys_end_the_jump_and_act: "icons", JUMPING, other_keys_end_the_jump_and_act;
    columns_vim_keys_jump_only_after_a_slash: "columns", VIM, vim_keys_jump_after_a_slash;
    list_vim_keys_jump_only_after_a_slash: "list", VIM, vim_keys_jump_after_a_slash;
}

#[test]
fn the_typing_mode_chooses_what_each_list_does_with_letters_and_slash() {
    use strata_components::collection::keyboard::{Jump, Letters};

    let mut p = Preferences::default();
    for (mode, jumps, letters, jump) in [
        (TypingMode::VimKeys, true, Letters::Arrows, Jump::Slash),
        (TypingMode::VimKeys, false, Letters::Arrows, Jump::Off),
        (TypingMode::JumpToName, true, Letters::Pass, Jump::Letters),
        (TypingMode::JumpToName, false, Letters::Pass, Jump::Off),
    ] {
        p.typing_mode = mode;
        let keys = untyped_keys(&p, jumps);
        assert_eq!(
            (keys.letters, keys.jump),
            (letters, jump),
            "{mode:?} {jumps}"
        );
    }

    for (type_to_search, tenxer, usable) in [
        (false, false, true),
        (true, false, false),
        (false, true, false),
    ] {
        p.type_to_search = type_to_search;
        p.tenxer_mode = tenxer;
        assert_eq!(available(&p), usable, "{type_to_search} {tenxer}");
    }
}

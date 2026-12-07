// SPDX-License-Identifier: MIT

use std::path::{Path, PathBuf};

use super::{Preferences, is_valid_send_to_relative_path};
use crate::settings::{TypingMode, parse_preferences};

#[test]
fn window_size_round_trips_and_drops_non_positive_extents() {
    let saved = Preferences {
        window_size: Some((900, 620)),
        ..Preferences::default()
    };
    let text = toml::to_string(&saved).expect("serializes");
    assert!(text.contains("window_size"), "{text}");
    assert_eq!(
        parse_preferences(&text).expect("parses").window_size,
        Some((900, 620))
    );

    let mut prefs = Preferences {
        window_size: Some((0, 620)),
        ..Preferences::default()
    };
    prefs.normalize_loaded();
    assert_eq!(prefs.window_size, None);
}

#[test]
fn send_to_path_validation_and_recent_destinations() {
    for valid in ["Photos", "Photos/2026", "a/b/c"] {
        assert!(is_valid_send_to_relative_path(Path::new(valid)), "{valid}");
    }
    for invalid in ["", ".", "..", "../escape", "Photos/../Other", "/abs/path"] {
        assert!(
            !is_valid_send_to_relative_path(Path::new(invalid)),
            "{invalid}"
        );
    }

    let mut prefs = Preferences::default();
    for path in ["A", "B", "C", "B", "D"] {
        assert!(prefs.remember_send_to_destination("volume:kingston", Path::new(path), None));
    }
    assert!(prefs.remember_send_to_destination("volume:sandisk", Path::new("Backup"), None));
    assert!(!prefs.remember_send_to_destination("volume:drive-root", Path::new(""), None));
    assert!(!prefs.remember_send_to_destination(
        "volume:drive-root",
        Path::new("../outside"),
        None
    ));

    assert_eq!(
        prefs.send_to_recent_destinations("volume:kingston"),
        [PathBuf::from("D"), PathBuf::from("B"), PathBuf::from("C")]
    );
    assert_eq!(
        prefs.send_to_recent_destinations("volume:sandisk"),
        [PathBuf::from("Backup")]
    );
    assert!(
        prefs
            .send_to_recent_destinations("volume:drive-root")
            .is_empty()
    );

    // Replacing a symlink alias moves the canonical target to the front and drops the alias.
    assert!(prefs.remember_send_to_destination(
        "volume:kingston",
        Path::new("Canonical"),
        Some(Path::new("B")),
    ));
    assert_eq!(
        prefs.send_to_recent_destinations("volume:kingston"),
        [
            PathBuf::from("Canonical"),
            PathBuf::from("D"),
            PathBuf::from("C")
        ]
    );
}

#[test]
fn the_typing_mode_round_trips_salvages_and_decides_what_letters_do() {
    let load = |extra: &str| {
        parse_preferences(&format!(
            "mode = \"theme\"\ntheme = \"tokyo-night\"\n{extra}"
        ))
        .expect("preferences")
    };
    assert_eq!(load("").typing_mode, TypingMode::VimKeys);
    for (stored, mode) in [
        ("vim_keys", TypingMode::VimKeys),
        ("jump_to_name", TypingMode::JumpToName),
    ] {
        let loaded = load(&format!("typing_mode = \"{stored}\"\n"));
        assert_eq!(loaded.typing_mode, mode);
        let saved = toml::to_string(&loaded).expect("serialized");
        assert!(saved.contains(&format!("typing_mode = \"{stored}\"")));
    }
    assert_eq!(
        load("typing_mode = \"emacs\"\ntype_to_search = false\n").typing_mode,
        TypingMode::VimKeys
    );

    for (type_to_search, tenxer, mode, jumps, types) in [
        (true, false, TypingMode::JumpToName, false, true),
        (true, false, TypingMode::VimKeys, false, true),
        (false, false, TypingMode::JumpToName, true, true),
        (false, false, TypingMode::VimKeys, false, false),
        (false, true, TypingMode::JumpToName, false, false),
        (true, true, TypingMode::VimKeys, false, false),
    ] {
        let preferences = Preferences {
            type_to_search,
            tenxer_mode: tenxer,
            typing_mode: mode,
            ..Preferences::default()
        };
        assert_eq!(
            (preferences.jumps_by_letters(), preferences.types_letters()),
            (jumps, types),
            "{type_to_search} {tenxer} {mode:?}"
        );
    }
}

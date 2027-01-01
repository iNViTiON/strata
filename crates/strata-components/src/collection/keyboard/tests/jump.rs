// SPDX-License-Identifier: MIT

use rune::{Key, Mods};

use super::super::jump::cycle_index;
use super::*;

fn rig(names: &[&str], jump: Jump) -> Rig {
    Rig::new(
        source(names),
        Box::new(UniformRows::new(names.len(), ROW, 400.0).viewport_height(ROW * 10.0)),
        KeySettings::default().jump(jump),
    )
}

fn files() -> Rig {
    rig(
        &["alpha", "Beta", "bravo", "Ärger", "brown", ".bashrc", "bin"],
        Jump::Letters,
    )
}

fn typed(r: &mut Rig, text: &str) {
    for c in text.chars() {
        assert!(r.ty(&c.to_string()), "{c:?} is taken");
    }
}

fn wake(r: &mut Rig) -> Option<f64> {
    r.out().into_iter().rev().find_map(|outcome| match outcome {
        Outcome::WakeAfter(after) => Some(after.as_secs_f64()),
        _ => None,
    })
}

fn at(r: &Rig, selected: u64, typed: &str, matched: bool) {
    assert_eq!(r.sel(), [selected], "selected after {typed:?}");
    assert_eq!(
        prefix(r),
        Some((typed.to_owned(), matched)),
        "prefix after {typed:?}"
    );
}

fn prefix(r: &Rig) -> Option<(String, bool)> {
    r.h.jump().map(|j| (j.prefix, j.matched))
}

#[test]
fn which_keys_open_a_jump_for_each_setting() {
    for (jump, key, opens) in [
        (Jump::Off, "/", false),
        (Jump::Off, "a", false),
        (Jump::Slash, "/", true),
        (Jump::Slash, "a", false),
        (Jump::Letters, "/", true),
        (Jump::Letters, "a", true),
        (Jump::Letters, "A", true),
        (Jump::Letters, "é", true),
        (Jump::Letters, "5", true),
        (Jump::Letters, ".", true),
        (Jump::Letters, " ", false),
    ] {
        let mut r = files();
        r.f.settings = KeySettings::default().jump(jump);
        assert_eq!(r.ty(key), opens, "{jump:?} {key:?}");
        assert_eq!(r.h.jump().is_some(), opens, "{jump:?} {key:?}");
    }

    let mut r = files();
    r.click(2);
    assert!(r.cl('a') && r.h.jump().is_none() && r.sel().len() == 7);
    assert!(!r.press(
        Key::Text("a".into()),
        Mods {
            alt: true,
            ..Mods::default()
        }
    ));
}

#[test]
fn a_slash_opens_an_empty_prefix_that_selects_nothing() {
    let mut r = files();
    r.click(2);
    assert!(r.ty("/"));
    assert_eq!(prefix(&r), Some((String::new(), true)));
    assert_eq!(r.sel(), [2]);
}

#[test]
fn the_prefix_selects_the_first_match_from_the_top_and_a_miss_keeps_the_selection() {
    let mut r = files();
    r.click(4);
    typed(&mut r, "b");
    at(&r, 1, "b", true);
    assert!(r.out().contains(&Outcome::Reveal(1)));
    typed(&mut r, "r");
    assert_eq!(r.sel(), [2]);
    typed(&mut r, "x");
    at(&r, 2, "brx", false);
    assert!(r.k(Key::Backspace) && r.sel() == [2]);
    assert_eq!(prefix(&r), Some(("br".into(), true)));
    assert!(r.k(Key::Backspace) && r.k(Key::Backspace));
    at(&r, 1, "", true);
}

#[test]
fn matching_ignores_case_and_composition_and_takes_a_leading_dot_literally() {
    let decomposed = "A\u{308}rger.md";
    for (names, typed_text, want) in [
        (vec!["alpha", "BETA"], "be", 1),
        (vec!["alpha", "beta"], "BE", 1),
        (vec![".bashrc", "bin"], "b", 1),
        (vec![".bashrc", "bin"], ".b", 0),
        (vec!["x", "Ärger.md"], "är", 1),
        (vec!["x", "Ärger.md"], "A\u{308}r", 1),
        (vec!["x", decomposed], "är", 1),
        (vec!["x", "ÅNGSTRÖM"], "ång", 1),
        (vec!["x", "日本語.txt"], "日本", 1),
    ] {
        let mut r = rig(&names, Jump::Slash);
        r.ty("/");
        for c in typed_text.chars() {
            assert!(r.ty(&c.to_string()));
        }
        assert_eq!(r.sel(), [want], "{typed_text:?} in {names:?}");
    }

    let mut r = rig(&["x", "Ärger", "ar"], Jump::Slash);
    r.ty("/");
    typed(&mut r, "ar");
    assert_eq!(r.sel(), [2]);
}

#[test]
fn the_same_letter_and_ctrl_n_and_ctrl_p_cycle_the_matches_and_wrap() {
    let mut r = files();
    typed(&mut r, "b");
    assert_eq!(r.sel(), [1]);
    for want in [2, 4, 6, 1] {
        typed(&mut r, "b");
        at(&r, want, "b", true);
    }
    assert!(r.cl('n') && r.sel() == [2]);
    assert!(r.cl('p') && r.sel() == [1]);
    assert!(r.cl('p') && r.sel() == [6]);
    assert!(r.cl('n') && r.sel() == [1]);
    typed(&mut r, "r");
    assert_eq!(r.sel(), [2]);
    assert!(r.cl('n') && r.sel() == [4]);
    assert!(r.cl('n') && r.sel() == [2]);
    typed(&mut r, "x");
    assert!(r.cl('n') && r.sel() == [2] && prefix(&r) == Some(("brx".into(), false)));
}

#[test]
fn cycling_starts_at_an_end_without_a_cursor() {
    let mut r = rig(&["ab", "ac", "ad"], Jump::Slash);
    r.ty("/");
    assert!(r.cl('p') && r.sel() == [2]);
    let mut r = rig(&["ab", "ac", "ad"], Jump::Slash);
    r.ty("/");
    assert!(r.cl('n') && r.sel() == [0]);
}

#[test]
fn a_cycle_walk_wraps_both_ways() {
    for (len, current, backward, offsets, expected) in [
        (4, Some(1), false, vec![1, 2, 3, 4], vec![2, 3, 0, 1]),
        (4, Some(1), true, vec![1, 2, 3, 4], vec![0, 3, 2, 1]),
        (4, None, false, vec![1, 2], vec![0, 1]),
        (4, None, true, vec![1, 2], vec![3, 2]),
        (1, Some(0), true, vec![1], vec![0]),
    ] {
        let walked: Vec<_> = offsets
            .into_iter()
            .map(|offset| cycle_index(len, current, backward, offset))
            .collect();
        assert_eq!(walked, expected, "{len} {current:?} {backward}");
    }
}

#[test]
fn escape_ends_the_jump_and_keeps_the_selection_before_it_clears() {
    for modifier in [Mods::default(), SHIFT] {
        let mut r = files();
        typed(&mut r, "br");
        assert!(r.press(Key::Escape, modifier));
        assert!(r.sel() == [2] && r.h.jump().is_none());
        assert!(r.press(Key::Escape, modifier));
        assert!(r.sel().is_empty());
    }
}

#[test]
fn backspace_on_an_empty_prefix_ends_the_jump_and_is_taken() {
    let mut r = rig(&["a", "b"], Jump::Slash);
    r.ty("/");
    assert!(r.k(Key::Backspace) && r.h.jump().is_none());
    assert!(!r.k(Key::Backspace));
}

#[test]
fn other_keys_end_the_jump_and_act_as_usual() {
    let mut r = files();
    typed(&mut r, "br");
    assert!(r.k(Key::Down) && r.h.jump().is_none() && r.sel() == [3]);

    let mut r = files();
    typed(&mut r, "be");
    r.out();
    assert!(r.k(Key::Enter) && r.h.jump().is_none());
    assert_eq!(
        r.out().last(),
        Some(&Outcome::Activate {
            id: EntryId::new(1)
        })
    );

    for key in [Key::Tab, Key::Home, Key::Function(2)] {
        let mut r = files();
        typed(&mut r, "b");
        r.k(key);
        assert!(r.h.jump().is_none());
    }
    let mut r = files();
    typed(&mut r, "b");
    assert!(!r.cl('c') && r.h.jump().is_none());
}

#[test]
fn space_and_modifier_keys_pass_on_and_keep_the_jump_open() {
    let mut r = files();
    typed(&mut r, "b");
    assert!(!r.k(Key::Text(" ".into())) && !r.sh(Key::Text(" ".into())));
    assert!(!r.k(Key::Modifier {
        modifier: rune::Modifier::ShiftLeft,
        pressed: true
    }));
    assert_eq!(prefix(&r), Some(("b".into(), true)));
}

#[test]
fn a_jump_begun_by_a_letter_ends_after_the_timeout_and_one_begun_by_slash_does_not() {
    let mut r = files();
    typed(&mut r, "b");
    assert!(r.h.jump_times_out());
    assert!(wake(&mut r).is_some_and(|after| (after - 1.0).abs() < 0.01));

    r.now = 0.9;
    typed(&mut r, "r");
    assert_eq!(prefix(&r), Some(("br".into(), true)));
    r.now = 1.5;
    assert!(!r.m.tick(r.now, &mut r.f) && r.h.jump().is_some());
    assert!(wake(&mut r).is_some_and(|after| (after - 0.4).abs() < 0.01));
    r.now = 2.0;
    assert!(r.m.tick(r.now, &mut r.f));
    assert!(r.h.jump().is_none() && r.out().contains(&Outcome::Repaint));
    assert!(!r.h.jump_times_out());

    let mut r = files();
    r.ty("/");
    typed(&mut r, "b");
    assert!(!r.h.jump_times_out());
    r.now = 60.0;
    assert!(!r.m.tick(r.now, &mut r.f) && r.h.jump().is_some());
    typed(&mut r, "r");
    assert_eq!(prefix(&r), Some(("br".into(), true)));
}

#[test]
fn a_letter_after_the_timeout_starts_a_fresh_prefix() {
    let mut r = files();
    typed(&mut r, "br");
    r.now = 5.0;
    typed(&mut r, "a");
    at(&r, 0, "a", true);
}

#[test]
fn a_press_a_reset_and_a_change_of_settings_end_the_jump() {
    let mut r = files();
    typed(&mut r, "b");
    r.m.pressed();
    assert!(r.h.jump().is_none());

    typed(&mut r, "b");
    r.m.reset();
    assert!(r.h.jump().is_none());

    r.ty("/");
    r.f.settings = KeySettings::default();
    assert!(!r.ty("x") && r.h.jump().is_none());
    assert!(!r.m.tick(0.0, &mut r.f));
}

#[test]
fn letters_stay_arrows_or_pass_while_no_jump_is_open() {
    let mut r = rig(&["a", "b", "c"], Jump::Slash);
    r.f.settings = KeySettings::default()
        .letters(Letters::Arrows)
        .jump(Jump::Slash);
    r.click(0);
    assert!(r.ty("j") && r.sel() == [1] && r.h.jump().is_none());
    r.ty("/");
    typed(&mut r, "j");
    at(&r, 1, "j", false);
}

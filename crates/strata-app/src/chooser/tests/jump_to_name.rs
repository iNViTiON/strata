// SPDX-License-Identifier: MIT

use rune::{Key, Tx};

use super::*;
use crate::{jump_to_name::open, shell};

#[test]
fn escape_leaves_jump_mode_before_it_can_cancel_the_chooser() {
    run_chooser(
        "jump_to_name::escape_leaves_jump_mode_before_it_can_cancel_the_chooser",
        "type_to_search = false\ntyping_mode = \"jump_to_name\"\n",
        |dir| (open_req(dir, false, false), None),
        |mut h, chosen, _folder| {
            upd(&mut h, |a, tx: &mut Tx| {
                tx.focus(shell::view_focus(a).unwrap().to_owned(), true);
            });
            let selected = |h: &Offscreen| -> Vec<String> {
                h.app()
                    .browser()
                    .selected_entries()
                    .into_iter()
                    .map(|entry| entry.display_name)
                    .collect()
            };
            key(&mut h, Key::Text("t".into()));
            assert_eq!(selected(&h), ["todo.txt"]);
            assert!(open(h.app()));

            key(&mut h, Key::Escape);
            assert!(!open(h.app()) && chosen.borrow().is_none());
            assert_eq!(selected(&h), ["todo.txt"]);

            key(&mut h, Key::Escape);
            assert!(chosen.borrow().is_some());
        },
    );
}

#[test]
fn enter_opens_the_jumped_to_entry_of_a_chooser() {
    run_chooser(
        "jump_to_name::enter_opens_the_jumped_to_entry_of_a_chooser",
        "type_to_search = false\ntyping_mode = \"jump_to_name\"\n",
        |dir| (open_req(dir, false, false), None),
        |mut h, chosen, folder| {
            upd(&mut h, |a, tx: &mut Tx| {
                tx.focus(shell::view_focus(a).unwrap().to_owned(), true);
            });
            type_text(&mut h, "tod");
            assert!(open(h.app()));
            key(&mut h, Key::Enter);
            assert!(!open(h.app()));
            assert_eq!(
                finish_uris(&mut h, &chosen),
                [local_uri(&folder.path().join("todo.txt")).unwrap()]
            );
        },
    );
}

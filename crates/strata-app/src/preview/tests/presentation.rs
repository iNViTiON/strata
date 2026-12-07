// SPDX-License-Identifier: MIT

use strata_core::model::Location;
use strata_fs::services::PreviewDetail;

use super::*;
use crate::preview::presentation;

hosted_test!(loads_ask_for_the_detail_the_preview_is_presented_at, |h| {
    let p = Recorded::default();
    install(&mut h, &p);
    let dir = listed_with(&mut h, &[("note.txt", "text")]);
    disable_auto_preview(&mut h);
    select(&mut h, &Location::local(dir.path().join("note.txt")));
    focus_view(&mut h);
    space(&mut h);
    p.wait_for(&mut h, 0);
    assert_eq!(p.request(0).detail, PreviewDetail::Standard);
});

hosted_test!(presentation_listeners_run_in_order_on_every_change, |h| {
    let calls = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    for label in ["first", "second"] {
        let calls = calls.clone();
        h.app_mut()
            .preview
            .presentation
            .on_changed(move |_| calls.borrow_mut().push(label));
    }
    upd(&mut h, |a, _| {
        presentation::changed(a);
        presentation::changed(a);
    });
    assert_eq!(*calls.borrow(), ["first", "second", "first", "second"]);
});

// SPDX-License-Identifier: MIT

//! How the preview is presented, which decides the detail its loads ask for,
//! and who is told when that changes.

use std::rc::Rc;

use strata_fs::services::PreviewDetail;

use crate::App;

type Listener = Rc<dyn Fn(&mut App)>;

#[derive(Default)]
pub(super) struct Presentation {
    listeners: Vec<Listener>,
    detail: PreviewDetail,
}

impl Presentation {
    /// The detail loads ask for: standard until something presents the preview
    /// larger than the drawer.
    pub(super) fn detail(&self) -> PreviewDetail {
        self.detail
    }

    /// Runs `listener` every time a change in how the preview is presented has
    /// settled, in the order listeners were added.
    pub(super) fn on_changed(&mut self, listener: impl Fn(&mut App) + 'static) {
        self.listeners.push(Rc::new(listener));
    }
}

/// Presents the preview at `detail` and tells the listeners, unless it already is.
pub(super) fn set_detail(app: &mut App, detail: PreviewDetail) {
    if app.preview.presentation.detail == detail {
        return;
    }
    app.preview.presentation.detail = detail;
    changed(app);
}

/// Tells every listener the presentation has settled. Listeners may subscribe
/// further listeners; those hear the next change.
pub(super) fn changed(app: &mut App) {
    let listeners = app.preview.presentation.listeners.clone();
    for listener in listeners {
        listener(app);
    }
}

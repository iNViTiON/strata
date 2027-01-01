// SPDX-License-Identifier: MIT

use std::rc::Rc;

use rune::{Key, KeyEvent, Mods, PointerButton};

use super::super::*;
use super::source;
use crate::collection::element::{
    Activation, Ctx, Effect, Flow, Hit, Intent, KeyController, KeyInput, PointerInput,
    PointerPhase, Region, Settings,
};
use crate::collection::selection::Selection;
use crate::contract::{Direction, EntryId, ListSource, Point, Rect, UniformRows};

struct Host {
    src: ListSource,
    geo: UniformRows,
    sel: Selection,
    settings: Rc<Settings>,
    now: f64,
}

impl Host {
    fn new(settings: Option<KeySettings>) -> Self {
        let names: Vec<String> = (0..10).map(|i| format!("e{i}")).collect();
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut s = Settings::default();
        if let Some(k) = settings {
            s.insert(k);
        }
        Self {
            src: source(&refs),
            geo: UniformRows::new(10, 20.0, 400.0).viewport_height(200.0),
            sel: Selection::new(),
            settings: Rc::new(s),
            now: 0.0,
        }
    }
    fn with(&mut self, f: impl FnOnce(&mut Ctx<'_>) -> Flow) -> (Flow, Vec<Effect>) {
        let mut cx = Ctx::new(
            &self.src,
            &self.geo,
            Rect::default(),
            self.now,
            &mut self.sel,
        )
        .with_settings(self.settings.clone());
        (f(&mut cx), cx.effects().to_vec())
    }
    fn key(&mut self, k: &mut Keyboard, key: Key, mods: Mods) -> (Flow, Vec<Effect>) {
        let ev = KeyEvent { key, mods };
        let mut input = KeyInput::new(&ev);
        input.now = self.now;
        self.with(|cx| k.key(&input, cx))
    }
    fn cursor(&self) -> Option<usize> {
        self.sel.cursor_index(&self.src)
    }
}

#[test]
fn adapter_intents_settings_ticks_pointer_interruption_and_reset() {
    let plain = Mods::default();
    let ctrl = Mods {
        ctrl: true,
        cmd: true,
        ..plain
    };

    let mut h = Host::new(None);
    let mut k = Keyboard::default();
    assert!(
        matches!(h.key(&mut k, Key::Down, plain), (Flow::Handled, e) if matches!(e[..], [Effect::Reveal(0)]))
    );
    assert!(
        matches!(h.key(&mut k, Key::Up, plain), (Flow::Handled, e) if matches!(e[..], [Effect::Intent(Intent::Edge(Direction::Up))]))
    );
    h.sel.select_only(&h.src, 4);
    assert!(matches!(
        h.key(&mut k, Key::Command('a'), ctrl).1[..],
        [Effect::KeyboardMode(true)]
    ));
    assert!(matches!(
        h.key(&mut k, Key::Escape, plain).1[..],
        [Effect::KeyboardMode(true)]
    ));
    assert!(matches!(
        h.key(&mut k, Key::Enter, plain).1[..],
        [Effect::Intent(Intent::Activate { id, how: Activation::Key })] if id == EntryId::new(4)
    ));
    assert_eq!(h.key(&mut k, Key::Text("j".into()), plain).0, Flow::Pass);

    let mut arrows = Host::new(Some(KeySettings::default().letters(Letters::Arrows)));
    arrows.sel.select_only(&arrows.src, 2);
    assert!(
        arrows.key(&mut k, Key::Text("j".into()), plain).0 == Flow::Handled
            && arrows.cursor() == Some(3)
    );

    let mut empty = Host::new(Some(KeySettings::tenxer()));
    empty.src = ListSource::new(Vec::new());
    empty.geo = UniformRows::new(0, 20.0, 400.0);
    let (flow, eff) = empty.key(&mut k, Key::Text(" ".into()), plain);
    assert!(
        flow == Flow::Handled
            && matches!(&eff[..], [Effect::Intent(Intent::Other(v))] if v.downcast_ref::<NothingToSelect>() == Some(&NothingToSelect))
    );

    // Queued commands tick once, emit KeyboardMode only on cursor move, deduplicate on SelectAll.
    let mut h = Host::new(Some(KeySettings::tenxer()));
    let handle = KeyHandle::new();
    let mut k = Keyboard::new(handle.clone());
    let (flow, eff) = h.with(|cx| k.tick(cx));
    assert!(flow == Flow::Pass && eff.is_empty());
    handle.run(Command::Cursor(Target::Last));
    let (flow, eff) = h.with(|cx| k.tick(cx));
    assert!(
        flow == Flow::Handled
            && h.cursor() == Some(9)
            && matches!(eff[..], [Effect::Reveal(9), Effect::KeyboardMode(true)])
    );
    handle.run(Command::Cursor(Target::Last));
    assert!(matches!(h.with(|cx| k.tick(cx)).1[..], [Effect::Reveal(9)]));

    let mut fresh = Host::new(None);
    handle.run(Command::SelectAll);
    assert_eq!(
        fresh
            .with(|cx| k.tick(cx))
            .1
            .iter()
            .filter(|e| matches!(e, Effect::KeyboardMode(true)))
            .count(),
        1
    );

    // Primary pointer press ends range (move & secondary do not); reset clears range and type-ahead.
    let press = |phase, button| {
        PointerInput::new(
            phase,
            button,
            Point::default(),
            Hit {
                index: Some(0),
                region: Region::Content,
            },
        )
    };
    h.sel.select_only(&h.src, 1);
    h.key(&mut k, Key::Text("v".into()), plain);
    k.pointer_seen(&press(PointerPhase::Move, PointerButton::Primary));
    k.pointer_seen(&press(PointerPhase::Down, PointerButton::Secondary));
    assert_eq!(handle.range(), Some(RangeKind::Select));
    k.pointer_seen(&press(PointerPhase::Down, PointerButton::Primary));
    assert_eq!(handle.range(), None);
    h.key(
        &mut k,
        Key::Text("V".into()),
        Mods {
            shift: true,
            ..plain
        },
    );
    assert_eq!(handle.range(), Some(RangeKind::Unset));
    k.reset();
    assert_eq!(handle.range(), None);

    let mut ta = Host::new(Some(KeySettings::default().letters(Letters::TypeAhead)));
    ta.src = source(&["bat", "bee", "cat"]);
    ta.geo = UniformRows::new(3, 20.0, 400.0);
    ta.key(&mut k, Key::Text("b".into()), plain);
    ta.key(&mut k, Key::Text("e".into()), plain);
    assert_eq!(ta.cursor(), Some(1));
    k.reset();
    ta.key(&mut k, Key::Text("c".into()), plain);
    assert_eq!(ta.cursor(), Some(2));
}

#[test]
fn adapter_jump_selects_wakes_for_its_timeout_and_ends_on_a_tick() {
    let plain = Mods::default();
    let mut h = Host::new(Some(KeySettings::default().jump(Jump::Letters)));
    h.src = source(&["bat", "bee", "cat"]);
    h.geo = UniformRows::new(3, 20.0, 400.0);
    let handle = KeyHandle::new();
    let mut k = Keyboard::new(handle.clone());
    assert!(!k.needs_tick());

    let (flow, eff) = h.key(&mut k, Key::Text("c".into()), plain);
    assert!(flow == Flow::Handled && h.cursor() == Some(2) && k.needs_tick());
    assert!(
        eff.iter().any(
            |e| matches!(e, Effect::WakeAfter(after) if (0.9..1.1).contains(&after.as_secs_f64()))
        ) && eff.iter().any(|e| matches!(e, Effect::Reveal(2)))
    );
    assert_eq!(handle.jump().map(|jump| jump.prefix), Some("c".to_owned()));

    h.now = 0.5;
    assert_eq!(h.with(|cx| k.tick(cx)).0, Flow::Pass);
    assert!(handle.jump().is_some());
    h.now = 2.0;
    assert_eq!(h.with(|cx| k.tick(cx)).0, Flow::Handled);
    assert!(handle.jump().is_none() && !k.needs_tick() && h.cursor() == Some(2));

    h.key(&mut k, Key::Text("b".into()), plain);
    k.reset();
    assert!(handle.jump().is_none());
}

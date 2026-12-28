use std::cell::RefCell;
use std::rc::Rc;

use super::*;

#[test]
fn reports_first_frame_and_teardown_once_each() {
    let mut notifier = Notifier::new();
    assert!(!notifier.has_drawn_first_frame());
    assert!(!notifier.has_torn_down());

    assert_eq!(
        notifier.on_phase(RenderPhase::Setup),
        RenderActions::default()
    );
    assert_eq!(
        notifier.on_phase(RenderPhase::BeforeRendering),
        RenderActions::default()
    );
    assert_eq!(
        notifier.on_phase(RenderPhase::AfterRendering),
        RenderActions {
            first_frame: true,
            teardown: false,
        }
    );
    assert!(notifier.has_drawn_first_frame());
    assert_eq!(
        notifier.on_phase(RenderPhase::AfterRendering),
        RenderActions::default()
    );
    assert_eq!(
        notifier.on_phase(RenderPhase::Teardown),
        RenderActions {
            first_frame: false,
            teardown: true,
        }
    );
    assert!(notifier.has_torn_down());
    assert_eq!(
        notifier.on_phase(RenderPhase::Teardown),
        RenderActions::default()
    );
}

#[test]
fn dispatches_hooks_forward_and_tears_down_in_reverse() {
    let events = Rc::new(RefCell::new(Vec::new()));
    let mut notifier = Notifier::new();
    for name in ["artwork", "video"] {
        let events = Rc::clone(&events);
        notifier.register(move |phase| events.borrow_mut().push((name, phase)));
    }

    notifier.on_phase(RenderPhase::Setup);
    notifier.on_phase(RenderPhase::BeforeRendering);
    notifier.on_phase(RenderPhase::AfterRendering);
    notifier.on_phase(RenderPhase::Teardown);
    // Repeated teardown does not call hooks a second time.
    notifier.on_phase(RenderPhase::Teardown);

    assert_eq!(
        *events.borrow(),
        [
            ("artwork", RenderPhase::Setup),
            ("video", RenderPhase::Setup),
            ("artwork", RenderPhase::BeforeRendering),
            ("video", RenderPhase::BeforeRendering),
            ("artwork", RenderPhase::AfterRendering),
            ("video", RenderPhase::AfterRendering),
            ("video", RenderPhase::Teardown),
            ("artwork", RenderPhase::Teardown),
        ]
    );
}

#[test]
fn fallback_first_frame_fires_once_and_prevents_duplicate_after_rendering() {
    let mut notifier = Notifier::new();
    assert!(notifier.fallback_first_frame());
    assert!(!notifier.fallback_first_frame());
    assert!(notifier.has_drawn_first_frame());
    assert_eq!(
        notifier.on_phase(RenderPhase::AfterRendering),
        RenderActions::default()
    );
}

//! Issue #108, follow-up to #99: a plain mouse hover (no button held)
//! over a ribbon button paints a real highlight, the mouse counterpart
//! to `tests/ribbon_focus.rs`'s keyboard-focus highlight. Unblocked by
//! quadraui#3287, which added `Toolbar::hovered_index` — a plain,
//! host-settable `Option<usize>` field the same shape as the
//! already-supported `Toolbar::focused_index` — so `CalcApp::render`
//! (one that drives the ribbon itself rather than through
//! `quadraui::Interactive`/`AppLogic::frame_tree`, per
//! `crate::ribbon::toolbar`'s own doc) can resolve `self.ribbon_hover`'s
//! tracked `WidgetId` (issue #97) to a slot index and set it, without
//! going through the full widget-contract interaction state
//! (`tests/ribbon_hover.rs`'s own doc covers why that path doesn't
//! apply here).
//!
//! `TuiDriver`-only, same reasoning as `tests/ribbon_focus.rs`: the
//! highlight changes only background colour — `quadraui::testing::
//! FrameInventory`'s `TextRun` carries no colour at all — so there is
//! no text difference a `screen_has`-based `ConformanceDriver` scenario
//! could ever see. Read here through `TuiDriver::style_at` instead.

use quadraui::tui::testing::TuiDriver;
use quadraui::{ButtonMask, Point, UiEvent};

use quadracalc_core::CalcApp;

/// Same 110×24 fixture `tests/ribbon.rs`/`tests/ribbon_hover.rs`/
/// `tests/ribbon_focus.rs` already use.
fn driver() -> TuiDriver<CalcApp> {
    TuiDriver::new(CalcApp::new(), 110, 24)
}

fn hover_at(x: f32, y: f32) -> UiEvent {
    UiEvent::MouseMoved {
        position: Point::new(x, y),
        buttons: ButtonMask::default(),
    }
}

/// "Cut" (`edit.cut`, Home's own Clipboard group) — the same button
/// `tests/ribbon_hover.rs` already hovers, for the same reason: always
/// enabled, so there is no ambiguity with a disabled button's own
/// (unrelated) paint path.
#[test]
fn hovering_a_ribbon_button_paints_a_real_highlight() {
    let mut driver = driver();
    let (x, y) = driver
        .find("Cut")
        .expect("Home's Clipboard group should show Cut");
    let (cx, cy) = (x as u16, y as u16);
    let resting = driver
        .style_at(cx, cy)
        .expect("Cut's own cell should be painted");

    driver.dispatch(hover_at(x, y));

    let hovered = driver
        .style_at(cx, cy)
        .expect("Cut's own cell should still be painted once hovered");
    assert_ne!(
        hovered.bg, resting.bg,
        "the hovered button should paint a different background than \
         its own resting state: resting {resting:?}, hovered {hovered:?}"
    );
}

/// Moving the mouse off the button (down onto the grid) restores its
/// resting background — the highlight tracks the live hover, not a
/// one-shot paint, mirroring `tests/ribbon_focus.rs`'s own keyboard
/// counterpart.
#[test]
fn moving_the_mouse_off_a_button_restores_its_resting_style() {
    let mut driver = driver();
    let (x, y) = driver
        .find("Cut")
        .expect("Home's Clipboard group should show Cut");
    let (cx, cy) = (x as u16, y as u16);
    let resting = driver
        .style_at(cx, cy)
        .expect("Cut's own cell should be painted");

    driver.dispatch(hover_at(x, y));
    let hovered = driver.style_at(cx, cy).unwrap();
    assert_ne!(hovered.bg, resting.bg, "Cut should be highlighted here");

    driver.dispatch(hover_at(0.0, 20.0)); // off the ribbon, onto the grid
    let after = driver
        .style_at(cx, cy)
        .expect("Cut's own cell should still be painted");
    assert_eq!(
        after.bg, resting.bg,
        "Cut should paint its resting background again once the mouse \
         moves off it"
    );
}

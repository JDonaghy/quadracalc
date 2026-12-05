//! Issue #97: a plain (no mouse button held) `MouseMoved` over the
//! ribbon's own `Toolbar` must reach `CalcApp::handle` and update
//! `ribbon_hover`'s tracker — the "pointer entered this rect, no button
//! down" path `app.rs` otherwise has none of (every other `MouseMoved`
//! arm there is drag- or modal-gated).
//!
//! Driven through `TuiDriver::parts_mut` (`app.handle(event, backend)`
//! directly) rather than `TuiDriver::dispatch`: `dispatch` runs the full
//! production pipeline, whose own ambient pointer tracking
//! (`quadraui::runtime::preprocess_event`'s step 1) already forces a
//! `Reaction::Redraw` on every hover change on its own, which would mask
//! whether `CalcApp::handle`'s own routing — the thing this issue adds —
//! actually claimed the event. Calling `handle` directly isolates that.
//! Not a `ConformanceDriver` test: nothing paints differently on hover
//! yet. quadraui's own ambient hover highlight for a `Toolbar` resolves
//! a painted sub-part back to a button id through the *undegraded*
//! `Toolbar::buttons` list, which no longer matches once the bar's own
//! `GroupDegradeTier` flattens groups to fit — true of every ribbon tab
//! here wide enough to need it — so there is no `screen_has`-visible
//! effect yet for a generic driver to assert on (tracked upstream in
//! quadraui; this crate can't paint around a widget-contract primitive
//! per this repo's own `CLAUDE.md`). This test covers the `Reaction`
//! `handle` itself returns from the routing this issue adds.

use quadraui::tui::testing::TuiDriver;
use quadraui::{AppLogic, ButtonMask, Point, Reaction, UiEvent};

use quadracalc_core::CalcApp;

fn driver() -> TuiDriver<CalcApp> {
    TuiDriver::new(CalcApp::new(), 110, 24)
}

fn hover_at(x: f32, y: f32) -> UiEvent {
    UiEvent::MouseMoved {
        position: Point::new(x, y),
        buttons: ButtonMask::default(),
    }
}

/// A plain hover move onto a real ribbon button claims the event (so the
/// caller knows to redraw) the first time it lands there, and does
/// nothing the second time at the same spot — `ToolbarHoverTracker`'s own
/// dedup, reused rather than hand-rolled.
#[test]
fn hovering_a_ribbon_button_redraws_once_then_settles() {
    let mut driver = driver();
    let (x, y) = driver
        .find("Cut")
        .expect("Home's Clipboard group should show Cut");

    let (backend, app) = driver.parts_mut();
    assert_eq!(
        app.handle(hover_at(x, y), backend),
        Reaction::Redraw,
        "the first hover over a button should claim the event"
    );
    assert_eq!(
        app.handle(hover_at(x, y), backend),
        Reaction::Continue,
        "hovering the same button again is not a change"
    );
}

/// Moving off the toolbar after hovering a button clears the tracker —
/// another claimed, redraw-worthy change — and settles the same way.
#[test]
fn leaving_the_toolbar_clears_the_hover() {
    let mut driver = driver();
    let (x, y) = driver
        .find("Cut")
        .expect("Home's Clipboard group should show Cut");

    let (backend, app) = driver.parts_mut();
    app.handle(hover_at(x, y), backend);
    assert_eq!(
        app.handle(hover_at(0.0, 20.0), backend),
        Reaction::Redraw,
        "leaving the toolbar for the grid below should clear the hover"
    );
    assert_eq!(
        app.handle(hover_at(0.0, 20.0), backend),
        Reaction::Continue,
        "already-cleared hover is not a further change"
    );
}

/// A drag in progress (left button held) is a different gesture
/// entirely — the grid's/formula bar's own `MouseMoved` arms claim it
/// first — so this hover routing must not also fire and clear/overwrite
/// whatever that drag is doing.
#[test]
fn a_left_button_drag_is_not_treated_as_hover() {
    let mut driver = driver();
    let (x, y) = driver
        .find("Cut")
        .expect("Home's Clipboard group should show Cut");

    let (backend, app) = driver.parts_mut();
    let dragging = UiEvent::MouseMoved {
        position: Point::new(x, y),
        buttons: ButtonMask {
            left: true,
            ..ButtonMask::default()
        },
    };
    assert_eq!(
        app.handle(dragging, backend),
        Reaction::Continue,
        "a left-button drag over the ribbon is not this issue's hover path"
    );
}

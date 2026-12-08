//! Issue #99: the ribbon's own keyboard cursor
//! (`CalcApp::ribbon_focus`, issue #98) paints a real, visible
//! highlight once it lands on a button — `Toolbar::focused_index`
//! reaching the TUI cell rasteriser's own "Action, focused" row
//! (`theme.accent_bg`, per `quadraui`'s `primitives::toolbar::cell_paint`
//! module doc table), read here through `TuiDriver::style_at` since
//! `quadraui::testing::FrameInventory` carries no colour at all
//! (`TextRun` is `{text, bounds}` — see `quadraui::testing::TextRun`'s
//! own doc) and a highlight that changes only background colour paints
//! no text difference a `screen_has`-based `ConformanceDriver` scenario
//! could ever see. A `TuiDriver`-only test for that reason, not a
//! generic one.
//!
//! Mouse *hover* is the sibling case issue #99 also asks for, and it
//! has no equivalent here: `tests/ribbon_hover.rs`'s own doc already
//! notes `CalcApp::handle`'s hover routing only ever claims the event
//! for a `Reaction::Redraw` (`self.ribbon_hover: ToolbarHoverTracker`) —
//! `app.rs`'s own `render` pushes the ribbon's `Toolbar` as a plain
//! `Surface::Widget` with no `hovered_id` wired in at all, and
//! `quadraui::Toolbar` has no host-driven `hovered_index` field a
//! `CalcApp`-shaped app (one that drives the ribbon itself rather than
//! through `quadraui::Interactive`/`AppLogic::frame_tree`, per
//! `crate::ribbon::toolbar`'s own doc) could set the way it already
//! sets `focused_index`. So, unlike keyboard focus, a mouse hover over a
//! ribbon button paints no highlight at all today — a real gap, tracked
//! upstream rather than worked around here.

use quadraui::NamedKey;
use quadraui::tui::testing::TuiDriver;

use quadracalc_core::CalcApp;

/// Same 110×24 fixture `tests/ribbon.rs`/`tests/ribbon_hover.rs` already
/// use: wide enough that `CalcApp::default_ribbon_visible` starts the
/// ribbon expanded with no explicit toggle.
fn driver() -> TuiDriver<CalcApp> {
    TuiDriver::new(CalcApp::new(), 110, 24)
}

/// "Paste" (`edit.paste`, Home's own Clipboard group) rather than a
/// loop over every button: `edit.paste` is always shown enabled
/// (`palette.rs`'s own doc: `app.rs`'s dispatch special-cases it to
/// `clipboard::paste_from_system` rather than classifying it like a
/// bare `execute`), so it's deterministically
/// [`crate::ribbon::focus_stops`]'s first entry for the Home tab —
/// F6 then one Down always lands the keyboard cursor there, with no
/// need to scan for it.
#[test]
fn keyboard_focus_paints_a_real_highlight_on_the_ribbon_button() {
    let mut driver = driver();
    let (x, y) = driver
        .find("Paste")
        .expect("Home's Clipboard group should show Paste");
    let (cx, cy) = (x as u16, y as u16);
    let resting = driver
        .style_at(cx, cy)
        .expect("Paste's own cell should be painted");

    driver.press_named(NamedKey::F(6)); // ribbon_focus = Tab(Home)
    driver.press_named(NamedKey::Down); // into the toolbar body, onto Paste

    let focused = driver
        .style_at(cx, cy)
        .expect("Paste's own cell should still be painted once focused");
    assert_ne!(
        focused.bg, resting.bg,
        "the keyboard-focused button should paint a different \
         background than its own resting state: resting {resting:?}, \
         focused {focused:?}"
    );
}

/// Moving the keyboard cursor off a button (Right, onto the next one)
/// restores its resting background — the highlight tracks the cursor,
/// not a one-shot paint.
#[test]
fn moving_the_keyboard_cursor_off_a_button_restores_its_resting_style() {
    let mut driver = driver();
    let (x, y) = driver
        .find("Paste")
        .expect("Home's Clipboard group should show Paste");
    let (cx, cy) = (x as u16, y as u16);
    let resting = driver
        .style_at(cx, cy)
        .expect("Paste's own cell should be painted");

    driver.press_named(NamedKey::F(6));
    driver.press_named(NamedKey::Down); // onto Paste
    let focused = driver.style_at(cx, cy).unwrap();
    assert_ne!(focused.bg, resting.bg, "Paste should be highlighted here");

    driver.press_named(NamedKey::Right); // onto the next focus stop
    let after = driver
        .style_at(cx, cy)
        .expect("Paste's own cell should still be painted");
    assert_eq!(
        after.bg, resting.bg,
        "Paste should paint its resting background again once the \
         keyboard cursor moves off it"
    );
}

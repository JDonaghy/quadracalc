//! Issue #96: Ctrl+F1 — Excel's own convention — collapses and expands
//! the ribbon, giving its rows back to (and taking them back from) the
//! grid. Black-box through quadraui's `TuiDriver` rather than the
//! generic `ConformanceDriver` used elsewhere in `tests/conformance/`:
//! `ConformanceDriver` exposes `ctrl_char` (a letter) and `press_named`
//! (no modifier) but no helper for a modifier held with a function key,
//! so this chord can't be dispatched through that trait today. The row
//! budget itself is also TUI-specific — a pixel backend has no "rows" to
//! reclaim, and `CalcApp::default_ribbon_visible` always expands there
//! (see that method's own doc) — so a `TuiDriver`-only test is the right
//! bar here, same as `sidebar.rs`'s own Ctrl+F3 test.

use quadraui::tui::testing::TuiDriver;
use quadraui::{Key, Modifiers, NamedKey, UiEvent};

use quadracalc_core::CalcApp;

/// Wide/tall enough that `CalcApp::default_ribbon_visible` starts the
/// ribbon expanded with no explicit toggle, and wide enough that
/// "Developer" — the catalog's 11th ribbon tab — clears the tab strip's
/// own `ToolbarOverflow::Clip` layout (the ten tabs ahead of it already
/// run past column 80, same as `tui_ribbon_tab_strip_switches_the_active_tab`
/// in `tests/conformance_tui.rs`).
fn driver() -> TuiDriver<CalcApp> {
    TuiDriver::new(CalcApp::new(), 110, 24)
}

fn ctrl_f1() -> UiEvent {
    UiEvent::KeyPressed {
        key: Key::Named(NamedKey::F(1)),
        modifiers: Modifiers {
            ctrl: true,
            ..Default::default()
        },
        repeat: false,
    }
}

/// "Developer" only ever appears in the ribbon's own tab strip —
/// `crate::menu::TABS` leaves every contextual tab (Developer included)
/// out of the always-visible menu bar, so it's unambiguous evidence the
/// ribbon itself is painting (see `ribbon_tab_strip_switches_the_active_tab`'s
/// own doc in `tests/conformance/mod.rs` for the same reasoning).
#[test]
fn ctrl_f1_collapses_and_expands_the_ribbon() {
    let mut driver = driver();
    assert!(
        driver.screen_contains("Developer"),
        "the ribbon should show expanded by default: {}",
        driver.screen()
    );

    driver.dispatch(ctrl_f1());
    assert!(
        !driver.screen_contains("Developer"),
        "Ctrl+F1 should collapse the ribbon: {}",
        driver.screen()
    );

    driver.dispatch(ctrl_f1());
    assert!(
        driver.screen_contains("Developer"),
        "Ctrl+F1 again should re-expand the ribbon: {}",
        driver.screen()
    );
}

/// Collapsing the ribbon gives its own two rows back to the grid rather
/// than leaving them blank — `CalcApp::bands`'s own row budget (issue
/// #96). The grid still starts at row 1 either way (the ribbon docks
/// above it, not inside its row range), but a row far enough down the
/// sheet to have scrolled below the viewport while the ribbon still ate
/// two of its rows comes back into view once it collapses.
#[test]
fn collapsing_the_ribbon_gives_its_rows_back_to_the_grid() {
    let mut driver = driver();
    assert!(
        !driver.screen_contains(" 18 "),
        "row 18 shouldn't fit on screen while the ribbon's own two rows \
         are still part of the budget: {}",
        driver.screen()
    );

    driver.dispatch(ctrl_f1());
    assert!(
        driver.screen_contains(" 18 "),
        "collapsing the ribbon should let the grid reclaim its two rows, \
         bringing row 18 into view: {}",
        driver.screen()
    );
}

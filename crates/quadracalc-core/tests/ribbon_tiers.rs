//! Issue #171: the ribbon's degrade ladder on a terminal. `TuiDriver`
//! only: the tiers are a character-grid policy (rows and columns), and a
//! pixel backend is always Full (see `CalcApp::ribbon_tier`).
//!
//! The ladder: Full (tab strip + three toolbar rows of boxed, captioned
//! groups) from 24 rows, Compact (tab strip + one toolbar row, no
//! captions) from 20 rows, Hidden (menu bar only) below 80 columns or 20
//! rows. At every rung the `:` palette still reaches every command.

use quadraui::testing::ConformanceDriver;
use quadraui::tui::testing::TuiDriver;

use quadracalc_core::CalcApp;

fn at(cols: u16, rows: u16) -> TuiDriver<CalcApp> {
    TuiDriver::new(CalcApp::new(), cols, rows)
}

/// The screen row (0-based) the formula bar (`fx`) is painted on.
fn formula_row(d: &TuiDriver<CalcApp>) -> usize {
    d.screen()
        .lines()
        .position(|l| l.contains(" fx "))
        .expect("the formula bar should be on screen")
}

#[test]
fn full_tier_boxes_groups_with_captions_and_three_toolbar_rows() {
    let d = at(110, 24);
    assert!(d.screen_contains("Paste"), "{}", d.screen());
    assert!(
        d.screen_contains("Clipboard"),
        "captions in Full: {}",
        d.screen()
    );
    assert!(d.screen_contains("»"), "{}", d.screen());
    // menu bar, tab strip, three toolbar rows, then the formula bar.
    assert_eq!(formula_row(&d), 5, "{}", d.screen());
}

#[test]
fn compact_tier_is_one_toolbar_row_with_no_captions() {
    for rows in [20, 22, 23] {
        let d = at(110, rows);
        assert!(d.screen_contains("Paste"), "{rows} rows: {}", d.screen());
        assert!(
            !d.screen_contains("Clipboard"),
            "no captions in Compact ({rows} rows): {}",
            d.screen()
        );
        assert!(d.screen_contains("»"), "{rows} rows: {}", d.screen());
        // menu bar, tab strip, one toolbar row, then the formula bar.
        assert_eq!(formula_row(&d), 3, "{rows} rows: {}", d.screen());
    }
}

#[test]
fn below_the_floor_the_ribbon_is_hidden_and_the_menu_bar_remains() {
    for (cols, rows) in [(70, 24), (79, 30), (100, 19)] {
        let d = at(cols, rows);
        assert!(
            !d.screen_contains("Paste") && !d.screen_contains("Format Painter"),
            "{cols}x{rows}: {}",
            d.screen()
        );
        assert!(d.screen_contains("Home"), "menu bar at {cols}x{rows}");
        // menu bar, then straight to the formula bar.
        assert_eq!(formula_row(&d), 1, "{cols}x{rows}: {}", d.screen());
    }
}

#[test]
fn the_palette_reaches_every_command_at_every_tier() {
    for (cols, rows) in [(110, 24), (110, 20), (70, 24)] {
        let mut d = at(cols, rows);
        d.type_text(":");
        d.type_text("Strikethrough");
        assert!(
            d.screen_contains("Strikethrough"),
            "palette at {cols}x{rows}: {}",
            d.screen()
        );
    }
}

/// #176: with the ribbon showing, the in-window menu bar is File/Edit/View
/// and the tab strip carries Home/Insert/Formulas/Data, so each name is on
/// screen once. With the ribbon hidden the full menu bar is back.
/// TUI-only: it counts words on the character grid (the native bar paints
/// outside the window, and pixel drivers may wrap the labels differently).
#[test]
fn menu_bar_and_tab_strip_do_not_repeat_each_other() {
    let mut shown = TuiDriver::new(CalcApp::new(), 110, 24);
    for tab in ["Insert", "Formulas", "Data"] {
        assert_eq!(
            shown.inventory().count(tab),
            1,
            "{tab} should appear once (ribbon tab) with the ribbon showing"
        );
    }
    assert!(shown.screen_has("File") && shown.screen_has("View"));

    let mut hidden = TuiDriver::new(CalcApp::new(), 70, 24);
    for tab in ["Insert", "Formulas", "Data", "File", "View"] {
        assert_eq!(
            hidden.inventory().count(tab),
            1,
            "{tab} should appear once (menu bar) with the ribbon hidden"
        );
    }
}

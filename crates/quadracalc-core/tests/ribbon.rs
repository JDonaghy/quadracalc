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
/// ribbon expanded with no explicit toggle, and wide enough that Home's
/// own "Format Painter" button (the marker these tests look for) clears
/// the active tab's `Toolbar`'s own `ToolbarOverflow::Clip` layout.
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

/// "Format Painter" (Home's own Clipboard group, the default active
/// tab) only ever appears in the ribbon's own `Toolbar` — nowhere else
/// on screen while no dropdown is open — so it's unambiguous evidence
/// the ribbon itself is painting.
#[test]
fn ctrl_f1_collapses_and_expands_the_ribbon() {
    let mut driver = driver();
    assert!(
        driver.screen_contains("Format Painter"),
        "the ribbon should show expanded by default: {}",
        driver.screen()
    );

    driver.dispatch(ctrl_f1());
    assert!(
        !driver.screen_contains("Format Painter"),
        "Ctrl+F1 should collapse the ribbon: {}",
        driver.screen()
    );

    driver.dispatch(ctrl_f1());
    assert!(
        driver.screen_contains("Format Painter"),
        "Ctrl+F1 again should re-expand the ribbon: {}",
        driver.screen()
    );
}

/// Collapsing the ribbon gives its own rows back to the grid rather
/// than leaving them blank — `CalcApp::bands`'s own row budget (issue
/// #96). The grid still starts at row 1 either way (the ribbon docks
/// above it, not inside its row range), but a row far enough down the
/// sheet to have scrolled below the viewport while the ribbon still ate
/// its own rows comes back into view once it collapses.
#[test]
fn collapsing_the_ribbon_gives_its_rows_back_to_the_grid() {
    let mut driver = driver();
    assert!(
        !driver.screen_contains(" 18 "),
        "row 18 shouldn't fit on screen while the ribbon's own rows \
         are still part of the budget: {}",
        driver.screen()
    );

    driver.dispatch(ctrl_f1());
    assert!(
        driver.screen_contains(" 18 "),
        "collapsing the ribbon should let the grid reclaim its rows, \
         bringing row 18 into view: {}",
        driver.screen()
    );
}

/// A ribbon button stacks icon over label on two rows (issues #111/
/// #122) — `crate::ribbon::action_button` sizes every `Action`
/// [`ButtonSize::Large`], and quadraui 0.21.0's TUI rasteriser
/// (`cell_paint::draw_group_horizontal`) stacks a `Large`
/// [`ToolbarButton::Group`] child's icon above its label once the
/// group's own row has a second row to grow into —
/// `CalcApp::RIBBON_TOOLBAR_ROWS` (app.rs) reserves exactly that.
///
/// `TuiDriver`-only: quadraui's own GTK/macOS/Windows pixel painter
/// (`button::native_surface_paint::paint`, the function a `Group`
/// child with a `spec` delegates to) never reads `ButtonSpec::size` at
/// all today — every button there, `Large` or not, paints the
/// identical single-row `[icon label]` layout regardless (see
/// `crate::ribbon::toolbar`'s own doc for the full account) — so there
/// is no stacked layout on a pixel backend for a `GtkDriver`/`MacDriver`/
/// `WinDriver` scenario to ever find.
///
/// "Paste" (Home's own Clipboard group) rather than scanning every
/// button: it's always enabled, so there's no risk of a disabled
/// button's own (unrelated) paint path. [`driver`]'s own 110-column
/// fixture is too narrow for Home's `Toolbar` to clear quadraui's own
/// Full-tier width threshold (`cell_layout::choose_group_tier`'s own
/// doc), so this test builds its own much wider one — `choose_group_tier`
/// measures the whole tab's `Toolbar` at once, not group by group, same
/// as `tui_ribbon_group_paints_a_boxed_caption` in
/// `tests/conformance_tui.rs` needs.
#[test]
fn a_ribbon_button_stacks_its_icon_row_above_its_label_row() {
    let driver = TuiDriver::new(CalcApp::new(), 2500, 24);
    let label_bounds = driver
        .find_bounds("Paste")
        .expect("Home's Clipboard group should show Paste");
    let label_row = label_bounds.y.round() as u16;
    let x = label_bounds.x.round() as u16;
    assert!(
        label_row > 0,
        "Paste's own label row shouldn't be the very first screen row"
    );
    let icon_row = label_row - 1;

    assert!(
        !driver
            .screen()
            .lines()
            .nth(icon_row as usize)
            .unwrap_or_default()
            .contains("Paste"),
        "the row above Paste's own label shouldn't repeat its text"
    );

    // `draw_group_horizontal`'s own per-child fill paints the *same*
    // `cell_bg` across every one of a `Large` child's stacked content
    // rows (`for y in content_rows { ... put_char(.., cell_bg) }`,
    // before the icon/label text itself) — so Paste's own slot painting
    // an identical background on the row directly above its label is
    // exactly the signal its slot spans two rows, not one, regardless
    // of whether `nerd_font_glyphs` leaves the icon row's own glyph
    // blank. A plain button one row tall (every `Action` before
    // issue #111/#122) would instead show the group's own flat
    // `group_bg` wash there, one tone darker than this.
    let label_style = driver
        .style_at(x, label_row)
        .expect("Paste's own label cell should be painted");
    let icon_row_style = driver
        .style_at(x, icon_row)
        .expect("the row above Paste should still be inside the toolbar");
    assert_eq!(
        icon_row_style.bg, label_style.bg,
        "Paste's own stacked slot should paint the same background on \
         both its icon and label rows"
    );

    // The caption row, one further up, is the group's own flat
    // background (`bar_bg`) rather than any child's stacked fill — the
    // row this test just asserted against isn't simply "every row up
    // to the caption looks the same".
    let caption_row = icon_row - 1;
    let caption_style = driver
        .style_at(x, caption_row)
        .expect("the caption row should still be inside the ribbon band");
    assert_ne!(
        caption_style.bg, label_style.bg,
        "the caption row shouldn't share Paste's own stacked-slot fill"
    );
}

/// Issue #125: at a realistic terminal width Home's whole `Toolbar` was
/// too wide for quadraui's `Full`/`IconOnly` tier, which measures the bar
/// at once (`choose_group_tier`), so every group flattened: no caption,
/// no border. The bar now asks for `ToolbarOverflow::Menu` and sheds its
/// lowest-priority groups behind a `»` instead, so what is left keeps
/// the `Full` tier: Clipboard is boxed with its caption under the
/// buttons, and the toolbar's three rows are all used (stacked button,
/// caption), leaving no blank row before the formula bar.
#[test]
fn a_realistic_width_ribbon_keeps_group_captions_and_an_overflow_control() {
    let driver = driver();
    let screen = driver.screen();
    assert!(
        driver.find_bounds("Clipboard").is_some(),
        "Clipboard's caption should paint, not flatten away: {screen}"
    );
    assert!(
        screen.contains('»'),
        "groups that don't fit should sit behind a »: {screen}"
    );
    let caption_row = driver.find_bounds("Clipboard").unwrap().y.round() as usize;
    assert!(
        screen
            .lines()
            .nth(caption_row + 1)
            .unwrap_or_default()
            .contains("fx"),
        "the formula bar should follow the caption row directly: {screen}"
    );
}

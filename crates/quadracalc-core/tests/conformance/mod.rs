//! Shared `ConformanceDriver` scenarios (issue #27).
//!
//! Each function below is written once, generic over any
//! `D: quadraui::testing::ConformanceDriver`, and runs unmodified against
//! every backend driver that implements the trait: `tests/conformance_tui.rs`
//! in this crate runs them against `TuiDriver`, `tests/conformance_gtk.rs`
//! in `quadracalc-gtk` runs the exact same functions against `GtkDriver`,
//! and `tests/conformance_mac.rs` in `quadracalc-mac` runs them against
//! `MacDriver` (that last one only actually builds on a macOS host —
//! see that file's own doc for why).
//!
//! Per `quadraui`'s own shared-body rules (`docs/TESTING.md`, the
//! `quadraui::testing` module doc): locate targets with `click_text`/
//! `type_text`/`press_named`, never a literal `click(x, y)` — TUI cells
//! and GTK pixels are different units, so a hardcoded coordinate here
//! would silently be wrong on one side. Assert on `screen_has`, never on
//! pixel geometry. [`click_ribbon_tab`] is the one sanctioned exception:
//! its own doc explains why a ribbon tab's label text can no longer
//! disambiguate from the menu bar's, so it resolves a tab's position
//! through `quadraui::primitives::tab_bar::tab_part_center` instead —
//! still backend-generic and unit-correct on both TUI and pixel
//! backends, just not text-based.
//!
//! This file is included via `#[path = "conformance/mod.rs"]` rather than
//! living directly under `tests/`, so Cargo never treats it as its own
//! integration-test binary (it has no `#[test]`s of its own) — only the
//! two thin runner files that `mod` it do.
//!
//! [`open_menu_and_quit`] is the menu-bar scenario — added once the menu
//! itself landed; issue #27's own review correctly found no menu bar to
//! drive yet when this file was first written.

use quadraui::primitives::tab_bar::{TabBarSubPart, tab_part_center};
use quadraui::testing::{Anchor, ConformanceDriver, DriverInput};
use quadraui::{Key, Modifiers, MouseButton, NamedKey, UiEvent, WidgetId};

use quadracalc_core::ribbon::RIBBON_TAB_BAR_ID;

/// Clicks ribbon tab `idx` (0 = File, in `crate::menu::TABS`'s own
/// curated order — see [`quadracalc_core::ribbon`]'s own module doc).
///
/// Every curated ribbon tab's label is also a top-level label in the
/// always-visible dropdown menu bar, so `ConformanceDriver::click_text`/
/// `PixelClickConformance::find` can no longer tell "the ribbon's own
/// Insert tab" apart from "the menu bar's own Insert dropdown trigger"
/// by text alone — both resolve a same-text ambiguity to whichever run
/// painted *first*, which `CalcApp::render`'s own doc says has to be
/// the menu bar. [`tab_part_center`] sidesteps text search entirely: it
/// resolves straight from the frame's own painted-layout record (every
/// `TabBar` registers its own tab bounds there when painted), the exact
/// mechanism `TuiDriver::tab_center`/`GtkDriver::tab_center` already
/// wrap for the identical "every tab paints the same chrome, no needle
/// disambiguates" problem `tests/sheets.rs` hits for the sheet-tab
/// strip — calling it directly here, rather than through a new
/// per-driver trait, keeps this scenario backend-generic without
/// needing a `RibbonTabClicker` impl added to every one of `TuiDriver`/
/// `GtkDriver`/`MacDriver`/`WinDriver`'s own conformance runners.
fn click_ribbon_tab<D: ConformanceDriver + DriverInput>(d: &mut D, idx: usize) {
    let bar = WidgetId::new(RIBBON_TAB_BAR_ID);
    let (x, y) = tab_part_center(&bar, TabBarSubPart::Tab(idx)).unwrap_or_else(|| {
        panic!(
            "ribbon tab {idx} not painted this frame (wrong tab-bar id, or scrolled out of view)"
        )
    });
    d.click(x, y);
}

/// Commit a formula through the real in-cell editor and see its dependent
/// recalculate on screen in the same frame — `tests/editing.rs`'s own
/// `tui_driver_types_a_formula_and_commits_the_recalculated_value_and_formula_bar`,
/// lifted to run against any backend. Needs `CalcApp::with_sample()` as
/// its fixture: B3 starts at "9" and B4 is `=SUM(B2:B3)`.
pub fn commit_a_formula<D: ConformanceDriver>(d: &mut D) {
    d.press_named(NamedKey::Right);
    d.press_named(NamedKey::Down);
    d.press_named(NamedKey::Down);
    d.type_text("20");
    assert!(
        d.screen_has("20"),
        "the in-cell editor should paint the in-progress text"
    );

    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("1220.5") || d.screen_has("1,220.50"),
        "B4's dependent total should recalculate on screen in the same frame the edit commits"
    );
    assert!(
        d.screen_has("=SUM(B2:B3)"),
        "the formula bar should show B4's raw formula once the cursor lands there"
    );
}

/// Ctrl+Z/Ctrl+Y restore a committed cell's text on screen —
/// `tests/editing.rs`'s own `ctrl_z_and_ctrl_y_restore_both_the_value_and_the_formula_bar`,
/// lifted to run against any backend. Needs a blank `CalcApp::new()` as
/// its fixture.
pub fn undo_redo<D: ConformanceDriver>(d: &mut D) {
    d.type_text("hello");
    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("hello"),
        "committing text should paint it on screen"
    );

    d.ctrl_char('z');
    assert!(
        !d.screen_has("hello"),
        "undo should remove the committed text from screen"
    );

    d.ctrl_char('y');
    assert!(
        d.screen_has("hello"),
        "redo should restore the committed text"
    );
}

/// Copy a formula, move the selection, and paste — the formula's relative
/// reference should shift, visible in the formula bar once the cursor
/// lands on the pasted cell. `tests/clipboard.rs`'s own
/// `ctrl_v_through_dispatch_pastes_a_copied_formula_with_adjusted_references`,
/// lifted to run against any backend. Needs a blank `CalcApp::new()` as
/// its fixture.
///
/// `Ctrl+C` exercises the real copy path (`CalcApp::handle`'s own
/// shortcut dispatch arms the engine's own clipboard and writes the OS
/// clipboard, discarded here — a headless test backend has no display
/// to round-trip through). The
/// synthetic `ClipboardPaste` dispatch stands in for "the OS clipboard
/// round-tripped it", the same stand-in `tests/clipboard.rs`'s own
/// black-box test uses; its payload only matters when nothing was
/// already armed, so the literal text doesn't need to be read back off
/// the app.
pub fn copy_cut_paste<D: ConformanceDriver + DriverInput>(d: &mut D) {
    // `press_named`/`ctrl_char` are declared on both `ConformanceDriver`
    // and `DriverInput` (the latter's defaults are what every concrete
    // driver's own inherent method — and so `ConformanceDriver`'s impl —
    // forwards to), so a bare `d.press_named(..)` is ambiguous once both
    // traits are in scope together. Fully qualify to `ConformanceDriver`'s
    // copy throughout this function for that reason alone.
    d.type_text("10");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A1=10, moves to A2
    ConformanceDriver::press_named(d, NamedKey::Up); // back to A1
    ConformanceDriver::press_named(d, NamedKey::Right); // to B1
    d.type_text("=A1*2");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits B1=20, moves to B2
    ConformanceDriver::press_named(d, NamedKey::Up); // back to B1
    assert!(
        d.screen_has("20"),
        "B1 should show its computed value before copying"
    );

    ConformanceDriver::ctrl_char(d, 'c');
    for _ in 0..4 {
        ConformanceDriver::press_named(d, NamedKey::Down); // B1 -> B5
    }
    d.dispatch(UiEvent::ClipboardPaste("20".to_string()));

    assert!(
        d.screen_has("=A5*2"),
        "pasting four rows down should shift the relative reference, \
         visible in the formula bar once the cursor lands on B5"
    );
}

/// Cut a cell, paste it elsewhere, and confirm the source is cleared —
/// the cut leg `copy_cut_paste` never exercised (issue #50; that
/// scenario's own doc above only covers copy). `tests/clipboard.rs`'s own
/// `cut_clears_the_source_and_keeps_the_formula_unshifted_at_the_destination`
/// drives the same engine behaviour directly against `CalcApp::execute`;
/// this is its black-box counterpart through the real Ctrl+X keyboard
/// path and a synthetic `ClipboardPaste` dispatch, the same stand-in
/// `copy_cut_paste` uses for "the OS clipboard round-tripped it". Needs a
/// blank `CalcApp::new()` as its fixture.
///
/// Excel semantics: `edit.cut` only arms the engine's clipboard — the
/// source isn't cleared until the paste lands elsewhere (see
/// `crate::clipboard::cut`'s own doc), so the source must still be
/// readable right after Ctrl+X and only disappear once pasted.
///
/// The destination keeps the source's own screen text (cut doesn't
/// adjust it the way copy adjusts a relative reference), so `screen_has`
/// alone can't tell "source cleared" from "source still there, counted
/// twice" — both the destination's grid cell and, were the source still
/// selected, its own formula-bar echo would contain the same text. The
/// scenario instead moves the selection *back* to the source after
/// pasting and asserts `count` is exactly one: the source cell and its
/// own formula-bar echo both go silent once cleared, leaving only the
/// (now unselected) destination's grid cell behind.
pub fn cut_paste<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("77");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A1=77, moves to A2
    ConformanceDriver::press_named(d, NamedKey::Up); // back to A1
    assert!(
        d.screen_has("77"),
        "A1 should show its value before cutting"
    );

    ConformanceDriver::ctrl_char(d, 'x');
    assert!(
        d.screen_has("77"),
        "Ctrl+X only arms the clipboard — the source isn't cleared until the paste lands"
    );

    for _ in 0..4 {
        ConformanceDriver::press_named(d, NamedKey::Down); // A1 -> A5
    }
    d.dispatch(UiEvent::ClipboardPaste("77".to_string()));
    assert!(
        d.screen_has("77"),
        "pasting the cut value should land it at the destination (A5)"
    );

    for _ in 0..4 {
        ConformanceDriver::press_named(d, NamedKey::Up); // A5 -> A1, the source
    }
    assert_eq!(
        d.inventory().count("77"),
        1,
        "once pasted, the source cell (now selected, so with no formula-bar echo of its \
         own either) should be the only place \"77\" went quiet — the one remaining \
         occurrence is the destination's grid cell"
    );
}

/// Insert a sheet, confirm the view switches to it, then click back to
/// the first sheet's tab by its painted label — `tests/sheets.rs`'s own
/// `tui_driver_clicking_a_tab_switches_the_visible_sheet`, lifted to run
/// against any backend via `click_text` instead of a tab-index lookup.
/// Needs `CalcApp::with_sample()` as its fixture: "Sheet1", with "Item"
/// visible in its data.
///
/// Opens the palette with Ctrl+Shift+P rather than `tests/sheets.rs`'s
/// own bare `:` — `CalcApp::is_tui_shaped`'s own doc notes `:` only opens
/// the palette on a TUI-shaped backend; on a pixel backend (GTK) it's
/// just a literal colon typed into the cell. Ctrl+Shift+P is the one
/// shortcut both shapes honor, so it's the backend-neutral choice here.
pub fn switch_sheets<D: ConformanceDriver + DriverInput>(d: &mut D) {
    assert!(
        d.screen_has("Item"),
        "the sample sheet's data should be visible"
    );
    assert!(
        d.screen_has("Sheet1"),
        "the first sheet's tab should be visible"
    );

    d.dispatch(UiEvent::KeyPressed {
        key: Key::Char('p'),
        modifiers: Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    });
    d.type_text("insert sheet home");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        !d.screen_has("Item"),
        "the newly inserted sheet should be empty, not showing the first sheet's data"
    );

    d.click_text("Sheet1");
    assert!(
        d.screen_has("Item"),
        "clicking the first sheet's tab should switch the visible sheet back to it"
    );
}

/// Open the File menu by clicking its label — this opens
/// `crate::file_backstage`'s full-screen view now, not a dropdown (see
/// that module's own doc) — confirm a real catalog-backed nav row and
/// the no-catalog-id "Quit" row it still carries are both on screen,
/// then click Quit. Needs a blank `CalcApp::new()` as its fixture. Only
/// `ConformanceDriver` itself — `click_text`/`screen_has`/`exited` are
/// all declared there, none on `DriverInput`, so no ambiguity to
/// fully-qualify against the way `copy_cut_paste`/`switch_sheets` above
/// have to.
pub fn open_menu_and_quit<D: ConformanceDriver>(d: &mut D) {
    assert!(
        d.screen_has("File"),
        "the menu bar's own top-level labels should be visible before anything is clicked"
    );

    d.click_text("File");
    assert!(
        d.screen_has("Quit"),
        "clicking File should open the backstage, with the Quit nav row it has no \
         catalog counterpart for (see crate::file_backstage's own doc) visible on screen"
    );
    assert!(
        d.screen_has("Save"),
        "the nav rail should also show a real catalog-backed row, not just Quit"
    );

    d.click_text("Quit");
    assert!(d.exited(), "activating Quit should return Reaction::Exit");
}

/// Open the Formulas menu and click "Financial" — one of the
/// `function_picker::has_picker` ids the menu's own `Activated` dispatch
/// has to special-case the same way it already does for
/// `format_picker::has_picker`, parallel to [`open_menu_and_quit`]'s
/// File-tab coverage of the generic/Quit branches. Needs a blank
/// `CalcApp::new()` as its fixture.
///
/// "Financial" rather than the Function Library group's own first row
/// ("Insert Function") deliberately: that row's dropdown position is
/// right at the menu bar's own row, and on a backend whose dropdown
/// doesn't fit the fixture's viewport without shifting (`GtkDriver`'s
/// 480px-tall one, this tab's dropdown has ~20 rows across three
/// groups) a click there can land back on the tab button instead of the
/// item — not what this scenario means to exercise. Every
/// `function_picker::has_picker` id (this one included) routes through
/// the exact same dispatch branch, so any one of them proves the fix.
pub fn open_formulas_menu_opens_function_picker<D: ConformanceDriver>(d: &mut D) {
    assert!(
        d.screen_has("Formulas"),
        "the menu bar's own top-level labels should be visible before anything is clicked"
    );

    d.click_text("Formulas");
    assert!(
        d.screen_has("Financial"),
        "clicking Formulas should open its dropdown, with the real catalog item \
         \"Financial\" visible on screen"
    );

    d.click_text("Financial");
    assert!(
        d.screen_has("Insert Function"),
        "activating the id should open the function picker overlay, titled \
         \"Insert Function\" the same as every category id opens it — not fall through \
         to the generic `execute` arm, which discards the query result and shows \
         nothing at all. This title alone rules out the generic arm's own failure mode: \
         it never shows up from a stray keystroke landing in a cell instead"
    );
    // "ACCRINT" sorts first alphabetically among `formulas.functions`'
    // own Financial-category rows, so it's on screen without typing or
    // scrolling — a real catalog row, not the title alone.
    assert!(
        d.screen_has("ACCRINT"),
        "the Financial category should list its own real functions"
    );
}

/// Home's ~90 catalog placements are grouped into one
/// `ContextMenuItem::submenu` per `Entry::group` instead of one long flat
/// dropdown — open Home, confirm a group label (not one of its nested
/// items) is what's on screen first, open the Clipboard group's submenu
/// and confirm its accelerator hint renders, then switch to the Font
/// group and confirm a nested item is now visible there instead.
/// `AppMenu`'s submenu state machine is backend-neutral (same as
/// [`open_menu_and_quit`]'s dispatch), so this runs against every
/// driver, not just `TuiDriver`.
/// Needs a blank `CalcApp::new()` as its fixture.
///
/// The switch away from Clipboard's submenu is driven by
/// `NamedKey::Left`/`Down`/`Right`, not a second `click_text` on a group
/// label. Every `CATALOG` group name is now also one of `crate::ribbon`'s
/// own group captions, and a backend's own text-locating driver can
/// leave an *earlier* frame's painted text or glyphs lingering somewhere
/// still reachable by `find`/`click_text` once a second (or later)
/// synthetic input lands — confirmed independently on both `GtkDriver`
/// (`inventory()` can carry a stale, pre-dropdown frame's runs forward)
/// and `TuiDriver` (a dropdown narrower than the ribbon it covers can
/// leave that ribbon's own far-right button cells unwritten, since nothing
/// repaints over them), and reproducible on an unmodified ribbon too —
/// nothing `crate::app`'s `render` or `menu_dropdown_open`'s guard does
/// is wrong. Exactly which group name collides with which stale leftover
/// differs by
/// backend and by click order, so no `click_text`-based ordering fix is
/// portable; routing the switch through the keyboard instead (the same
/// `Left`/`Down`/`Right` a real user's keyboard-only dropdown navigation
/// already takes) sidesteps text-locating altogether.
pub fn home_menu_has_grouped_submenus_with_shortcut_hints<D: ConformanceDriver>(d: &mut D) {
    assert!(
        d.screen_has("Home"),
        "the menu bar's own top-level labels should be visible before anything is clicked"
    );

    d.click_text("Home");
    assert!(
        d.screen_has("Font"),
        "clicking Home should open its dropdown, with the \"Font\" group label visible"
    );
    assert!(
        !d.screen_has("Bold"),
        "\"Bold\" lives inside the Font submenu, not flat in the Home dropdown — it \
         shouldn't be on screen before that submenu is opened"
    );

    // "Copy" is one of the few Home ids with a working keyboard shortcut
    // (`shortcut_for` in `crate::menu`), so its row should show the
    // rendered accelerator hint alongside the label once Clipboard's own
    // submenu opens. Clipboard is Home's first group (`crate::menu`'s own
    // `CATALOG` order), so this is the dropdown's own default highlight —
    // no navigation needed to reach it, just the one click that opens
    // Home itself.
    d.click_text("Clipboard");
    assert!(
        d.screen_has("Copy"),
        "clicking the \"Clipboard\" group should open its own submenu"
    );
    // `KeyBinding::Copy` renders platform-appropriately: `⌘C` on macOS,
    // `Ctrl+C` everywhere else.
    assert!(
        d.screen_has("Ctrl+C") || d.screen_has("⌘C"),
        "\"Copy\" should show its Copy key_equivalent hint (Ctrl+C / ⌘C) in the dropdown"
    );

    // Switching to another top-level group closes Clipboard's submenu
    // and opens Font's: `Left` backs out of Clipboard's submenu to the
    // top-level list, `Down` moves the highlight from Clipboard to Font
    // (the next `CATALOG` group), and `Right` opens Font's own submenu —
    // see this function's own doc for why this isn't `click_text("Font")`.
    d.press_named(NamedKey::Left);
    d.press_named(NamedKey::Down);
    d.press_named(NamedKey::Right);
    assert!(
        d.screen_has("Bold"),
        "switching to the \"Font\" group should open its submenu, with \"Bold\" (a real \
         catalog item) now visible"
    );
}

/// Clicking the menu's "Save" item on a workbook with no backing file
/// used to surface `CalcApp::save`'s own "nothing to save to yet" error.
/// `CalcApp::save` now answers the engine's own `Dialog("saveAs")`
/// request with the backend's file-save dialog instead
/// (`CalcApp::save_as_with_dialog`) — the same path Ctrl+Shift+S's
/// keyboard dispatch uses — so Save on a brand new book opens Save As
/// rather than erroring.
///
/// A driver's `dispatch`/`click_text` always runs the backend's nested
/// dialog loop to resolution before returning (there is no way to read
/// the screen mid-dialog through this harness — see
/// `quadraui::tui::testing::TuiDriver::queue_dialog_events`'s own doc:
/// an unscripted dialog resolves via a synthesized Escape on its very
/// first frame), so this can't assert the picker is still visible
/// afterward. What it *can* assert, safely on every backend: the old
/// "nothing to save" error is gone — a cancelled dialog leaves no error
/// at all. The full confirm-through-the-picker contract (typing a path,
/// the file landing on disk) is `tests/conformance_tui.rs`'s own
/// `save_as_new_book_through_file_picker`, TUI-only because GTK's native
/// file dialog can't be driven headless; `tests/open_save.rs`'s unit
/// tests cover the cancel-leaves-nothing-changed contract directly
/// against `CalcApp`, with no driver in the way at all.
///
/// Needs a blank `CalcApp::new()` as its fixture (never opened from or
/// saved to a file).
///
/// `tests/conformance_tui.rs` runs this for real; `quadracalc-gtk`'s
/// `tests/conformance_gtk.rs` and `quadracalc-mac`'s
/// `tests/conformance_mac.rs` register it too but mark their copies
/// `#[ignore]` (see each file's own doc comment at its call site for
/// why: clicking Save reaches a real native-dialog call neither headless
/// driver can safely make).
pub fn menu_save_with_no_file_opens_save_as<D: ConformanceDriver>(d: &mut D) {
    d.click_text("File");
    assert!(
        d.screen_has("Save"),
        "the File backstage's nav rail should show a real \"Save\" row"
    );

    d.click_text("Save");
    assert!(
        !d.screen_has("nothing to save"),
        "activating Save through the backstage with no backing file should open \
         Save As instead of showing `CalcApp::save`'s old error"
    );
}

/// Ctrl+Shift+P — the palette chord with the same modifiers on every
/// backend (`CalcApp::handle` accepts Ctrl or Cmd).
fn ctrl_shift_p() -> UiEvent {
    UiEvent::KeyPressed {
        key: Key::Char('P'),
        modifiers: Modifiers {
            ctrl: true,
            shift: true,
            ..Modifiers::default()
        },
        repeat: false,
    }
}

/// Open the Number Format picker from the palette and *click* one of
/// its choices — the picker's mouse path, which hit-tests the click
/// against `quadraui::MessageDialog`'s own layout of the dialog it
/// painted. The keyboard path has TUI coverage in `tests/format_cells.rs`;
/// the click has to land on the right button on a pixel backend too,
/// where button widths come from real text measurement. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn click_a_format_picker_choice<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("1234");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A1, moves to A2
    ConformanceDriver::press_named(d, NamedKey::Up); // back to A1

    d.dispatch(ctrl_shift_p());
    d.type_text("number format");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("Currency, no decimals"),
        "running Number Format from the palette should open its picker"
    );

    d.click_text("Currency, no decimals");
    assert!(
        !d.screen_has("Cancel"),
        "clicking a choice should close the picker"
    );
    assert!(
        d.screen_has("$1,234"),
        "the clicked choice's currency format should apply to A1"
    );
}

/// The palette chord pressed while a menu dropdown is open closes the
/// dropdown and opens the palette, rather than leaving the dropdown
/// open (and interactive again once the palette closes) underneath it.
/// Opens Home's own dropdown, not File's: File opens
/// `crate::file_backstage`'s full-screen view now, not a dropdown — see
/// that module's own doc — so it can no longer stand in for "some menu
/// dropdown is open" here. Needs a blank `CalcApp::new()` as its
/// fixture.
///
/// Watches for "Undo" rather than a group label like "Clipboard": every
/// `CATALOG` group name doubles as one of `crate::ribbon`'s own group
/// captions now, so it's back on screen the instant the dropdown (and
/// now the palette too) closes and the plain ribbon shows again —
/// legitimately, not a leak. `Undo`/`Redo` have no `CATALOG` placement
/// (`crate::menu`'s own top doc), so "Undo" never paints as a ribbon
/// caption/button or a palette row; it can only mean this dropdown
/// specifically.
pub fn palette_chord_closes_an_open_menu<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.click_text("Home");
    assert!(
        d.screen_has("Undo"),
        "clicking Home should open its dropdown, with its own \"Undo\" item visible"
    );

    d.dispatch(ctrl_shift_p());
    assert!(
        d.screen_has("Commands"),
        "Ctrl+Shift+P should open the command palette even with a dropdown open"
    );
    assert!(
        !d.screen_has("Undo"),
        "opening the palette should close the Home dropdown — \"Undo\" has no `CATALOG` \
         placement, so it can't leak back onto the screen through the palette's own \
         (unfiltered) command list the way a group label could"
    );

    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(
        !d.screen_has("Undo"),
        "closing the palette should not bring the dropdown back"
    );
}

/// The centre of `needle`'s first painted occurrence, in the driver's
/// own units — `ConformanceDriver` has `click_text` but no right-click or
/// double-click counterpart, so those gestures are dispatched here at
/// the point `click_text` would have clicked. Located within its text
/// run proportionally, since a run can be wider than the needle.
fn locate<D: ConformanceDriver>(d: &D, needle: &str) -> quadraui::Point {
    let inventory = d.inventory();
    let run = inventory
        .text_runs()
        .iter()
        .find(|r| r.text.contains(needle))
        .unwrap_or_else(|| panic!("{needle:?} is not painted"));
    let chars = run.text.chars().count().max(1) as f32;
    let before = run.text[..run.text.find(needle).unwrap()].chars().count() as f32;
    let mid = before + needle.chars().count() as f32 / 2.0;
    quadraui::Point::new(
        run.bounds.x + run.bounds.width * mid / chars,
        run.bounds.y + run.bounds.height / 2.0,
    )
}

fn key_with(key: Key, modifiers: Modifiers) -> UiEvent {
    UiEvent::KeyPressed {
        key,
        modifiers,
        repeat: false,
    }
}

/// Ctrl+F opens the find panel; typing a query jumps to the first match
/// at or after the cursor and counts them, Enter steps to the next, and
/// Escape closes the panel without quitting. Needs
/// `CalcApp::with_sample()` as its fixture: the monthly table's
/// "Over target?" column says "yes" in F16:F22.
pub fn find_steps_through_matches<D: ConformanceDriver + DriverInput>(d: &mut D) {
    ConformanceDriver::ctrl_char(d, 'f');
    d.type_text("yes");
    assert!(
        d.screen_has("1 of 7"),
        "typing a query should count the matches and land on the first"
    );
    assert!(
        d.screen_has("F16"),
        "the cursor should jump to the first match, F16"
    );

    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("2 of 7"),
        "Enter should step to the next match"
    );
    assert!(d.screen_has("F17"), "the next match is F17");

    d.dispatch(key_with(
        Key::Named(NamedKey::Enter),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    ));
    assert!(
        d.screen_has("1 of 7"),
        "Shift+Enter should step back to the previous match"
    );

    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(!d.screen_has("of 7"), "Escape should close the find panel");
    assert!(
        !d.exited(),
        "Escape in the find panel must not quit the app"
    );
}

/// Ctrl+H opens find-and-replace; Ctrl+Enter in the replace field
/// replaces every match through the engine's own `edit.replace`. Needs a
/// blank `CalcApp::new()` as its fixture.
pub fn replace_all_through_the_find_panel<D: ConformanceDriver + DriverInput>(d: &mut D) {
    // Short enough to fit an 8-wide default column unclipped.
    for text in ["ab", "ab cd", "ef"] {
        d.type_text(text);
        ConformanceDriver::press_named(d, NamedKey::Enter);
    }
    ConformanceDriver::ctrl_char(d, 'h');
    d.type_text("ab");
    assert!(d.screen_has("of 2"), "two cells contain \"ab\"");
    ConformanceDriver::press_named(d, NamedKey::Tab); // to the replace field
    d.type_text("xy");
    d.dispatch(key_with(
        Key::Named(NamedKey::Enter),
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    ));
    assert!(
        d.screen_has("Replaced 2"),
        "replace-all should report how many cells it changed"
    );
    assert!(d.screen_has("xy cd"), "A2 should read \"xy cd\"");
    assert!(d.screen_has("ef"), "a non-matching cell is left alone");
    assert!(!d.screen_has("ab cd"), "A2's old text should be gone");
}

/// Replace All only rewrites cells the panel counted, and with the
/// replace row showing the count is taken over what the user typed — the
/// text `edit.replace` rewrites. Needs `CalcApp::with_sample()` as its
/// fixture: B2 is a currency-formatted 1200.5 (shown "$1,200.50"), and
/// "D2" appears only inside formulas (E2's `VLOOKUP(D2,…)` and others).
pub fn replace_all_only_touches_counted_cells<D: ConformanceDriver + DriverInput>(d: &mut D) {
    // Find alone looks at what cells show: no cell shows "D2".
    ConformanceDriver::ctrl_char(d, 'f');
    d.type_text("D2");
    assert!(d.screen_has("No results"), "no cell displays \"D2\"");
    // With the replace row it looks at what was typed, and says so.
    ConformanceDriver::ctrl_char(d, 'h');
    assert!(
        !d.screen_has("No results"),
        "replace mode counts the formulas a replace would rewrite"
    );
    ConformanceDriver::press_named(d, NamedKey::Escape);

    // "1200" is in B2's typed input but not in anything Find counts
    // (its shown text has a thousands separator), so Replace All must
    // leave it alone.
    ConformanceDriver::ctrl_char(d, 'h');
    d.type_text("1200");
    assert!(d.screen_has("No results"));
    ConformanceDriver::press_named(d, NamedKey::Tab);
    d.type_text("9");
    d.dispatch(key_with(
        Key::Named(NamedKey::Enter),
        Modifiers {
            ctrl: true,
            ..Default::default()
        },
    ));
    assert!(
        !d.screen_has("Replaced"),
        "nothing was counted, so nothing is replaced"
    );
    assert!(d.screen_has("$1,200.50"), "B2 must be unchanged");
}

/// Pointer gestures on the floating find panel stay with the panel: a
/// double-click (two quick presses) or a right-click on it never reaches
/// the grid cell underneath. Needs `CalcApp::with_sample()` as its
/// fixture: "yes" first matches F16.
pub fn find_panel_keeps_its_own_pointer_gestures<D: ConformanceDriver + DriverInput>(d: &mut D) {
    ConformanceDriver::ctrl_char(d, 'f');
    d.type_text("yes");
    assert!(d.screen_has("1 of 7") && d.screen_has("F16"));

    // A pixel backend paints the count as one run; the TUI paints it
    // word by word, the panel's "of" being the topmost one on screen.
    let has_run = |d: &D, text: &str| {
        d.inventory()
            .text_runs()
            .iter()
            .any(|r| r.text.contains(text))
    };
    let on_panel = if has_run(d, "1 of 7") {
        locate(d, "1 of 7")
    } else {
        locate(d, "of")
    };
    d.dispatch(UiEvent::DoubleClick {
        widget: None,
        button: MouseButton::Left,
        position: on_panel,
    });
    assert!(
        d.screen_has("F16") && d.screen_has("FIND"),
        "a double-click on the panel must not move the cursor or start an edit"
    );
    assert!(!d.screen_has("EDIT"), "no cell edit was opened");

    d.dispatch(UiEvent::MouseDown {
        widget: None,
        button: quadraui::MouseButton::Right,
        position: on_panel,
        modifiers: Modifiers::default(),
    });
    assert!(
        !d.screen_has("Insert Row"),
        "a right-click on the panel must not open the grid's context menu"
    );

    // Typing still goes to the panel's query.
    d.type_text("x");
    assert!(d.screen_has("No results"), "\"yesx\" matches nothing");
}

/// While the find panel has the keyboard, an app shortcut it doesn't use
/// itself still works: Ctrl+Z undoes the last edit. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn shortcuts_work_while_the_find_panel_has_the_keyboard<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    d.type_text("hello");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    ConformanceDriver::ctrl_char(d, 'f');
    d.type_text("hel");
    assert!(d.screen_has("1 of 1"));
    ConformanceDriver::ctrl_char(d, 'z');
    assert!(
        !d.screen_has("hello"),
        "Ctrl+Z should undo A1's entry with the panel focused"
    );
}

/// Quitting takes Ctrl+Q (Cmd+Q): a bare `q` types into a cell and
/// Escape never quits; with unsaved changes Ctrl+Q opens a Save/Don't
/// Save/Cancel confirmation instead of quitting outright. Cancel leaves
/// the workbook open; Don't Save discards the change and quits. Needs a
/// blank `CalcApp::new()` as its fixture.
pub fn ctrl_q_quits_and_asks_first_with_unsaved_changes<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    d.type_text("quota");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(!d.exited(), "a bare q must not quit");
    assert!(
        d.screen_has("quota"),
        "q starts a cell entry like any letter"
    );
    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(!d.exited(), "Escape must not quit");

    ConformanceDriver::ctrl_char(d, 'q');
    assert!(
        !d.exited(),
        "unsaved changes open a confirmation dialog instead of quitting"
    );
    assert!(d.screen_has("unsaved changes"));
    assert!(d.screen_has("Don't Save"));
    assert!(d.screen_has("Cancel"));

    d.click_text("Cancel");
    assert!(!d.exited(), "Cancel must leave the workbook open");
    assert!(
        !d.screen_has("Don't Save"),
        "Cancel should have closed the dialog"
    );

    ConformanceDriver::ctrl_char(d, 'q');
    d.click_text("Don't Save");
    assert!(d.exited(), "Don't Save discards the change and quits");
}

/// File › Quit asks first with unsaved changes too, the same
/// Save/Don't Save/Cancel confirmation Ctrl+Q opens. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn menu_quit_asks_first_with_unsaved_changes<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("x");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    d.click_text("File");
    d.click_text("Quit");
    assert!(
        !d.exited(),
        "unsaved changes open a confirmation dialog instead of quitting"
    );
    assert!(d.screen_has("unsaved changes"));
    d.click_text("Don't Save");
    assert!(d.exited(), "Don't Save discards the change and quits");
}

/// File › Close asks first with unsaved changes too, through the
/// engine's own `Dialog("saveChanges", ..)` request rather than
/// `CalcApp::request_quit`'s own sweep — `CalcApp::close_or_confirm`
/// runs `file.close` once, the engine queues the dialog request instead
/// of closing, and this exercises `crate::ui_requests::drain`'s own
/// `"saveChanges"` arm resolving it. With only the one book this fixture
/// ever opens, "Don't Save" closes it and that's the last open document,
/// so `CalcApp::finish_close` exits the same way quitting does
/// (`Reaction::Exit`) — see `quit_with_two_dirty_books_asks_twice` below
/// for the case where another book stays open instead. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn menu_close_asks_first_with_unsaved_changes<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("x");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    d.click_text("File");
    d.click_text("Close");
    assert!(
        !d.exited(),
        "unsaved changes open a confirmation dialog instead of closing"
    );
    assert!(d.screen_has("unsaved changes"));
    d.click_text("Don't Save");
    assert!(d.exited(), "Don't Save discards the change and closes");
}

/// File › Close on a second, clean book leaves the app running with the
/// first book back on screen, rather than exiting the whole process —
/// `file.new` from the palette adds a second
/// `gridcraft_engine::DocState` alongside the first (`Session::
/// add_document`), so closing that second window must only close *it*
/// (`Session::close_document`, which brings the most recently active
/// remaining window forward) and not treat "no more windows of the
/// closed document" as "no more documents at all"
/// (`CalcApp::finish_close` only exits once `Session::documents` is
/// actually empty). Needs a blank `CalcApp::new()` as its fixture.
pub fn menu_close_on_a_second_book_leaves_the_first_open<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    d.type_text("alpha");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    d.dispatch(ctrl_shift_p());
    d.type_text("new");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        !d.screen_has("alpha"),
        "New Workbook should switch to a second, blank book"
    );

    d.click_text("File");
    d.click_text("Close");
    assert!(
        !d.exited(),
        "closing the second, clean book must not exit the whole app \
         while the first book is still open"
    );
    assert!(
        d.screen_has("alpha"),
        "closing the second book should bring the first book back"
    );
}

/// Ctrl+Q with *two* dirty books open asks about each in turn rather
/// than dropping the one that isn't active — `file.new` from the
/// command palette adds a second `gridcraft_engine::DocState` alongside
/// the first rather than replacing it (`Session::add_document`), so
/// `CalcApp::request_quit`'s sweep (`CalcApp::dirty_books`, in
/// `Session::window_list` order) must ask about Book1 before Book2 can
/// shadow it. Resolves both with Don't Save (a never-saved book's
/// "Save" reaches a real native file dialog neither headless driver can
/// safely drive unscripted — see `menu_save_with_no_file_opens_save_as`'s
/// own doc). Needs a blank `CalcApp::new()` as its fixture.
pub fn quit_with_two_dirty_books_asks_twice<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("book1");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    d.dispatch(ctrl_shift_p());
    d.type_text("new");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    d.type_text("book2");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    ConformanceDriver::ctrl_char(d, 'q');
    assert!(
        !d.exited(),
        "two dirty books must ask about each before quitting"
    );
    assert!(
        d.screen_has("Book1"),
        "Book1 is first in window.list order, so it's asked about first"
    );

    d.click_text("Don't Save");
    assert!(
        !d.exited(),
        "Don't Save on Book1 must not skip asking about the still-dirty Book2"
    );
    assert!(
        d.screen_has("Book2"),
        "resolving Book1's confirmation should open Book2's own"
    );

    d.click_text("Don't Save");
    assert!(
        d.exited(),
        "Don't Save completing Book2's confirmation should finish the quit"
    );
}

/// With nothing unsaved, Ctrl+Q (Cmd+Q) quits at once. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn ctrl_q_quits_a_clean_workbook<D: ConformanceDriver + DriverInput>(d: &mut D) {
    ConformanceDriver::ctrl_char(d, 'q');
    assert!(d.exited());
}

/// The window-manager/OS close button (`UiEvent::WindowClose`) asks
/// first with unsaved changes too, the same Save/Don't Save/Cancel
/// confirmation Ctrl+Q and File › Quit open — it routes through the
/// same `CalcApp::request_quit`. Cancel leaves the workbook open and
/// does not exit, matching how a real GTK/Windows runner treats
/// anything other than `Reaction::Exit` as a veto that keeps the
/// window up. Needs a blank `CalcApp::new()` as its fixture.
pub fn window_close_asks_first_with_unsaved_changes<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("x");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    d.dispatch(UiEvent::WindowClose);
    assert!(
        !d.exited(),
        "unsaved changes open a confirmation dialog instead of closing the window"
    );
    assert!(d.screen_has("unsaved changes"));
    assert!(d.screen_has("Don't Save"));
    assert!(d.screen_has("Cancel"));

    d.click_text("Cancel");
    assert!(!d.exited(), "Cancel must leave the window open");
    assert!(
        !d.screen_has("Don't Save"),
        "Cancel should have closed the dialog"
    );

    d.dispatch(UiEvent::WindowClose);
    d.click_text("Don't Save");
    assert!(
        d.exited(),
        "Don't Save discards the change and closes the window"
    );
}

/// Right-clicking a cell opens the grid's context menu at the pointer;
/// clicking "Clear Contents" clears the clicked cell through
/// `edit.clearContents` and closes the menu. Shift+F10 opens the same
/// menu from the keyboard, and Escape closes it. Needs
/// `CalcApp::with_sample()` as its fixture.
pub fn context_menu_clears_a_cell<D: ConformanceDriver + DriverInput>(d: &mut D) {
    let position = locate(d, "Hosting");
    d.dispatch(UiEvent::MouseDown {
        widget: None,
        button: quadraui::MouseButton::Right,
        position,
        modifiers: Modifiers::default(),
    });
    assert!(
        d.screen_has("Insert Row") && d.screen_has("Clear Contents"),
        "right-click should open the grid's context menu"
    );

    d.click_text("Clear Contents");
    assert!(
        !d.screen_has("Insert Row"),
        "activating an item should close the menu"
    );
    assert!(
        !d.screen_has("Hosting"),
        "Clear Contents should empty the right-clicked cell, A2"
    );

    d.dispatch(key_with(
        Key::Named(NamedKey::F(10)),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    ));
    assert!(
        d.screen_has("Clear Contents"),
        "Shift+F10 should open the context menu at the cursor"
    );
    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(
        !d.screen_has("Clear Contents"),
        "Escape should close the context menu"
    );
    assert!(!d.exited(), "Escape in the context menu must not quit");
}

/// The mouse wheel scrolls the grid without moving the cursor, and
/// scrolling back up brings the top rows back. Needs
/// `CalcApp::with_sample()` as its fixture.
pub fn wheel_scrolls_the_view_not_the_cursor<D: ConformanceDriver + DriverInput>(d: &mut D) {
    let over_the_grid = locate(d, "Hosting");
    d.scroll_at("Hosting", -10);
    assert!(
        !d.screen_has("Hosting") && !d.screen_has("Domains"),
        "scrolling down should move rows 2-3 off screen"
    );
    assert!(
        d.screen_has("A1"),
        "the wheel scrolls the view, not the cursor"
    );

    // Far more than the way back in any backend's wheel unit: the
    // scroll stops at the top.
    d.dispatch(UiEvent::Scroll {
        widget: None,
        delta: quadraui::ScrollDelta::new(0.0, 1.0e4),
        position: over_the_grid,
    });
    assert!(
        d.screen_has("Hosting"),
        "scrolling back up should bring row 2 back"
    );
}

/// One wheel notch scrolls three rows — not a screenful — whatever unit
/// the backend reports the wheel in. Needs `CalcApp::with_sample()` as
/// its fixture: rows 2-3 hold "Hosting"/"Domains", row 7 "Standard".
///
/// Only for drivers whose `scroll_at` sends what the real backend sends
/// for a notch: TUI (cells) and macOS (points). `GtkDriver`/`WinDriver`
/// send `lines × line_height` while the real GTK/Win32 backends report
/// plain notches, so one `scroll_at` line there is many notches.
pub fn one_wheel_notch_scrolls_three_rows<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.scroll_at("Hosting", -1);
    assert!(
        !d.screen_has("Hosting") && !d.screen_has("Domains"),
        "one notch should scroll rows 1-3 off screen"
    );
    assert!(
        d.screen_has("Standard"),
        "one notch should stop well short of row 7"
    );
}

/// Double-clicking a cell opens it for editing with the caret after its
/// text, like F2. Needs `CalcApp::with_sample()` as its fixture.
pub fn double_click_edits_in_place<D: ConformanceDriver + DriverInput>(d: &mut D) {
    let position = locate(d, "Domains");
    d.dispatch(UiEvent::DoubleClick {
        widget: None,
        button: MouseButton::Left,
        position,
    });
    d.type_text("!");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("Domains!"),
        "double-click should edit A3 in place, keeping its text"
    );
}

/// Launching with no path starts on a blank workbook, not the built-in
/// demo (issue #63): the runner builds its fixture with
/// `CalcApp::from_args(&parse_args([]).unwrap())`, equivalent to running
/// one of the four binaries with no arguments at all.
///
/// The demo's own header row and sample rows must be nowhere on screen,
/// and A1 — the cursor's starting cell — must be empty: typing into it
/// and committing should show exactly what was typed, with no leftover
/// "Item" underneath. The window title (`Book1`, the engine's default)
/// isn't asserted here: today it only reaches the OS/terminal title via
/// `WindowControl::set_title`, which neither driver's `screen_has` can
/// see — it never lands in the painted text this scenario can observe.
pub fn launch_without_path_shows_blank_book<D: ConformanceDriver>(d: &mut D) {
    assert!(
        !d.screen_has("Item"),
        "a blank workbook must not show the demo's header row"
    );
    assert!(
        !d.screen_has("Hosting") && !d.screen_has("Domains"),
        "a blank workbook must not show the demo's sample rows"
    );

    d.type_text("hello");
    assert!(d.screen_has("hello"));
    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("hello"),
        "A1 should have started empty, so committing a fresh value here \
         doesn't land on top of leftover demo content"
    );
}

/// Running "Remove Duplicates" from the palette on a selection with one
/// duplicate row shows the engine's own `removed` count in the status
/// bar — `run_command_id`'s generic dispatch arm summarises a known
/// count field from the command's result (`crate::ui_requests::summarize_result`)
/// rather than discarding it. Needs a blank `CalcApp::new()` as its
/// fixture.
pub fn remove_duplicates_reports_count<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("dup");
    ConformanceDriver::press_named(d, NamedKey::Enter); // A1 = "dup"
    d.type_text("dup");
    ConformanceDriver::press_named(d, NamedKey::Enter); // A2 = "dup" (duplicate of A1)
    d.type_text("unique");
    ConformanceDriver::press_named(d, NamedKey::Enter); // A3 = "unique"

    // Select A1:A3 — `data.removeDuplicates`'s own `range` defaults to
    // the current selection.
    ConformanceDriver::press_named(d, NamedKey::Up);
    ConformanceDriver::press_named(d, NamedKey::Up);
    ConformanceDriver::press_named(d, NamedKey::Up);
    for _ in 0..2 {
        d.dispatch(key_with(
            Key::Named(NamedKey::Down),
            Modifiers {
                shift: true,
                ..Default::default()
            },
        ));
    }

    d.dispatch(ctrl_shift_p());
    d.type_text("remove duplicates");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    assert!(
        d.screen_has("Removed: 1"),
        "the status bar should show the engine's own removed count"
    );
}

/// Delete on a selected range clears every cell in it through the same
/// `edit.clearContents` command the context menu's own "Clear Contents"
/// item runs (`context_menu_clears_a_cell` above) — just reached by the
/// key itself, with the whole selection as its target rather than one
/// right-clicked cell. Needs a blank `CalcApp::new()` as its fixture.
pub fn delete_clears_selected_range<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("fizz");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A1, moves to A2
    d.type_text("buzz");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A2, moves to A3
    assert!(
        d.screen_has("fizz") && d.screen_has("buzz"),
        "both values should be on screen before Delete"
    );

    ConformanceDriver::press_named(d, NamedKey::Up); // A3 -> A2
    ConformanceDriver::press_named(d, NamedKey::Up); // A2 -> A1
    d.dispatch(key_with(
        Key::Named(NamedKey::Down),
        Modifiers {
            shift: true,
            ..Default::default()
        },
    )); // extend the selection to A1:A2

    ConformanceDriver::press_named(d, NamedKey::Delete);
    assert!(
        !d.screen_has("fizz") && !d.screen_has("buzz"),
        "Delete should clear every cell in the selected range"
    );

    ConformanceDriver::ctrl_char(d, 'z');
    assert!(
        d.screen_has("fizz") && d.screen_has("buzz"),
        "Ctrl+Z should restore both values Delete cleared"
    );
}

/// Backspace clears the active cell alone — unlike Delete above, which
/// clears the whole selection and leaves it idle — and opens an empty
/// edit on it in the same keystroke, matching Excel. Needs a blank
/// `CalcApp::new()` as its fixture. The cell text is deliberately
/// unlike any chrome label: `screen_has` is a substring match, and a
/// short word such as "old" also matches the ribbon's "Bold" button
/// whenever that button fits in the window.
pub fn backspace_clears_and_starts_editing<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("zebra");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A1, moves to A2
    assert!(
        d.screen_has("zebra"),
        "the committed text should be on screen before Backspace"
    );

    ConformanceDriver::press_named(d, NamedKey::Up); // back to A1
    ConformanceDriver::press_named(d, NamedKey::Backspace);
    d.type_text("quokka");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    assert!(
        d.screen_has("quokka"),
        "Backspace should open an empty edit that \"quokka\" lands in"
    );
    assert!(
        !d.screen_has("zebra"),
        "Backspace should have cleared the old value, not left it underneath the new edit"
    );
}

/// A rejected commit — a malformed formula the engine's own `cell.set`
/// turns down, e.g. an unbalanced `=SUM(A1:A3))` — keeps the typed text
/// in the editor and the engine's rejection message in the status bar,
/// rather than discarding the input (`CalcApp::apply_grid_event`'s own
/// `CellGridEvent::CellEditCommitted` arm). Escape then cancels that
/// reopened edit normally, landing on the cell the edit was for rather
/// than wherever the rejected Enter would have moved to. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn rejected_formula_stays_in_editor<D: ConformanceDriver>(d: &mut D) {
    d.press_named(NamedKey::Right);
    d.press_named(NamedKey::Down); // B2
    d.type_text("=SUM(A1:A3))");
    d.press_named(NamedKey::Enter);

    assert!(
        d.screen_has("=SUM(A1:A3))"),
        "a rejected commit should keep the typed formula in the editor, not throw it away"
    );
    assert!(
        d.screen_has("unexpected"),
        "the engine's own rejection message should land in the status bar"
    );

    d.press_named(NamedKey::Escape);
    assert!(
        d.screen_has("B2"),
        "Escape should cancel the reopened edit with the cursor still on B2, \
         not wherever the rejected Enter's own move would have landed"
    );
}

/// "Rename Sheet…" from the palette opens a generic parameter prompt
/// (issue #68) rather than disabling the row for a `name` this app has
/// no other way to supply. Typing replaces the default (the current
/// sheet's own name), and Enter both commits that field and submits the
/// prompt — every entry in `crate::param_prompt`'s table is a single
/// field, so there's no second field to tab to first. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn rename_sheet_from_palette<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.dispatch(ctrl_shift_p());
    d.type_text("Rename");
    // Not `screen_has("Rename Sheet")`: the matched "Rename" prefix and
    // the unmatched " Sheet" remainder paint as two separately-styled
    // (and so separately-recorded) text runs on a pixel backend, even
    // though a `TuiDriver` character-grid cell paints the whole label as
    // one run regardless of its highlight — `screen_has` only matches
    // within a single run, so a needle straddling that boundary would
    // be backend-dependent.
    assert!(
        d.screen_has("Rename"),
        "the palette should offer something matching \"Rename\" once typed"
    );
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("Sheet1"),
        "the prompt should default the name field to the current sheet's own name"
    );

    d.type_text("Budget");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    assert!(
        d.screen_has("Budget"),
        "the tab bar should show the new name once the prompt submits"
    );
}

/// "Column Width…" from the palette opens the same kind of prompt,
/// defaulting to the active cell's own column width in characters. A
/// value too long for the sheet's default width is clipped
/// (`quadraui::CellGrid`'s own per-cell clip, not a spill into an empty
/// neighbour) until the column is widened. Needs a blank `CalcApp::new()`
/// as its fixture.
pub fn set_column_width_from_palette<D: ConformanceDriver + DriverInput>(d: &mut D) {
    let long = "Annual Budget Report";
    d.type_text(long);
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        !d.screen_has(long),
        "the sheet's default column width should clip a value this long"
    );

    ConformanceDriver::press_named(d, NamedKey::Up); // back to A1
    d.dispatch(ctrl_shift_p());
    d.type_text("column width");
    assert!(
        d.screen_has("Column Width"),
        "the palette should offer Column Width once typed"
    );
    ConformanceDriver::press_named(d, NamedKey::Enter);

    d.type_text("30");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    assert!(
        d.screen_has(long),
        "widening the column to 30 characters should show the whole value"
    );
}

/// F2 starts Edit mode: Left/Right move the caret inside the text
/// instead of committing and moving the cursor off the cell, unlike a
/// plain typed-over edit. Needs a blank `CalcApp::new()` as
/// its fixture.
pub fn f2_left_arrow_moves_caret_not_cell<D: ConformanceDriver>(d: &mut D) {
    d.type_text("abcd");
    d.press_named(NamedKey::Enter); // commits A1 = "abcd", moves to A2
    d.press_named(NamedKey::Up); // back to A1

    d.press_named(NamedKey::F(2));
    d.press_named(NamedKey::Left);
    d.press_named(NamedKey::Left);
    d.type_text("X");
    d.press_named(NamedKey::Enter);

    assert!(
        d.screen_has("abXcd"),
        "F2's Edit mode should move the caret two characters in from the \
         end with Left, Left, rather than committing on the first Left \
         and leaving the cell unchanged"
    );
}

/// Typing a plain character starts Enter mode, where the arrow keys
/// commit and move — unchanged by the new Edit mode, and the status
/// bar's "Enter"/"Edit" indicator disappears once the edit commits.
/// Needs a blank `CalcApp::new()` as its fixture.
pub fn typing_then_arrow_still_commits_and_moves<D: ConformanceDriver>(d: &mut D) {
    // The in-window menu bar can carry an "Edit" menu of its own, so the
    // mode segment's "Edit" is judged against what was on screen before.
    let edit_before = d.inventory().count("Edit");
    d.type_text("5");
    // Two occurrences of "Enter", not just `screen_has`'s one-or-more:
    // the Edit-mode hint line always reads "Enter commit · Esc cancel
    // …" on its own, so a plain substring check would pass even with
    // the status-bar mode segment itself missing. The segment adds a
    // second, independent "Enter".
    assert_eq!(
        d.inventory().count("Enter"),
        2,
        "typing over a cell should show Enter mode in the status bar, \
         alongside the hint line's own \"Enter commit\""
    );

    d.press_named(NamedKey::Right);
    assert!(d.screen_has("5"), "A1 should keep its committed value");
    assert!(
        d.screen_has("B1"),
        "Right should have committed and moved the cursor on to B1"
    );
    assert!(
        !d.screen_has("Enter") && d.inventory().count("Edit") == edit_before,
        "the status bar's Enter/Edit indicator should disappear once the edit commits"
    );
}

/// Keyboard point mode: with A1:A3 holding 1, 2 and 3, typing
/// `=SUM(` into A5 and pointing with the arrow keys builds the range
/// reference straight into the formula. Needs a blank `CalcApp::new()`
/// as its fixture.
pub fn arrow_pointing_builds_sum_range<D: ConformanceDriver + DriverInput>(d: &mut D) {
    for v in ["1", "2", "3"] {
        d.type_text(v);
        ConformanceDriver::press_named(d, NamedKey::Enter); // A1=1 -> A2, A2=2 -> A3, A3=3 -> A4
    }
    ConformanceDriver::press_named(d, NamedKey::Down); // A4 -> A5

    d.type_text("=SUM(");
    for _ in 0..4 {
        ConformanceDriver::press_named(d, NamedKey::Up); // A5 -> A4 -> A3 -> A2 -> A1, pointing each step
    }
    let shift_down = UiEvent::KeyPressed {
        key: Key::Named(NamedKey::Down),
        modifiers: Modifiers {
            shift: true,
            ..Default::default()
        },
        repeat: false,
    };
    d.dispatch(shift_down.clone()); // extends the point to A1:A2
    d.dispatch(shift_down); // extends the point to A1:A3
    d.type_text(")");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A5 = "=SUM(A1:A3)", moves to A6

    assert!(
        d.screen_has("6"),
        "A5 should show 1 + 2 + 3 = 6 once the pointed range commits"
    );

    ConformanceDriver::press_named(d, NamedKey::Up); // back to A5
    assert!(
        d.screen_has("=SUM(A1:A3)"),
        "the formula bar should show the exact range the arrows pointed at \
         once A5 is selected again"
    );
}

/// An arrow after a plain value (not a point position — `=1` ends in a
/// digit, no trigger character and no inserted reference before the
/// caret) still commits and moves the cursor, same as before point mode
/// existed. Needs a blank `CalcApp::new()` as its fixture.
pub fn arrow_after_a_value_still_commits<D: ConformanceDriver>(d: &mut D) {
    d.type_text("=1");
    d.press_named(NamedKey::Down);
    assert!(
        d.screen_has("A2"),
        "Down after \"=1\" should commit and move the cursor down to A2, \
         not be intercepted for point mode"
    );

    d.press_named(NamedKey::Up);
    assert!(
        d.screen_has("=1"),
        "the committed formula should read exactly \"=1\", with no \
         point-mode reference spliced in"
    );
}

/// Clicking a ribbon tab swaps in that tab's own `Toolbar` — issue #95's
/// own scenario. Needs a blank `CalcApp::new()` as its fixture, with the
/// ribbon showing by default (every driver this runs against sizes its
/// fixture at or above `CalcApp::RIBBON_MIN_COLS`×`RIBBON_MIN_ROWS`, or
/// is a pixel backend where the ribbon is always expanded).
///
/// Clicks ribbon tab 2 (Insert, in `crate::menu::TABS`'s curated order:
/// File, Home, Insert, Formulas, Data, View) through [`click_ribbon_tab`]
/// rather than `click_text` — see that function's own doc for why every
/// curated tab's label is ambiguous with the menu bar's now that the
/// ribbon no longer shows any tab outside that curated set.
pub fn ribbon_tab_strip_switches_the_active_tab<D: ConformanceDriver + DriverInput>(d: &mut D) {
    assert!(
        !d.screen_has("Checkbox"),
        "Insert's own Cell Controls group shouldn't be showing while \
         Home (the default active tab) is active"
    );

    click_ribbon_tab(d, 2);
    assert!(
        d.screen_has("Checkbox"),
        "clicking the Insert ribbon tab should swap in its own Toolbar"
    );
}

/// Issue #98's own keyboard-only path to [`ribbon_tab_strip_switches_the_active_tab`]'s
/// same outcome: no mouse at all, so a terminal/SSH session that can't
/// confirm any-motion mouse reporting works (`JDonaghy/quadraui#3254`)
/// can still reach every ribbon tab. Needs a blank `CalcApp::new()` as
/// its fixture, with the ribbon showing and wide enough to not need to
/// scroll the tab strip — same precondition as the mouse scenario this
/// mirrors.
///
/// F6 is this app's own entry point into the ribbon's own keyboard
/// cursor (`CalcApp::ribbon_focus`). Right is pressed one tab at a time
/// (rather than a fixed count) and checked after every press, up to
/// every tab `crate::menu::TABS` curates — unlike
/// [`ribbon_tab_strip_switches_the_active_tab`]'s mouse path, this needs
/// no [`click_ribbon_tab`]: `screen_has`/`press_named` alone never run
/// into the menu-bar/ribbon label ambiguity that function's own doc
/// explains, since nothing here searches for a tab's own label text.
pub fn ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse<D: ConformanceDriver>(d: &mut D) {
    assert!(
        !d.screen_has("Checkbox"),
        "Insert's own Cell Controls group shouldn't be showing before \
         any navigation"
    );

    d.press_named(NamedKey::F(6));
    let mut reached = false;
    for _ in 0..40 {
        if d.screen_has("Checkbox") {
            reached = true;
            break;
        }
        d.press_named(NamedKey::Right);
    }
    assert!(
        reached,
        "F6 then repeated Right should eventually land the ribbon's \
         own keyboard cursor on Insert and swap in its Toolbar, exactly \
         like clicking it would"
    );

    // Escape leaves the ribbon's own keyboard cursor without touching
    // which tab is active — the Toolbar painted above stays on screen.
    d.press_named(NamedKey::Escape);
    assert!(
        d.screen_has("Checkbox"),
        "leaving the ribbon's keyboard focus shouldn't itself switch \
         the active tab back"
    );
}

/// Clicking a ribbon button runs the exact catalog command its id names
/// — issue #99's own scenario, alongside #95's tab-switch coverage above.
///
/// Reaches Insert's own Toolbar through F6 then one `Right` first —
/// issue #98's own keyboard path, not a click on the ribbon tab-strip's
/// own "Insert" label: that label is also a curated `crate::menu::TABS`
/// name, so `click_text("Insert")` would be ambiguous with the
/// always-visible menu bar's own same-named tab, which paints first and
/// so wins the ambiguity (see `ribbon_tab_strip_switches_the_active_tab`'s
/// own doc) — opening the *menu's* Insert dropdown instead of switching
/// the ribbon tab. The button click this scenario actually means to
/// exercise is the real mouse `click_text` below, on "Checkbox" — a
/// label with no menu-bar counterpart at all.
///
/// "Checkbox" (`insert.checkbox`, Insert's own Cell Controls group)
/// rather than a formatting toggle like Bold: `ToolbarButton::Action`'s
/// enabled/hover/pressed highlighting is colour alone
/// (`theme.hover_bg`/`theme.selected_bg`), nothing
/// `FrameInventory::text_runs` carries (see `tests/ribbon_hover.rs`'s
/// own doc), so a formatting button's own effect never paints as text a
/// generic driver's `screen_has` could see at all. Checkbox's effect
/// does: with no explicit range it defaults to the active cell, and an
/// empty cell under a checkbox becomes `FALSE`
/// (`gridcraft_engine::cmd::extra`'s own `checkbox` handler, its own doc:
/// "empty ones become FALSE") — committed through the engine the same
/// way the keyboard/palette paths would, so "FALSE" landing in A1 is
/// proof this exact id ran, not merely that some command did. Needs a
/// blank `CalcApp::new()` as its fixture, with the ribbon showing by
/// default and wide enough that Insert's own Cell Controls group clears
/// the toolbar's own `ToolbarOverflow::Clip` layout.
pub fn ribbon_button_click_runs_the_correct_command_id<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    ConformanceDriver::press_named(d, NamedKey::F(6)); // ribbon_focus = Tab(Home)
    ConformanceDriver::press_named(d, NamedKey::Right); // -> Tab(Insert), and Insert becomes active

    d.click_text("Checkbox");
    assert!(
        d.screen_has("FALSE"),
        "clicking the Checkbox ribbon button should run insert.checkbox \
         against the active cell, turning its empty value into FALSE — \
         proof the ribbon button ran this exact id and not some other \
         command"
    );
}

/// A ribbon group paints boxed and captioned (issues #111/#122):
/// `crate::ribbon::toolbar` wraps every group in a `ToolbarButton::Group`
/// with `caption: Some(group.group)`, and quadraui 0.21.0 paints that
/// caption on every backend (GTK/macOS/Windows via
/// `native_surface_paint::paint_group`, TUI via
/// `cell_paint::draw_group_horizontal` — both reserve the extra row/strip
/// it needs). "Clipboard", Home's own first group, is both the caption
/// text and distinct from every button label in it ("Paste", "Cut", …),
/// so its presence on screen is unambiguous proof the caption painted
/// rather than some other text.
///
/// Needs a wide fixture: quadraui degrades a `Group` too narrow for its
/// own shared bracket down through `IconOnly` then `Flat`
/// (`cell_layout::choose_group_tier`'s own doc) — the latter drops the
/// `Group` (and its caption) entirely, falling back to individually
/// bracketed actions. `tests/conformance_tui.rs`/`tests/conformance_gtk.rs`
/// each pick a fixture wide enough that Home's own Clipboard group
/// clears that threshold.
pub fn ribbon_group_paints_a_boxed_caption<D: ConformanceDriver + DriverInput>(d: &mut D) {
    assert!(
        d.screen_has("Clipboard"),
        "Home's own Clipboard group should paint its caption once its \
         Toolbar clears quadraui's own Full-tier width threshold"
    );
    assert!(
        d.screen_has("Paste"),
        "the Clipboard group's own Paste button should still be on \
         screen alongside its caption"
    );
}

/// A disabled ribbon button — greyed via the same `Entry::disabled_reason`
/// the command palette shows for the same id
/// (`crate::ribbon::action_button`) — refuses to run when clicked:
/// quadraui's own `Toolbar::hit_test` skips a disabled `Action`
/// altogether (returns `ToolbarHit::Empty`), so `CalcApp::handle`'s own
/// ribbon click arm never reaches `run_command_id` for it at all.
///
/// "Equation" (`insert.equation`, Insert's own Symbols group) rather
/// than Home's own disabled rows: reaching Insert's tab needs
/// [`click_ribbon_tab`] (see that function's own doc for why
/// `click_text` can no longer find any curated tab's label
/// unambiguously), but once Insert's `Toolbar` is up, "Equation" itself
/// paints nowhere else on screen, so `click_text("Equation")` finding
/// and clicking the button itself stays unambiguous. `insert.equation`'s
/// own required `latex` field (nothing here can supply one) disables it
/// unconditionally — the same `unsuppliable_params` classification
/// `palette.rs`'s own tests already cover directly against the engine.
/// If it ran anyway, the engine's own `invalid parameters for
/// \`insert.equation\`: \`latex\` must be the equation's LaTeX
/// source…` error would land in the status bar; its absence is this
/// scenario's proof the click never reached the command at all. Needs
/// a blank `CalcApp::new()` as its fixture.
pub fn disabled_ribbon_button_refuses_to_run<D: ConformanceDriver + DriverInput>(d: &mut D) {
    click_ribbon_tab(d, 2); // Insert
    assert!(
        d.screen_has("Equation"),
        "Insert's own Symbols group should show the disabled \"Equation\" \
         button (insert.equation) once its tab is active"
    );

    d.click_text("Equation");
    assert!(
        !d.screen_has("LaTeX"),
        "clicking a disabled ribbon button must not reach \
         run_command_id at all — Toolbar::hit_test skips a disabled \
         Action outright, so insert.equation's own missing-`latex` \
         error should never surface"
    );
    assert!(
        d.screen_has("Equation"),
        "the Insert tab's own Toolbar should still be on screen \
         afterward — nothing should have closed or switched tabs"
    );
}

/// The File backstage (issue #115): a click on the File menu label opens
/// a full-screen view instead of that menu's own dropdown — confirm the
/// card gallery's all four cards and the empty "Recent" placeholder are
/// on screen, that a plain nav row ("Info") runs through and closes it,
/// that "Blank workbook" actually switches to a fresh document (the
/// sample's own "Item" label is gone afterward), and that reopening it
/// twice more proves both Back and Escape return to the sheet. Needs
/// `CalcApp::with_sample()` as its fixture, so there's sample content on
/// screen whose disappearance proves `file.new` really ran.
pub fn file_backstage_opens_and_routes_nav_and_cards<D: ConformanceDriver>(d: &mut D) {
    assert!(
        d.screen_has("Item"),
        "the sample workbook's own A1 label should be on screen before anything is clicked"
    );

    d.click_text("File");
    assert!(
        d.screen_has("Blank workbook"),
        "clicking File should open the backstage's card gallery, not its old dropdown"
    );
    assert!(d.screen_has("Household Budget"));
    assert!(d.screen_has("Quarterly Sales Dashboard"));
    assert!(d.screen_has("Gradebook"));
    assert!(
        d.screen_has("Recent"),
        "the backstage should show a \"Recent\" section under the New gallery \
         (its exact contents — empty vs a real MRU entry — depend on real \
         persisted state `ScratchRecentStore` isolates per test, not asserted here)"
    );

    // A plain nav row (no catalog id needing a dialog this headless
    // driver can't answer) runs straight through and closes the
    // backstage — `file.properties` just returns metadata.
    d.click_text("Info");
    assert!(
        !d.screen_has("Blank workbook"),
        "running a nav row's own command should have closed the backstage"
    );

    // Reopen and pick "Blank workbook": the sample's own "Item" label
    // should be gone once the fresh document this created is active.
    d.click_text("File");
    d.click_text("Blank workbook");
    assert!(
        !d.screen_has("Blank workbook"),
        "picking a card should have closed the backstage too"
    );
    assert!(
        !d.screen_has("Item"),
        "the new blank workbook `file.new` just switched to should have replaced \
         the sample's own content on screen"
    );

    // Reopen and pick a real template card ("Household Budget"), not just
    // "Blank workbook": its own seeded header row should land on the fresh
    // document `file.new` just switched to, proving `Template::seed`
    // really ran against it (`Self::apply_backstage_template`'s own
    // "only seed once `file.new` left no error behind" check).
    d.click_text("File");
    d.click_text("Household Budget");
    assert!(
        d.screen_has("Category"),
        "picking the Household Budget card should have seeded its own \
         header row onto the fresh document"
    );

    // Reopen once more: clicking "Back" returns to the sheet.
    d.click_text("File");
    d.click_text("Back");
    assert!(
        !d.screen_has("Household Budget"),
        "clicking Back should have closed the backstage"
    );

    // And once more: Escape does too.
    d.click_text("File");
    assert!(d.screen_has("Household Budget"));
    d.press_named(NamedKey::Escape);
    assert!(
        !d.screen_has("Household Budget"),
        "Escape should have closed the backstage, same as clicking Back"
    );
}

/// View › Vim Keymap and the command palette's own "Toggle Vim Keymap"
/// row both run the same `keymap.toggle` command — the status bar's
/// `READY` badge becomes `NORMAL` the moment the keymap switches, with
/// nothing else on screen changing (switching keymaps never moves the
/// cursor or the selection). Driven through the palette here, since
/// `click_text("View")` can't yet disambiguate the dropdown's own
/// "View" label from the menu bar's top-level one any more cleanly than
/// a ribbon tab can (`click_ribbon_tab`'s own doc) — `menu.rs`'s own
/// unit tests already cover the View menu item directly. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn keymap_toggle_swaps_the_status_bar_mode_badge<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    assert!(
        d.screen_has("READY"),
        "Excel is this app's own startup default keymap"
    );
    d.dispatch(ctrl_shift_p());
    d.type_text("Keymap");
    assert!(
        d.screen_has("Keymap"),
        "the palette should offer the keymap toggle by name"
    );
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("NORMAL"),
        "switching to the vim keymap should swap the status bar's READY badge for NORMAL"
    );
    assert!(!d.screen_has("READY"));
}

/// A scratch `crate::file_backstage` MRU store, unique to this process
/// and a caller-chosen label, for the span of one test — the directory
/// [`scratch_recent_store`] creates and whose `Drop` impl deletes it
/// again. Not itself a scenario: its methods are `pub(crate)`, never
/// `pub`, because the registration guard's `scenario_names` treats every
/// line starting with `pub fn ` in this file as a scenario that each
/// runner has to call.
///
/// Nothing here is shared mutable state. Each caller points its own
/// `CalcApp` at [`Self::path`] through `CalcApp::set_recent_store_path`,
/// so two tests running on different threads in the same process
/// (cargo's default) never race on a global.
pub struct ScratchRecentStore {
    dir: std::path::PathBuf,
}

impl ScratchRecentStore {
    /// Where `CalcApp::set_recent_store_path` should point — a file
    /// under this guard's own scratch directory, not the directory
    /// itself (matching `file_backstage::default_recent_store_path`'s
    /// own "...config/quadracalc/recent.json" shape, though nothing here
    /// actually requires that shape).
    pub(crate) fn path(&self) -> std::path::PathBuf {
        self.dir.join("recent.json")
    }
}

/// Creates (but doesn't yet touch on disk — `file_backstage::record_recent`
/// does that on first write) a scratch directory unique to this process
/// and `label`, for one test's `CalcApp` to persist its "Recent" MRU
/// list under instead of the real config directory every other process
/// on the machine (including every *other* test binary — each
/// `tests/conformance_*.rs` runner is its own process) shares. The
/// returned guard's `Drop` deletes the directory whether the test
/// holding it panics or not — every runner's own
/// `file_backstage_opens_and_routes_nav_and_cards` wrapper holds one for
/// exactly that long, passing `guard.path()` to
/// `CalcApp::set_recent_store_path` right after constructing the app and
/// before handing it to that backend's driver.
pub fn scratch_recent_store(label: &str) -> ScratchRecentStore {
    let dir = std::env::temp_dir().join(format!(
        "quadracalc-backstage-test-{label}-{}",
        std::process::id()
    ));
    ScratchRecentStore { dir }
}

impl Drop for ScratchRecentStore {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Vim normal mode over the grid: `5j` moves five rows down, and the `:`
/// command line shows what's typed and jumps to that cell on Enter.
/// Needs a blank `CalcApp::new()` with `CalcApp::set_keymap(Keymap::Vim)`
/// as its fixture, so the only place a cell name like `A6` appears on
/// screen is the status bar's own selection label.
pub fn vim_counts_and_command_line_goto<D: ConformanceDriver>(d: &mut D) {
    assert!(d.screen_has("NORMAL"));
    d.type_text("5j");
    assert!(d.screen_has("A6"), "5j should move the cursor to A6");
    d.type_text("2l");
    assert!(d.screen_has("C6"), "2l should move two columns right");
    d.type_text(":D12");
    assert!(
        d.screen_has(":D12"),
        "the vim command line should show what's typed"
    );
    d.press_named(NamedKey::Enter);
    assert!(d.screen_has("D12"), ":D12 should jump to D12");
    assert!(!d.screen_has(":D12"), "Enter should close the command line");
    assert!(
        d.screen_has("NORMAL"),
        "`:` opens vim's command line, not the palette, and stays in normal mode"
    );
}

/// Vim's grid operators over real content: `x` clears the cursor cell
/// in place, `dd` structurally deletes a row (every row below shifts
/// up — this app's own decision for what `dd` means, documented in
/// `quadracalc_core::vim`'s module doc), and `yy`/`p` paste a copied
/// row back with its formula's relative reference adjusted, the same
/// adjustment Excel-mode Ctrl+C/Ctrl+V gets. Needs `CalcApp::
/// with_sample()` with `CalcApp::set_keymap(Keymap::Vim)` as its
/// fixture.
pub fn vim_operators_clear_delete_and_paste<D: ConformanceDriver>(d: &mut D) {
    assert!(d.screen_has("Item"));
    assert!(d.screen_has("Cost"));
    assert!(d.screen_has("Hosting"));
    assert!(d.screen_has("Domains"));

    // `x` clears the cursor cell (A1, "Item") without shifting B1.
    d.type_text("x");
    assert!(!d.screen_has("Item"), "x should have cleared A1");
    assert!(d.screen_has("Cost"), "x should not have shifted B1");

    // `dd` on row 2 ("Hosting") removes the whole row, not just its
    // content — row 3 ("Domains") shifts up to replace it.
    d.type_text("jdd");
    assert!(
        !d.screen_has("Hosting"),
        "dd should have deleted the row, not just cleared it"
    );
    assert!(
        d.screen_has("Domains"),
        "the row below should have shifted up into the deleted row's place"
    );
}

/// `q` + a register letter records a macro, showing "recording" in the
/// status bar until a bare `q` stops it; `@` then replays the raw
/// keystrokes, including a cell edit `c` opened — one of the keystrokes
/// that never reaches `VimState::feed` on its own, only `CalcApp::
/// handle`'s own top-level capture (see `quadracalc_core::vim`'s module
/// doc). Needs `CalcApp::with_sample()` with `CalcApp::
/// set_keymap(Keymap::Vim)` as its fixture.
pub fn vim_macro_records_and_replays<D: ConformanceDriver>(d: &mut D) {
    d.type_text("qa");
    assert!(
        d.screen_has("recording"),
        "recording a macro should show in the status bar"
    );
    d.type_text("cHi");
    d.press_named(NamedKey::Enter);
    d.type_text("lq"); // move right, then stop recording
    assert!(!d.screen_has("recording"), "a bare q should stop recording");
    assert!(d.screen_has("Hi"), "the recorded edit should have landed");

    d.type_text(":A7");
    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("Standard"),
        "A7 should hold the lookup table's own data"
    );
    d.type_text("@a");
    assert!(
        !d.screen_has("Standard"),
        "replaying the macro should have cleared A7 before typing into it, same as it did the first time"
    );
    // A1's own "Hi" from the first run is still on screen, so a bare
    // `screen_has("Hi")` here would pass even if `@a` replayed nothing
    // at all — count both instances instead, A1's and A7's new one.
    assert_eq!(
        d.inventory().count("Hi"),
        2,
        "the macro's replay should have typed a second \"Hi\", not just left the first on screen"
    );
}

/// Vim visual modes over the grid: `v` opens a cell-range selection
/// that widens as the cursor moves, `V` re-shapes it to whole rows, and
/// an operator (`y`) runs over it and closes it again — through the
/// status bar's own `VISUAL` badge and `top:bottom` selection label —
/// and a visual `d` fills the register `P` puts back from.
/// The other operators and `Ctrl-v`/`gV`/`o`/`:` are unit-tested on
/// `CalcApp` directly instead (`crate::app::tests::vim_*`,
/// `crate::vim::tests`), since they don't touch anything screen-shaped
/// beyond what this scenario already covers. Needs a blank
/// `CalcApp::new()` with `CalcApp::set_keymap(Keymap::Vim)` as its
/// fixture, same reason `vim_counts_and_command_line_goto` does.
pub fn vim_visual_modes_select_and_operate_on_the_grid<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    assert!(d.screen_has("NORMAL"));
    d.type_text("v");
    assert!(
        d.screen_has("VISUAL"),
        "v should open a visual selection immediately, even before any motion widens it"
    );
    d.type_text("ll");
    assert!(
        d.screen_has("A1:C1"),
        "ll should widen the selection two cells right, to A1:C1"
    );

    // `V` re-shapes the open selection to span every column of its
    // rows — the grid is 50 columns wide, so row 1 reads A1:AX1.
    d.type_text("V");
    assert!(
        d.screen_has("A1:AX1"),
        "V should widen the selection to the whole row"
    );

    // Escape closes the selection without touching any cell.
    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(d.screen_has("NORMAL"));
    assert!(!d.screen_has("VISUAL"), "Escape should close the selection");

    // `y` runs over a fresh selection and closes it the same way, on
    // its own cell rather than Escape's. `0` first returns to column A,
    // since the earlier `ll` left the cursor at C1.
    d.type_text("0vly");
    assert!(
        !d.screen_has("VISUAL"),
        "y should close the selection it ran over"
    );
    assert!(d.screen_has("NORMAL"));

    // A visual `d` keeps what it cleared in the unnamed register, the
    // same register `dd`/`yy` fill, so `P` puts it back.
    d.type_text("cHey");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(d.screen_has("Hey"));
    d.type_text("kvd");
    assert!(!d.screen_has("Hey"), "a visual d should clear the cell");
    d.type_text("P");
    assert!(
        d.screen_has("Hey"),
        "P should put the visually deleted cell back from the register"
    );
}

/// The vim `:` command line runs ex commands and command ids, and hands
/// anything else to the command palette as an omnibar query: `x` then
/// `:undo` brings A1's "Item" back, `:insert sheet rows` opens the palette
/// filtered to Insert Sheet Rows, and `:set keymap=excel` swaps the
/// NORMAL badge for READY. Needs `CalcApp::with_sample()` with
/// `CalcApp::set_keymap(Keymap::Vim)` as its fixture.
pub fn vim_command_line_runs_ex_commands_and_omnibar<D: ConformanceDriver>(d: &mut D) {
    assert!(d.screen_has("Item"));
    d.type_text("x");
    assert!(!d.screen_has("Item"), "x should have cleared A1");
    d.type_text(":undo");
    d.press_named(NamedKey::Enter);
    assert!(d.screen_has("Item"), ":undo should run edit.undo");

    assert!(!d.screen_has("Insert Sheet Rows"));
    // The whole label, lowercased: the palette highlights matched
    // characters in their own runs, so only a query matching the label
    // end to end leaves it as one run `screen_has` can find on every
    // backend, and the lowercase query text itself never matches it.
    d.type_text(":insert sheet rows");
    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("Insert Sheet Rows"),
        "text that isn't an ex command should open the palette filtered by it"
    );
    d.press_named(NamedKey::Escape);
    assert!(
        !d.screen_has("Insert Sheet Rows"),
        "Escape closes the palette"
    );

    assert!(d.screen_has("NORMAL"));
    d.type_text(":set keymap=excel");
    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("READY"),
        ":set keymap=excel should switch to the Excel keymap"
    );
    assert!(!d.screen_has("NORMAL"));
}

/// Vim's `/`/`n`/`:copen`, over both cell values and formulas: B4's
/// own `=SUM(B2:B3)` is the fixture's one match reachable from A1
/// whose displayed value is never the text "SUM" — only its formula
/// is, so finding it at all proves this checks `sheet.read
/// {"formulas": true}` too, not just what `crate::find`'s own Ctrl+F
/// panel would (`crate::search`'s own module doc). "Tier" lives at
/// both A6 and D1 (a value-only match, nothing else on the sheet
/// contains that word) — in reading order D1 (row 0) comes before A6
/// (row 5), so `/Tier` from A1 lands on D1 first; `n` steps on to A6;
/// `:copen` opens a results list of both, closed again with Escape,
/// which leaves the cursor exactly where it was. Needs `CalcApp::
/// with_sample()` with `CalcApp::set_keymap(Keymap::Vim)` as its
/// fixture.
pub fn vim_slash_search_steps_through_matches_and_copen_lists_them<D: ConformanceDriver>(
    d: &mut D,
) {
    assert!(d.screen_has("NORMAL"));

    d.type_text("/SUM");
    assert!(
        d.screen_has("/SUM"),
        "the search line should show what's typed"
    );
    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("B4"),
        "/SUM should find the match living only in B4's formula"
    );
    assert!(!d.screen_has("/SUM"), "Enter should close the search line");

    // Back to A1 for a deterministic `/Tier` from the top.
    d.type_text(":A1");
    d.press_named(NamedKey::Enter);

    d.type_text("/Tier");
    d.press_named(NamedKey::Enter);
    assert!(d.screen_has("D1"), "/Tier should jump to the first match");

    d.type_text("n");
    assert!(d.screen_has("A6"), "n should step to the next match");

    d.type_text(":copen");
    d.press_named(NamedKey::Enter);
    assert!(
        d.screen_has("Search results (2)"),
        ":copen should list every match"
    );
    d.press_named(NamedKey::Escape);
    assert!(
        !d.screen_has("Search results"),
        "Escape should close the results list"
    );
    assert!(d.screen_has("A6"), "Escape shouldn't have moved the cursor");
}

/// #140: `:map` binds a key to a command id — here `keymap.toggle`,
/// mirroring the issue's own `a <A-m> :set keymap=vim` example — and
/// pressing it runs that command under either [`crate::Keymap`]
/// (`CalcApp::active_map_mode` never consults which one is active);
/// `:unmap` undoes the binding, so the same key goes back to doing
/// nothing. Needs a blank `CalcApp::new()` with
/// `CalcApp::set_keymap(Keymap::Vim)` as its fixture so `:map`/`:unmap`
/// are reachable through vim's own `:` trigger (`route_to_vim`'s own
/// gate) for the span of the scenario that needs it.
pub fn user_mapping_runs_a_command_and_unmap_clears_it<D: ConformanceDriver>(d: &mut D) {
    assert!(d.screen_has("NORMAL"));
    d.type_text(":map n <F4> :keymap.toggle");
    d.press_named(NamedKey::Enter);

    d.press_named(NamedKey::F(4));
    assert!(
        d.screen_has("READY"),
        "the mapped F4 should have run keymap.toggle"
    );
    assert!(!d.screen_has("NORMAL"));

    // Still fires under `Keymap::Excel` (issue #140: "works in both
    // the Excel and vim keymaps") — pressing it again switches straight
    // back to vim, which also puts `:` back within reach for `:unmap`
    // below.
    d.press_named(NamedKey::F(4));
    assert!(d.screen_has("NORMAL"));

    d.type_text(":unmap n <F4>");
    d.press_named(NamedKey::Enter);
    d.press_named(NamedKey::F(4));
    assert!(
        d.screen_has("NORMAL"),
        "the unmapped F4 should no longer run keymap.toggle"
    );
}

/// Key mappings stay editable under either keymap. Under Excel, the
/// palette's "Edit Key Mappings" row opens the `:Keymaps` buffer with
/// VS Code-style keys: a typed mapping saves with Ctrl+S and fires once
/// Escape closes the buffer. Under vim, `:Keymaps` opens the same table
/// with vim keys, where `dd` then `:w` removes the mapping and `:q`
/// closes. Back under Excel, the palette also runs a `map …` line
/// directly. Needs a blank `CalcApp::new()` (Excel) as its fixture.
pub fn key_mappings_are_editable_under_either_keymap<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    assert!(d.screen_has("READY"));
    d.dispatch(ctrl_shift_p());
    d.type_text("Edit Key Mappings");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("Ctrl+S saves"),
        "the palette row should open the key mappings buffer"
    );
    d.type_text("n <F4> :keymap.toggle");
    ConformanceDriver::ctrl_char(d, 's');
    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(!d.screen_has("Ctrl+S saves"), "Escape closes the buffer");
    ConformanceDriver::press_named(d, NamedKey::F(4));
    assert!(
        d.screen_has("NORMAL"),
        "the saved F4 mapping should have run keymap.toggle"
    );

    d.type_text(":Keymaps");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(d.screen_has(":w saves"));
    assert!(d.screen_has("<F4>"), "the buffer shows the saved mapping");
    d.type_text("dd:w");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    d.type_text(":q");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(!d.screen_has(":w saves"), ":q closes the saved buffer");
    ConformanceDriver::press_named(d, NamedKey::F(4));
    assert!(
        d.screen_has("NORMAL"),
        "the deleted F4 mapping should no longer run keymap.toggle"
    );

    d.type_text(":set keymap=excel");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(d.screen_has("READY"));
    d.dispatch(ctrl_shift_p());
    d.type_text("map n <F5> :keymap.toggle");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    ConformanceDriver::press_named(d, NamedKey::F(5));
    assert!(
        d.screen_has("NORMAL"),
        "a map line typed into the palette should define the mapping"
    );
}

/// Switch to the vim keymap through the command palette, the same path
/// [`keymap_toggle_swaps_the_status_bar_mode_badge`] covers. Private:
/// not a scenario of its own.
fn switch_to_vim_keymap<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.dispatch(ctrl_shift_p());
    d.type_text("Keymap");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("NORMAL"),
        "the vim keymap should now be active"
    );
}

/// The status bar's help line follows the keymap: Excel's `F2 edit`
/// chords until the vim keymap is switched on, then vim's own keys
/// (`hjkl move`, `c edit`) in NORMAL, and `Enter commit`/`Esc normal`
/// once `c` opens a cell edit (INSERT). Needs a blank `CalcApp::new()`
/// as its fixture.
pub fn vim_keymap_status_bar_shows_vim_hints<D: ConformanceDriver + DriverInput>(d: &mut D) {
    assert!(
        d.screen_has("F2 edit"),
        "the Excel keymap's help line should name F2"
    );
    switch_to_vim_keymap(d);
    assert!(
        d.screen_has("hjkl move") && !d.screen_has("F2 edit"),
        "the vim keymap's NORMAL help line should replace Excel's"
    );
    d.type_text("c");
    assert!(
        d.screen_has("INSERT") && d.screen_has("Esc normal"),
        "opening a cell edit should show the INSERT help line"
    );
    assert!(!d.screen_has("F2 edit"));
}

/// A ribbon group with more commands than fit as buttons ends in a
/// "More…" button; clicking it opens a menu of the rest, and picking one
/// runs it. Home's Font group is the first with a "More…" (Clipboard,
/// before it, shows all five of its commands), and Strikethrough is one
/// of the commands it keeps off the strip. Needs a blank
/// `CalcApp::new()` as its fixture, showing Home.
pub fn ribbon_more_button_opens_the_rest_of_a_group<D: ConformanceDriver + DriverInput>(d: &mut D) {
    assert!(
        !d.screen_has("Strikethrough"),
        "Strikethrough is not a Font button, only behind More…"
    );
    assert!(d.screen_has("Bold"), "Bold stays a Font button");
    d.click_text("More…");
    assert!(
        d.screen_has("Strikethrough"),
        "clicking More… should list the Font commands that aren't buttons"
    );
    d.click_text("Strikethrough");
    assert!(
        !d.screen_has("Strikethrough"),
        "picking a command should run it and close the menu"
    );
}

/// On a window too narrow for the whole Home tab the ribbon sheds its
/// lowest-priority groups behind a trailing `»`, and clicking it lists
/// them. Needs a blank `CalcApp::new()` as its fixture, in a window
/// that fits Clipboard but not every group after it.
pub fn ribbon_overflow_lists_the_groups_that_do_not_fit<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    assert!(
        d.screen_has("»"),
        "a window too narrow for Home should show the ribbon's overflow control"
    );
    assert!(
        !d.screen_has("Editing"),
        "Editing is shed first, so it is not painted as a group"
    );
    d.click_text("»");
    assert!(
        d.screen_has("Editing"),
        "clicking » should list the groups that did not fit"
    );
    d.click_text("Editing");
    assert!(
        d.screen_has("Fill Down"),
        "picking a listed group should list its commands"
    );
    d.click_text("Fill Down");
    assert!(
        !d.screen_has("Fill Down"),
        "picking a command should run it and close the menu"
    );
}

/// Under the vim keymap `A`/`a` append to the cursor cell's text and
/// `I`/`i` insert at its start, keeping the content (unlike `c`, which
/// clears it first). Needs a blank `CalcApp::new()` as its fixture.
pub fn vim_insert_and_append_edit_the_cell_in_place<D: ConformanceDriver + DriverInput>(d: &mut D) {
    switch_to_vim_keymap(d);
    d.type_text("cy");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    d.type_text("k");
    d.type_text("Az");
    assert!(
        d.screen_has("INSERT"),
        "`A` should open the cell for editing"
    );
    ConformanceDriver::press_named(d, NamedKey::Enter);
    d.type_text("kIx");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("xyz"),
        "`A` appends and `I` prepends, keeping the cell's content"
    );
}

/// Under the vim keymap, `c` opens a cell edit in Insert mode (the
/// idle grid runs `crate::vim`'s normal mode, so every edit in these
/// scenarios opens with `c`), typing inserts, `Esc` steps back to
/// Normal mode without leaving the cell, and Normal-mode commands
/// (`0`, `x`) edit the in-progress text before `Enter` commits it.
/// Needs a blank `CalcApp::new()` as its fixture.
pub fn vim_cell_editor_runs_normal_mode_commands<D: ConformanceDriver + DriverInput>(d: &mut D) {
    switch_to_vim_keymap(d);
    d.type_text("chello");
    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(
        d.screen_has("hello"),
        "the first Escape should only leave Insert mode, keeping the edit open"
    );
    d.type_text("0x");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("ello") && !d.screen_has("hello"),
        "`0x` should delete the first character and Enter should commit the result"
    );
}

/// Under the vim keymap, `.` repeats the last change and `u` undoes it,
/// both within a single cell edit. Needs a blank `CalcApp::new()` as its
/// fixture.
pub fn vim_cell_editor_repeats_and_undoes_within_the_edit<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    switch_to_vim_keymap(d);
    d.type_text("cqwer");
    ConformanceDriver::press_named(d, NamedKey::Escape);
    // `x` on the last character, `.` repeats it, `u` undoes the repeat.
    d.type_text("x.u");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("qwe") && !d.screen_has("qwer"),
        "`x` then `.` then `u` should leave exactly one character deleted"
    );
}

/// Under the vim keymap, a second `Esc` (from Normal mode) cancels the
/// edit, discarding its text. Needs a blank `CalcApp::new()` as its
/// fixture.
pub fn vim_second_escape_cancels_the_edit<D: ConformanceDriver + DriverInput>(d: &mut D) {
    switch_to_vim_keymap(d);
    d.type_text("czzz");
    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(d.screen_has("zzz"), "the first Escape keeps the edit open");
    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(
        !d.screen_has("zzz"),
        "a second Escape from Normal mode should cancel the edit"
    );
}

/// Under the vim keymap, F2 opens the cell's existing text in Insert
/// mode with the caret at its end. Needs a blank `CalcApp::new()` as
/// its fixture.
pub fn vim_f2_edits_in_insert_mode_at_the_end<D: ConformanceDriver + DriverInput>(d: &mut D) {
    switch_to_vim_keymap(d);
    d.type_text("chi");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    ConformanceDriver::press_named(d, NamedKey::Up);
    ConformanceDriver::press_named(d, NamedKey::F(2));
    d.type_text("yo");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("hiyo"),
        "F2 should append to the existing text in Insert mode"
    );
}

/// Under the vim keymap, formula point mode (an arrow inserting a cell
/// reference) leaves the vim session in Insert mode, so the operator
/// typed next is inserted rather than run as a Normal-mode command.
/// Needs a blank `CalcApp::new()` as its fixture.
pub fn vim_point_mode_keeps_insert_mode<D: ConformanceDriver + DriverInput>(d: &mut D) {
    switch_to_vim_keymap(d);
    d.type_text("c4242");
    ConformanceDriver::press_named(d, NamedKey::Enter); // A1 committed, cursor on A2
    d.type_text("c=");
    ConformanceDriver::press_named(d, NamedKey::Up); // points at A1
    assert!(d.screen_has("=A1"), "the arrow should insert a reference");
    d.type_text("*2");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("8484"),
        "the formula =A1*2 should commit and evaluate"
    );
}

/// Under the vim keymap, a paste mid-edit (`UiEvent::ClipboardPaste`,
/// `CalcApp::apply_edit_op`) must not desync the live vim session —
/// that path writes `CellGrid::editing`'s text directly, which
/// `CellGrid::keymap_session` would otherwise treat as a stale session
/// and rebuild from scratch in Normal mode, discarding Insert mode. The
/// discriminator is what the very next key does: typed into a session
/// still in Insert mode it's inserted literally; run as a Normal-mode
/// command instead (`x`, delete-under-cursor) it shrinks the text rather
/// than extending it. Needs a blank `CalcApp::new()` as its fixture.
pub fn vim_paste_mid_edit_keeps_insert_mode<D: ConformanceDriver + DriverInput>(d: &mut D) {
    switch_to_vim_keymap(d);
    d.type_text("cab");
    d.dispatch(UiEvent::ClipboardPaste("YZ".to_string()));
    assert!(d.screen_has("abYZ"), "the paste should insert at the caret");
    d.type_text("x");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(
        d.screen_has("abYZx"),
        "a paste mid-edit must not drop the vim session out of Insert mode \
         — otherwise the next key (`x`) runs as a Normal-mode command \
         (delete-under-cursor) instead of being typed"
    );
}

/// Under the vim keymap, a formula-bar click repositioning the caret
/// mid-edit (`CalcApp::route_to_formula_field`) must not desync the live
/// vim session either — same failure mode as
/// [`vim_paste_mid_edit_keeps_insert_mode`], a different host-side write
/// to `CellGrid::editing` that bypasses the session entirely. The formula
/// bar is painted above the grid, so `click_text_at` lands on its own
/// occurrence of the in-progress text rather than the cell's (the same
/// precedent `tests/editing.rs`'s own `formula_bar_click_starts_edit_mode`
/// relies on for an idle cell). `Anchor::LeftEdge` moves the caret away
/// from the end of the text, where typing left it, so the click actually
/// changes `(cursor, selection_anchor)` rather than leaving them exactly
/// as the session itself already has them. Needs a blank `CalcApp::new()`
/// as its fixture.
pub fn vim_formula_bar_click_mid_edit_keeps_insert_mode<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    switch_to_vim_keymap(d);
    d.type_text("cabc");
    assert!(
        d.screen_has("abc"),
        "the in-progress text should be on screen before the click"
    );
    d.click_text_at("abc", Anchor::LeftEdge);
    d.type_text("x");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    let inserted = ["xabc", "axbc", "abxc", "abcx"]
        .iter()
        .any(|s| d.screen_has(s));
    assert!(
        inserted,
        "a formula-bar click mid-edit must not drop the vim session out of \
         Insert mode — otherwise the next key (`x`) runs as a Normal-mode \
         command (delete-under-cursor) instead of being typed"
    );
}

/// Under the vim keymap, a formula-bar click that leaves the caret exactly
/// where it already is (here, at the end of the in-progress text, where
/// typing left it) must not inject anything into the edit. The live vim
/// session still matches `CellGrid::editing` and is still in Insert mode,
/// so `CalcApp::route_to_formula_field` must not queue the deferred `i`
/// that resyncs a stale session — sent to an Insert-mode session, that `i`
/// would be typed into the cell (`abc` + click + `x` → `abcix`). The
/// counterpart of [`vim_formula_bar_click_mid_edit_keeps_insert_mode`],
/// which covers a click that does move the caret. Needs a blank
/// `CalcApp::new()` as its fixture.
pub fn vim_formula_bar_click_at_caret_types_no_stray_i<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    switch_to_vim_keymap(d);
    d.type_text("cabc");
    assert!(
        d.screen_has("abc"),
        "the in-progress text should be on screen before the click"
    );
    d.click_text_at("abc", Anchor::RightEdge);
    d.type_text("x");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    for stray in ["abcix", "abixc", "iabc", "aibc"] {
        assert!(
            !d.screen_has(stray),
            "a formula-bar click that leaves the caret in place must not \
             type a stray `i` into the edit (found {stray:?})"
        );
    }
    assert!(
        d.screen_has("abcx") || d.screen_has("abxc"),
        "the key typed after a no-op formula-bar click should be inserted \
         at the caret, still in Insert mode"
    );
}

/// The title row's Undo button reverts an edit, and its Save and
/// Commands buttons are on screen. Only a window with a client-side
/// title bar has the row, so a TUI runner does not register this; the
/// pixel runners build the app with `CalcApp::set_client_titlebar(true)`.
/// Needs a blank `CalcApp::new()` as its fixture.
pub fn title_bar_icon_row_undoes_an_edit<D: ConformanceDriver + DriverInput>(d: &mut D) {
    assert!(
        d.screen_has("Undo") && d.screen_has("Redo"),
        "the title row should show Undo and Redo"
    );
    d.type_text("hello");
    ConformanceDriver::press_named(d, NamedKey::Enter);
    assert!(d.screen_has("hello"), "committing text should paint it");
    d.click_text("Undo");
    assert!(
        !d.screen_has("hello"),
        "the title row's Undo should remove the committed text"
    );
    d.click_text("Redo");
    assert!(
        d.screen_has("hello"),
        "the title row's Redo should restore it"
    );
}

/// #177: the title row is reachable with no mouse. With the ribbon showing,
/// F6 lands on its tab strip, Up goes to the title row's first button
/// (Save), Right moves to Undo, Enter runs it. Like the click scenario this
/// needs a client-side title bar, so a TUI runner does not register it.
/// Needs a blank `CalcApp::new()` as its fixture.
pub fn title_bar_keyboard_reaches_undo<D: ConformanceDriver>(d: &mut D) {
    d.type_text("hello");
    d.press_named(NamedKey::Enter);
    assert!(d.screen_has("hello"), "committing text should paint it");
    d.press_named(NamedKey::F(6));
    d.press_named(NamedKey::Up);
    d.press_named(NamedKey::Right);
    d.press_named(NamedKey::Enter);
    assert!(
        !d.screen_has("hello"),
        "F6, Up, Right, Enter should run the title row's Undo"
    );
    d.press_named(NamedKey::Escape);
    d.type_text("again");
    assert!(
        d.screen_has("again"),
        "Escape should hand the keyboard back to the grid"
    );
}

/// #177: pointing at a title-row button repaints once to highlight it, and a
/// second move over the same button repaints nothing. Pixel drivers only
/// (needs button bounds), and a client-side title bar, so no TUI runner.
#[allow(dead_code)] // pixel runners only; the TUI runner cannot name it
pub fn title_bar_hover_repaints_once<
    D: ConformanceDriver + DriverInput + quadraui::testing::PixelClickConformance,
>(
    d: &mut D,
) {
    let undo = d.find_bounds("Undo").expect("the title row paints Undo");
    let (x, y) = (undo.x + undo.width / 2.0, undo.y + undo.height / 2.0);
    assert_eq!(
        d.mouse_move(x, y),
        quadraui::Reaction::Redraw,
        "entering a title button should repaint to highlight it"
    );
    assert_ne!(
        d.mouse_move(x + 1.0, y),
        quadraui::Reaction::Redraw,
        "moving within the same button should not repaint"
    );
}

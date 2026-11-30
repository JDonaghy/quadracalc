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
//! pixel geometry.
//!
//! This file is included via `#[path = "conformance/mod.rs"]` rather than
//! living directly under `tests/`, so Cargo never treats it as its own
//! integration-test binary (it has no `#[test]`s of its own) — only the
//! two thin runner files that `mod` it do.
//!
//! [`open_menu_and_quit`] is the menu-bar scenario — added once the menu
//! itself landed; issue #27's own review correctly found no menu bar to
//! drive yet when this file was first written.

use quadraui::testing::{ConformanceDriver, DriverInput};
use quadraui::{Key, Modifiers, MouseButton, NamedKey, UiEvent};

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

/// Open the File menu by clicking its label, confirm the dropdown's real
/// catalog items are on screen, then click Quit. Needs a blank
/// `CalcApp::new()` as its fixture. Only `ConformanceDriver` itself —
/// `click_text`/`screen_has`/`exited` are all declared there, none on
/// `DriverInput`, so no ambiguity to fully-qualify against the way
/// `copy_cut_paste`/`switch_sheets` above have to.
pub fn open_menu_and_quit<D: ConformanceDriver>(d: &mut D) {
    assert!(
        d.screen_has("File"),
        "the menu bar's own top-level labels should be visible before anything is clicked"
    );

    d.click_text("File");
    assert!(
        d.screen_has("Quit"),
        "clicking File should open its dropdown, with the Quit item it has no catalog \
         counterpart for (see crate::menu's own doc) visible on screen"
    );
    assert!(
        d.screen_has("Save"),
        "the dropdown should also show a real catalog item, not just the appended Quit"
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
/// items) is what's on screen first, open that group's submenu and
/// confirm a nested item is now visible, then switch to the Clipboard
/// group and confirm its accelerator hint renders. `AppMenu`'s submenu
/// state machine is backend-neutral (same as [`open_menu_and_quit`]'s
/// dispatch), so this runs against every driver, not just `TuiDriver`.
/// Needs a blank `CalcApp::new()` as its fixture.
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

    d.click_text("Font");
    assert!(
        d.screen_has("Bold"),
        "clicking the \"Font\" group should open its submenu, with \"Bold\" (a real \
         catalog item) now visible"
    );

    // Switching to another top-level group closes Font's submenu and
    // opens Clipboard's — "Copy" is one of the few Home ids with a
    // working keyboard shortcut (`shortcut_for` in `crate::menu`), so its
    // row should show the rendered accelerator hint alongside the label.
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
        "the File dropdown should show a real \"Save\" catalog item"
    );

    d.click_text("Save");
    assert!(
        !d.screen_has("nothing to save"),
        "activating Save through the menu with no backing file should open \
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
/// Needs a blank `CalcApp::new()` as its fixture.
pub fn palette_chord_closes_an_open_menu<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.click_text("File");
    assert!(
        d.screen_has("Quit"),
        "clicking File should open its dropdown"
    );

    d.dispatch(ctrl_shift_p());
    assert!(
        d.screen_has("Commands"),
        "Ctrl+Shift+P should open the command palette even with a dropdown open"
    );
    assert!(
        !d.screen_has("Quit"),
        "opening the palette should close the File dropdown"
    );

    ConformanceDriver::press_named(d, NamedKey::Escape);
    assert!(
        !d.screen_has("Quit"),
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
/// `CalcApp::new()` as its fixture.
pub fn backspace_clears_and_starts_editing<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("old");
    ConformanceDriver::press_named(d, NamedKey::Enter); // commits A1, moves to A2
    assert!(
        d.screen_has("old"),
        "the committed text should be on screen before Backspace"
    );

    ConformanceDriver::press_named(d, NamedKey::Up); // back to A1
    ConformanceDriver::press_named(d, NamedKey::Backspace);
    d.type_text("x");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    assert!(
        d.screen_has("x"),
        "Backspace should open an empty edit that \"x\" lands in"
    );
    assert!(
        !d.screen_has("old"),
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

/// Ctrl+G — the shortcut `crate::param_prompt`'s own `edit.goTo` opens.
fn ctrl_g() -> UiEvent {
    UiEvent::KeyPressed {
        key: Key::Char('g'),
        modifiers: Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
        repeat: false,
    }
}

/// Both halves of the catalog-hiding behavior `crate::palette` and
/// `crate::menu` apply, in one scenario: a command that can never do
/// anything useful here is gone from the palette's results and the menu
/// bar entirely, not just shown disabled, while a command that does
/// work stays reachable from both. Needs a blank `CalcApp::new()` as its
/// fixture.
pub fn dead_commands_are_absent_and_working_ones_present<D: ConformanceDriver + DriverInput>(
    d: &mut D,
) {
    // The palette: a query matching only hidden rows ("Merge & Center",
    // "Merge Across", "Merge Cells", "Unmerge Cells" — none of them
    // paint anything `cell_style.rs` maps) comes back with none of them
    // on screen. Checked against each full label rather than the bare
    // query "Merge": the palette's own query box echoes whatever was
    // typed verbatim, so `screen_has("Merge")` alone would trivially
    // pass from that echo even if every one of these rows still showed.
    d.dispatch(ctrl_shift_p());
    d.type_text("Merge");
    for hidden in [
        "Merge & Center",
        "Merge Across",
        "Merge Cells",
        "Unmerge Cells",
    ] {
        assert!(
            !d.screen_has(hidden),
            "{hidden} has no visible effect and should be hidden, not shown disabled"
        );
    }
    ConformanceDriver::press_named(d, NamedKey::Escape);

    // ...while a working command stays reachable, the same row
    // `rename_sheet_from_palette` above already drives.
    d.dispatch(ctrl_shift_p());
    d.type_text("Rename");
    assert!(
        d.screen_has("Rename"),
        "a working command should still show up once typed"
    );
    ConformanceDriver::press_named(d, NamedKey::Escape);

    // The menu bar: Home's own Alignment group hides Wrap Text and the
    // Merge family but keeps Align Left, which `cell_style.rs` does map.
    d.click_text("Home");
    d.click_text("Alignment");
    assert!(
        !d.screen_has("Wrap Text"),
        "Wrap Text has no visible effect and should be hidden from the Alignment group"
    );
    assert!(
        !d.screen_has("Merge"),
        "the Merge family has no visible effect and should be hidden from the Alignment group"
    );
    assert!(
        d.screen_has("Align Left"),
        "Align Left does paint and should stay in the Alignment group"
    );

    // Switching tabs: Data hides Filter (AutoFilter paints no header
    // button and no hidden-row effect either) but keeps Sort A to Z.
    d.click_text("Data");
    assert!(
        !d.screen_has("Filter"),
        "AutoFilter has no visible effect and should be hidden from the Data menu"
    );
    assert!(
        d.screen_has("Sort A to Z"),
        "Sort does reorder rows on screen and should stay in the Data menu"
    );
}

/// Running Sort through its own `crate::param_prompt` (`data.sort`,
/// placed on the Home tab as "Custom Sort") actually reorders the rows
/// on screen, not just accepts the dialog. "Custom Sort" is typed in
/// full because `data.sort` has two catalog placements (Home and Data)
/// that would otherwise tie a bare "sort" query between them; this is
/// the unique label of the one on Home. Needs a blank `CalcApp::new()`
/// as its fixture.
///
/// Verified by clearing the now-top row rather than reading any cell
/// back directly (this harness only offers `screen_has`, not a
/// backend-neutral cell read): if the sort actually ran, A1 holds
/// "apple" and clearing it leaves "banana"/"cherry" on screen; if it
/// silently no-op'd, A1 would still hold "cherry" and clearing it would
/// remove that word instead — the two outcomes are screen-distinguishable.
pub fn sort_from_prompt_orders_rows<D: ConformanceDriver + DriverInput>(d: &mut D) {
    d.type_text("cherry");
    ConformanceDriver::press_named(d, NamedKey::Enter); // A1 = "cherry"
    d.type_text("apple");
    ConformanceDriver::press_named(d, NamedKey::Enter); // A2 = "apple"
    d.type_text("banana");
    ConformanceDriver::press_named(d, NamedKey::Enter); // A3 = "banana"
    assert!(
        d.screen_has("cherry") && d.screen_has("apple") && d.screen_has("banana"),
        "all three values should be on screen before sorting"
    );

    ConformanceDriver::press_named(d, NamedKey::Up);
    ConformanceDriver::press_named(d, NamedKey::Up);
    ConformanceDriver::press_named(d, NamedKey::Up); // back to A1

    d.dispatch(ctrl_shift_p());
    d.type_text("Custom Sort");
    assert!(
        d.screen_has("Custom Sort"),
        "the palette should offer Custom Sort once typed"
    );
    ConformanceDriver::press_named(d, NamedKey::Enter); // opens the prompt

    // Both fields already default to what this needs (order: A to Z,
    // column: A, the active cell's own column) — Tab onto the trailing
    // text field and Enter submits it, the same two-field path
    // `param_prompt`'s own `data_sort_builds_a_nested_keys_array…` unit
    // test exercises.
    ConformanceDriver::press_named(d, NamedKey::Tab);
    ConformanceDriver::press_named(d, NamedKey::Enter);

    assert!(
        d.screen_has("cherry") && d.screen_has("apple") && d.screen_has("banana"),
        "sorting should reorder the values, not lose any of them"
    );

    ConformanceDriver::press_named(d, NamedKey::Delete); // clear A1
    assert!(
        !d.screen_has("apple"),
        "ascending order should have moved \"apple\" to A1, now cleared"
    );
    assert!(
        d.screen_has("banana") && d.screen_has("cherry"),
        "clearing A1 should leave the other two values untouched"
    );
}

/// Ctrl+G opens the Go To prompt (`edit.goTo`, `crate::param_prompt`) and
/// jumping to a cell moves the grid's own cursor there, shown in the
/// name box — not just the engine's own `doc.selection`, which
/// `CalcApp::sync_selection` only ever pushes the other way. Needs a
/// blank `CalcApp::new()` as its fixture.
pub fn go_to_jumps_the_cursor<D: ConformanceDriver + DriverInput>(d: &mut D) {
    assert!(
        !d.screen_has("D40"),
        "D40 shouldn't be the name box's content yet"
    );

    d.dispatch(ctrl_g());
    assert!(d.screen_has("Go To"), "Ctrl+G should open the Go To prompt");

    d.type_text("D40");
    ConformanceDriver::press_named(d, NamedKey::Enter);

    assert!(
        d.screen_has("D40"),
        "the name box should show the cursor's new address"
    );
}

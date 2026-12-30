//! TUI runner for the shared `ConformanceDriver` scenarios (issue #27).
//!
//! Each `#[test]` below is a thin wrapper: build a `TuiDriver` and hand it
//! to the scenario function `tests/conformance/mod.rs` defines once,
//! generic over any `ConformanceDriver`. `quadracalc-gtk`'s
//! `tests/conformance_gtk.rs` runs the exact same functions against
//! `GtkDriver`, and `quadracalc-mac`'s `tests/conformance_mac.rs` runs
//! them against `MacDriver` on a macOS host.
//!
//! This is additive to, not a replacement for, the existing per-file
//! `TuiDriver` tests in `tests/editing.rs`/`clipboard.rs`/`sheets.rs`:
//! those stay as they are where they assert on something TUI-specific
//! (character-grid string matching, tab-index coordinates). These four
//! cover the same flows through the backend-neutral surface instead.

#[path = "conformance/mod.rs"]
mod scenarios;

use quadraui::testing::ConformanceDriver;
use quadraui::tui::testing::TuiDriver;
use quadraui::{Key, Modifiers, NamedKey, UiEvent};

use quadracalc_core::{CalcApp, Keymap, agent};

fn ctrl(c: char) -> UiEvent {
    UiEvent::KeyPressed {
        key: Key::Char(c),
        modifiers: Modifiers {
            ctrl: true,
            ..Default::default()
        },
        repeat: false,
    }
}

fn key_char(c: char) -> UiEvent {
    UiEvent::KeyPressed {
        key: Key::Char(c),
        modifiers: Modifiers::default(),
        repeat: false,
    }
}

fn named(key: NamedKey) -> UiEvent {
    UiEvent::KeyPressed {
        key: Key::Named(key),
        modifiers: Modifiers::default(),
        repeat: false,
    }
}

#[test]
fn tui_commit_a_formula() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 80, 20);
    scenarios::commit_a_formula(&mut driver);
}

#[test]
fn tui_undo_redo() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::undo_redo(&mut driver);
}

#[test]
fn tui_copy_cut_paste() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::copy_cut_paste(&mut driver);
}

#[test]
fn tui_cut_paste() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::cut_paste(&mut driver);
}

#[test]
fn tui_switch_sheets() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 80, 24);
    scenarios::switch_sheets(&mut driver);
}

#[test]
fn tui_open_menu_and_quit() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::open_menu_and_quit(&mut driver);
}

#[test]
fn tui_open_formulas_menu_opens_function_picker() {
    let mut driver = TuiDriver::new(menus_floor(), 80, 20);
    scenarios::open_formulas_menu_opens_function_picker(&mut driver);
}

#[test]
fn tui_home_menu_has_grouped_submenus_with_shortcut_hints() {
    let mut driver = TuiDriver::new(menus_floor(), 80, 20);
    scenarios::home_menu_has_grouped_submenus_with_shortcut_hints(&mut driver);
}

#[test]
fn tui_menu_save_with_no_file_opens_save_as() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::menu_save_with_no_file_opens_save_as(&mut driver);
}

#[test]
fn tui_click_a_format_picker_choice() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 24);
    scenarios::click_a_format_picker_choice(&mut driver);
}

#[test]
fn tui_palette_chord_closes_an_open_menu() {
    let mut driver = TuiDriver::new(menus_floor(), 80, 24);
    scenarios::palette_chord_closes_an_open_menu(&mut driver);
}

#[test]
fn tui_find_steps_through_matches() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 100, 30);
    scenarios::find_steps_through_matches(&mut driver);
}

#[test]
fn tui_replace_all_through_the_find_panel() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::replace_all_through_the_find_panel(&mut driver);
}

#[test]
fn tui_context_menu_clears_a_cell() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 100, 30);
    scenarios::context_menu_clears_a_cell(&mut driver);
}

#[test]
fn tui_wheel_scrolls_the_view_not_the_cursor() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 100, 30);
    scenarios::wheel_scrolls_the_view_not_the_cursor(&mut driver);
}

#[test]
fn tui_double_click_edits_in_place() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 100, 30);
    scenarios::double_click_edits_in_place(&mut driver);
}

#[test]
fn tui_replace_all_only_touches_counted_cells() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 100, 30);
    scenarios::replace_all_only_touches_counted_cells(&mut driver);
}

#[test]
fn tui_find_panel_keeps_its_own_pointer_gestures() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 100, 30);
    scenarios::find_panel_keeps_its_own_pointer_gestures(&mut driver);
}

#[test]
fn tui_shortcuts_work_while_the_find_panel_has_the_keyboard() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::shortcuts_work_while_the_find_panel_has_the_keyboard(&mut driver);
}

#[test]
fn tui_ctrl_q_quits_and_asks_first_with_unsaved_changes() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::ctrl_q_quits_and_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn tui_menu_close_on_a_second_book_leaves_the_first_open() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::menu_close_on_a_second_book_leaves_the_first_open(&mut driver);
}

#[test]
fn tui_quit_with_two_dirty_books_asks_twice() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::quit_with_two_dirty_books_asks_twice(&mut driver);
}

#[test]
fn tui_ctrl_q_quits_a_clean_workbook() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::ctrl_q_quits_a_clean_workbook(&mut driver);
}

#[test]
fn tui_window_close_asks_first_with_unsaved_changes() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::window_close_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn tui_one_wheel_notch_scrolls_three_rows() {
    let mut driver = TuiDriver::new(CalcApp::with_sample().unwrap(), 100, 30);
    scenarios::one_wheel_notch_scrolls_three_rows(&mut driver);
}

#[test]
fn tui_menu_quit_asks_first_with_unsaved_changes() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::menu_quit_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn tui_menu_close_asks_first_with_unsaved_changes() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 30);
    scenarios::menu_close_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn tui_launch_without_path_shows_blank_book() {
    let args = agent::parse_args(std::iter::empty()).unwrap();
    let mut driver = TuiDriver::new(CalcApp::from_args(&args).unwrap(), 80, 20);
    scenarios::launch_without_path_shows_blank_book(&mut driver);
}

#[test]
fn tui_remove_duplicates_reports_count() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::remove_duplicates_reports_count(&mut driver);
}

#[test]
fn tui_delete_clears_selected_range() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::delete_clears_selected_range(&mut driver);
}

#[test]
fn tui_backspace_clears_and_starts_editing() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::backspace_clears_and_starts_editing(&mut driver);
}

#[test]
fn tui_rejected_formula_stays_in_editor() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::rejected_formula_stays_in_editor(&mut driver);
}

#[test]
fn tui_rename_sheet_from_palette() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::rename_sheet_from_palette(&mut driver);
}

#[test]
fn tui_set_column_width_from_palette() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::set_column_width_from_palette(&mut driver);
}

#[test]
fn tui_f2_left_arrow_moves_caret_not_cell() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::f2_left_arrow_moves_caret_not_cell(&mut driver);
}

#[test]
fn tui_typing_then_arrow_still_commits_and_moves() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::typing_then_arrow_still_commits_and_moves(&mut driver);
}

#[test]
fn tui_arrow_pointing_builds_sum_range() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::arrow_pointing_builds_sum_range(&mut driver);
}

#[test]
fn tui_arrow_after_a_value_still_commits() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::arrow_after_a_value_still_commits(&mut driver);
}

/// TUI-only: GTK's native file dialog can't be driven
/// headless (no `gtk::init`, no display — see `quadraui::gtk::testing`'s
/// own module doc), so this exercises `CalcApp::save_as_with_dialog`
/// through `TuiDriver`'s in-canvas `FilePicker` instead, the one place
/// the whole confirm-a-real-path flow can run under test at all. On a
/// brand new book, Ctrl+S opens the save dialog (no file to save in
/// place yet); typing a scratch path and confirming it writes the file
/// for real and clears the title's dirty marker.
#[test]
fn save_as_new_book_through_file_picker() {
    let scratch = std::env::temp_dir().join(format!(
        "quadracalc-save-as-picker-{}.xlsx",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&scratch);

    let mut driver: TuiDriver<CalcApp> = TuiDriver::new(CalcApp::new(), 80, 20);
    // The dialog seeds its query from the workbook's own display title
    // ("Book1" on a new book) — clear that first, or the typed path
    // lands appended onto it instead of replacing it.
    let backspaces = (0..16).map(|_| named(NamedKey::Backspace));
    driver.queue_dialog_events(
        backspaces
            .chain(scratch.to_str().unwrap().chars().map(key_char))
            .chain(std::iter::once(named(NamedKey::Enter))),
    );
    driver.dispatch(ctrl('s'));

    // The TUI backend sets the window title through the terminal's own
    // OSC escape sequence (`window.set_title`), never paints it into the
    // character grid `driver.screen()` reads back — so "no dirty marker"
    // is checked the same way `app.rs`'s own
    // `ctrl_s_saves_through_handle_and_clears_the_title_dirty_marker`
    // unit test does, just through the public `is_dirty` rather than the
    // crate-private `last_title` that test reaches directly.
    assert!(
        !driver.app().is_dirty(),
        "Save As through the picker should clear the dirty marker"
    );
    assert!(scratch.exists(), "Save As should have written {scratch:?}");

    let _ = std::fs::remove_file(&scratch);
}

/// The single most likely action in the whole Save As flow: Ctrl+S on a
/// brand new book opens the dialog pre-filled with `display_title()`
/// ("Book1", no extension), and the user just presses Enter without
/// typing anything. `FileKind::confirm`'s own doc says a non-empty
/// Save-mode query confirms on the very first Enter, so this must save
/// `CalcApp::savable_filename`'s extension-appended name
/// (`"Book1.xlsx"`), not bounce off the engine's "unknown file format"
/// rejection of a bare `"Book1"`. TUI-only for the same reason as
/// `save_as_new_book_through_file_picker` above. Writes into the crate
/// root (the dialog's root defaults to the process's current directory,
/// same as `open_through_file_picker_shows_cell` below), cleaned up
/// through the same `catch_unwind` guard.
#[test]
fn save_as_accepting_the_default_filename_through_file_picker() {
    let scratch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Book1.xlsx");
    let _ = std::fs::remove_file(&scratch);

    let mut driver: TuiDriver<CalcApp> = TuiDriver::new(CalcApp::new(), 80, 20);
    driver.queue_dialog_events(std::iter::once(named(NamedKey::Enter)));
    driver.dispatch(ctrl('s'));

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(
            !driver.app().is_dirty(),
            "accepting the default Save As name should clear the dirty marker, not error"
        );
        assert!(
            scratch.exists(),
            "accepting the default name should have written {scratch:?}"
        );
        assert!(
            driver.app().view().error.is_none(),
            "should not surface the engine's own \"unknown file format\" error: {:?}",
            driver.app().view().error
        );
    }));
    let _ = std::fs::remove_file(&scratch);
    result.unwrap();
}

/// TUI-only for the same reason as
/// `save_as_new_book_through_file_picker` above: Ctrl+O on a blank book
/// opens `file.open`'s dialog; typing a filename to filter the picker's
/// own directory listing down to a single match and confirming it loads
/// the real file, same as passing a path on the command line
/// (`tests/open_save.rs`'s own
/// `tui_driver_launches_on_the_sample_file_and_shows_a_known_cell`), but
/// reached through the picker instead of `CalcApp::new_for_path`.
///
/// Unlike the Save dialog, Open only ever confirms the picker's own
/// *highlighted list entry* — never the typed query text directly (see
/// `quadraui::compose::path_picker::PathPicker`'s own `confirm`) — so the
/// fixture has to be a file the dialog's walk can actually reach from
/// its root (`opts.initial_dir` defaults to the process's current
/// directory — `crates/quadracalc-core` under `cargo test`), not
/// `examples/sample.xlsx` two directories above it. This writes its own
/// scratch copy right there instead.
#[test]
fn open_through_file_picker_shows_cell() {
    let scratch_name = format!("quadracalc-open-picker-{}.xlsx", std::process::id());
    let scratch = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(&scratch_name);
    let mut seed = CalcApp::with_sample().unwrap();
    seed.save_as(scratch.to_str().unwrap()).unwrap();

    let mut driver: TuiDriver<CalcApp> = TuiDriver::new(CalcApp::new(), 80, 20);
    driver.queue_dialog_events(
        scratch_name
            .chars()
            .map(key_char)
            .chain(std::iter::once(named(NamedKey::Enter))),
    );
    driver.dispatch(ctrl('o'));

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert!(
            driver.screen_contains("Hosting"),
            "a known cell from the opened file should be on screen: {}",
            driver.screen()
        );
    }));
    let _ = std::fs::remove_file(&scratch);
    result.unwrap();
}

/// TUI-only for the same reason as `save_as_new_book_through_file_picker`
/// above: clicking "Save" in the quit-confirmation dialog on a
/// never-saved book runs `CalcApp::save`, which opens the real Save As
/// file dialog since there's no path yet — a real dialog-backed call
/// `GtkDriver` has no hook to drive headless.
///
/// Scripts the Save As dialog's own events through `queue_dialog_events`
/// *before* clicking "Save": `MessageDialog::handle_event`'s own
/// `Save`-button click resolves `QuitOutcome::Save` and runs `save`
/// synchronously inside that one `click_text` call, which is also where
/// the nested Save As dialog opens and resolves — same single-dispatch
/// shape `save_as_new_book_through_file_picker` relies on for Ctrl+S.
#[test]
fn save_from_quit_dialog_writes_file() {
    let scratch = std::env::temp_dir().join(format!(
        "quadracalc-quit-dialog-save-{}.xlsx",
        std::process::id()
    ));
    let _ = std::fs::remove_file(&scratch);

    let mut driver: TuiDriver<CalcApp> = TuiDriver::new(CalcApp::new(), 80, 20);
    driver.dispatch(key_char('x'));
    driver.dispatch(named(NamedKey::Enter));

    let backspaces = (0..16).map(|_| named(NamedKey::Backspace));
    driver.queue_dialog_events(
        backspaces
            .chain(scratch.to_str().unwrap().chars().map(key_char))
            .chain(std::iter::once(named(NamedKey::Enter))),
    );
    driver.dispatch(ctrl('q'));
    assert!(
        driver.screen_contains("unsaved changes"),
        "the quit dialog should be open: {}",
        driver.screen()
    );

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        driver.click_text("Save");
        assert!(driver.exited(), "Save should write the file and then quit");
        assert!(scratch.exists(), "Save should have written {scratch:?}");
    }));
    let _ = std::fs::remove_file(&scratch);
    result.unwrap();
}

/// The simpler counterpart to `save_from_quit_dialog_writes_file` above: a
/// book that already has a backing path (opened from a temp copy of
/// `examples/sample.xlsx`, not a never-saved one) writes straight back to
/// that same path when "Save" is clicked in the quit dialog — `CalcApp::
/// save`'s `command_wants_dialog` check finds no `saveAs` request queued,
/// so this never opens the nested Save As picker at all and needs no
/// `queue_dialog_events` script.
#[test]
fn save_from_quit_dialog_writes_in_place_with_an_existing_path() {
    let scratch = std::env::temp_dir().join(format!(
        "quadracalc-quit-dialog-save-in-place-{}.xlsx",
        std::process::id()
    ));
    let sample =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/sample.xlsx");
    std::fs::copy(&sample, &scratch).unwrap();

    let mut app = CalcApp::new_for_path(Some(scratch.to_str().unwrap())).unwrap();
    app.set_cell("A1", "edited").unwrap();
    let mut driver: TuiDriver<CalcApp> = TuiDriver::new(app, 80, 20);
    driver.dispatch(ctrl('q'));
    // The dialog's title bar embeds the scratch file's long generated name
    // and can truncate in an 80-column terminal, so this checks the fixed
    // body text instead of the title's "... has unsaved changes" suffix.
    assert!(
        driver.screen_contains("Your changes will be lost"),
        "the quit dialog should be open: {}",
        driver.screen()
    );

    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        driver.click_text("Save");
        assert!(driver.exited(), "Save should write the file and then quit");
    }));
    // No nested Save As dialog should have opened for a book that already
    // has a path (see the doc comment above): if one had, the unscripted
    // dialog would have resolved via a synthesized Escape
    // (`TuiDriver::queue_dialog_events`'s own doc) — a cancel that would
    // leave the on-disk file untouched. Reading the edit back off disk
    // proves the in-place save actually ran.
    let edited = CalcApp::new_for_path(Some(scratch.to_str().unwrap()))
        .unwrap()
        .execute("cell.get", serde_json::json!({ "cell": "A1" }))
        .unwrap()
        .get("text")
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string();
    let _ = std::fs::remove_file(&scratch);
    result.unwrap();
    assert_eq!(
        edited, "edited",
        "Save should have written the edit to {scratch:?} in place"
    );
}

#[test]
fn tui_ribbon_tab_strip_switches_the_active_tab() {
    // Wide enough that Insert's own Cell Controls group ("Checkbox",
    // the scenario's own target) clears the toolbar's own
    // `ToolbarOverflow::Clip` layout — every group ahead of it (Tables,
    // Illustrations, Charts, Sparklines, Filters, Links, Comments,
    // Text, Symbols) already runs past column 700, same as
    // `tui_ribbon_button_click_runs_the_correct_command_id` below.
    let mut driver = TuiDriver::new(CalcApp::new(), 900, 20);
    scenarios::ribbon_tab_strip_switches_the_active_tab(&mut driver);
}

/// Issue #98's keyboard-only path to the same outcome — see
/// `scenarios::ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse`'s
/// own doc. Same fixture width as the mouse scenario above, for the
/// same "Checkbox" clears the toolbar's own `ToolbarOverflow::Clip`
/// reason.
#[test]
fn tui_ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse() {
    let mut driver = TuiDriver::new(CalcApp::new(), 900, 20);
    scenarios::ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse(&mut driver);
}

/// Wide enough that Insert's own Cell Controls group ("Checkbox", the
/// scenario's own target) clears the toolbar's own
/// `ToolbarOverflow::Clip` layout — every group ahead of it (Tables,
/// Illustrations, Charts, Sparklines, Filters, Links, Comments, Text,
/// Symbols) already runs past column 700.
#[test]
fn tui_ribbon_button_click_runs_the_correct_command_id() {
    let mut driver = TuiDriver::new(CalcApp::new(), 900, 20);
    scenarios::ribbon_button_click_runs_the_correct_command_id(&mut driver);
}

/// Same 900-wide fixture as the tab-strip scenarios above: "Equation"
/// (Insert's own Symbols group) needs it to clear the toolbar's own
/// `ToolbarOverflow::Clip` layout.
#[test]
fn tui_disabled_ribbon_button_refuses_to_run() {
    let mut driver = TuiDriver::new(CalcApp::new(), 900, 20);
    scenarios::disabled_ribbon_button_refuses_to_run(&mut driver);
}

/// Much wider than the other ribbon scenarios' own 900-cell fixture:
/// `cell_layout::choose_group_tier` measures the active tab's *entire*
/// `Toolbar` at once, not group by group, so Home's own Clipboard group
/// (first in catalog order) only paints boxed and captioned once every
/// later group on the same tab — Font, Alignment, Number, Styles,
/// Cells, Editing, and more — also clears the row, not just Clipboard
/// itself.
#[test]
fn tui_ribbon_group_paints_a_boxed_caption() {
    let mut driver = TuiDriver::new(CalcApp::new(), 2500, 24);
    scenarios::ribbon_group_paints_a_boxed_caption(&mut driver);
}

/// Points this app's own MRU persistence at a scratch directory for the
/// span of this test, rather than the real
/// `~/.config/quadracalc/recent.json` every other process on this
/// machine shares — see `CalcApp::recent_store`'s own doc. The guard's
/// `Drop` deletes the scratch directory whether the scenario panics or
/// not.
#[test]
fn tui_file_backstage_opens_and_routes_nav_and_cards() {
    let guard = scenarios::scratch_recent_store("tui");
    let mut app = CalcApp::with_sample().unwrap();
    app.set_recent_store_path(Some(guard.path()));
    let mut driver = TuiDriver::new(app, 80, 24);
    scenarios::file_backstage_opens_and_routes_nav_and_cards(&mut driver);
}

#[test]
fn tui_keymap_toggle_swaps_the_status_bar_mode_badge() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::keymap_toggle_swaps_the_status_bar_mode_badge(&mut driver);
}

#[test]
fn tui_vim_keymap_status_bar_shows_vim_hints() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_keymap_status_bar_shows_vim_hints(&mut driver);
}

#[test]
fn tui_ribbon_more_button_opens_the_rest_of_a_group() {
    // Wide enough that Home's Font group (and its More…) clears the
    // toolbar's own `Clip` layout, like the other ribbon scenarios.
    let mut driver = TuiDriver::new(CalcApp::new(), 900, 20);
    scenarios::ribbon_more_button_opens_the_rest_of_a_group(&mut driver);
}

#[test]
fn tui_vim_insert_and_append_edit_the_cell_in_place() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_insert_and_append_edit_the_cell_in_place(&mut driver);
}

#[test]
fn tui_vim_counts_and_command_line_goto() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = TuiDriver::new(app, 80, 20);
    scenarios::vim_counts_and_command_line_goto(&mut driver);
}

#[test]
fn tui_vim_operators_clear_delete_and_paste() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = TuiDriver::new(app, 80, 24);
    scenarios::vim_operators_clear_delete_and_paste(&mut driver);
}

#[test]
fn tui_vim_macro_records_and_replays() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = TuiDriver::new(app, 80, 24);
    scenarios::vim_macro_records_and_replays(&mut driver);
}

#[test]
fn tui_vim_visual_modes_select_and_operate_on_the_grid() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = TuiDriver::new(app, 80, 20);
    scenarios::vim_visual_modes_select_and_operate_on_the_grid(&mut driver);
}

#[test]
fn tui_vim_command_line_runs_ex_commands_and_omnibar() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = TuiDriver::new(app, 80, 24);
    scenarios::vim_command_line_runs_ex_commands_and_omnibar(&mut driver);
}

#[test]
fn tui_vim_slash_search_steps_through_matches_and_copen_lists_them() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = TuiDriver::new(app, 100, 30);
    scenarios::vim_slash_search_steps_through_matches_and_copen_lists_them(&mut driver);
}

#[test]
fn tui_user_mapping_runs_a_command_and_unmap_clears_it() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = TuiDriver::new(app, 80, 20);
    scenarios::user_mapping_runs_a_command_and_unmap_clears_it(&mut driver);
}

#[test]
fn tui_key_mappings_are_editable_under_either_keymap() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::key_mappings_are_editable_under_either_keymap(&mut driver);
}

#[test]
fn tui_vim_cell_editor_runs_normal_mode_commands() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_cell_editor_runs_normal_mode_commands(&mut driver);
}

#[test]
fn tui_vim_cell_editor_repeats_and_undoes_within_the_edit() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_cell_editor_repeats_and_undoes_within_the_edit(&mut driver);
}

#[test]
fn tui_vim_second_escape_cancels_the_edit() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_second_escape_cancels_the_edit(&mut driver);
}

#[test]
fn tui_vim_f2_edits_in_insert_mode_at_the_end() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_f2_edits_in_insert_mode_at_the_end(&mut driver);
}

#[test]
fn tui_vim_point_mode_keeps_insert_mode() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_point_mode_keeps_insert_mode(&mut driver);
}

#[test]
fn tui_vim_paste_mid_edit_keeps_insert_mode() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_paste_mid_edit_keeps_insert_mode(&mut driver);
}

#[test]
fn tui_vim_formula_bar_click_mid_edit_keeps_insert_mode() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_formula_bar_click_mid_edit_keeps_insert_mode(&mut driver);
}

#[test]
fn tui_vim_formula_bar_click_at_caret_types_no_stray_i() {
    let mut driver = TuiDriver::new(CalcApp::new(), 80, 20);
    scenarios::vim_formula_bar_click_at_caret_types_no_stray_i(&mut driver);
}

#[test]
fn tui_ribbon_overflow_lists_the_groups_that_do_not_fit() {
    let mut driver = TuiDriver::new(CalcApp::new(), 100, 20);
    scenarios::ribbon_overflow_lists_the_groups_that_do_not_fit(&mut driver);
}

/// A blank app with the ribbon off, so the in-window menu bar carries every
/// menu. These scenarios drive the menus themselves; with the ribbon showing
/// the bar is File/Edit/View and the rest live on the ribbon's tabs.
fn menus_floor() -> CalcApp {
    let mut app = CalcApp::new();
    app.set_ribbon_visible(false);
    app
}

/// A terminal has no title bar to hold the icon row, so this scenario is
/// excluded from the TUI runner (see `conformance_registration.rs`); the
/// reference keeps it compiled and used.
#[test]
fn tui_title_bar_icon_row_is_not_a_terminal_feature() {
    let _ = scenarios::title_bar_icon_row_undoes_an_edit::<TuiDriver<CalcApp>>;
    let _ = scenarios::title_bar_keyboard_reaches_undo::<TuiDriver<CalcApp>>;
    // `scenarios::title_bar_hover_repaints_once` needs pixel bounds a TuiDriver has no
    // notion of, so it cannot be named with a TuiDriver type argument.
}

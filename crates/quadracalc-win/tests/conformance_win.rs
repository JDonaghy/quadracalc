//! Windows runner for the shared `ConformanceDriver` scenarios (issue #27).
//!
//! Each `#[test]` below is a thin wrapper: build a `WinDriver` and hand
//! it to the scenario function `quadracalc-core`'s own
//! `tests/conformance/mod.rs` defines once, generic over any
//! `ConformanceDriver`. `quadracalc-core`'s own `tests/conformance_tui.rs`
//! and `quadracalc-gtk`'s own `tests/conformance_gtk.rs` run the exact
//! same functions against `TuiDriver`/`GtkDriver` — see those files' docs
//! for why the shared module lives in `quadracalc-core` rather than
//! duplicated here.
//!
//! Gated behind this crate's own `win` feature (`Cargo.toml`), not
//! `target_os = "windows"`: `quadraui`'s `win` feature type-checks on
//! every host (every real Direct2D/DirectWrite call inside
//! `quadraui::win` is itself individually `cfg(target_os = "windows")`-
//! gated — see that module's own doc), so this file compiles under
//! `cargo test -p quadracalc-win --features win` on any machine. Only
//! `WinDriver::new()` itself panics off Windows, so actually *running*
//! these tests needs the fleet's Windows host (dell64).
#![cfg(feature = "win")]

#[path = "../../quadracalc-core/tests/conformance/mod.rs"]
mod scenarios;

use quadraui::win::testing::WinDriver;

use quadracalc_core::{CalcApp, Keymap, agent};

// Win-GUI's native unit is the pixel, like GTK's — see
// `quadracalc-gtk`'s own `tests/conformance_gtk.rs` for the sizing
// rationale; these use the same viewport.
const W: u32 = 900;
const H: u32 = 480;

#[test]
fn win_commit_a_formula() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), W, H);
    scenarios::commit_a_formula(&mut driver);
}

#[test]
fn win_undo_redo() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::undo_redo(&mut driver);
}

#[test]
fn win_copy_cut_paste() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::copy_cut_paste(&mut driver);
}

#[test]
fn win_cut_paste() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::cut_paste(&mut driver);
}

#[test]
fn win_switch_sheets() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), W, H);
    scenarios::switch_sheets(&mut driver);
}

#[test]
fn win_open_menu_and_quit() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::open_menu_and_quit(&mut driver);
}

#[test]
fn win_open_formulas_menu_opens_function_picker() {
    let mut driver = WinDriver::new(menus_floor(), W, H);
    scenarios::open_formulas_menu_opens_function_picker(&mut driver);
}

#[test]
fn win_home_menu_has_grouped_submenus_with_shortcut_hints() {
    let mut driver = WinDriver::new(menus_floor(), W, H);
    scenarios::home_menu_has_grouped_submenus_with_shortcut_hints(&mut driver);
}

/// Ignored, for the same reason `quadracalc-gtk`'s and `quadracalc-mac`'s
/// own runners ignore their twins: clicking "Save" now runs
/// `CalcApp::save_as_with_dialog`, which calls `backend.services().
/// show_file_save_dialog` — on Windows a real `IFileSaveDialog` COM call
/// (`quadraui::win::services`'s own `win_show_save_dialog`) that blocks on
/// native UI. `WinDriver` offers no hook to substitute or observe that
/// call headlessly. The TUI side
/// (`tui_menu_save_with_no_file_opens_save_as`) and the dialog-driven
/// scenarios in `quadracalc-core`'s own `tests/conformance_tui.rs` cover
/// the behaviour this would have.
#[test]
#[ignore = "clicking Save reaches a real IFileSaveDialog COM call; WinDriver offers no headless hook"]
fn win_menu_save_with_no_file_opens_save_as() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::menu_save_with_no_file_opens_save_as(&mut driver);
}

#[test]
fn win_click_a_format_picker_choice() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::click_a_format_picker_choice(&mut driver);
}

#[test]
fn win_palette_chord_closes_an_open_menu() {
    let mut driver = WinDriver::new(menus_floor(), W, H);
    scenarios::palette_chord_closes_an_open_menu(&mut driver);
}

/// The showcase scenarios run on a larger window: the sample sheet's
/// columns are sized for content, and the find panel and context menu
/// need room beside them.
const WIDE_W: u32 = 1400;
const WIDE_H: u32 = 800;

#[test]
fn win_find_steps_through_matches() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::find_steps_through_matches(&mut driver);
}

#[test]
fn win_replace_all_through_the_find_panel() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::replace_all_through_the_find_panel(&mut driver);
}

#[test]
fn win_context_menu_clears_a_cell() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::context_menu_clears_a_cell(&mut driver);
}

#[test]
fn win_wheel_scrolls_the_view_not_the_cursor() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::wheel_scrolls_the_view_not_the_cursor(&mut driver);
}

#[test]
fn win_double_click_edits_in_place() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::double_click_edits_in_place(&mut driver);
}

#[test]
fn win_replace_all_only_touches_counted_cells() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::replace_all_only_touches_counted_cells(&mut driver);
}

#[test]
fn win_find_panel_keeps_its_own_pointer_gestures() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::find_panel_keeps_its_own_pointer_gestures(&mut driver);
}

#[test]
fn win_shortcuts_work_while_the_find_panel_has_the_keyboard() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::shortcuts_work_while_the_find_panel_has_the_keyboard(&mut driver);
}

#[test]
fn win_ctrl_q_quits_and_asks_first_with_unsaved_changes() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::ctrl_q_quits_and_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn win_ctrl_q_quits_a_clean_workbook() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::ctrl_q_quits_a_clean_workbook(&mut driver);
}

#[test]
fn win_menu_quit_asks_first_with_unsaved_changes() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::menu_quit_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn win_menu_close_asks_first_with_unsaved_changes() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::menu_close_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn win_menu_close_on_a_second_book_leaves_the_first_open() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::menu_close_on_a_second_book_leaves_the_first_open(&mut driver);
}

#[test]
fn win_quit_with_two_dirty_books_asks_twice() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::quit_with_two_dirty_books_asks_twice(&mut driver);
}

#[test]
fn win_window_close_asks_first_with_unsaved_changes() {
    let mut driver = WinDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::window_close_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn win_launch_without_path_shows_blank_book() {
    let args = agent::parse_args(std::iter::empty()).unwrap();
    let mut driver = WinDriver::new(CalcApp::from_args(&args).unwrap(), W, H);
    scenarios::launch_without_path_shows_blank_book(&mut driver);
}

#[test]
fn win_remove_duplicates_reports_count() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::remove_duplicates_reports_count(&mut driver);
}

#[test]
fn win_delete_clears_selected_range() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::delete_clears_selected_range(&mut driver);
}

#[test]
fn win_backspace_clears_and_starts_editing() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::backspace_clears_and_starts_editing(&mut driver);
}

#[test]
fn win_rejected_formula_stays_in_editor() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::rejected_formula_stays_in_editor(&mut driver);
}

#[test]
fn win_rename_sheet_from_palette() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::rename_sheet_from_palette(&mut driver);
}

#[test]
fn win_set_column_width_from_palette() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::set_column_width_from_palette(&mut driver);
}

#[test]
fn win_f2_left_arrow_moves_caret_not_cell() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::f2_left_arrow_moves_caret_not_cell(&mut driver);
}

#[test]
fn win_typing_then_arrow_still_commits_and_moves() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::typing_then_arrow_still_commits_and_moves(&mut driver);
}

#[test]
fn win_arrow_pointing_builds_sum_range() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::arrow_pointing_builds_sum_range(&mut driver);
}

#[test]
fn win_arrow_after_a_value_still_commits() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::arrow_after_a_value_still_commits(&mut driver);
}

/// Ignored: `WinDriver::scroll_at` sends `lines × line_height` as the wheel
/// delta, but the real backend reports plain notches, so one
/// `scroll_at` line arrives here as many notches. A quadraui testing gap,
/// not an app one — the TUI and macOS runners do run this scenario.
#[test]
#[ignore = "WinDriver::scroll_at's delta unit differs from the real backend's (quadraui gap)"]
fn win_one_wheel_notch_scrolls_three_rows() {
    let mut driver = WinDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::one_wheel_notch_scrolls_three_rows(&mut driver);
}

/// Much wider than the shared `W` above — see `quadracalc-gtk`'s own
/// `conformance_gtk.rs` doc at its matching test for why (both
/// backends measure in real pixels, not TUI's fixed-width cells):
/// Insert's own Cell Controls group ("Checkbox", the scenario's own
/// target) sits behind every group ahead of it.
#[test]
fn win_ribbon_tab_strip_switches_the_active_tab() {
    let mut driver = WinDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_tab_strip_switches_the_active_tab(&mut driver);
}

/// Same wide fixture as the mouse scenario above, for the same
/// "Checkbox" clears the toolbar's own `ToolbarOverflow::Clip` reason.
#[test]
fn win_ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse() {
    let mut driver = WinDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse(&mut driver);
}

/// Much wider than the shared `W` above — see `quadracalc-gtk`'s own
/// `conformance_gtk.rs` doc at its matching test for why (both
/// backends measure in real pixels, not TUI's fixed-width cells).
#[test]
fn win_ribbon_button_click_runs_the_correct_command_id() {
    let mut driver = WinDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_button_click_runs_the_correct_command_id(&mut driver);
}

/// Same wide fixture as the scenarios above: "Equation" (Insert's own
/// Symbols group) needs it to clear the toolbar's own
/// `ToolbarOverflow::Clip` layout.
#[test]
fn win_disabled_ribbon_button_refuses_to_run() {
    let mut driver = WinDriver::new(CalcApp::new(), 6000, H);
    scenarios::disabled_ribbon_button_refuses_to_run(&mut driver);
}

/// Same `W`/`H` fixture every other ribbon scenario above uses: Home's
/// own Clipboard group (the default active tab) sits well within the
/// first screenful, with no need for the wider fixture the Insert-tab
/// scenarios above need to reach past its own earlier groups.
#[test]
fn win_ribbon_group_paints_a_boxed_caption() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::ribbon_group_paints_a_boxed_caption(&mut driver);
}

/// Points this app's own MRU persistence at a scratch directory for the
/// span of this test, rather than the real
/// `~/.config/quadracalc/recent.json` every other process on this
/// machine shares — see `CalcApp::recent_store`'s own doc. The guard's
/// `Drop` deletes the scratch directory whether the scenario panics or
/// not.
#[test]
fn win_file_backstage_opens_and_routes_nav_and_cards() {
    let guard = scenarios::scratch_recent_store("win");
    let mut app = CalcApp::with_sample().unwrap();
    app.set_recent_store_path(Some(guard.path()));
    let mut driver = WinDriver::new(app, W, H);
    scenarios::file_backstage_opens_and_routes_nav_and_cards(&mut driver);
}

#[test]
fn win_keymap_toggle_swaps_the_status_bar_mode_badge() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::keymap_toggle_swaps_the_status_bar_mode_badge(&mut driver);
}

#[test]
fn win_vim_keymap_status_bar_shows_vim_hints() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_keymap_status_bar_shows_vim_hints(&mut driver);
}

#[test]
fn win_ribbon_more_button_opens_the_rest_of_a_group() {
    // Wide enough that Home's Font group clears the toolbar's `Clip` layout.
    let mut driver = WinDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_more_button_opens_the_rest_of_a_group(&mut driver);
}

#[test]
fn win_vim_insert_and_append_edit_the_cell_in_place() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_insert_and_append_edit_the_cell_in_place(&mut driver);
}

#[test]
fn win_vim_counts_and_command_line_goto() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::vim_counts_and_command_line_goto(&mut driver);
}

#[test]
fn win_vim_operators_clear_delete_and_paste() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::vim_operators_clear_delete_and_paste(&mut driver);
}

#[test]
fn win_vim_macro_records_and_replays() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::vim_macro_records_and_replays(&mut driver);
}

#[test]
fn win_vim_visual_modes_select_and_operate_on_the_grid() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::vim_visual_modes_select_and_operate_on_the_grid(&mut driver);
}

#[test]
fn win_vim_command_line_runs_ex_commands_and_omnibar() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::vim_command_line_runs_ex_commands_and_omnibar(&mut driver);
}

#[test]
fn win_vim_slash_search_steps_through_matches_and_copen_lists_them() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = WinDriver::new(app, WIDE_W, WIDE_H);
    scenarios::vim_slash_search_steps_through_matches_and_copen_lists_them(&mut driver);
}

#[test]
fn win_user_mapping_runs_a_command_and_unmap_clears_it() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::user_mapping_runs_a_command_and_unmap_clears_it(&mut driver);
}

#[test]
fn win_key_mappings_are_editable_under_either_keymap() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::key_mappings_are_editable_under_either_keymap(&mut driver);
}

#[test]
fn win_vim_cell_editor_runs_normal_mode_commands() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_cell_editor_runs_normal_mode_commands(&mut driver);
}

#[test]
fn win_vim_cell_editor_repeats_and_undoes_within_the_edit() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_cell_editor_repeats_and_undoes_within_the_edit(&mut driver);
}

#[test]
fn win_vim_second_escape_cancels_the_edit() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_second_escape_cancels_the_edit(&mut driver);
}

#[test]
fn win_vim_f2_edits_in_insert_mode_at_the_end() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_f2_edits_in_insert_mode_at_the_end(&mut driver);
}

#[test]
fn win_vim_point_mode_keeps_insert_mode() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_point_mode_keeps_insert_mode(&mut driver);
}

#[test]
fn win_vim_paste_mid_edit_keeps_insert_mode() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_paste_mid_edit_keeps_insert_mode(&mut driver);
}

#[test]
fn win_vim_formula_bar_click_mid_edit_keeps_insert_mode() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_formula_bar_click_mid_edit_keeps_insert_mode(&mut driver);
}

#[test]
fn win_vim_formula_bar_click_at_caret_types_no_stray_i() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
    scenarios::vim_formula_bar_click_at_caret_types_no_stray_i(&mut driver);
}

#[test]
fn win_ribbon_overflow_lists_the_groups_that_do_not_fit() {
    let mut driver = WinDriver::new(CalcApp::new(), W, H);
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

#[test]
fn win_title_bar_icon_row_undoes_an_edit() {
    let mut app = CalcApp::new();
    app.set_client_titlebar(true);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::title_bar_icon_row_undoes_an_edit(&mut driver);
}

#[test]
fn win_title_bar_keyboard_reaches_undo() {
    let mut app = CalcApp::new();
    app.set_client_titlebar(true);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::title_bar_keyboard_reaches_undo(&mut driver);
}

#[test]
fn win_title_bar_hover_repaints_once() {
    let mut app = CalcApp::new();
    app.set_client_titlebar(true);
    let mut driver = WinDriver::new(app, W, H);
    scenarios::title_bar_hover_repaints_once(&mut driver);
}

//! GTK runner for the shared `ConformanceDriver` scenarios (issue #27).
//!
//! Each `#[test]` below is a thin wrapper: build a `GtkDriver` and hand
//! it to the scenario function `quadracalc-core`'s own
//! `tests/conformance/mod.rs` defines once, generic over any
//! `ConformanceDriver`. `quadracalc-core`'s own `tests/conformance_tui.rs`
//! runs the exact same functions against `TuiDriver` — see that file's
//! doc for why the shared module lives there rather than duplicated here.

#[path = "../../quadracalc-core/tests/conformance/mod.rs"]
mod scenarios;

use quadraui::gtk::testing::GtkDriver;

use quadracalc_core::{CalcApp, Keymap, agent};

/// GTK's native unit is the pixel, not the TUI cell — these are sized to
/// comfortably fit the same `CalcApp` grid the TUI runner's 80×20/80×24
/// cell viewports do, at the backend's own nominal 8px/16px char
/// metrics (`GtkDriver::new_fixture`'s own doc spells out the scaling).
const W: i32 = 900;
const H: i32 = 480;

#[test]
fn gtk_commit_a_formula() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), W, H);
    scenarios::commit_a_formula(&mut driver);
}

#[test]
fn gtk_undo_redo() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::undo_redo(&mut driver);
}

#[test]
fn gtk_copy_cut_paste() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::copy_cut_paste(&mut driver);
}

#[test]
fn gtk_cut_paste() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::cut_paste(&mut driver);
}

#[test]
fn gtk_switch_sheets() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), W, H);
    scenarios::switch_sheets(&mut driver);
}

#[test]
fn gtk_open_menu_and_quit() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::open_menu_and_quit(&mut driver);
}

#[test]
fn gtk_open_formulas_menu_opens_function_picker() {
    let mut driver = GtkDriver::new(menus_floor(), W, H);
    scenarios::open_formulas_menu_opens_function_picker(&mut driver);
}

#[test]
fn gtk_home_menu_has_grouped_submenus_with_shortcut_hints() {
    let mut driver = GtkDriver::new(menus_floor(), W, H);
    scenarios::home_menu_has_grouped_submenus_with_shortcut_hints(&mut driver);
}

/// Ignored: clicking "Save" now runs `CalcApp::save_as_with_dialog`,
/// which calls `backend.services().show_file_save_dialog` —
/// `GtkPlatformServices`'s real `gtk4::FileDialog`. `GtkDriver` renders
/// into a headless `cairo::ImageSurface` with no `gtk::init` call at all
/// (this file's own module doc), so that reaches straight into a
/// `gtk4-rs` panic ("GTK has not been initialized. Call `gtk::init`
/// first.") — confirmed by actually running it, not assumed — and
/// `GtkDriver` offers no hook to substitute or observe the call instead
/// (no `set_services`/spy seam on `GtkBackend`). The TUI side of the
/// same rewritten scenario (`tui_menu_save_with_no_file_opens_save_as`)
/// and the dialog-driven conformance scenarios in `quadracalc-core`'s own
/// `tests/conformance_tui.rs` (TUI-only for the identical reason, just
/// the other direction: TUI's dialog *can* be driven headless) cover the
/// behaviour this would have.
#[test]
#[ignore = "clicking Save reaches a real gtk4::FileDialog call; GtkDriver never calls gtk::init"]
fn gtk_menu_save_with_no_file_opens_save_as() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::menu_save_with_no_file_opens_save_as(&mut driver);
}

#[test]
fn gtk_click_a_format_picker_choice() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::click_a_format_picker_choice(&mut driver);
}

#[test]
fn gtk_palette_chord_closes_an_open_menu() {
    let mut driver = GtkDriver::new(menus_floor(), W, H);
    scenarios::palette_chord_closes_an_open_menu(&mut driver);
}

/// The showcase scenarios run on a larger window: the sample sheet's
/// columns are sized for content, and the find panel and context menu
/// need room beside them.
const WIDE_W: i32 = 1400;
const WIDE_H: i32 = 800;

#[test]
fn gtk_find_steps_through_matches() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::find_steps_through_matches(&mut driver);
}

#[test]
fn gtk_replace_all_through_the_find_panel() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::replace_all_through_the_find_panel(&mut driver);
}

#[test]
fn gtk_context_menu_clears_a_cell() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::context_menu_clears_a_cell(&mut driver);
}

#[test]
fn gtk_wheel_scrolls_the_view_not_the_cursor() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::wheel_scrolls_the_view_not_the_cursor(&mut driver);
}

#[test]
fn gtk_double_click_edits_in_place() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::double_click_edits_in_place(&mut driver);
}

#[test]
fn gtk_replace_all_only_touches_counted_cells() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::replace_all_only_touches_counted_cells(&mut driver);
}

#[test]
fn gtk_find_panel_keeps_its_own_pointer_gestures() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::find_panel_keeps_its_own_pointer_gestures(&mut driver);
}

#[test]
fn gtk_shortcuts_work_while_the_find_panel_has_the_keyboard() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::shortcuts_work_while_the_find_panel_has_the_keyboard(&mut driver);
}

#[test]
fn gtk_ctrl_q_quits_and_asks_first_with_unsaved_changes() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::ctrl_q_quits_and_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn gtk_menu_close_on_a_second_book_leaves_the_first_open() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::menu_close_on_a_second_book_leaves_the_first_open(&mut driver);
}

#[test]
fn gtk_quit_with_two_dirty_books_asks_twice() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::quit_with_two_dirty_books_asks_twice(&mut driver);
}

#[test]
fn gtk_ctrl_q_quits_a_clean_workbook() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::ctrl_q_quits_a_clean_workbook(&mut driver);
}

#[test]
fn gtk_menu_quit_asks_first_with_unsaved_changes() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::menu_quit_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn gtk_menu_close_asks_first_with_unsaved_changes() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::menu_close_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn gtk_window_close_asks_first_with_unsaved_changes() {
    let mut driver = GtkDriver::new(CalcApp::new(), WIDE_W, WIDE_H);
    scenarios::window_close_asks_first_with_unsaved_changes(&mut driver);
}

#[test]
fn gtk_launch_without_path_shows_blank_book() {
    let args = agent::parse_args(std::iter::empty()).unwrap();
    let mut driver = GtkDriver::new(CalcApp::from_args(&args).unwrap(), W, H);
    scenarios::launch_without_path_shows_blank_book(&mut driver);
}

#[test]
fn gtk_remove_duplicates_reports_count() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::remove_duplicates_reports_count(&mut driver);
}

#[test]
fn gtk_delete_clears_selected_range() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::delete_clears_selected_range(&mut driver);
}

#[test]
fn gtk_backspace_clears_and_starts_editing() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::backspace_clears_and_starts_editing(&mut driver);
}

#[test]
fn gtk_rejected_formula_stays_in_editor() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::rejected_formula_stays_in_editor(&mut driver);
}

#[test]
fn gtk_rename_sheet_from_palette() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::rename_sheet_from_palette(&mut driver);
}

#[test]
fn gtk_set_column_width_from_palette() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::set_column_width_from_palette(&mut driver);
}

#[test]
fn gtk_f2_left_arrow_moves_caret_not_cell() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::f2_left_arrow_moves_caret_not_cell(&mut driver);
}

#[test]
fn gtk_typing_then_arrow_still_commits_and_moves() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::typing_then_arrow_still_commits_and_moves(&mut driver);
}

#[test]
fn gtk_arrow_pointing_builds_sum_range() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::arrow_pointing_builds_sum_range(&mut driver);
}

#[test]
fn gtk_arrow_after_a_value_still_commits() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::arrow_after_a_value_still_commits(&mut driver);
}

/// Ignored: `GtkDriver::scroll_at` sends `lines × line_height` as the wheel
/// delta, but the real backend reports plain notches, so one
/// `scroll_at` line arrives here as many notches. A quadraui testing gap,
/// not an app one — the TUI and macOS runners do run this scenario.
#[test]
#[ignore = "GtkDriver::scroll_at's delta unit differs from the real backend's (quadraui gap)"]
fn gtk_one_wheel_notch_scrolls_three_rows() {
    let mut driver = GtkDriver::new(CalcApp::with_sample().unwrap(), WIDE_W, WIDE_H);
    scenarios::one_wheel_notch_scrolls_three_rows(&mut driver);
}

/// Much wider than the shared `W` above: GTK measures button labels in
/// real pixels rather than TUI's fixed-width cells, and Insert's own
/// Cell Controls group ("Checkbox", the scenario's own target) sits
/// behind every group ahead of it (Tables, Illustrations, Charts,
/// Sparklines, Filters, Links, Comments, Text, Symbols), which needs
/// several thousand pixels to clear the toolbar's own
/// `ToolbarOverflow::Clip` layout — same reasoning as
/// `gtk_ribbon_button_click_runs_the_correct_command_id` below.
#[test]
fn gtk_ribbon_tab_strip_switches_the_active_tab() {
    let mut driver = GtkDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_tab_strip_switches_the_active_tab(&mut driver);
}

/// Issue #98's keyboard-only path to the same outcome — see
/// `scenarios::ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse`'s
/// own doc. Same wide fixture as the mouse scenario above, for the same
/// "Checkbox" clears the toolbar's own `ToolbarOverflow::Clip` reason.
#[test]
fn gtk_ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse() {
    let mut driver = GtkDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_keyboard_navigation_reaches_a_tab_with_no_mouse(&mut driver);
}

/// Much wider than the shared `W` above: GTK measures button labels in
/// real pixels rather than TUI's fixed-width cells, and every group
/// ahead of Insert's own Cell Controls group (Tables, Illustrations,
/// Charts, Sparklines, Filters, Links, Comments, Text, Symbols) needs
/// several thousand pixels to clear the toolbar's own
/// `ToolbarOverflow::Clip` layout.
#[test]
fn gtk_ribbon_button_click_runs_the_correct_command_id() {
    let mut driver = GtkDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_button_click_runs_the_correct_command_id(&mut driver);
}

/// Same wide fixture as the scenarios above: "Equation" (Insert's own
/// Symbols group) needs it to clear the toolbar's own
/// `ToolbarOverflow::Clip` layout.
#[test]
fn gtk_disabled_ribbon_button_refuses_to_run() {
    let mut driver = GtkDriver::new(CalcApp::new(), 6000, H);
    scenarios::disabled_ribbon_button_refuses_to_run(&mut driver);
}

/// Same `W`/`H` fixture every other ribbon scenario above uses: Home's
/// own Clipboard group (the default active tab) sits well within the
/// first screenful, with no need for the wider fixture the Insert-tab
/// scenarios above need to reach past its own earlier groups.
#[test]
fn gtk_ribbon_group_paints_a_boxed_caption() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::ribbon_group_paints_a_boxed_caption(&mut driver);
}

/// Points this app's own MRU persistence at a scratch directory for the
/// span of this test, rather than the real
/// `~/.config/quadracalc/recent.json` every other process on this
/// machine shares — see `CalcApp::recent_store`'s own doc. The guard's
/// `Drop` deletes the scratch directory whether the scenario panics or
/// not.
#[test]
fn gtk_file_backstage_opens_and_routes_nav_and_cards() {
    let guard = scenarios::scratch_recent_store("gtk");
    let mut app = CalcApp::with_sample().unwrap();
    app.set_recent_store_path(Some(guard.path()));
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::file_backstage_opens_and_routes_nav_and_cards(&mut driver);
}

#[test]
fn gtk_keymap_toggle_swaps_the_status_bar_mode_badge() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::keymap_toggle_swaps_the_status_bar_mode_badge(&mut driver);
}

#[test]
fn gtk_vim_keymap_status_bar_shows_vim_hints() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_keymap_status_bar_shows_vim_hints(&mut driver);
}

#[test]
fn gtk_ribbon_more_button_opens_the_rest_of_a_group() {
    // Wide enough that Home's Font group clears the toolbar's `Clip` layout.
    let mut driver = GtkDriver::new(CalcApp::new(), 6000, H);
    scenarios::ribbon_more_button_opens_the_rest_of_a_group(&mut driver);
}

#[test]
fn gtk_vim_insert_and_append_edit_the_cell_in_place() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_insert_and_append_edit_the_cell_in_place(&mut driver);
}

#[test]
fn gtk_vim_counts_and_command_line_goto() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::vim_counts_and_command_line_goto(&mut driver);
}

#[test]
fn gtk_vim_operators_clear_delete_and_paste() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::vim_operators_clear_delete_and_paste(&mut driver);
}

#[test]
fn gtk_vim_macro_records_and_replays() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::vim_macro_records_and_replays(&mut driver);
}

#[test]
fn gtk_vim_visual_modes_select_and_operate_on_the_grid() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::vim_visual_modes_select_and_operate_on_the_grid(&mut driver);
}

#[test]
fn gtk_vim_command_line_runs_ex_commands_and_omnibar() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::vim_command_line_runs_ex_commands_and_omnibar(&mut driver);
}

#[test]
fn gtk_vim_slash_search_steps_through_matches_and_copen_lists_them() {
    let mut app = CalcApp::with_sample().unwrap();
    app.set_keymap(Keymap::Vim);
    let mut driver = GtkDriver::new(app, WIDE_W, WIDE_H);
    scenarios::vim_slash_search_steps_through_matches_and_copen_lists_them(&mut driver);
}

#[test]
fn gtk_user_mapping_runs_a_command_and_unmap_clears_it() {
    let mut app = CalcApp::new();
    app.set_keymap(Keymap::Vim);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::user_mapping_runs_a_command_and_unmap_clears_it(&mut driver);
}

#[test]
fn gtk_key_mappings_are_editable_under_either_keymap() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::key_mappings_are_editable_under_either_keymap(&mut driver);
}

#[test]
fn gtk_vim_cell_editor_runs_normal_mode_commands() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_cell_editor_runs_normal_mode_commands(&mut driver);
}

#[test]
fn gtk_vim_cell_editor_repeats_and_undoes_within_the_edit() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_cell_editor_repeats_and_undoes_within_the_edit(&mut driver);
}

#[test]
fn gtk_vim_second_escape_cancels_the_edit() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_second_escape_cancels_the_edit(&mut driver);
}

#[test]
fn gtk_vim_f2_edits_in_insert_mode_at_the_end() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_f2_edits_in_insert_mode_at_the_end(&mut driver);
}

#[test]
fn gtk_vim_point_mode_keeps_insert_mode() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_point_mode_keeps_insert_mode(&mut driver);
}

#[test]
fn gtk_vim_paste_mid_edit_keeps_insert_mode() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_paste_mid_edit_keeps_insert_mode(&mut driver);
}

#[test]
fn gtk_vim_formula_bar_click_mid_edit_keeps_insert_mode() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_formula_bar_click_mid_edit_keeps_insert_mode(&mut driver);
}

#[test]
fn gtk_vim_formula_bar_click_at_caret_types_no_stray_i() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
    scenarios::vim_formula_bar_click_at_caret_types_no_stray_i(&mut driver);
}

#[test]
fn gtk_ribbon_overflow_lists_the_groups_that_do_not_fit() {
    let mut driver = GtkDriver::new(CalcApp::new(), W, H);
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
fn gtk_title_bar_icon_row_undoes_an_edit() {
    let mut app = CalcApp::new();
    app.set_client_titlebar(true);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::title_bar_icon_row_undoes_an_edit(&mut driver);
}

#[test]
fn gtk_title_bar_keyboard_reaches_undo() {
    let mut app = CalcApp::new();
    app.set_client_titlebar(true);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::title_bar_keyboard_reaches_undo(&mut driver);
}

#[test]
fn gtk_title_bar_hover_repaints_once() {
    let mut app = CalcApp::new();
    app.set_client_titlebar(true);
    let mut driver = GtkDriver::new(app, W, H);
    scenarios::title_bar_hover_repaints_once(&mut driver);
}

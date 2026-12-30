//! Backend-neutral core of quadracalc: a quadraui frontend for the GridCraft
//! spreadsheet engine.
//!
//! The engine is used unchanged. Every action goes through
//! [`gridcraft_engine::Session::execute`] with GridCraft's own command ids
//! (`cell.set`, `cell.get`, …), the same surface its egui app, CLI and MCP
//! server use. This crate owns view state (cursor, scroll) and builds quadraui
//! surfaces; the per-backend binaries only hand [`CalcApp`] to a runner.

mod action;
mod address;
pub mod agent;
mod app;
mod cell_style;
mod chart_view;
mod clipboard;
mod file_backstage;
mod find;
pub mod format_picker;
mod formula_bar;
pub mod function_picker;
mod keymap;
mod menu;
pub mod palette;
mod param_prompt;
mod point_mode;
mod quit_dialog;
pub mod ribbon;
mod search;
mod sheet_view;
mod sheets;
mod sidebar;
mod titlebar;
mod ui_requests;
mod user_keymaps;
mod vim;

pub use address::{Address, column_label};
pub use app::{CalcApp, Mode, View};
pub use keymap::Keymap;

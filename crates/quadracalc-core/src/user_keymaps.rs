//! User key mappings (`:map`/`:unmap`) over quadraui's shared mapping
//! table ([`quadraui::app::quadraui_editor::keymap::mapping`]) — the
//! table, its one-line-per-mapping storage format and its `:map`/
//! `:unmap` argument grammar all come from there; this module only
//! supplies what's specific to quadracalc: where the table persists
//! between runs, and the five-mode set a key press resolves against
//! (`crate::app::CalcApp::active_map_mode`, built from this app's own
//! [`crate::app::Mode`]/selection state, not from a `quadraui_editor`
//! vim session — quadracalc drives its own `crate::vim`, not
//! `quadraui::app::EditorWidget`).
//!
//! Persistence mirrors `crate::file_backstage::default_recent_store_path`/
//! `load_recent`/`record_recent`'s own shape and "explicit opt-in"
//! reasoning: [`default_user_mappings_path`] names a small text file
//! under this app's own config directory (in the table's own
//! [`MappingTable::to_text`]/[`MappingTable::load_from_text`] format,
//! not JSON — there's no reason to re-encode what the table already
//! reads and writes as plain lines), [`load_user_mappings`] reads it
//! (an empty table on anything missing, unreadable or unparsable), and
//! [`save_user_mappings`] writes it. Unlike `crate::keymap`'s own
//! startup-only setting, `:map`/`:unmap` are themselves the user
//! editing a persisted setting (the same category as clicking Save, not
//! an automatic side effect of `CalcApp::new`), so `CalcApp::run_map_command`/
//! `run_unmap_command` call `save_user_mappings` on every successful
//! change, gated on `CalcApp::user_mappings_path` the same way
//! `record_recent` is gated on `CalcApp::recent_store`.
//!
//! [`KeymapsBuffer`] is `:Keymaps` (command id [`KEYMAPS_EDIT`]): the
//! whole table as an editable text buffer in a quadraui
//! [`EditorWidget`], one mapping per line. Saving hands the buffer's
//! text back to [`MappingTable::load_from_text`], which parses every
//! line before replacing anything, so a typo keeps the old table and
//! reports the bad line instead.

use std::path::{Path, PathBuf};

use quadraui::app::{EditorInput, EditorWidget};
use quadraui::{Key, Modifiers, NamedKey};

pub(crate) use quadraui::app::quadraui_editor::{MapMode, MappingTable, Resolution, Rhs};

/// The command id that opens the `:Keymaps` buffer — quadraui's own
/// shared name for it, so a mapping like `a <A-k> :keymaps.edit` means
/// the same thing in every quadraui app.
pub const KEYMAPS_EDIT: &str =
    quadraui::app::quadraui_editor::keymap::mapping::KEYMAPS_EDIT_COMMAND;

/// What one key press in the [`KeymapsBuffer`] asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BufferOutcome {
    /// The buffer handled the key itself (an edit, a motion, a mode
    /// change) — just redraw.
    Continue,
    /// Parse [`KeymapsBuffer::text`] into the live table and persist it
    /// (`:w`, Ctrl+S); with `close`, also close the buffer once the save
    /// succeeds (`:wq`, `:x`).
    Save { close: bool },
    /// Close the buffer without saving (`:q` with nothing unsaved,
    /// `:q!`, or Escape under the Excel keymap).
    Close,
    /// Something to tell the user (an unknown `:` command, `:q` over
    /// unsaved changes); the buffer stays open.
    Message(String),
}

/// The open `:Keymaps` buffer: the mapping table's own text format in an
/// [`EditorWidget`], driven by vim keys under the vim keymap (`:w`,
/// `:wq`, `:q`, `:q!`) and by VS Code-style keys under Excel (Escape
/// closes). Ctrl+S (Cmd+S) saves under either.
pub(crate) struct KeymapsBuffer {
    editor: EditorWidget,
    vim: bool,
    /// The text as of the last open or successful save — what `:q`
    /// compares against to decide whether there's anything unsaved.
    saved_text: String,
}

impl KeymapsBuffer {
    /// Opens `table`'s current text, with vim keys when `vim`.
    pub(crate) fn open(table: &MappingTable, vim: bool) -> Self {
        let text = table.to_text();
        let editor = if vim {
            EditorWidget::vim(KEYMAPS_EDIT, &text)
        } else {
            EditorWidget::vscode(KEYMAPS_EDIT, &text)
        };
        Self {
            editor,
            vim,
            saved_text: text,
        }
    }

    /// The buffer's current text.
    pub(crate) fn text(&self) -> String {
        self.editor.text()
    }

    /// Whether this buffer uses vim keys (`:w`/`:q`) rather than VS
    /// Code-style ones (Escape closes).
    pub(crate) fn is_vim(&self) -> bool {
        self.vim
    }

    /// Records the current text as saved, after the app has loaded it
    /// into the live table.
    pub(crate) fn mark_saved(&mut self) {
        self.saved_text = self.text();
    }

    /// Tells the editor how many rows/columns it has, so scrolling
    /// tracks the cursor.
    pub(crate) fn set_viewport_size(&mut self, rows: usize, cols: usize) {
        self.editor.set_viewport_size(rows, cols);
    }

    /// The editor primitive to paint at `rect` (pixel-space on GTK,
    /// cell-space on the TUI — `cell_width`/`line_height` convert).
    pub(crate) fn descriptor(
        &self,
        rect: quadraui::Rect,
        cell_width: f32,
        line_height: f32,
    ) -> quadraui::Editor {
        self.editor.descriptor_at(rect, cell_width, line_height)
    }

    /// The `:`/`/` prompt the editor has open, with what's typed so far,
    /// for the buffer's own title line to show.
    pub(crate) fn prompt_line(&self) -> Option<String> {
        let kind = self.editor.prompt_kind()?;
        Some(format!(
            "{}{}",
            kind.glyph(),
            self.editor.prompt_input().unwrap_or_default()
        ))
    }

    /// The editor's own last status message (an ex error, say).
    pub(crate) fn message(&self) -> Option<&str> {
        self.editor.message()
    }

    /// The editor's own mode label (`NORMAL`, `INSERT`, …).
    pub(crate) fn mode_label(&self) -> String {
        self.editor.mode_label()
    }

    /// Feeds one key press to the buffer.
    pub(crate) fn handle_key(&mut self, key: &Key, modifiers: &Modifiers) -> BufferOutcome {
        let save_chord = (modifiers.ctrl || modifiers.cmd)
            && !modifiers.shift
            && matches!(key, Key::Char('s') | Key::Char('S'));
        if save_chord {
            return BufferOutcome::Save { close: false };
        }
        if !self.vim && matches!(key, Key::Named(NamedKey::Escape)) {
            return BufferOutcome::Close;
        }
        let effects = self
            .editor
            .update(EditorInput::key(key.clone(), *modifiers));
        for effect in effects {
            if let quadraui_text::Effect::HostCommand(name, _) = effect {
                return self.host_command(&name);
            }
        }
        BufferOutcome::Continue
    }

    /// A `:` command the editor itself left for the host.
    fn host_command(&self, name: &str) -> BufferOutcome {
        match name {
            "w" | "write" => BufferOutcome::Save { close: false },
            "wq" | "x" | "xit" | "wq!" | "x!" => BufferOutcome::Save { close: true },
            "q!" | "quit!" => BufferOutcome::Close,
            "q" | "quit" if self.text() == self.saved_text => BufferOutcome::Close,
            "q" | "quit" => BufferOutcome::Message(
                "E37: No write since last change (add ! to override)".to_string(),
            ),
            other => BufferOutcome::Message(format!("E492: Not an editor command: {other}")),
        }
    }
}

/// The real user-mappings store path — under this app's own config
/// directory, resolved the same way
/// [`crate::file_backstage::default_recent_store_path`] is (see that
/// function's own doc for why `None` is possible). Not read by
/// [`crate::app::CalcApp::new`] automatically; each binary's `main()`
/// passes this to [`load_user_mappings`] and the result to
/// `CalcApp::set_mappings`, then this same path to
/// `CalcApp::set_user_mappings_path` so later `:map`/`:unmap` calls
/// persist to it too.
pub(crate) fn default_user_mappings_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("quadracalc").join("keymaps.txt"))
}

/// Every mapping persisted at `path` — an empty table when `path` is
/// `None`, the file is missing or unreadable, or
/// [`MappingTable::load_from_text`] rejects its contents (one bad line
/// anywhere drops the whole file back to empty, matching
/// `crate::keymap::load_keymap_setting`'s own "a bad config file just
/// means nothing is set" choice rather than surfacing a startup error
/// for a file the user may have hand-edited).
pub(crate) fn load_user_mappings(path: Option<&Path>) -> MappingTable {
    let mut table = MappingTable::new();
    let Some(path) = path else {
        return table;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return table;
    };
    if table.load_from_text(&text).is_err() {
        return MappingTable::new();
    }
    table
}

/// Persist `table` at `path` — a no-op when `path` is `None`, matching
/// `crate::file_backstage::record_recent`'s own "store disabled" shape.
/// Called once after every successful `:map`/`:unmap`
/// (`CalcApp::run_map_command`/`run_unmap_command`), not just at
/// startup, since editing the table *is* the user's own save action —
/// the same immediate-save shape `CalcApp::switch_keymap` follows for
/// `crate::keymap`'s own settings file, just with its own path.
pub(crate) fn save_user_mappings(path: Option<&Path>, table: &MappingTable) {
    let Some(path) = path else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, table.to_text());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "quadracalc-user-keymaps-{name}-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn load_with_no_store_is_empty() {
        assert!(load_user_mappings(None).lines().is_empty());
    }

    #[test]
    fn load_with_a_missing_file_is_empty() {
        let path = scratch_path("missing");
        assert!(load_user_mappings(Some(&path)).lines().is_empty());
    }

    #[test]
    fn load_with_a_corrupt_file_is_empty() {
        let path = scratch_path("corrupt");
        std::fs::write(&path, "not a mapping line\n").unwrap();
        assert!(load_user_mappings(Some(&path)).lines().is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_then_load_round_trips_a_mapping() {
        let path = scratch_path("roundtrip");
        let mut table = MappingTable::new();
        table
            .add(MapMode::Normal, "<A-m>", ":set keymap=vim")
            .unwrap();
        save_user_mappings(Some(&path), &table);
        let loaded = load_user_mappings(Some(&path));
        assert_eq!(loaded.lines(), table.lines());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_with_no_store_is_a_silent_no_op() {
        // Just needs to not panic — there's no path to inspect.
        save_user_mappings(None, &MappingTable::new());
    }
}

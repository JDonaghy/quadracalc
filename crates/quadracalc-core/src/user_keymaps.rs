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

use std::path::{Path, PathBuf};

pub(crate) use quadraui::app::quadraui_editor::{MapMode, MappingTable, Resolution, Rhs};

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
/// unlike `crate::keymap`'s session-only runtime switch, there's no
/// separate "commit this as the new default" step to wait for.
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

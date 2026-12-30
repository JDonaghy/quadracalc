//! The Excel/vim keymap switch.
//!
//! [`Keymap`] is which keyboard layer a session is currently driving —
//! `Excel`, this app's own default, or `Vim`, whose normal-mode grid
//! navigation lives in `crate::vim` (and whose mode names the status
//! bar's badge shows, `crate::app::Mode::badge`). Under `Vim` the cell
//! editor and the formula bar also edit through `quadraui`'s single-line
//! vim `Keymap` (`CellGrid::edit_keymap`, wired in `CalcApp::set_keymap`).
//! The switch itself is the `keymap.toggle` command id, a View menu item
//! and a command-palette row (`crate::palette`).
//!
//! The *startup* default is a separate, persisted thing from the
//! runtime switch: [`default_keymap_setting_path`] names a small JSON
//! file under this app's own config directory, [`load_keymap_setting`]
//! reads it (`Keymap::Excel` on anything missing or unreadable), and
//! [`save_keymap_setting`] writes it. Both mirror
//! `crate::file_backstage::default_recent_store_path`/`load_recent`/
//! `record_recent`'s own shape, including the same "explicit opt-in"
//! reasoning: `CalcApp::new` has no way to tell a real binary's `main()`
//! apart from a unit test's, so it never touches this file itself —
//! each binary's own `main()` reads it once at startup through
//! [`crate::CalcApp::default_keymap_setting_path`] and
//! [`crate::CalcApp::set_keymap`], and opts into persistence through
//! [`crate::CalcApp::set_keymap_setting_path`]. Every user-initiated
//! switch — the View menu item and the command palette (both
//! `keymap.toggle`) and `:set keymap=`/`:set km=` — goes through
//! `CalcApp::switch_keymap`, which calls `CalcApp::set_keymap` and then
//! `save_keymap_setting`, so it changes what the *next* session starts
//! in too. Applying the saved setting at startup calls `set_keymap`
//! directly and never writes the file back.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

/// Which keyboard layer a session is driving. `Excel` is this app's own
/// default (`Default` impl below, and [`load_keymap_setting`]'s
/// fallback) — see this module's own top doc for what `Vim` changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keymap {
    #[default]
    Excel,
    Vim,
}

impl Keymap {
    fn as_json_str(self) -> &'static str {
        match self {
            Keymap::Excel => "excel",
            Keymap::Vim => "vim",
        }
    }

    fn from_json_str(s: &str) -> Option<Self> {
        match s {
            "excel" => Some(Keymap::Excel),
            "vim" => Some(Keymap::Vim),
            _ => None,
        }
    }

    /// The other keymap — what `keymap.toggle` switches to.
    pub(crate) fn toggled(self) -> Self {
        match self {
            Keymap::Excel => Keymap::Vim,
            Keymap::Vim => Keymap::Excel,
        }
    }
}

/// The real keymap-setting path, wired through
/// `CalcApp::default_keymap_setting_path` to each binary's own `main()`
/// — the same `XDG_CONFIG_HOME`/`HOME`/`APPDATA` resolution order as
/// `file_backstage::default_recent_store_path`, under the same
/// `quadracalc` config directory but its own file, since the two
/// settings persist independently. `None` on the same "no candidate
/// environment variable at all" case that function's own doc explains.
pub fn default_keymap_setting_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("quadracalc").join("keymap.json"))
}

/// The startup keymap persisted at `path` — `Keymap::Excel` whenever
/// `path` is `None`, or the file there is missing, unreadable, not JSON,
/// or holds anything other than `{"keymap": "excel"}`/`{"keymap":
/// "vim"}`. Never surfaced as an app error, matching
/// `file_backstage::load_recent`'s own "a bad config file just means
/// nothing is set" choice.
pub fn load_keymap_setting(path: Option<&Path>) -> Keymap {
    let Some(path) = path else {
        return Keymap::default();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Keymap::default();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Keymap::default();
    };
    value
        .get("keymap")
        .and_then(Value::as_str)
        .and_then(Keymap::from_json_str)
        .unwrap_or_default()
}

/// Persist `keymap` as the startup default at `path` — a no-op when
/// `path` is `None`, matching `file_backstage::record_recent`'s own
/// "store disabled" shape. Called by `CalcApp::switch_keymap` after
/// every user-initiated switch (the View menu item and the command
/// palette's `keymap.toggle`, and `:set keymap=`/`:set km=`), never by
/// `CalcApp::set_keymap` itself, so applying the saved setting at
/// startup never writes it back. A failed write (an unwritable path, a
/// missing parent directory that can't be created) is silently
/// swallowed, same as `file_backstage::record_recent`: it must never
/// stop the switch or crash the app.
pub(crate) fn save_keymap_setting(path: Option<&Path>, keymap: Keymap) {
    let Some(path) = path else {
        return;
    };
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, json!({ "keymap": keymap.as_json_str() }).to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "quadracalc-keymap-{name}-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    #[test]
    fn excel_is_the_default() {
        assert_eq!(Keymap::default(), Keymap::Excel);
    }

    #[test]
    fn toggled_flips_between_excel_and_vim() {
        assert_eq!(Keymap::Excel.toggled(), Keymap::Vim);
        assert_eq!(Keymap::Vim.toggled(), Keymap::Excel);
    }

    #[test]
    fn load_with_no_store_falls_back_to_excel() {
        assert_eq!(load_keymap_setting(None), Keymap::Excel);
    }

    #[test]
    fn load_with_a_missing_file_falls_back_to_excel() {
        let path = scratch_path("missing");
        assert_eq!(load_keymap_setting(Some(&path)), Keymap::Excel);
    }

    #[test]
    fn load_with_a_corrupt_file_falls_back_to_excel() {
        let path = scratch_path("corrupt");
        std::fs::write(&path, "not json").unwrap();
        assert_eq!(load_keymap_setting(Some(&path)), Keymap::Excel);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_then_load_round_trips_vim() {
        let path = scratch_path("roundtrip-vim");
        save_keymap_setting(Some(&path), Keymap::Vim);
        assert_eq!(load_keymap_setting(Some(&path)), Keymap::Vim);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_then_load_round_trips_excel() {
        let path = scratch_path("roundtrip-excel");
        save_keymap_setting(Some(&path), Keymap::Vim);
        save_keymap_setting(Some(&path), Keymap::Excel);
        assert_eq!(load_keymap_setting(Some(&path)), Keymap::Excel);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn save_with_no_store_is_a_silent_no_op() {
        // Just needs to not panic — there's no path to inspect.
        save_keymap_setting(None, Keymap::Vim);
    }
}

//! The layer between key handling and the app.
//!
//! [`CalcApp::keymap`] turns one `UiEvent` into at most one [`Action`] —
//! pure classification, no mutation and no `Session::execute` call of its
//! own. [`CalcApp::apply_action`] is the one place that turns an `Action`
//! into engine commands (`Session::execute`) and app-state updates. A
//! second keymap — a different set of chords producing the same `Action`s
//! — is a second `&self` method with `keymap`'s own signature; it needs no
//! change to `apply_action` at all.
//!
//! Counts and cell ranges a chord resolves (a repeated arrow, a page of
//! rows, the selection an undo/clear acts on) are carried on the `Action`
//! itself rather than recomputed from scratch on the apply side, the same
//! split `cell-sheet-tui` draws between its own keymap and apply step.

/// One user-facing effect a keymap can resolve a key chord to.
///
/// Every variant here is deliberately a *request*, not a command id —
/// `CalcApp::apply_action` still decides which `Session::execute` call (if
/// any) carries it out, exactly as the inline shortcut handling it replaces
/// did.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Action {
    /// Ctrl+F opens Find, Ctrl+H opens Find & Replace; already open, either
    /// just gives the panel the keyboard back.
    OpenFind { replace: bool },
    /// Ctrl+Shift+P, or a bare `:` on a TUI-shaped backend, opens the
    /// command palette.
    OpenPalette,
    /// Ctrl+F1 — Excel's own shortcut — toggles the ribbon.
    ToggleRibbon,
    /// Ctrl+F3 toggles the Name Manager sidebar.
    ToggleSidebar,
    /// Escape outside an active edit collapses a range selection to the
    /// cursor.
    CollapseSelection,
    /// Delete clears every cell in the selection.
    ClearSelection,
    /// Backspace clears the active cell alone and opens an edit on it.
    ClearActiveCellAndEdit,
    /// Ctrl+S saves; Ctrl+Shift+S runs Save As.
    Save { save_as: bool },
    /// Ctrl+O opens a workbook.
    Open,
    /// Ctrl+Z undoes the last engine command.
    Undo,
    /// Ctrl+Y redoes the last undone command.
    Redo,
    /// Ctrl+PageUp switches to the previous sheet tab.
    PreviousSheet,
    /// Ctrl+PageDown switches to the next sheet tab.
    NextSheet,
    /// Ctrl+C copies the selection.
    Copy,
    /// Ctrl+X cuts the selection.
    Cut,
    /// Ctrl+D fills the selection down from its top row.
    FillDown,
    /// Ctrl+R fills the selection right from its left column.
    FillRight,
    /// F2, pressed while already editing, toggles between Excel's Edit and
    /// Enter caret modes instead of starting a new edit.
    ToggleEditMode,
    /// An arrow, Shift+arrow, PageUp or PageDown while the caret sits in a
    /// point position builds or extends an A1 reference into the edit text
    /// — `delta` is the same row/column count (already resolved against
    /// the viewport's page size) the point-mode session advances by, and
    /// `extend` is whether Shift was held.
    PointAdvance { delta: (isize, isize), extend: bool },
}

//! The Save / Don't Save / Cancel confirmation shown before discarding a
//! dirty workbook — quitting (Ctrl/Cmd+Q, File › Quit), closing the
//! window (`UiEvent::WindowClose`), and the engine's own
//! `Dialog("saveChanges", {title})` request all open the same
//! [`QuitDialog`] (see `CalcApp::request_quit` and `crate::ui_requests`).
//!
//! Composes [`quadraui::MessageDialog`] exactly the way
//! [`crate::format_picker::FormatPicker`] does: a host that reads raw
//! [`UiEvent`]s keeps the widget and its [`MessageDialogState`], paints it
//! through [`ScreenLayout`], and resolves each event through
//! [`MessageDialog::handle_event`].
//!
//! [`QuitDialog`] itself only ever asks about one workbook at a time —
//! its `title` is one book's own display title, and it never reads
//! `Session::window_list` or anything else multi-document. Asking about
//! *several* dirty books in turn (the engine already supports more than
//! one open document — `Session::add_document`, reachable today through
//! the always-enabled `file.new` catalog command) is `app.rs`'s own job:
//! `CalcApp::request_quit` walks every dirty book in `window.list` order
//! and opens a fresh [`QuitDialog`] for each in `CalcApp::advance_quit`,
//! this widget staying exactly as single-book as it looks here.

#[cfg(test)]
use quadraui::Dialog;
use quadraui::{
    Backend, DialogHit, DialogLayout, DialogSeverity, Handled, MessageDialog, MessageDialogButton,
    MessageDialogOptions, MessageDialogState, ScreenLayout, Surface, UiEvent, WidgetId,
};

/// What resolving (or not resolving) one event did, mirroring
/// [`crate::format_picker::PickerOutcome`]'s own shape so `app.rs` routes
/// both the same way.
pub enum QuitOutcome {
    /// Keyboard focus moved among the buttons — redraw, dialog stays open.
    Changed,
    /// Escape, a click outside the dialog's bounds, or the explicit
    /// Cancel button: close the dialog and abort the quit.
    Cancel,
    /// "Don't Save": discard the change and proceed with the quit.
    DontSave,
    /// "Save": the caller should run `CalcApp::save` and, only if the
    /// workbook is no longer dirty afterwards (`CalcApp::save` itself
    /// opened a Save As dialog that could still have been cancelled),
    /// proceed with the quit.
    Save,
    /// The event meant nothing to the dialog.
    Ignored,
}

/// Open, modal confirmation state for one dirty workbook. `app.rs` holds
/// one of these in `Some` exactly like
/// [`crate::format_picker::FormatPicker`], feeding it every event while
/// it's open.
pub struct QuitDialog {
    dialog: MessageDialog,
    dialog_state: MessageDialogState,
    save_id: WidgetId,
    dont_save_id: WidgetId,
}

impl QuitDialog {
    /// `title` is the dirty workbook's own display title (`CalcApp`'s own
    /// `doc.display_title()` — "Book1" for a never-saved new book, the
    /// file's own name once it has one).
    pub fn open(title: &str) -> Self {
        let save_id = WidgetId::new("quadracalc-quit-dialog:save");
        let dont_save_id = WidgetId::new("quadracalc-quit-dialog:dont-save");
        let cancel_id = WidgetId::new("quadracalc-quit-dialog:cancel");
        // Save, Don't Save, Cancel — in that left-to-right order, so a
        // test locating the plain "Save" button by its painted text
        // (`ConformanceDriver::click_text`) finds it before "Don't Save"
        // rather than landing inside that later button's own label.
        let buttons = vec![
            MessageDialogButton {
                id: save_id,
                label: "Save".to_string(),
                is_default: true,
                is_cancel: false,
                spec: None,
            },
            MessageDialogButton {
                id: dont_save_id,
                label: "Don't Save".to_string(),
                is_default: false,
                is_cancel: false,
                spec: None,
            },
            MessageDialogButton {
                id: cancel_id,
                label: "Cancel".to_string(),
                is_default: false,
                is_cancel: true,
                spec: None,
            },
        ];
        // The title deliberately avoids the standalone word "Save"
        // (capitalised, matching the button's own label exactly): every
        // button here paints below the title in the same frame, and
        // `ConformanceDriver::click_text`'s underlying search
        // (`TuiDriver::find_bounds`/its GTK pixel-search equivalent)
        // returns the *first* on-screen match scanning top to bottom —
        // a title containing "Save" would shadow the "Save" button
        // itself, since the title always paints first.
        let dialog = MessageDialog::new(MessageDialogOptions {
            title: format!("\"{title}\" has unsaved changes"),
            body: "Your changes will be lost if you don't save them.".to_string(),
            buttons,
            severity: Some(DialogSeverity::Warning),
        })
        .with_id("quadracalc-quit-dialog");
        Self {
            dialog,
            dialog_state: MessageDialogState::default(),
            save_id,
            dont_save_id,
        }
    }

    /// The dialog descriptor this is currently showing — only this
    /// module's own tests read it directly; `app.rs` paints through
    /// [`Self::render`] instead.
    #[cfg(test)]
    fn dialog(&self) -> &Dialog {
        &self.dialog.dialog
    }

    /// This frame's [`DialogLayout`], centred in `backend`'s viewport —
    /// the same `layout_primitive` call [`Self::render`]'s `Surface::Widget`
    /// resolves when it paints, so a click [`Self::handle_event`]
    /// hit-tests against it always lands on what was painted.
    fn layout(&self, backend: &dyn Backend) -> DialogLayout {
        self.dialog.dialog_layout(backend)
    }

    /// Push this frame's dialog over the whole viewport — the same
    /// `ScreenLayout`/`Surface` path every other overlay in this app (the
    /// palette, the format picker) paints through, so it shows up in the
    /// accessibility tree and the MCP `snapshot`/`act` surface while it's
    /// open.
    pub fn render(&self, layout: &mut ScreenLayout, backend: &dyn Backend) {
        layout.push(Surface::Widget {
            rect: backend.viewport().rect(),
            widget: Box::new(self.dialog.clone()),
        });
    }

    /// Feed one event to the dialog. A `MouseDown` is hit-tested against
    /// [`Self::layout`] directly instead of going through
    /// [`MessageDialog::handle_event`], whose own click handling treats a
    /// press outside the dialog as consumed rather than as a cancel —
    /// this dialog closes (aborting the quit) on an outside click, the
    /// same as [`crate::format_picker::FormatPicker`] does.
    ///
    /// A `DoubleClick` gets the exact same hit-test, per `UiEvent`'s own
    /// doc ("a widget with no double-click meaning of its own receives
    /// this as a plain press") — this dialog has none. It matters here
    /// more than most: resolving one dirty book in
    /// `CalcApp::request_quit`'s own sweep opens the next book's
    /// `QuitDialog` at the exact same screen position, so a user
    /// quick-clicking "Don't Save" twice in a row (once per book) is
    /// indistinguishable, at the backend level, from one double-click on
    /// a single dialog that never moved.
    pub fn handle_event(&mut self, event: &UiEvent, backend: &dyn Backend) -> QuitOutcome {
        if let UiEvent::MouseDown { position, .. } | UiEvent::DoubleClick { position, .. } = event {
            return match self.layout(backend).hit_test(position.x, position.y) {
                DialogHit::Button(id) => self.resolve(id),
                DialogHit::Outside => QuitOutcome::Cancel,
                DialogHit::Body | DialogHit::BodyToolbarButton(_) => QuitOutcome::Changed,
            };
        }
        match self
            .dialog
            .handle_event(&mut self.dialog_state, event, backend)
        {
            Handled::Event(chosen) => self.resolve(chosen),
            Handled::Consumed => QuitOutcome::Changed,
            Handled::Ignored => QuitOutcome::Ignored,
        }
    }

    /// Map a resolved button id back onto a [`QuitOutcome`]: both
    /// `cancel_id` and anything that isn't one of the three ids this
    /// dialog built (shouldn't happen) resolve to `Cancel` rather than
    /// silently quitting.
    fn resolve(&self, chosen: WidgetId) -> QuitOutcome {
        if chosen == self.save_id {
            QuitOutcome::Save
        } else if chosen == self.dont_save_id {
            QuitOutcome::DontSave
        } else {
            QuitOutcome::Cancel
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn open_titles_the_dialog_with_the_workbook_name() {
        let dialog = QuitDialog::open("Book1");
        assert_eq!(
            dialog.dialog().title.spans[0].text,
            "\"Book1\" has unsaved changes"
        );
    }

    #[test]
    fn open_has_three_buttons_save_dont_save_cancel_in_that_order() {
        let dialog = QuitDialog::open("Book1");
        let labels: Vec<&str> = dialog
            .dialog()
            .buttons
            .iter()
            .map(|b| b.label.as_str())
            .collect();
        assert_eq!(labels, ["Save", "Don't Save", "Cancel"]);
    }
}

//! The title-bar icon row: Save, Undo, Redo and the command palette, as
//! a quick-access strip on the window's title row beside the macOS
//! traffic lights (the row Excel for Mac and the GridCraft ribbon both
//! put theirs on). Only a window created with a client-side title bar
//! has one; see `CalcApp::set_client_titlebar`.
//!
//! Every button but the palette runs the same catalog command id the
//! ribbon and menus run, through `CalcApp::run_command_id`.

use quadraui::{
    ButtonSize, ButtonSpec, ButtonVariant, Icon, Toolbar, ToolbarButton, ToolbarOrientation,
    WidgetId,
};

/// The palette button's id. Not a catalog command: the app handles it.
pub const PALETTE_ID: &str = "quadracalc-title:palette";

/// `(id, label, codicon name, ASCII fallback)`. A `None` name is a
/// button whose icon is not in quadraui 0.26's bundled codicon subset
/// (undo and redo): it stays a text button until the next quadraui
/// release ships them (quadraui#3930), instead of borrowing a glyph from
/// somewhere else.
const BUTTONS: &[(&str, &str, Option<&str>, &str)] = &[
    ("file.save", "Save", Some("save"), "S"),
    ("edit.undo", "Undo", None, ""),
    ("edit.redo", "Redo", None, ""),
    (PALETTE_ID, "Commands", Some("search"), "?"),
];

/// Which of the row's buttons are enabled this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Availability {
    pub undo: bool,
    pub redo: bool,
}

impl Default for Availability {
    fn default() -> Self {
        Self {
            undo: true,
            redo: true,
        }
    }
}

/// The row as a quadraui toolbar: the buttons, then the window title
/// centred in the space that is left. `glyphs` is the same flag the
/// ribbon follows; without it every button is its text label.
pub fn toolbar(title: &str, glyphs: bool, available: Availability) -> Toolbar {
    let mut buttons: Vec<ToolbarButton> = BUTTONS
        .iter()
        .map(|&(id, label, name, fallback)| {
            let enabled = match id {
                "edit.undo" => available.undo,
                "edit.redo" => available.redo,
                _ => true,
            };
            let icon = name
                .filter(|_| glyphs)
                .and_then(|name| Icon::codicon(name, fallback));
            let mut spec = ButtonSpec::new(label);
            spec.size = ButtonSize::Normal;
            spec.variant = if icon.is_some() {
                ButtonVariant::Icon
            } else {
                ButtonVariant::Ghost
            };
            spec.icon = icon.clone();
            spec.tooltip = Some(label.to_string());
            ToolbarButton::Action {
                id: WidgetId::new(id),
                label: label.to_string(),
                icon: icon.map(|i| i.glyph),
                key_hint: None,
                enabled,
                is_active: false,
                tooltip: label.to_string(),
                spec: Some(spec),
            }
        })
        .collect();
    buttons.push(ToolbarButton::Spacer);
    buttons.push(ToolbarButton::Label {
        text: title.to_string(),
        fg: None,
    });
    buttons.push(ToolbarButton::Spacer);
    Toolbar::new(WidgetId::new("quadracalc-titlebar"))
        .with_buttons(buttons)
        .with_orientation(ToolbarOrientation::Horizontal)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action_ids(bar: &Toolbar) -> Vec<String> {
        bar.buttons
            .iter()
            .filter_map(|b| match b {
                ToolbarButton::Action { id, .. } => Some(id.as_str().to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_row_is_save_undo_redo_and_the_palette_then_the_title() {
        let bar = toolbar("Book1", true, Availability::default());
        assert_eq!(
            action_ids(&bar),
            ["file.save", "edit.undo", "edit.redo", PALETTE_ID]
        );
        assert!(matches!(bar.buttons.last(), Some(ToolbarButton::Spacer)));
        assert!(
            bar.buttons
                .iter()
                .any(|b| matches!(b, ToolbarButton::Label { text, .. } if text == "Book1"))
        );
    }

    #[test]
    fn every_named_codicon_exists_and_the_gaps_are_exactly_undo_and_redo() {
        for &(id, _, name, fallback) in BUTTONS {
            if let Some(name) = name {
                assert!(
                    Icon::codicon(name, fallback).is_some(),
                    "{id}: {name:?} is not a bundled codicon"
                );
            }
        }
        let text_only: Vec<_> = BUTTONS
            .iter()
            .filter(|b| b.2.is_none())
            .map(|b| b.0)
            .collect();
        assert_eq!(text_only, ["edit.undo", "edit.redo"]);
    }

    #[test]
    fn without_glyphs_every_button_is_text_and_availability_greys_undo_redo() {
        let bar = toolbar(
            "Book1",
            false,
            Availability {
                undo: false,
                redo: true,
            },
        );
        for b in &bar.buttons {
            if let ToolbarButton::Action {
                id,
                icon,
                spec,
                enabled,
                ..
            } = b
            {
                assert!(
                    icon.is_none(),
                    "{} has an icon with glyphs off",
                    id.as_str()
                );
                assert!(spec.as_ref().unwrap().icon.is_none());
                assert_eq!(*enabled, id.as_str() != "edit.undo");
            }
        }
    }
}

//! Generic parameter prompt for a catalog command whose only obstacle is
//! a required field this app has no other way to supply: `sheet.rename`'s
//! `name`, `home.columnWidth`'s `chars`, `home.rowHeight`'s `points`,
//! `home.defaultWidth`'s `width`, `edit.goTo`'s `reference` and
//! `data.sort`'s `keys: [{column, order}]` — the last one exercises
//! [`Target::ArrayField`] (several fields building one object inside a
//! nested array) and [`FieldValue::Choice`] (a fixed choice, `order`'s
//! ascending/descending) together.
//!
//! [`spec_for`] is this module's one table: a command id maps to a
//! dialog title and a list of fields, each with a default read from
//! `session` (the current sheet name, the active cell's column width in
//! characters, …) and a [`Target`] saying where its value lands in the
//! params object [`gridcraft_engine::Session::execute`] runs the command
//! with. [`has_prompt`] is all [`crate::palette`] needs to classify an
//! id as runnable — the same shape as
//! [`crate::format_picker::has_picker`]'s own override.
//!
//! [`ParamPrompt`] hosts the collected fields in a
//! [`quadraui::FormDialog`] — this app's first use of that widget, per
//! this repo's CLAUDE.md: quadracalc builds no widgets of its own, and
//! quadraui already ships the one this needed. OK builds the params
//! object and reports [`PromptOutcome::Submit`] for `app.rs` to run
//! through [`crate::CalcApp::execute`]; Escape (routed to the dialog's
//! Cancel button by [`quadraui::FormDialog`] itself) and a click outside
//! report [`PromptOutcome::Closed`]/consumed respectively. An engine
//! error from that `execute` is not this module's to detect — `app.rs`
//! calls [`ParamPrompt::set_error`] with it, which shows inside the
//! dialog's body and leaves it open rather than closing on a rejected
//! value, the same "keep editing, don't lose what was typed" shape
//! issue #67 gave cell editing.
//!
//! Every text/number field is single-line, so Enter committing one
//! (`FormEvent::TextInputCommitted`, which [`quadraui::FormDialog`]'s
//! own keyboard model fires on Enter while no button has focus) submits
//! the whole prompt when it's the *last* field in [`spec_for`]'s own
//! order, and otherwise just advances focus to the next one — the same
//! place Tab would land, so repeatedly pressing Enter walks every field
//! and submits once it reaches the end. A single-field prompt (every
//! entry but `data.sort`) submits on its only field's first Enter, which
//! is this module's own conformance scenarios' shortcut
//! (`tests/conformance/mod.rs`'s `rename_sheet_from_palette` et al.). A
//! trailing `FieldValue::Choice` field has no `TextInputCommitted` of its
//! own to submit on (`FieldKind::Dropdown` commits on Up/Down, not
//! Enter) — `spec_for` puts `data.sort`'s choice field first and its
//! text field last so the prompt still ends on one Enter commits.

use gridcraft_engine::Session;
use quadraui::{
    Backend, DialogButton, FieldKind, Form, FormDialog, FormDialogAction, FormDialogState,
    FormEvent, FormField, Handled, ScreenLayout, StyledText, Surface, UiEvent, WidgetId,
};
use serde_json::{Map, Value, json};

/// Whether [`spec_for`] knows `id` — all [`crate::palette`] and
/// `app.rs`'s `run_command_id` need, since neither looks at the fields
/// themselves.
pub fn has_prompt(id: &str) -> bool {
    matches!(
        id,
        "sheet.rename"
            | "home.columnWidth"
            | "home.rowHeight"
            | "home.defaultWidth"
            | "edit.goTo"
            | "data.sort"
    )
}

/// Where a field's value lands in the params object
/// [`gridcraft_engine::Session::execute`] runs the command with.
#[derive(Debug, Clone, Copy)]
enum Target {
    /// `{ <name>: value }` at the params' top level.
    Top(&'static str),
    /// `{ <array>: [ { …, <field>: value, … } ] }` — `index` is which
    /// element of `array` this field's value belongs to, so several
    /// fields sharing an `index` build one object inside it
    /// (`data.sort`'s `keys: [{column, order}]`, one field each for
    /// `column` and `order`, both at `index: 0`).
    ArrayField {
        array: &'static str,
        index: usize,
        field: &'static str,
    },
}

/// One field's current value, owned by [`ParamPrompt`] across frames —
/// `quadraui::primitives::form`'s own "app owns the data" contract: the
/// `Form` primitive is rebuilt from this, never the other way round.
#[derive(Debug, Clone)]
enum FieldValue {
    /// Free text, submitted as a JSON string.
    Text(String),
    /// A number, edited as text — the same keystrokes, and the same
    /// select-all-on-open, as [`Self::Text`] — and parsed to `f64` on
    /// submit. A value that fails to parse blocks submission with an
    /// inline error instead of running the command with a silently
    /// wrong one.
    Number(String),
    /// A fixed choice, committed immediately on every Up/Down move
    /// ([`FieldKind::Dropdown`]'s own contract — there's no separate
    /// open/confirm step to wait for). `options`' first element of each
    /// pair is the label shown in the dropdown; the second is the value
    /// actually submitted (`data.sort`'s own `order` needs the engine's
    /// `asc`/`desc` tokens, not the "A to Z"/"Z to A" a reader wants).
    Choice {
        options: &'static [(&'static str, &'static str)],
        selected: usize,
    },
}

/// One field this prompt collects.
#[derive(Debug, Clone)]
struct Field {
    id: WidgetId,
    label: &'static str,
    target: Target,
    value: FieldValue,
}

impl Field {
    fn text(id_suffix: &str, label: &'static str, target: Target, default: String) -> Self {
        Self {
            id: WidgetId::new(format!("quadracalc-param-prompt:{id_suffix}")),
            label,
            target,
            value: FieldValue::Text(default),
        }
    }

    fn number(id_suffix: &str, label: &'static str, target: Target, default: f64) -> Self {
        Self {
            id: WidgetId::new(format!("quadracalc-param-prompt:{id_suffix}")),
            label,
            target,
            value: FieldValue::Number(format_number(default)),
        }
    }

    fn choice(
        id_suffix: &str,
        label: &'static str,
        target: Target,
        options: &'static [(&'static str, &'static str)],
        default_idx: usize,
    ) -> Self {
        Self {
            id: WidgetId::new(format!("quadracalc-param-prompt:{id_suffix}")),
            label,
            target,
            value: FieldValue::Choice {
                options,
                selected: default_idx,
            },
        }
    }

    /// This field's live [`FormField`] — a single-line [`FieldKind`]
    /// seeded so the first keystroke replaces the whole default (select
    /// all, cursor at the end), the same convention `crate::find`'s own
    /// `FindBar::open`/`refocus` use for a pre-filled query.
    fn to_form_field(&self) -> FormField {
        let kind = match &self.value {
            FieldValue::Text(v) | FieldValue::Number(v) => {
                let len = v.len();
                FieldKind::TextInput {
                    value: v.clone(),
                    placeholder: String::new(),
                    cursor: Some(len),
                    selection_anchor: (len > 0).then_some(0),
                }
            }
            FieldValue::Choice { options, selected } => FieldKind::Dropdown {
                options: options
                    .iter()
                    .map(|(label, _)| StyledText::plain(*label))
                    .collect(),
                selected_idx: *selected,
            },
        };
        FormField {
            id: self.id,
            label: StyledText::plain(self.label),
            kind,
            hint: StyledText::default(),
            disabled: false,
            validation: None,
            label_position: None,
            label_align: None,
            label_width: None,
            tab_index: None,
            control_width: None,
            min_control_width: None,
            row_align: None,
        }
    }
}

/// `(dialog title, fields)` for every command id [`has_prompt`] knows,
/// each field's default read from `session`'s current state; `None` for
/// everything else.
fn spec_for(session: &Session, id: &str) -> Option<(&'static str, Vec<Field>)> {
    let doc = session.doc().ok();
    let sheet = doc.and_then(|d| d.wb.active());
    match id {
        "sheet.rename" => {
            let name = sheet.map(|s| s.name.clone()).unwrap_or_default();
            Some((
                "Rename Sheet",
                vec![Field::text(
                    "sheet.rename:name",
                    "Name",
                    Target::Top("name"),
                    name,
                )],
            ))
        }
        "home.columnWidth" => {
            let col = doc.map(|d| d.selection.active.col).unwrap_or(0);
            let px = sheet.map(|s| s.col_width(col) as f64).unwrap_or(64.0);
            Some((
                "Column Width",
                vec![Field::number(
                    "home.columnWidth:chars",
                    "Width (characters)",
                    Target::Top("chars"),
                    px_to_chars(px),
                )],
            ))
        }
        "home.rowHeight" => {
            let row = doc.map(|d| d.selection.active.row).unwrap_or(0);
            let px = sheet.map(|s| s.row_height(row) as f64).unwrap_or(20.0);
            Some((
                "Row Height",
                vec![Field::number(
                    "home.rowHeight:points",
                    "Height (points)",
                    Target::Top("points"),
                    px_to_points(px),
                )],
            ))
        }
        "home.defaultWidth" => {
            let width = sheet.map(|s| s.default_col_width as f64).unwrap_or(64.0);
            Some((
                "Default Width",
                vec![Field::number(
                    "home.defaultWidth:width",
                    "Width (pixels)",
                    Target::Top("width"),
                    width,
                )],
            ))
        }
        "edit.goTo" => Some((
            "Go To",
            vec![Field::text(
                "edit.goTo:reference",
                "Reference",
                Target::Top("reference"),
                String::new(),
            )],
        )),
        // `order` first and `column` last: a trailing `FieldValue::Choice`
        // has no `TextInputCommitted` of its own to submit the prompt on
        // — see this module's top doc.
        "data.sort" => {
            let column = doc
                .map(|d| crate::address::column_label(d.selection.active.col))
                .unwrap_or_else(|| "A".to_string());
            Some((
                "Sort",
                vec![
                    Field::choice(
                        "data.sort:order",
                        "Order",
                        Target::ArrayField {
                            array: "keys",
                            index: 0,
                            field: "order",
                        },
                        &[("A to Z", "asc"), ("Z to A", "desc")],
                        0,
                    ),
                    Field::text(
                        "data.sort:column",
                        "Column",
                        Target::ArrayField {
                            array: "keys",
                            index: 0,
                            field: "column",
                        },
                        column,
                    ),
                ],
            ))
        }
        _ => None,
    }
}

/// Inverse of the engine's own characters → pixels conversion, read
/// straight from the model crate `gridcraft_engine` re-exports (`pub use
/// gridcraft_model as model`) rather than duplicated here — the engine's
/// own `cmd::format::sizes::chars_to_points` isn't public to this crate,
/// but its exact inverse already is.
fn px_to_chars(px: f64) -> f64 {
    gridcraft_engine::model::points_to_chars(px)
}

/// Inverse of the engine's own points → pixels conversion for row
/// height (`points * 4.0 / 3.0`) — see [`px_to_chars`]'s own doc for why
/// an approximate default is fine here.
fn px_to_points(px: f64) -> f64 {
    px * 0.75
}

/// `v` as a field's starting text: a whole number with no decimal
/// point, otherwise two decimal places.
fn format_number(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

/// The params object [`gridcraft_engine::Session::execute`] runs
/// `command_id` with, or the first field whose text failed to parse as
/// a number.
fn build_params(fields: &[Field]) -> Result<Value, String> {
    let mut map = Map::new();
    for field in fields {
        let value = match &field.value {
            FieldValue::Text(s) => Value::String(s.clone()),
            FieldValue::Number(s) => {
                let n: f64 = s
                    .trim()
                    .parse()
                    .map_err(|_| format!("{}: not a number", field.label))?;
                json!(n)
            }
            FieldValue::Choice { options, selected } => Value::String(
                options
                    .get(*selected)
                    .map(|(_, value)| *value)
                    .unwrap_or_default()
                    .to_string(),
            ),
        };
        match field.target {
            Target::Top(name) => {
                map.insert(name.to_string(), value);
            }
            Target::ArrayField {
                array,
                index,
                field: field_name,
            } => {
                let entry = map
                    .entry(array.to_string())
                    .or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(items) = entry {
                    while items.len() <= index {
                        items.push(Value::Object(Map::new()));
                    }
                    if let Value::Object(obj) = &mut items[index] {
                        obj.insert(field_name.to_string(), value);
                    }
                }
            }
        }
    }
    Ok(Value::Object(map))
}

/// What [`ParamPrompt::handle_event`] did, mirroring
/// [`crate::format_picker::PickerOutcome`]'s own shape so `app.rs`
/// routes both the same way.
pub enum PromptOutcome {
    /// A field edited, or keyboard focus moved — redraw, prompt stays
    /// open.
    Changed,
    /// Cancel (click or Escape): close the prompt with no further
    /// action.
    Closed,
    /// OK, or Enter committing a field (see this module's top doc):
    /// run this id with these params and close the prompt — unless
    /// `app.rs`'s `execute` rejects them, in which case it calls
    /// [`ParamPrompt::set_error`] instead of closing.
    Submit(&'static str, Value),
    /// The event meant nothing to the prompt.
    Ignored,
}

/// Open, modal prompt state for one command id's [`spec_for`] fields.
/// `app.rs` holds one of these in `Some` exactly like
/// [`crate::format_picker::FormatPicker`], feeding it every event while
/// it's open.
pub struct ParamPrompt {
    command_id: &'static str,
    fields: Vec<Field>,
    dialog: FormDialog,
    state: FormDialogState,
    ok_id: WidgetId,
    cancel_id: WidgetId,
}

impl ParamPrompt {
    /// `None` when `id` has no [`spec_for`] entry — the caller only
    /// ever reaches this after [`has_prompt`] already confirmed `Some`,
    /// so this should never actually return `None` in practice (the
    /// same "shouldn't happen" shape as
    /// [`crate::format_picker::FormatPicker::open`]).
    pub fn open(session: &Session, id: &'static str) -> Option<Self> {
        let (title, fields) = spec_for(session, id)?;
        let ok_id = WidgetId::new(format!("quadracalc-param-prompt:{id}:ok"));
        let cancel_id = WidgetId::new(format!("quadracalc-param-prompt:{id}:cancel"));
        let mut dialog = FormDialog::new(
            WidgetId::new(format!("quadracalc-param-prompt:{id}")),
            title,
        )
        .with_buttons(vec![
            DialogButton {
                id: cancel_id,
                label: "Cancel".to_string(),
                is_default: false,
                is_cancel: true,
                tint: None,
                spec: None,
            },
            DialogButton {
                id: ok_id,
                label: "OK".to_string(),
                is_default: true,
                is_cancel: false,
                tint: None,
                spec: None,
            },
        ]);
        dialog.form = Some(Form {
            id: WidgetId::new(format!("quadracalc-param-prompt:{id}:form")),
            fields: fields.iter().map(Field::to_form_field).collect(),
            focused_field: fields.first().map(|f| f.id),
            scroll_offset: 0,
            has_focus: true,
            label_position: Default::default(),
            label_align: Default::default(),
            label_width: None,
            control_width: Default::default(),
            min_control_width: None,
            spacing: Default::default(),
        });
        Some(Self {
            command_id: id,
            fields,
            dialog,
            state: FormDialogState::default(),
            ok_id,
            cancel_id,
        })
    }

    /// Show `message` inside the dialog's body and leave it open — what
    /// `app.rs` calls when `execute`ing [`PromptOutcome::Submit`]'s
    /// params rejects them.
    pub fn set_error(&mut self, message: &str) {
        self.dialog.body = vec![StyledText::plain(message.to_string())];
    }

    /// Push this frame's dialog over the whole viewport — the same
    /// `ScreenLayout`/`Surface` path every other overlay in this app (the
    /// palette, the format picker) paints through, so the prompt shows up
    /// in the accessibility tree and the MCP `snapshot`/`act` surface
    /// while it's open. `painted` bakes this controller's own
    /// `FormDialogState` into the pushed copy (per
    /// `quadraui::compose::FormDialog`'s own "raw-event host" doc
    /// section) rather than relying on the runtime's widget-state store,
    /// which nothing ever populates for a widget this app drives by
    /// hand instead of through its frame tree.
    pub fn render(&self, layout: &mut ScreenLayout, backend: &dyn Backend) {
        layout.push(Surface::Widget {
            rect: backend.viewport().rect(),
            widget: Box::new(self.dialog.painted(&self.state)),
        });
    }

    /// Feed one event to the prompt.
    pub fn handle_event(&mut self, event: &UiEvent, backend: &dyn Backend) -> PromptOutcome {
        match self.dialog.handle_event(&mut self.state, event, backend) {
            Handled::Event(FormDialogAction::ButtonClicked(id)) => {
                if id == self.cancel_id {
                    PromptOutcome::Closed
                } else if id == self.ok_id {
                    self.try_submit()
                } else {
                    PromptOutcome::Ignored
                }
            }
            // Enter committing a text/number field (no button focused)
            // submits the prompt once it's the last field, otherwise it
            // advances focus to the next one — see this module's top
            // doc.
            Handled::Event(FormDialogAction::FormAction(FormEvent::TextInputCommitted {
                id,
                value,
            })) => {
                self.set_text_value(id, value);
                match self.fields.iter().position(|f| f.id == id) {
                    Some(i) if i + 1 < self.fields.len() => {
                        let next = self.fields[i + 1].id;
                        if let Some(form) = &mut self.dialog.form {
                            form.focused_field = Some(next);
                        }
                        PromptOutcome::Changed
                    }
                    _ => self.try_submit(),
                }
            }
            Handled::Event(FormDialogAction::FormAction(event)) => {
                self.apply_form_event(&event);
                PromptOutcome::Changed
            }
            Handled::Consumed => PromptOutcome::Changed,
            Handled::Ignored => PromptOutcome::Ignored,
        }
    }

    /// Build this prompt's params and report [`PromptOutcome::Submit`],
    /// or show the parse error inline and stay open.
    fn try_submit(&mut self) -> PromptOutcome {
        match build_params(&self.fields) {
            Ok(params) => PromptOutcome::Submit(self.command_id, params),
            Err(message) => {
                self.set_error(&message);
                PromptOutcome::Changed
            }
        }
    }

    /// Apply a field-level [`FormEvent`] other than
    /// `TextInputCommitted` (handled by [`Self::handle_event`] itself) —
    /// everything [`quadraui::FormDialog::handle_event`] doesn't already
    /// apply on `self.dialog.form` for us (it applies
    /// `FormEvent::FocusChanged` internally; see its own doc).
    fn apply_form_event(&mut self, event: &FormEvent) {
        match event {
            FormEvent::TextInputChanged { id, value } => self.set_text_value(*id, value.clone()),
            FormEvent::DropdownChanged { id, selected_idx } => self.set_choice(*id, *selected_idx),
            _ => {}
        }
    }

    fn set_text_value(&mut self, id: WidgetId, value: String) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.id == id) {
            match &mut f.value {
                FieldValue::Text(v) | FieldValue::Number(v) => *v = value.clone(),
                FieldValue::Choice { .. } => {}
            }
        }
        if let Some(form) = &mut self.dialog.form
            && let Some(field) = form.fields.iter_mut().find(|f| f.id == id)
            && let FieldKind::TextInput { value: v, .. } = &mut field.kind
        {
            *v = value;
        }
    }

    fn set_choice(&mut self, id: WidgetId, idx: usize) {
        if let Some(f) = self.fields.iter_mut().find(|f| f.id == id)
            && let FieldValue::Choice { selected, .. } = &mut f.value
        {
            *selected = idx;
        }
        if let Some(form) = &mut self.dialog.form
            && let Some(field) = form.fields.iter_mut().find(|f| f.id == id)
            && let FieldKind::Dropdown { selected_idx, .. } = &mut field.kind
        {
            *selected_idx = idx;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quadraui::tui::TuiBackend;
    use quadraui::{Key, Modifiers, NamedKey, Viewport};

    fn session() -> Session {
        let mut s = Session::new();
        s.new_workbook();
        s
    }

    fn backend() -> TuiBackend {
        let mut b = TuiBackend::new();
        b.begin_frame(Viewport::new(80.0, 20.0, 1.0));
        b
    }

    #[test]
    fn every_known_id_has_at_least_one_field() {
        let s = session();
        for id in [
            "sheet.rename",
            "home.columnWidth",
            "home.rowHeight",
            "home.defaultWidth",
            "edit.goTo",
            "data.sort",
        ] {
            assert!(has_prompt(id), "{id}");
            let (_, fields) = spec_for(&s, id).unwrap_or_else(|| panic!("{id} has no prompt"));
            assert!(!fields.is_empty(), "{id}");
        }
    }

    /// `data.sort`'s two fields share `index: 0` of `keys`, so typing a
    /// column and pressing Enter twice (the second Enter on the last
    /// field, per this module's top doc) submits `{keys: [{column,
    /// order}]}` without ever touching the `order` dropdown — it keeps
    /// its default, ascending.
    #[test]
    fn data_sort_builds_a_nested_keys_array_from_its_default_order_and_a_typed_column() {
        let s = session();
        let mut prompt = ParamPrompt::open(&s, "data.sort").unwrap();
        let b = backend();
        let tab = UiEvent::KeyPressed {
            key: Key::Named(NamedKey::Tab),
            modifiers: Modifiers::default(),
            repeat: false,
        };
        prompt.handle_event(&tab, &b); // order -> column
        for c in "B".chars() {
            let key = UiEvent::KeyPressed {
                key: Key::Char(c),
                modifiers: Modifiers::default(),
                repeat: false,
            };
            prompt.handle_event(&key, &b);
        }
        let enter = UiEvent::KeyPressed {
            key: Key::Named(NamedKey::Enter),
            modifiers: Modifiers::default(),
            repeat: false,
        };
        match prompt.handle_event(&enter, &b) {
            PromptOutcome::Submit(id, params) => {
                assert_eq!(id, "data.sort");
                assert_eq!(
                    params,
                    json!({ "keys": [ { "order": "asc", "column": "B" } ] })
                );
            }
            other => panic!(
                "expected Submit: {}",
                matches!(other, PromptOutcome::Changed)
            ),
        }
    }

    #[test]
    fn unrelated_ids_have_no_prompt() {
        assert!(!has_prompt("home.bold"));
        assert!(!has_prompt("file.open"));
    }

    #[test]
    fn sheet_rename_defaults_to_the_current_sheet_name() {
        let s = session();
        let (_, fields) = spec_for(&s, "sheet.rename").unwrap();
        match &fields[0].value {
            FieldValue::Text(name) => assert_eq!(name, "Sheet1"),
            other => panic!("expected FieldValue::Text, got {other:?}"),
        }
    }

    #[test]
    fn escape_closes_without_running_anything() {
        let s = session();
        let mut prompt = ParamPrompt::open(&s, "sheet.rename").unwrap();
        let b = backend();
        let esc = UiEvent::KeyPressed {
            key: Key::Named(NamedKey::Escape),
            modifiers: Modifiers::default(),
            repeat: false,
        };
        assert!(matches!(
            prompt.handle_event(&esc, &b),
            PromptOutcome::Closed
        ));
    }

    #[test]
    fn typing_replaces_the_selected_default_and_enter_submits() {
        let s = session();
        let mut prompt = ParamPrompt::open(&s, "sheet.rename").unwrap();
        let b = backend();
        for c in "Budget".chars() {
            let key = UiEvent::KeyPressed {
                key: Key::Char(c),
                modifiers: Modifiers::default(),
                repeat: false,
            };
            assert!(matches!(
                prompt.handle_event(&key, &b),
                PromptOutcome::Changed
            ));
        }
        let enter = UiEvent::KeyPressed {
            key: Key::Named(NamedKey::Enter),
            modifiers: Modifiers::default(),
            repeat: false,
        };
        match prompt.handle_event(&enter, &b) {
            PromptOutcome::Submit(id, params) => {
                assert_eq!(id, "sheet.rename");
                assert_eq!(params, json!({ "name": "Budget" }));
            }
            PromptOutcome::Changed => panic!("expected Submit, got Changed"),
            PromptOutcome::Closed => panic!("expected Submit, got Closed"),
            PromptOutcome::Ignored => panic!("expected Submit, got Ignored"),
        }
    }

    #[test]
    fn a_number_field_that_fails_to_parse_blocks_submission() {
        let fields = vec![Field {
            id: WidgetId::new("n"),
            label: "N",
            target: Target::Top("n"),
            value: FieldValue::Number("not a number".to_string()),
        }];
        assert!(build_params(&fields).is_err());
    }

    #[test]
    fn a_nested_shape_field_builds_the_expected_json() {
        let fields = vec![
            Field {
                id: WidgetId::new("column"),
                label: "Column",
                target: Target::ArrayField {
                    array: "keys",
                    index: 0,
                    field: "column",
                },
                value: FieldValue::Text("A".to_string()),
            },
            Field {
                id: WidgetId::new("order"),
                label: "Order",
                target: Target::ArrayField {
                    array: "keys",
                    index: 0,
                    field: "order",
                },
                value: FieldValue::Text("asc".to_string()),
            },
        ];
        let params = build_params(&fields).unwrap();
        assert_eq!(
            params,
            json!({ "keys": [ { "column": "A", "order": "asc" } ] })
        );
    }

    #[test]
    fn set_error_shows_the_message_in_the_dialog_body() {
        let s = session();
        let mut prompt = ParamPrompt::open(&s, "home.columnWidth").unwrap();
        prompt.set_error("Column width must be between 0 and 255 characters.");
        assert_eq!(prompt.dialog.body.len(), 1);
    }
}

//! Command palette over GridCraft's own command catalog
//! (`gridcraft_engine::catalog::CATALOG`): id, ribbon tab, group and
//! label for every placement GridCraft's own UI would show. Opened with
//! Ctrl+Shift+P (or `:` on a TUI-shaped backend — see `app.rs`), it
//! fuzzy-filters by label and tab and runs the selected row through
//! `Session::execute` against the current selection.
//!
//! This builds and drives quadraui's own [`Palette`] primitive; it does
//! not paint anything itself (`CommandPalette::palette` just returns the
//! primitive's declarative struct for `app.rs` to push through
//! `ScreenLayout`, same as every other surface).
//!
//! A catalog entry whose command needs a parameter this app can't supply
//! yet (a cell range picker aside — every optional `range` already
//! defaults to the current selection, see `gridcraft_engine::cmd::target_ranges`)
//! is shown disabled with a short reason, same for an id the catalog
//! lists but no command implements (`catalog.rs`'s own doc: "a catalog
//! entry counts as done when a command with its id is registered").
//! A command that creates engine-side state this app's `CellGrid`-only
//! terminal view has no surface for at all (a floating object, or
//! print-only state) is disabled honestly too, even when every one of
//! its parameters is otherwise suppliable — see `no_terminal_surface`'s
//! own doc.
//!
//! Four exceptions, all shown enabled and routed around a plain
//! `Outcome::Run`: an id `crate::format_picker::has_picker` knows
//! (`Outcome::Pick`) opens that module's choice dialog to collect the
//! parameter, an id `crate::param_prompt::has_prompt` knows
//! (`Outcome::Prompt`) opens a `quadraui::FormDialog` instead (a sheet
//! rename, a column width, …), an id `crate::function_picker::has_picker`
//! knows (`Outcome::PickFunction`) opens the Formulas tab's searchable
//! function list instead of running `formulas.insertFunction`/a category
//! id generically, and `edit.paste` is shown enabled too — `app.rs`'s
//! own `Outcome::Run` dispatch special-cases that one id to
//! `clipboard::paste_from_system` instead of a generic `execute`.
//!
//! `file.open`, `file.saveAs`, and the Save-As-backed exports
//! (`file.exportCsv`, `file.exportHtml`, `file.exportPdf`) are shown
//! enabled the same way: each needs a `path` this module can't supply,
//! but `app.rs`'s dispatch answers the engine's own dialog request (or,
//! for the exports, shows one up front) with the backend's file dialogs
//! before running the command for real.
//!
//! A row is dropped from the palette's own results and from `menu.rs`'s
//! menus entirely — not just shown disabled — when it could never do
//! anything useful here: `classify` marks `hidden` for the three shapes
//! above that disable a row for a reason with no path to ever change
//! (no registered command, `no_terminal_surface`, `unsuppliable_params`),
//! and separately for an *enabled* id in [`NO_VISIBLE_EFFECT`] whose
//! effect this app's `CellGrid`-only view never paints at all (a merge,
//! a border, conditional formatting, …). An id disabled only by an
//! engine precondition (`!info.enabled`, e.g. Undo with nothing to undo)
//! stays visible and greyed instead: unlike the shapes above, that one
//! can start working the moment the precondition changes.

use gridcraft_engine::{Session, catalog::CATALOG, find_command};
use quadraui::{
    Color, Key, Modifiers, NamedKey, Palette, PaletteItem, PaletteMode, StyledText, WidgetId,
    fuzzy_score, next_char_boundary, prev_char_boundary,
};

/// Colour for a disabled row's label and reason — muted, distinct from
/// the normal row's default foreground.
fn muted() -> Color {
    Color::rgb(130, 130, 130)
}

/// One catalog placement (an id can appear under more than one ribbon
/// tab, e.g. `data.sort` under both Home and Data — each placement is
/// its own row, matching GridCraft's own ribbon), plus whether this app
/// can run it right now.
#[derive(Debug, Clone)]
pub struct Entry {
    pub id: &'static str,
    pub tab: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub enabled: bool,
    /// Why `enabled` is `false`. Always `Some` when `enabled` is `false`,
    /// always `None` when it's `true`.
    pub disabled_reason: Option<String>,
    /// Whether running this entry opens a [`crate::format_picker::FormatPicker`]
    /// (`Outcome::Pick`) instead of running the command directly
    /// (`Outcome::Run`). Only ever `true` when `enabled` is too — see
    /// `classify`.
    pub picker: bool,
    /// Whether running this entry opens a [`crate::param_prompt::ParamPrompt`]
    /// (`Outcome::Prompt`) instead of running the command directly.
    /// Only ever `true` when `enabled` is too, and mutually exclusive
    /// with `picker` — see `classify`.
    pub prompt: bool,
    /// Whether this row should be dropped from the palette's results and
    /// from `menu.rs`'s menus entirely, rather than shown disabled. See
    /// this module's own top doc for which disabled shapes, and which
    /// enabled ids, set this.
    pub hidden: bool,
}

/// One row per `CATALOG` entry, each classified against `session`: no
/// registered command, a precondition the engine itself enforces (no
/// workbook open, nothing to undo, …), or a required parameter this app
/// has no way to supply yet all disable the row with a reason; anything
/// else can run as-is.
pub fn entries(session: &Session) -> Vec<Entry> {
    CATALOG
        .iter()
        .map(|&(id, tab, group, label)| {
            let (enabled, disabled_reason, hidden) = classify(session, id);
            Entry {
                id,
                tab,
                group,
                label,
                enabled,
                disabled_reason,
                picker: enabled && crate::format_picker::has_picker(id),
                prompt: enabled && crate::param_prompt::has_prompt(id),
                hidden,
            }
        })
        .collect()
}

/// Ids whose command runs and changes engine state, but never anything
/// this app can show for it at all: no `CellStyle` field
/// (`cell_style.rs`'s own doc: only bold/italic/underline/fg/bg/
/// horizontal-align paint) *and* no other query this app ever reads
/// back either, so there's no way to tell the command ran short of
/// re-reading the engine's raw style JSON by hand. Unlike
/// `no_terminal_surface`, every one of these *is* otherwise runnable
/// (`unsuppliable_params` sees every field optional); `classify` hides
/// them anyway, by this list rather than by a disabled reason, since
/// there's nothing wrong with the command itself.
///
/// `home.borders`/`home.drawBorder` are deliberately absent despite
/// `CellStyle` having no border field either: `crate::format_picker`
/// already gives them their own dedicated, tested picker UI
/// (`tests/format_cells.rs`), so they're a known exception the same way
/// `home.fontSize`/`home.numberFormat` are — this app already treats
/// "the engine's own `cell.get` records it" as enough to keep a row
/// reachable for those, and borders round-trips the same way.
/// `data.subtotal` is deliberately absent too: it inserts real `SUM`
/// formulas into real cells, which the grid does paint.
const NO_VISIBLE_EFFECT: &[&str] = &[
    "home.alignTop",
    "home.alignMiddle",
    "home.alignBottom",
    "home.orientation",
    "home.wrapText",
    "home.increaseIndent",
    "home.decreaseIndent",
    "home.mergeCenter",
    "home.mergeAcross",
    "home.mergeCells",
    "home.unmergeCells",
    "home.conditionalFormat",
    "home.clearRules",
    "home.manageRules",
    "home.hideRows",
    "home.hideColumns",
    "home.unhideRows",
    "home.unhideColumns",
    "data.filter",
    "data.clearFilter",
    "data.reapply",
    "data.advancedFilter",
    "data.group",
    "data.ungroup",
    "data.showDetail",
    "data.hideDetail",
];

/// `(enabled, disabled_reason, hidden)` — see this module's top doc for
/// which shapes set `hidden`.
fn classify(session: &Session, id: &str) -> (bool, Option<String>, bool) {
    let Some(spec) = find_command(id) else {
        return (
            false,
            Some("not implemented by this engine".to_string()),
            true,
        );
    };
    let info = spec.info(session);
    if !info.enabled {
        // An engine precondition (nothing to undo, no workbook open, a
        // protected sheet, …): visible and greyed, not hidden, since it
        // can start working the moment the precondition changes —
        // unlike every `true` returned below this point.
        return (false, info.disabled_reason, false);
    }
    // `crate::format_picker` can supply this command's own required
    // parameter through its own dialog host, so a required field here
    // doesn't disable the row the way `unsuppliable_params` below would.
    if crate::format_picker::has_picker(id) {
        return (true, None, NO_VISIBLE_EFFECT.contains(&id));
    }
    // Same shape: `crate::param_prompt` can supply this command's own
    // required parameter through its own `quadraui::FormDialog` host.
    if crate::param_prompt::has_prompt(id) {
        return (true, None, NO_VISIBLE_EFFECT.contains(&id));
    }
    // Same shape as the picker check above: `edit.paste` needs a
    // `text`/`at` this function's `(session, id)` signature has no
    // `Backend` to fill in, but `app.rs`'s own dispatch does (both the
    // palette's `PaletteOutcome::Run` arm and the menu's `Activated`
    // arm special-case this id to `clipboard::paste_from_system`
    // instead of a generic `execute(id, {})`), so it isn't actually
    // unsuppliable the way `unsuppliable_params` below would classify
    // it.
    if id == "edit.paste" {
        return (true, None, false);
    }
    // Same shape again: `file.open`/`file.saveAs` need a `path` this
    // function's `(session, id)` signature has no `Backend` to fill in,
    // but `app.rs`'s own dispatch does — both the Ctrl+O/Ctrl+Shift+S
    // keyboard path and the menu/palette `Outcome::Run` arm answer the
    // engine's own dialog request with the backend's file dialogs
    // (`CalcApp::open_with_dialog`/`save_as_with_dialog`) instead of a
    // bare `execute(id, {})`. `file.exportCsv`/`file.exportHtml`/
    // `file.exportPdf` get the same treatment even though their own
    // `path` is required for a different reason: the engine never
    // queues a dialog for them at all, so `CalcApp::export_with_dialog`
    // shows one up front instead.
    if matches!(
        id,
        "file.open" | "file.saveAs" | "file.exportCsv" | "file.exportHtml" | "file.exportPdf"
    ) {
        return (true, None, false);
    }
    // The opposite override: a row `unsuppliable_params` would leave
    // enabled (every param really is optional) but that this app still
    // has nothing to show for — see `no_terminal_surface`'s own doc.
    if let Some(reason) = no_terminal_surface(id) {
        return (false, Some(reason.to_string()), true);
    }
    if let Some(fields) = unsuppliable_params(spec.params) {
        return (false, Some(format!("needs {fields}")), true);
    }
    (true, None, NO_VISIBLE_EFFECT.contains(&id))
}

/// Why `id` is disabled when it creates engine-side state this app's
/// `CellGrid`-only terminal view has no surface for at all — `None` for
/// every other id. Unlike `insert.table`/`insert.pivotTable`/
/// `insert.checkbox` (plain cell content and formatting `CellGrid`
/// already paints) or `insert.chart`/`insert.pivotChart` (wired to a
/// `Chart` widget panel — `crate::chart_view`), each of these creates
/// a *floating* object anchored at a point rather than inside a cell
/// (a `Shape`/`Slicer`) or print-only state no view here ever renders
/// (`pageLayout.headerFooter`), and quadraui has no floating-object
/// widget to paint one with (CLAUDE.md: "If quadracalc needs a widget
/// quadraui lacks, say so" — belongs upstream, not built here).
/// Disabling honestly beats leaving a menu item that runs and changes
/// nothing the user can see (#20).
fn no_terminal_surface(id: &str) -> Option<&'static str> {
    match id {
        "insert.textBox" | "insert.wordArt" | "insert.slicer" => {
            Some("no terminal surface yet: creates a floating object this view doesn't paint")
        }
        "pageLayout.headerFooter" => {
            Some("no terminal surface yet: print-only, never shown in the grid view")
        }
        _ => None,
    }
}

/// `None` when `params` (a `CommandSpec::params` doc string, e.g.
/// `"{range?, on?: bool}"`) describes no parameter this app can't
/// already fill in by itself — every field is optional, since an
/// omitted `range`/`cell` already falls back to the current selection
/// (`gridcraft_engine::cmd::target_ranges`). Otherwise, the
/// comma-separated names of the required top-level fields.
///
/// `params` is free-form documentation, not a real schema, so this is a
/// heuristic: it only looks at the first balanced `{…}` group and splits
/// on top-level commas. Good enough to tell "nothing required" apart
/// from "something required" for every command in `CATALOG` today;
/// anything it can't parse (no brace group at all) is treated as
/// "nothing required" rather than disabling the row, since a doc string
/// this heuristic can't read is far more likely to be a `{}`-free command
/// than a required field it failed to spot. Prose inside the braces is
/// not a field: everything after a top-level `;` is skipped, as is a
/// "field" whose name runs straight on into another word
/// (`{cell?: "B2"; without `cell`, unfreezes a frozen sheet}` requires
/// nothing).
fn unsuppliable_params(params: &str) -> Option<String> {
    let open = params.find('{')?;
    let close = matching_brace(params, open)?;
    let inner = params[open + 1..close].trim();
    let inner = inner[..top_level_semicolon(inner).unwrap_or(inner.len())].trim();
    if inner.is_empty() {
        return None;
    }
    let required: Vec<&str> = split_top_level(inner)
        .into_iter()
        .filter_map(|field| {
            let field = field.trim();
            if field.is_empty() {
                return None;
            }
            let name_end = field
                .find(|c: char| !(c.is_alphanumeric() || c == '_'))
                .unwrap_or(field.len());
            let optional = field[name_end..].starts_with('?');
            let prose = name_end > 0
                && field[name_end..]
                    .trim_start()
                    .starts_with(|c: char| c.is_alphanumeric());
            if optional || prose {
                None
            } else if name_end == 0 {
                Some(field)
            } else {
                Some(&field[..name_end])
            }
        })
        .collect();
    if required.is_empty() {
        None
    } else {
        Some(required.join(", "))
    }
}

/// Index of the `}` (or `]`/`)`, bracket type is not enforced — good
/// enough for well-formed doc strings) that balances the opening
/// delimiter at `open`, skipping over nested brackets and anything
/// inside a `"…"` run.
fn matching_brace(s: &str, open: usize) -> Option<usize> {
    let bytes = s.as_bytes();
    let mut depth = 0i32;
    let mut in_quote = false;
    for (i, &b) in bytes.iter().enumerate().skip(open) {
        match b {
            b'"' => in_quote = !in_quote,
            b'{' | b'[' | b'(' if !in_quote => depth += 1,
            b'}' | b']' | b')' if !in_quote => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Splits `s` on commas that sit at bracket depth 0 and outside any
/// `"…"` run — so `"range?: \"A1:B2\" | by?: rows|cols"` and
/// `"columns?: [\"A\",\"C\"]"` each stay one field instead of splitting
/// on the commas their own value lists carry.
/// Byte index of the first `;` outside brackets and quotes in `s`.
fn top_level_semicolon(s: &str) -> Option<usize> {
    let mut depth = 0i32;
    let mut in_quote = false;
    for (i, b) in s.bytes().enumerate() {
        match b {
            b'"' => in_quote = !in_quote,
            b'{' | b'[' | b'(' if !in_quote => depth += 1,
            b'}' | b']' | b')' if !in_quote => depth -= 1,
            b';' if !in_quote && depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

fn split_top_level(s: &str) -> Vec<&str> {
    let bytes = s.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut in_quote = false;
    let mut start = 0usize;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'"' => in_quote = !in_quote,
            b'{' | b'[' | b'(' if !in_quote => depth += 1,
            b'}' | b']' | b')' if !in_quote => depth -= 1,
            b',' if !in_quote && depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    out.push(&s[start..]);
    out
}

/// How well `entry` matches the lowercased `query`, and which label
/// characters to highlight. A fuzzy match on the label itself always
/// outranks a match that needs the tab or group: those only count when
/// the query appears in "label tab group" as one contiguous run, so a
/// query scattered across a long category path ("freeze" in "Refresh
/// PivotTable Analyze Data") doesn't match at all.
fn match_entry(entry: &Entry, query: &str) -> Option<(i32, Vec<usize>)> {
    const LABEL_BONUS: i32 = 1 << 20;
    if let Some((score, positions)) = fuzzy_score(&entry.label.to_lowercase(), query) {
        return Some((score.saturating_add(LABEL_BONUS), positions));
    }
    let haystack = format!("{} {} {}", entry.label, entry.tab, entry.group).to_lowercase();
    haystack.contains(query).then(|| (0, Vec::new()))
}

/// What a key handled by [`CommandPalette::handle_key`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Query, cursor or selection changed — redraw, palette stays open.
    Changed,
    /// The highlighted, enabled row was confirmed: run this id (against
    /// the current selection, with no extra params) and close the
    /// palette.
    Run(&'static str),
    /// The highlighted row needs a parameter `crate::format_picker`
    /// supplies: close the palette and open a `FormatPicker` for this
    /// id instead of running it directly.
    Pick(&'static str),
    /// The highlighted row needs a parameter `crate::param_prompt`
    /// supplies: close the palette and open a `ParamPrompt` for this id
    /// instead of running it directly.
    Prompt(&'static str),
    /// The highlighted row is one `crate::function_picker::has_picker`
    /// claims (`formulas.insertFunction` or a Function Library category):
    /// close the palette and open a `FunctionPicker` instead of running
    /// the id directly — running it generically would just discard
    /// whatever `formulas.functions`/`formulas.insertFunction` returned.
    PickFunction(&'static str),
    /// Escape: close the palette with no further action.
    Closed,
    /// The key meant nothing to the palette (including Enter on a
    /// disabled row, or on an empty filtered list).
    Ignored,
}

/// Open, query-filtered state for the command palette overlay.
/// `app.rs` holds one of these in `Some` while the palette is open, gets
/// it from [`CommandPalette::open`], feeds every key to
/// [`CommandPalette::handle_key`], and renders it with
/// [`CommandPalette::palette`].
pub struct CommandPalette {
    entries: Vec<Entry>,
    query: String,
    /// Byte offset of the query's edit caret.
    cursor: usize,
    /// `(index into entries, match byte positions in that entry's label)`,
    /// in descending score order — the palette's displayed rows.
    filtered: Vec<(usize, Vec<usize>)>,
    selected: usize,
}

impl CommandPalette {
    /// Snapshot `session`'s catalog classification and show every row
    /// (empty query = no filtering), selecting the first one.
    pub fn open(session: &Session) -> Self {
        let mut palette = Self {
            entries: entries(session),
            query: String::new(),
            cursor: 0,
            filtered: Vec::new(),
            selected: 0,
        };
        palette.refilter();
        palette
    }

    /// The current query text (for tests and for the odd caller that
    /// wants to show it outside the rendered `Palette`).
    pub fn query(&self) -> &str {
        &self.query
    }

    /// The currently visible rows, in display order — what
    /// [`Self::palette`] renders and [`Self::handle_key`]'s Enter/arrows
    /// act on.
    pub fn filtered(&self) -> Vec<&Entry> {
        self.filtered
            .iter()
            .map(|&(idx, _)| &self.entries[idx])
            .collect()
    }

    fn refilter(&mut self) {
        let query = self.query.to_lowercase();
        let mut scored: Vec<(i32, usize, Vec<usize>)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(idx, entry)| {
                if entry.hidden {
                    return None;
                }
                let (score, positions) = match_entry(entry, &query)?;
                Some((score, idx, positions))
            })
            .collect();
        // Higher score first; ties keep the catalog's own order (a
        // stable sort key on the original index) rather than whatever
        // order `filter_map` happened to produce.
        scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        self.filtered = scored.into_iter().map(|(_, idx, pos)| (idx, pos)).collect();
        self.selected = 0;
    }

    /// Feed one key event to the palette. The caller (`app.rs`) routes
    /// every `KeyPressed` here while the palette is open and ignores
    /// everything else, matching the primitive's own "intercept all
    /// input while modal" contract.
    pub fn handle_key(&mut self, key: &Key, modifiers: &Modifiers) -> Outcome {
        match key {
            Key::Named(NamedKey::Escape) => Outcome::Closed,
            Key::Named(NamedKey::Enter) => {
                let Some(&(idx, _)) = self.filtered.get(self.selected) else {
                    return Outcome::Ignored;
                };
                let entry = &self.entries[idx];
                if !entry.enabled {
                    Outcome::Ignored
                } else if entry.picker {
                    Outcome::Pick(entry.id)
                } else if entry.prompt {
                    Outcome::Prompt(entry.id)
                } else if crate::function_picker::has_picker(entry.id) {
                    Outcome::PickFunction(entry.id)
                } else {
                    Outcome::Run(entry.id)
                }
            }
            Key::Named(NamedKey::Up) => {
                if self.selected > 0 {
                    self.selected -= 1;
                    Outcome::Changed
                } else {
                    Outcome::Ignored
                }
            }
            Key::Named(NamedKey::Down) => {
                if self.selected + 1 < self.filtered.len() {
                    self.selected += 1;
                    Outcome::Changed
                } else {
                    Outcome::Ignored
                }
            }
            Key::Named(NamedKey::Backspace) => {
                if self.cursor == 0 {
                    return Outcome::Ignored;
                }
                let prev = prev_char_boundary(&self.query, self.cursor);
                self.query.replace_range(prev..self.cursor, "");
                self.cursor = prev;
                self.refilter();
                Outcome::Changed
            }
            Key::Named(NamedKey::Delete) => {
                if self.cursor >= self.query.len() {
                    return Outcome::Ignored;
                }
                let next = next_char_boundary(&self.query, self.cursor);
                self.query.replace_range(self.cursor..next, "");
                self.refilter();
                Outcome::Changed
            }
            Key::Named(NamedKey::Left) => {
                if self.cursor == 0 {
                    return Outcome::Ignored;
                }
                self.cursor = prev_char_boundary(&self.query, self.cursor);
                Outcome::Changed
            }
            Key::Named(NamedKey::Right) => {
                if self.cursor >= self.query.len() {
                    return Outcome::Ignored;
                }
                self.cursor = next_char_boundary(&self.query, self.cursor);
                Outcome::Changed
            }
            Key::Named(NamedKey::Home) => {
                if self.cursor == 0 {
                    return Outcome::Ignored;
                }
                self.cursor = 0;
                Outcome::Changed
            }
            Key::Named(NamedKey::End) => {
                if self.cursor >= self.query.len() {
                    return Outcome::Ignored;
                }
                self.cursor = self.query.len();
                Outcome::Changed
            }
            // Only a plain (or shifted, for uppercase) character edits
            // the query — a Ctrl/Cmd chord reaching here is some other
            // shortcut the palette doesn't understand, not a character
            // to insert.
            Key::Char(c) if !modifiers.ctrl && !modifiers.cmd => {
                self.query.insert(self.cursor, *c);
                self.cursor += c.len_utf8();
                self.refilter();
                Outcome::Changed
            }
            _ => Outcome::Ignored,
        }
    }

    /// Build this frame's [`Palette`] primitive for `app.rs` to push
    /// through `ScreenLayout`. A disabled row's label and detail (its
    /// reason, in place of the usual tab/group breadcrumb) paint muted.
    pub fn palette(&self) -> Palette {
        let items = self
            .filtered
            .iter()
            .map(|(idx, positions)| {
                let entry = &self.entries[*idx];
                let (text, detail) = if entry.enabled {
                    (
                        StyledText::plain(entry.label),
                        StyledText::plain(format!("{} › {}", entry.tab, entry.group)),
                    )
                } else {
                    (
                        StyledText::colored(entry.label, muted()),
                        StyledText::colored(
                            entry.disabled_reason.clone().unwrap_or_default(),
                            muted(),
                        ),
                    )
                };
                PaletteItem {
                    text,
                    detail: Some(detail),
                    icon: None,
                    match_positions: positions.clone(),
                    depth: 0,
                    expandable: false,
                    expanded: false,
                }
            })
            .collect();
        Palette {
            id: WidgetId::new("quadracalc-command-palette"),
            title: "Commands".to_string(),
            query: self.query.clone(),
            query_cursor: self.cursor,
            items,
            selected_idx: self.selected,
            scroll_offset: 0,
            total_count: self.entries.len(),
            has_focus: true,
            show_query: true,
            create_label: None,
            preview: None,
            mode: PaletteMode::List,
            show_mode_badge: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> Session {
        let mut s = Session::new();
        s.new_workbook();
        s
    }

    #[test]
    fn unsuppliable_params_accepts_every_field_optional() {
        assert_eq!(unsuppliable_params("{range?, on?: bool}"), None);
        assert_eq!(unsuppliable_params("{}"), None);
        assert_eq!(unsuppliable_params("{range?}"), None);
    }

    #[test]
    fn unsuppliable_params_names_a_required_field() {
        assert_eq!(
            unsuppliable_params("{path} | {name, base64}"),
            Some("path".to_string())
        );
        assert_eq!(
            unsuppliable_params("{id, latex}"),
            Some("id, latex".to_string())
        );
    }

    #[test]
    fn unsuppliable_params_skips_prose_after_the_fields() {
        // view.freezePanes's own params doc.
        assert_eq!(
            unsuppliable_params(
                "{sheet?, cell?: \"B2\" (rows above and columns left of it freeze); \
                 without `cell`, unfreezes a frozen sheet}"
            ),
            None
        );
        // A word after a name is prose, but a parenthetical note keeps
        // the field required.
        assert_eq!(unsuppliable_params("{range?, unfreezes a sheet}"), None);
        assert_eq!(
            unsuppliable_params("{path (absolute)}"),
            Some("path".to_string())
        );
    }

    #[test]
    fn a_label_match_outranks_a_category_path_and_scattered_paths_drop_out() {
        let s = session();
        let mut p = CommandPalette::open(&s);
        for c in "freeze".chars() {
            p.handle_key(&Key::Char(c), &Modifiers::default());
        }
        let rows = p.filtered();
        let labels: Vec<_> = rows.iter().map(|e| (e.label, e.tab, e.group)).collect();
        assert!(rows.iter().all(|e| e.label != "Refresh"), "{labels:?}");
        assert!(rows[0].label.starts_with("Freeze"), "{labels:?}");
    }

    #[test]
    fn freeze_panes_runs_from_the_palette() {
        let s = session();
        let freeze = entries(&s)
            .into_iter()
            .find(|e| e.id == "view.freezePanes")
            .expect("view.freezePanes is in the catalog");
        assert!(freeze.enabled, "{:?}", freeze.disabled_reason);
    }

    #[test]
    fn open_and_save_as_and_the_save_dialog_backed_exports_are_classified_enabled() {
        let s = session();
        let entries = entries(&s);
        for id in [
            "file.open",
            "file.saveAs",
            "file.exportCsv",
            "file.exportHtml",
            "file.exportPdf",
        ] {
            let e = entries
                .iter()
                .find(|e| e.id == id)
                .unwrap_or_else(|| panic!("{id} is in the catalog"));
            assert!(e.enabled, "{id}: {:?}", e.disabled_reason);
        }
    }

    #[test]
    fn unsuppliable_params_does_not_split_inside_nested_brackets() {
        // The comma inside `[...]` and inside the quoted alternation must
        // not be mistaken for a field separator.
        assert_eq!(
            unsuppliable_params("{range?, columns?: [\"A\",\"C\"], header?: bool}"),
            None
        );
    }

    #[test]
    fn catalog_loads_every_entry_and_classifies_a_simple_command_as_runnable() {
        let s = session();
        let all = entries(&s);
        assert_eq!(all.len(), CATALOG.len());
        let bold = all
            .iter()
            .find(|e| e.id == "home.bold")
            .expect("home.bold is in the catalog");
        assert!(bold.enabled, "{:?}", bold.disabled_reason);
    }

    #[test]
    fn a_command_needing_a_param_the_app_cannot_supply_is_disabled_with_a_reason() {
        let s = session();
        let all = entries(&s);
        // `file.open`/`file.saveAs` also require a `path` this module
        // can't fill in, but `app.rs`'s dispatch answers it with a real
        // file dialog, so they're the deliberate exceptions covered by
        // `open_and_save_as_and_the_save_dialog_backed_exports_are_classified_enabled`
        // above instead — `insert.equation`'s required `latex` has no
        // such override.
        let equation = all
            .iter()
            .find(|e| e.id == "insert.equation")
            .expect("insert.equation is in the catalog");
        assert!(!equation.enabled);
        assert!(
            equation
                .disabled_reason
                .as_deref()
                .unwrap()
                .contains("latex"),
            "{:?}",
            equation.disabled_reason
        );
    }

    /// #20: before `no_terminal_surface` existed, every one of these
    /// classified as runnable — each catalog entry's own `params` doc
    /// has every field optional — even though running one creates a
    /// floating object or print-only state this app's grid view never
    /// paints, so clicking the Insert menu item did nothing visible.
    #[test]
    fn floating_object_and_print_only_commands_are_disabled_with_a_reason() {
        let s = session();
        let all = entries(&s);
        for id in [
            "insert.textBox",
            "insert.wordArt",
            "insert.slicer",
            "pageLayout.headerFooter",
        ] {
            let entry = all.iter().find(|e| e.id == id).expect(id);
            assert!(!entry.enabled, "{id} should be disabled");
            assert!(
                entry
                    .disabled_reason
                    .as_deref()
                    .unwrap()
                    .contains("no terminal surface"),
                "{id}: {:?}",
                entry.disabled_reason
            );
        }
    }

    /// Chart/PivotChart/Table/PivotTable/Checkbox all paint through
    /// `CellGrid` or the chart panel (`crate::chart_view`) — none of
    /// them are the floating-object/print-only shape
    /// `no_terminal_surface` disables, so they stay runnable.
    #[test]
    fn commands_with_a_grid_or_chart_render_path_stay_enabled() {
        let s = session();
        let all = entries(&s);
        for id in [
            "insert.table",
            "insert.pivotTable",
            "insert.chart",
            "insert.pivotChart",
            "insert.checkbox",
        ] {
            let entry = all.iter().find(|e| e.id == id).expect(id);
            assert!(entry.enabled, "{id}: {:?}", entry.disabled_reason);
        }
    }

    #[test]
    fn fuzzy_query_narrows_to_matching_labels() {
        let s = session();
        let mut palette = CommandPalette::open(&s);
        // Not `CATALOG.len()`: an empty query still drops every hidden
        // row (`entries(&s).iter().filter(|e| e.hidden).count()` of
        // them) — see `every_hidden_id_is_absent_even_with_an_empty_query`
        // below for the dedicated assertion.
        let visible = entries(&s).iter().filter(|e| !e.hidden).count();
        assert_eq!(palette.filtered().len(), visible);
        assert!(visible < CATALOG.len(), "hiding should drop some rows");

        for c in "bold".chars() {
            assert_eq!(
                palette.handle_key(&Key::Char(c), &Modifiers::default()),
                Outcome::Changed
            );
        }
        let labels: Vec<&str> = palette.filtered().iter().map(|e| e.label).collect();
        assert!(labels.contains(&"Bold"), "{labels:?}");
        assert!(
            labels.len() < CATALOG.len(),
            "filtering should narrow the list"
        );
    }

    #[test]
    fn enter_on_the_selected_runnable_row_returns_its_id() {
        let s = session();
        let mut palette = CommandPalette::open(&s);
        for c in "bold".chars() {
            palette.handle_key(&Key::Char(c), &Modifiers::default());
        }
        assert_eq!(
            palette.handle_key(&Key::Named(NamedKey::Enter), &Modifiers::default()),
            Outcome::Run("home.bold")
        );
    }

    /// Every id `crate::param_prompt::has_prompt` knows (the generic
    /// parameter-prompt table) classifies as enabled, with `prompt` set
    /// so the palette routes it to `Outcome::Prompt` rather than
    /// `Outcome::Run`.
    #[test]
    fn every_param_prompt_id_is_enabled_and_routed_to_prompt() {
        let s = session();
        let all = entries(&s);
        for id in [
            "sheet.rename",
            "home.columnWidth",
            "home.rowHeight",
            "home.defaultWidth",
            "edit.goTo",
            "data.sort",
        ] {
            let entry = all.iter().find(|e| e.id == id).expect(id);
            assert!(entry.enabled, "{id}: {:?}", entry.disabled_reason);
            assert!(entry.prompt, "{id} should route to a param prompt");
        }
    }

    #[test]
    fn escape_closes_without_running_anything() {
        let s = session();
        let mut palette = CommandPalette::open(&s);
        assert_eq!(
            palette.handle_key(&Key::Named(NamedKey::Escape), &Modifiers::default()),
            Outcome::Closed
        );
    }

    /// Every id in [`NO_VISIBLE_EFFECT`] is hidden — not just
    /// disabled — even though its command is otherwise runnable.
    #[test]
    fn every_no_visible_effect_id_is_hidden() {
        let s = session();
        let all = entries(&s);
        for &id in NO_VISIBLE_EFFECT {
            let matches: Vec<&Entry> = all.iter().filter(|e| e.id == id).collect();
            assert!(!matches.is_empty(), "{id} should be in the catalog");
            for entry in matches {
                assert!(entry.hidden, "{id} should be hidden");
            }
        }
    }

    /// An entry `unsuppliable_params` disables, with no `picker`/`prompt`
    /// override to make it runnable anyway, is hidden rather than shown
    /// disabled — `insert.equation`'s required `latex` is exactly that
    /// shape (see `a_command_needing_a_param_the_app_cannot_supply_is_disabled_with_a_reason`
    /// above).
    #[test]
    fn an_unsuppliable_entry_with_no_prompt_or_picker_is_hidden() {
        let s = session();
        let all = entries(&s);
        let equation = all
            .iter()
            .find(|e| e.id == "insert.equation")
            .expect("insert.equation is in the catalog");
        assert!(!equation.enabled);
        assert!(!equation.picker);
        assert!(!equation.prompt);
        assert!(equation.hidden, "insert.equation should be hidden");
    }

    /// `Entry` itself has no `CATALOG` placement for Undo (`menu.rs`'s
    /// own doc covers why), so this exercises `classify` directly via
    /// `gridcraft_engine::find_command` the same way `menu.rs`'s
    /// `undo_redo_items` does: disabled purely by the engine's own
    /// precondition (nothing to undo yet) stays visible, not hidden —
    /// unlike every shape the two tests above cover.
    #[test]
    fn a_precondition_disabled_entry_stays_visible_and_greyed() {
        let s = session();
        let (enabled, reason, hidden) = classify(&s, "edit.undo");
        assert!(!enabled, "a fresh workbook has nothing to undo");
        assert!(reason.is_some());
        assert!(!hidden, "a precondition-disabled row should stay visible");
    }

    /// An empty query shows every entry's own hidden rows too — hiding
    /// isn't query-dependent.
    #[test]
    fn every_hidden_id_is_absent_even_with_an_empty_query() {
        let s = session();
        let palette = CommandPalette::open(&s);
        for entry in palette.filtered() {
            assert!(!entry.hidden, "{} should not be in filtered()", entry.id);
        }
    }
}

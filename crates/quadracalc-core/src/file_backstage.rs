//! Excel-style "Backstage" view for the File menu: a full-screen overlay
//! with a left nav rail and a content pane, replacing the plain dropdown
//! [`crate::menu`] still builds (that `MenuDef` is kept for the one
//! consumer that still needs a flat item list — a native platform menu
//! bar install — and for every id this module routes clicks to; see
//! `app.rs`'s own doc on where the two meet).
//!
//! Like [`crate::ribbon`], this module only builds declarative
//! view-model values (a nav-rail [`ListView`] and a card-gallery one —
//! see [`card_grid`]'s own doc for why both are `ListView`, not a
//! wrapping tile grid) plus the small bit of state ([`Backstage`])
//! they're built from; `app.rs` is the only place that paints them
//! (through `ScreenLayout`) or hit-tests them, same division of labour
//! as every other overlay in this crate (`crate::sidebar`,
//! `crate::quit_dialog`).
//!
//! # Nav rail
//!
//! [`NavItem`] is every row below "Back" in display order. Each maps
//! onto an existing GridCraft catalog id ([`NavItem::command_id`]) that
//! `app.rs`'s own `run_command_id` already knows how to run — Open,
//! Info, Save, Save As, Print, Close and Options behave exactly like
//! clicking that same label in the old dropdown did. `Export` is a
//! simplification: the old dropdown listed the catalog's three Export
//! entries (PDF/CSV/Web Page) as separate flat items, but the
//! reference screenshot's nav rail has only one "Export" row, and a
//! format-choice pane for it is out of scope here (not part of the
//! "Layout, from the reference screenshot" this module was scoped
//! against) — clicking it exports straight to CSV, the first of the
//! three. `Home` and `New` have no command id at all: both just show
//! [`Backstage::selected`]'s content pane (the same one — Excel's own
//! "New" pane is a fuller-page version of "Home"'s own New section,
//! not modelled separately here), differing only in which nav row
//! paints selected.
//!
//! Excel's own rail also pins an "Account" row at the bottom; it has
//! no catalog id (`gridcraft_engine::catalog::CATALOG` has nothing
//! under a "File" tab named "Account") and nothing in this app for it
//! to show, so it's left out entirely rather than painted inert —
//! matching this crate's own precedent of only ever surfacing what the
//! catalog can actually run (see `crate::menu`'s own module doc).
//! [`NavItem::Quit`] has no reference screenshot counterpart at all
//! (Excel relies on its own window chrome to exit, which this app's
//! TUI/GTK backends have nothing equivalent to) but is kept as the
//! rail's own last row regardless: the File dropdown this view replaces
//! always ended in a "Quit" item with no catalog id of its own either
//! (`menu::QUIT`), and losing mouse access to it entirely would be a
//! real regression, not a simplification.
//!
//! # New / Recent
//!
//! The "New" section's four cards: "Blank workbook" runs the existing
//! `file.new` catalog id directly (already a multi-document-aware
//! command — see `crate::quit_dialog`'s own module doc); the other
//! three ([`Template::HouseholdBudget`], [`Template::QuarterlySalesDashboard`],
//! [`Template::Gradebook`]) also run `file.new` first (so a template
//! pick gets the exact same fresh-document behaviour a blank workbook
//! does) and then seed a handful of cells through [`Template::seed`] —
//! a small pre-built workbook, not a templating system: no saved
//! layout format, no user-authored templates, just a fixed list of
//! `(cell, input)` pairs per template, the same shape `CalcApp::with_sample`
//! already seeds its own demo sheet from.
//!
//! "Recent" is a small most-recently-used list, capped at
//! [`MAX_RECENT`] entries, persisted as plain JSON under this app's own
//! config directory ([`recent_store_path`]) rather than through any
//! engine or quadraui facility — neither has one. [`record_recent`] is
//! `app.rs`'s hook to call it: once after a successful `file.open`
//! (`CalcApp::open_path`) and once after a successful `file.saveAs`
//! (`CalcApp::save_as`), the two places a path becomes known. A write
//! failure (no config dir resolvable, no permission) is silently
//! dropped — same "best effort, never surfaced as an app error" choice
//! `Session`'s own autosave-adjacent paths make — so a sandboxed or
//! read-only environment just always shows "No recent workbooks yet."
//! instead of failing to open backstage at all.

use gridcraft_engine::Session;
use quadraui::{Decoration, Icon, ListItem, ListView, StyledText, WidgetId};
use serde_json::{Value, json};
use std::path::PathBuf;

/// How many most-recently-used workbooks [`record_recent`] keeps.
const MAX_RECENT: usize = 5;

/// One row of the nav rail below "Back" — see this module's own doc for
/// what each one does when clicked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NavItem {
    Home,
    New,
    Open,
    Info,
    Save,
    SaveAs,
    Print,
    Export,
    Close,
    Options,
    Quit,
}

/// Every [`NavItem`], in the nav rail's own display order (Back, then
/// these, top to bottom).
pub const NAV_ITEMS: [NavItem; 11] = [
    NavItem::Home,
    NavItem::New,
    NavItem::Open,
    NavItem::Info,
    NavItem::Save,
    NavItem::SaveAs,
    NavItem::Print,
    NavItem::Export,
    NavItem::Close,
    NavItem::Options,
    NavItem::Quit,
];

impl NavItem {
    pub fn label(&self) -> &'static str {
        match self {
            NavItem::Home => "Home",
            NavItem::New => "New",
            NavItem::Open => "Open",
            NavItem::Info => "Info",
            NavItem::Save => "Save",
            NavItem::SaveAs => "Save As",
            NavItem::Print => "Print",
            NavItem::Export => "Export",
            NavItem::Close => "Close",
            NavItem::Options => "Options",
            NavItem::Quit => "Quit",
        }
    }

    /// The id `app.rs`'s own `run_command_id` should run when this row
    /// is clicked, or `None` for the two rows ([`NavItem::Home`]/
    /// [`NavItem::New`]) that show a content pane instead of running
    /// anything — see this module's own doc for `Export`'s own
    /// simplification. Every other row's id is a real catalog id except
    /// [`NavItem::Quit`]'s own `menu::QUIT` — a sentinel `run_command_id`
    /// already special-cases first, before it ever reaches
    /// `Session::execute`, the exact same way the old File dropdown's
    /// own appended "Quit" item did.
    pub fn command_id(&self) -> Option<&'static str> {
        match self {
            NavItem::Home | NavItem::New => None,
            NavItem::Open => Some("file.open"),
            NavItem::Info => Some("file.properties"),
            NavItem::Save => Some("file.save"),
            NavItem::SaveAs => Some("file.saveAs"),
            NavItem::Print => Some("file.print"),
            NavItem::Export => Some("file.exportCsv"),
            NavItem::Close => Some("file.close"),
            NavItem::Options => Some("file.options"),
            NavItem::Quit => Some(crate::menu::QUIT),
        }
    }
}

/// A gallery card under "New" — [`Template::Blank`] runs `file.new`
/// as-is; the other three additionally seed a few cells through
/// [`Self::seed`] — see this module's own doc.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Template {
    Blank,
    HouseholdBudget,
    QuarterlySalesDashboard,
    Gradebook,
}

/// Every [`Template`], in the card grid's own left-to-right order —
/// the four cards the reference screenshot shows under "New".
pub const TEMPLATES: [Template; 4] = [
    Template::Blank,
    Template::HouseholdBudget,
    Template::QuarterlySalesDashboard,
    Template::Gradebook,
];

impl Template {
    pub fn label(&self) -> &'static str {
        match self {
            Template::Blank => "Blank workbook",
            Template::HouseholdBudget => "Household Budget",
            Template::QuarterlySalesDashboard => "Quarterly Sales Dashboard",
            Template::Gradebook => "Gradebook",
        }
    }

    /// A small glyph standing in for the reference screenshot's own
    /// hand-drawn mock-preview thumbnail (a little white rectangle with
    /// green bars mimicking sheet rows) — this app's "card grid" is a
    /// `ListView` (see [`card_grid`]'s own doc for why), whose rows
    /// carry an icon, not an inline-painted thumbnail.
    fn icon(&self) -> Icon {
        let (glyph, fallback) = match self {
            Template::Blank => ("▭", "[ ]"),
            Template::HouseholdBudget => ("▦", "[$]"),
            Template::QuarterlySalesDashboard => ("▤", "[#]"),
            Template::Gradebook => ("▥", "[A]"),
        };
        Icon::new(glyph, fallback)
    }

    /// Fill a handful of cells on `session`'s active document (already
    /// the fresh blank book `app.rs` ran `file.new` into) — small,
    /// static sample data, not a saved layout. A no-op for
    /// [`Template::Blank`]: that card's whole point is the blank book
    /// `file.new` alone already produced.
    pub fn seed(&self, session: &mut Session) {
        let rows: &[(&str, &str)] = match self {
            Template::Blank => &[],
            Template::HouseholdBudget => &[
                ("A1", "Category"),
                ("B1", "Budgeted"),
                ("C1", "Actual"),
                ("A2", "Rent"),
                ("B2", "1200"),
                ("C2", "1200"),
                ("A3", "Groceries"),
                ("B3", "400"),
                ("C3", "380"),
                ("A4", "Utilities"),
                ("B4", "150"),
                ("C4", "165"),
                ("A5", "Total"),
                ("B5", "=SUM(B2:B4)"),
                ("C5", "=SUM(C2:C4)"),
            ],
            Template::QuarterlySalesDashboard => &[
                ("A1", "Quarter"),
                ("B1", "Sales"),
                ("A2", "Q1"),
                ("B2", "12000"),
                ("A3", "Q2"),
                ("B3", "15000"),
                ("A4", "Q3"),
                ("B4", "13000"),
                ("A5", "Q4"),
                ("B5", "18000"),
                ("A6", "Total"),
                ("B6", "=SUM(B2:B5)"),
            ],
            Template::Gradebook => &[
                ("A1", "Student"),
                ("B1", "Score"),
                ("A2", "Ava"),
                ("B2", "92"),
                ("A3", "Ben"),
                ("B3", "85"),
                ("A4", "Chloe"),
                ("B4", "78"),
                ("A5", "Average"),
                ("B5", "=AVERAGE(B2:B4)"),
            ],
        };
        for (cell, input) in rows {
            let _ = session.execute("cell.set", json!({ "cell": cell, "input": input }));
        }
    }
}

/// One most-recently-used workbook — a path and the display name
/// [`crate::menu`]-driven saves/opens already know, not re-derived from
/// the path here, so a path whose last component isn't its "real" name
/// (unlikely, but `CalcApp` owns that decision) isn't guessed at twice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentEntry {
    pub path: String,
    pub name: String,
}

/// Open backstage state: which nav row paints selected, and the
/// most-recently-used list loaded fresh from disk the moment this
/// opened (not kept live afterwards — the view closes on every click
/// that would change either, so there's nothing to resync while it's
/// up).
#[derive(Debug, Clone)]
pub struct Backstage {
    pub selected: NavItem,
    pub recent: Vec<RecentEntry>,
}

impl Backstage {
    /// Opens on "Home", the reference screenshot's own default
    /// selection.
    pub fn open() -> Self {
        Self {
            selected: NavItem::Home,
            recent: load_recent(),
        }
    }
}

/// This frame's nav rail: "Back" (index `0`) followed by [`NAV_ITEMS`]
/// in order, `selected`'s row highlighted. `app.rs` resolves a click
/// against the exact same list — see its own `handle_backstage_click`.
pub fn nav_rail(selected: NavItem) -> ListView {
    let mut items = vec![ListItem {
        text: StyledText::plain("Back"),
        icon: None,
        detail: None,
        decoration: Decoration::default(),
    }];
    items.extend(NAV_ITEMS.iter().map(|item| ListItem {
        text: StyledText::plain(item.label()),
        icon: None,
        detail: None,
        decoration: Decoration::default(),
    }));
    let selected_idx = NAV_ITEMS
        .iter()
        .position(|&item| item == selected)
        .map(|idx| idx + 1)
        .unwrap_or(0);
    ListView {
        id: WidgetId::new("backstage:nav"),
        title: None,
        items,
        selected_idx,
        scroll_offset: 0,
        has_focus: true,
        bordered: false,
        h_scroll: 0,
        max_content_width: None,
        show_v_scrollbar: false,
        striped: false,
        items_window: None,
        scroll_px: None,
    }
}

/// Resolve a `nav_rail` row index (as `ListView`'s own hit-test hands
/// back) to what clicking it means: `0` is "Back"; `n` is
/// `NAV_ITEMS[n - 1]`. `None` for an index past the end — unreachable
/// in practice (the list has exactly `NAV_ITEMS.len() + 1` rows), kept
/// as a real `Option` rather than panicking since a hit-test result is
/// still just data, not a guarantee.
pub fn nav_item_at(row: usize) -> Option<Option<NavItem>> {
    if row == 0 {
        Some(None)
    } else {
        NAV_ITEMS.get(row - 1).copied().map(Some)
    }
}

/// The "New" section's card gallery — all four [`TEMPLATES`], in order,
/// one row per card with its own icon standing in for the reference
/// screenshot's mock-preview thumbnail. A `ListView`, not a wrapping
/// `quadraui::IconGrid` tile grid: `IconGrid`'s own `Primitive` impl is
/// gated behind the `gtk`/`tui`/`win`/`macos` feature (unlike every
/// other primitive this crate uses), and this crate's own normal
/// (non-dev) dependency on `quadraui` enables none of them — each
/// per-backend binary turns on its own — so building `quadracalc-core`
/// by itself would fail to resolve `IconGrid: Primitive` at all. A
/// `ListView` carries no such gate. `app.rs` paints this under the
/// "Home"/"New" content pane and resolves a click against the same
/// list through `backend.layout_primitive`, same as [`nav_rail`]/
/// [`recent_list`].
pub fn card_grid() -> ListView {
    let items = TEMPLATES
        .iter()
        .map(|template| ListItem {
            text: StyledText::plain(template.label()),
            icon: Some(template.icon()),
            detail: None,
            decoration: Decoration::default(),
        })
        .collect();
    ListView {
        id: WidgetId::new("backstage:cards"),
        title: None,
        items,
        selected_idx: 0,
        scroll_offset: 0,
        has_focus: false,
        bordered: false,
        h_scroll: 0,
        max_content_width: None,
        show_v_scrollbar: false,
        striped: false,
        items_window: None,
        scroll_px: None,
    }
}

/// The "Recent" section's list — one row per [`RecentEntry`], or a
/// single inert placeholder row when there are none yet (today's
/// reality on a fresh install: "No recent workbooks yet.", matching the
/// reference screenshot's own words). The placeholder is index `0` of a
/// one-row list; `app.rs`'s click handling only acts on a real entry
/// when `recent` is non-empty, so clicking the placeholder is a no-op.
pub fn recent_list(recent: &[RecentEntry]) -> ListView {
    let items = if recent.is_empty() {
        vec![ListItem {
            text: StyledText::plain("No recent workbooks yet."),
            icon: None,
            detail: None,
            decoration: Decoration::default(),
        }]
    } else {
        recent
            .iter()
            .map(|entry| ListItem {
                text: StyledText::plain(entry.name.clone()),
                icon: None,
                detail: Some(StyledText::plain(entry.path.clone())),
                decoration: Decoration::default(),
            })
            .collect()
    };
    ListView {
        id: WidgetId::new("backstage:recent"),
        title: None,
        items,
        selected_idx: 0,
        scroll_offset: 0,
        has_focus: false,
        bordered: false,
        h_scroll: 0,
        max_content_width: None,
        show_v_scrollbar: true,
        striped: false,
        items_window: None,
        scroll_px: None,
    }
}

/// Where [`load_recent`]/[`record_recent`] keep the MRU list: a plain
/// JSON array of `{"path": ..., "name": ...}` objects under this app's
/// own config directory. Resolved from the environment directly
/// (`QUADRACALC_CONFIG_HOME` first, then `XDG_CONFIG_HOME`, else
/// `HOME`/.config, else `APPDATA` on Windows) rather than a `dirs`-style
/// crate — nothing else in this crate touches the filesystem outside
/// the engine's own `Session::execute`, so one small resolver here is
/// less than a new dependency would be. `None` when no candidate
/// environment variable is set at all (every desktop platform this app
/// targets sets at least one), which both reader and writer below treat
/// as "nothing persisted" rather than an error.
///
/// `QUADRACALC_CONFIG_HOME` exists only so a test can point this at a
/// scratch directory instead of the real one — every scenario in
/// `tests/conformance/mod.rs` that opens the backstage sets it (see
/// `file_backstage_opens_and_routes_nav_and_cards`'s own runner
/// wrappers); nothing in normal use ever needs to set it.
fn recent_store_path() -> Option<PathBuf> {
    let base = std::env::var_os("QUADRACALC_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from))
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))?;
    Some(base.join("quadracalc").join("recent.json"))
}

fn recent_entry_to_json(entry: &RecentEntry) -> Value {
    json!({ "path": entry.path, "name": entry.name })
}

fn recent_entry_from_json(value: &Value) -> Option<RecentEntry> {
    let path = value.get("path")?.as_str()?.to_string();
    let name = value.get("name")?.as_str()?.to_string();
    Some(RecentEntry { path, name })
}

/// Every persisted [`RecentEntry`], most-recent-first — an empty list on
/// a fresh install, a missing/corrupt store, or an environment
/// [`recent_store_path`] can't resolve a directory from at all. Never
/// surfaced as an app error: a read failure here means "nothing to
/// show", the same as `crate::sidebar::fetch_names`'s own "no open
/// workbook" fallback.
pub fn load_recent() -> Vec<RecentEntry> {
    let Some(path) = recent_store_path() else {
        return Vec::new();
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return Vec::new();
    };
    let Some(array) = value.as_array() else {
        return Vec::new();
    };
    array.iter().filter_map(recent_entry_from_json).collect()
}

/// Record `path`/`name` as the most recent workbook, moving it to the
/// front if it was already in the list, then persist — called once
/// after a successful `file.open` and once after a successful
/// `file.saveAs` (`app.rs`'s own `CalcApp::open_path`/`CalcApp::save_as`,
/// the two places a path becomes known). A write failure (no resolvable
/// config directory, no permission) is silently dropped, same "best
/// effort" choice [`load_recent`]'s own doc explains — the in-memory
/// list this still returns is what the caller's own state should hold
/// regardless of whether the write actually landed.
pub fn record_recent(path: &str, name: &str) -> Vec<RecentEntry> {
    let mut list = load_recent();
    list.retain(|entry| entry.path != path);
    list.insert(
        0,
        RecentEntry {
            path: path.to_string(),
            name: name.to_string(),
        },
    );
    list.truncate(MAX_RECENT);
    if let Some(store) = recent_store_path() {
        if let Some(parent) = store.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let json = Value::Array(list.iter().map(recent_entry_to_json).collect());
        let _ = std::fs::write(store, json.to_string());
    }
    list
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nav_rail_highlights_the_selected_row() {
        let rail = nav_rail(NavItem::Save);
        let idx = NAV_ITEMS.iter().position(|&i| i == NavItem::Save).unwrap() + 1;
        assert_eq!(rail.selected_idx, idx);
        assert_eq!(rail.items[idx].text, StyledText::plain("Save"));
    }

    #[test]
    fn nav_rail_starts_with_back() {
        let rail = nav_rail(NavItem::Home);
        assert_eq!(rail.items[0].text, StyledText::plain("Back"));
    }

    #[test]
    fn nav_item_at_resolves_back_and_every_nav_item() {
        assert_eq!(nav_item_at(0), Some(None));
        for (i, &item) in NAV_ITEMS.iter().enumerate() {
            assert_eq!(nav_item_at(i + 1), Some(Some(item)));
        }
        assert_eq!(nav_item_at(NAV_ITEMS.len() + 1), None);
    }

    #[test]
    fn every_nav_item_except_home_and_new_has_a_command_id() {
        for item in NAV_ITEMS {
            match item {
                NavItem::Home | NavItem::New => assert_eq!(item.command_id(), None),
                _ => assert!(
                    item.command_id().is_some(),
                    "{item:?} should have a command id"
                ),
            }
        }
    }

    #[test]
    fn card_grid_has_all_four_templates_in_order() {
        let grid = card_grid();
        let labels: Vec<&str> = grid
            .items
            .iter()
            .map(|item| item.text.spans[0].text.as_str())
            .collect();
        assert_eq!(
            labels,
            [
                "Blank workbook",
                "Household Budget",
                "Quarterly Sales Dashboard",
                "Gradebook",
            ]
        );
    }

    #[test]
    fn blank_template_seeds_nothing() {
        let mut session = Session::new();
        session.new_workbook();
        Template::Blank.seed(&mut session);
        let cell = session
            .execute("cell.get", json!({ "cell": "A1" }))
            .unwrap();
        assert_eq!(cell.get("text").and_then(Value::as_str), Some(""));
    }

    #[test]
    fn household_budget_seeds_a_total_formula() {
        let mut session = Session::new();
        session.new_workbook();
        Template::HouseholdBudget.seed(&mut session);
        let a1 = session
            .execute("cell.get", json!({ "cell": "A1" }))
            .unwrap();
        assert_eq!(a1.get("text").and_then(Value::as_str), Some("Category"));
        let b5 = session
            .execute("cell.get", json!({ "cell": "B5" }))
            .unwrap();
        assert_eq!(b5.get("text").and_then(Value::as_str), Some("1750"));
    }

    #[test]
    fn quarterly_sales_dashboard_seeds_a_total_formula() {
        let mut session = Session::new();
        session.new_workbook();
        Template::QuarterlySalesDashboard.seed(&mut session);
        let b6 = session
            .execute("cell.get", json!({ "cell": "B6" }))
            .unwrap();
        assert_eq!(b6.get("text").and_then(Value::as_str), Some("58000"));
    }

    #[test]
    fn gradebook_seeds_an_average_formula() {
        let mut session = Session::new();
        session.new_workbook();
        Template::Gradebook.seed(&mut session);
        let b5 = session
            .execute("cell.get", json!({ "cell": "B5" }))
            .unwrap();
        assert_eq!(b5.get("text").and_then(Value::as_str), Some("85"));
    }

    #[test]
    fn recent_entry_json_round_trips() {
        let entry = RecentEntry {
            path: "/tmp/book.xlsx".to_string(),
            name: "book.xlsx".to_string(),
        };
        let json = recent_entry_to_json(&entry);
        assert_eq!(recent_entry_from_json(&json), Some(entry));
    }

    #[test]
    fn recent_entry_from_json_rejects_a_missing_field() {
        assert_eq!(recent_entry_from_json(&json!({ "path": "/tmp/x" })), None);
    }

    #[test]
    fn recent_list_shows_a_placeholder_when_empty() {
        let list = recent_list(&[]);
        assert_eq!(list.items.len(), 1);
        assert_eq!(
            list.items[0].text,
            StyledText::plain("No recent workbooks yet.")
        );
    }

    #[test]
    fn recent_list_shows_every_entry_with_its_path_as_detail() {
        let entries = vec![RecentEntry {
            path: "/tmp/book.xlsx".to_string(),
            name: "book.xlsx".to_string(),
        }];
        let list = recent_list(&entries);
        assert_eq!(list.items.len(), 1);
        assert_eq!(list.items[0].text, StyledText::plain("book.xlsx"));
        assert_eq!(
            list.items[0].detail.as_ref().unwrap(),
            &StyledText::plain("/tmp/book.xlsx")
        );
    }
}

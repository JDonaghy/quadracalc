//! Ribbon model: GridCraft's own command catalog
//! (`gridcraft_engine::catalog::CATALOG`, reached through
//! [`crate::palette::entries`]) grouped into tabs and, within each tab,
//! groups — the same shape Excel's own ribbon paints a row of buttons
//! under a labelled strip for.
//!
//! No display code lives here. [`ribbon_tabs`] is pure core logic: a
//! [`RibbonTabView`]/[`RibbonGroupView`] tree a GTK or TUI ribbon widget
//! can paint buttons from directly, with each button already carrying
//! [`crate::palette::Entry::enabled`]/`disabled_reason` — so a ribbon
//! button greys out, with the same reason, the instant the command
//! palette's own row for the same id would.
//!
//! Grouping follows [`crate::menu`]'s own two groupers exactly:
//! [`crate::menu::tab_items`] groups one tab's entries by `Entry::group`
//! (catalog order, a separator between groups) and
//! [`crate::menu::home_items`] does the same for Home specifically, each
//! wrapped in its own submenu. [`ribbon_tabs`] generalises both into one
//! `(tab, group)` grouping, in the order each tab (then each group
//! within it) is first encountered — catalog order, same as both menu
//! groupers preserve.
//!
//! [`ribbon_tabs`] only ever surfaces [`crate::menu::TABS`]'s own
//! curated set (File, Home, Insert, Formulas, Data, View) — the same
//! list [`crate::menu::menus`] builds the dropdown bar from — rather
//! than every tab the catalog places *any* entry under. Developer stays
//! off by default (matching Excel's own default), and Page Layout,
//! Review, Draw and Automate stay out because no catalog command is
//! wired under them yet, same reasoning `crate::menu`'s own doc gives.
//! The object-contextual tabs (Table Design, Chart Design, PivotTable
//! Analyze/Design) are future work: showing them only once their object
//! is selected needs selection state plumbed into [`ribbon_tabs`] that
//! doesn't exist yet, so for now they're simply never shown.

use gridcraft_engine::Session;
use quadraui::{
    ButtonSize, ButtonSpec, ButtonVariant, ContextMenuItem, Icon, TabBar, TabItem, Toolbar,
    ToolbarButton, ToolbarOverflow, ToolbarOverflowPriorities, WidgetId,
};

use crate::palette::{self, Entry};

/// One ribbon tab (e.g. "Home", "Insert") and the groups of buttons it
/// contains, in catalog order.
#[derive(Debug, Clone)]
pub struct RibbonTabView {
    pub tab: &'static str,
    pub groups: Vec<RibbonGroupView>,
}

/// One labelled group of buttons within a [`RibbonTabView`] (e.g. Home's
/// "Font" or "Clipboard"), in catalog order. Each button is a full
/// [`Entry`] — already classified against the session, so `enabled` and
/// `disabled_reason` are ready to paint without re-running
/// [`palette::entries`]'s own classification.
#[derive(Debug, Clone)]
pub struct RibbonGroupView {
    pub group: &'static str,
    pub items: Vec<Entry>,
}

/// Build this frame's ribbon model from `session`'s current
/// classification (`palette::entries`): every catalog placement under
/// one of [`crate::menu::TABS`]'s curated tabs, grouped first by
/// `Entry::tab` and then by `Entry::group` within it, so a ribbon
/// button's enabled state and `disabled_reason` always match what the
/// command palette would show for the very same id.
///
/// Entries under any other tab (Developer, Page Layout, the
/// chart/table/pivot contextual tabs, …) are skipped outright — see
/// this module's own top doc for why — so the ribbon and
/// [`crate::menu::menus`]'s dropdown bar always agree on "the tabs"
/// with nothing selected.
pub fn ribbon_tabs(session: &Session) -> Vec<RibbonTabView> {
    let mut tabs: Vec<RibbonTabView> = Vec::new();
    for entry in palette::entries(session) {
        if !crate::menu::TABS.iter().any(|&(tab, _)| tab == entry.tab) {
            continue;
        }
        let tab = match tabs.iter_mut().find(|t| t.tab == entry.tab) {
            Some(tab) => tab,
            None => {
                tabs.push(RibbonTabView {
                    tab: entry.tab,
                    groups: Vec::new(),
                });
                tabs.last_mut().expect("just pushed")
            }
        };
        match tab.groups.iter_mut().find(|g| g.group == entry.group) {
            Some(group) => group.items.push(entry),
            None => tab.groups.push(RibbonGroupView {
                group: entry.group,
                items: vec![entry],
            }),
        }
    }
    tabs
}

/// The ribbon icons: `(catalog id, codicon name, ASCII fallback)`.
///
/// Every icon is a name in quadraui's bundled codicon table
/// (`quadraui::codicon_names`), the one icon font a pixel backend always
/// has — never a raw codepoint from a wider Nerd Font, which paints as a
/// blank box on a machine without that font installed. A
/// command with no fitting codicon (underline, AutoSum, cut, replace, …)
/// has no row here and stays a text-only button; a bigger icon set is
/// upstream work (<https://github.com/JDonaghy/quadraui/issues/3930>).
/// Where codicon has no exact glyph the closest one stands in:
/// `arrow-up`/`arrow-down` for sort ascending/descending, `clippy` for
/// paste, `paintcan` for the format painter, `files` for copy.
///
/// Each fallback is short and never the button's own label, so a caller
/// painting icon and label side by side never prints one word twice.
/// [`tests::every_icon_names_a_real_catalog_id_and_codicon`] checks every
/// row.
const ICONS: &[(&str, &str, &str)] = &[
    ("home.bold", "bold", "B"),
    ("home.italic", "italic", "I"),
    ("home.percent", "percentage", "%"),
    ("data.filter", "filter", "▽"),
    ("data.sortAscending", "arrow-up", "▲"),
    ("data.sortDescending", "arrow-down", "▼"),
    ("edit.paste", "clippy", "Clip"),
    ("edit.copy", "files", "Cp"),
    ("edit.formatPainter", "paintcan", "Paint"),
    ("edit.find", "search", "?"),
    ("home.deleteRows", "trash", "Del"),
    ("home.deleteColumns", "trash", "Del"),
    ("home.formatAsTable", "table", "▦"),
    ("insert.table", "table", "▦"),
    ("insert.chart", "graph", "◢"),
    ("insert.pivotChart", "pie-chart", "◔"),
    ("insert.sparkline", "graph-line", "~"),
    ("insert.link", "link", "@"),
    ("data.refreshAll", "sync", "↻"),
    ("data.validation", "check", "✓"),
    ("formulas.errorChecking", "warning", "!"),
];

/// A ribbon button's icon for a `CATALOG` id, or `None` for every id
/// [`ICONS`] has no row for — the button stays text-only.
pub fn icon_for(id: &str) -> Option<Icon> {
    let &(_, name, fallback) = ICONS.iter().find(|&&(i, _, _)| i == id)?;
    Some(
        Icon::codicon(name, fallback)
            .unwrap_or_else(|| panic!("{name:?} should be a real quadraui codicon name ({id})")),
    )
}

/// [`tab_strip`]'s own [`TabBar::id`] — every curated tab's label (see
/// this module's own top doc) is now also a top-level label in
/// [`crate::menu::menus`]'s always-visible dropdown bar, so a
/// conformance driver's own text search (`click_text`/`find`) always
/// resolves the shared label to the menu bar, which paints first (see
/// `CalcApp::render`'s own doc for why that has to win the race). A
/// test that needs to click a specific ribbon tab rather than open its
/// same-named menu has to resolve the tab's position through this id
/// instead — the same `TuiDriver`/`GtkDriver` `tab_center(&WidgetId,
/// usize)` lookup `tests/sheets.rs` already uses for the identical
/// "every tab paints the same chrome, no needle disambiguates" problem.
pub const RIBBON_TAB_BAR_ID: &str = "quadracalc-ribbon-tabs";

/// This frame's ribbon tab-strip as a quadraui [`TabBar`] — the exact
/// same primitive [`crate::sheets::tab_bar`] builds for the sheet tabs,
/// so the two strips share one hit-test/paint path (`TabBarHit::Tab(i)`
/// indexes `tabs`, same as it indexes the sheet list there). `active`
/// names whichever tab [`CalcApp::resolved_ribbon_active_tab`] resolved
/// to this frame — a name `tabs` doesn't contain (stale after a catalog
/// change, or simply absent) just leaves every tab unmarked rather than
/// panicking, since `TabItem::is_active` is a plain bool per entry, not
/// an index into `tabs` that could go out of range.
pub fn tab_strip(tabs: &[RibbonTabView], active: &str) -> TabBar {
    TabBar {
        id: WidgetId::new(RIBBON_TAB_BAR_ID),
        tabs: tabs
            .iter()
            .map(|t| TabItem {
                label: format!(" {} ", t.tab),
                is_active: t.tab == active,
                is_closable: false,
                ..Default::default()
            })
            .collect(),
        scroll_offset: 0,
        right_segments: vec![],
        active_accent: None,
        show_tab_close: false,
        compact: false,
        ..TabBar::default()
    }
}

/// One ribbon tab's body as a quadraui [`Toolbar`]: one
/// [`ToolbarButton::Group`] per [`RibbonGroupView`] — boxed, with a
/// visible `caption` (its `group` name, e.g. "Font", "Clipboard") —
/// holding one [`ToolbarButton::Action`] per [`Entry`], each sized
/// [`ButtonSize::Large`] (icon over label, Excel's own "big button"
/// ribbon look) via [`ButtonSpec`]. `enabled`/`disabled_reason` carry
/// straight through onto each `Action`'s own legacy fields, so a button
/// greys out for the same reason the palette's own row for the same id
/// would.
///
/// This is the boxed/captioned shape
/// <https://github.com/JDonaghy/quadraui/issues/3253> added, which an
/// earlier pass of this function avoided because three gaps in that
/// primitive's own contract each independently ruled it out for an app
/// that drives every ribbon interaction itself (mouse hit-testing
/// included — see `CalcApp::handle`'s own ribbon click arm) rather than
/// through `quadraui::Interactive`. Two are closed as of quadraui
/// 0.21.0:
///
/// - **The caption now paints on every backend.**
///   `ToolbarButton::Group::caption` paints on GTK/macOS/Windows
///   (`native_surface_paint::paint_group`) as well as the TUI cell grid
///   (`cell_paint::draw_group_horizontal`) — both reserve the extra row/
///   strip the caption needs, same as `Toolbar::measure` now does for
///   either unit.
/// - **`ButtonSize::Large` stacks icon over label inside a `Group`, on
///   the TUI cell grid.** `cell_paint::draw_group_horizontal`'s own doc
///   and tests (`large_action_inside_a_group_stacks_icon_over_label_on_a_two_row_bar`)
///   confirm a `Large` child stacks onto two rows exactly like a
///   top-level `Large` action does, falling back to the same
///   single-row fit when the group's slot has no second row to stack
///   into (too narrow a ribbon band, or every spare row already spent
///   on this group's own caption).
///
/// **One gap is still open, on GTK/macOS/Windows only:** neither
/// backend's pixel painter (`button::native_surface_paint::paint`, the
/// function a `Group` child with a `spec` delegates to, and the one a
/// top-level `Large` action would delegate to too) ever reads
/// `ButtonSpec::size` at all — every button, `Large` or not, top-level
/// or grouped, paints the identical single-row `[icon label]` layout on
/// those three backends today (filed upstream as
/// <https://github.com/JDonaghy/quadraui/issues/3928>). `ButtonSize`'s own doc undersells this
/// ("today" reads as TUI-only even for a plain, ungrouped action); this
/// module still sets `size: Large` regardless; a GTK/macOS/Windows
/// ribbon gets the exact same look it always has, a real two-row stack
/// only on TUI, and no regression either way once the pixel backends
/// catch up.
///
/// **Keyboard focus and mouse hover for a `Group` child have no plain-field
/// equivalent of `Toolbar::focused_index`/`hovered_index` at all** —
/// both painters' own doc on the point: "a `Group` child is never a
/// keyboard focus target today", and the `hovered_id` parameter they do
/// read per child only ever carries a real id coming from
/// `quadraui::Interactive`'s own ambient `PaintEnv::hovered_sub`, which
/// `CalcApp` never populates (it drives the ribbon directly — see
/// `CalcApp::handle`'s own ribbon arms). This is not the regression it
/// looks like: every backend already reads `ToolbarButton::Action::is_active`
/// identically for a top-level action and a `Group` child alike
/// (`theme.selected_bg`, the same fill a toggled-on button already
/// uses) — [`with_highlighted_action`] is `CalcApp::render`'s own
/// id-addressed replacement for both plain fields, built on that one
/// shared field instead.
///
/// `nerd_font_glyphs` picks [`icon_for`]'s glyph half when `true` and
/// omits the icon entirely otherwise — not its ASCII fallback, which
/// exists for a caller painting icon and label side by side (see
/// [`icon_for`]'s own doc) and would otherwise sit right next to an
/// identical-looking `label` with nothing to distinguish the two.
/// Resolved here rather than deferred to a [`quadraui::ToolbarIcons`]
/// table since `CalcApp::render` has no `Backend` of its own to read
/// `nerd_fonts_enabled()` from (unlike `CalcApp::refresh`, which
/// already threads this same flag onto `backend.set_nerd_fonts` every
/// frame).
pub fn toolbar(tab: &RibbonTabView, nerd_font_glyphs: bool) -> Toolbar {
    toolbar_sized(tab, nerd_font_glyphs, ButtonSize::Large)
}

/// [`toolbar`] with every button at `size`: [`ButtonSize::Large`] on a
/// terminal, where quadraui stacks icon over label, and
/// [`ButtonSize::Normal`] on a pixel backend, whose painter has no
/// stacked layout yet
/// (<https://github.com/JDonaghy/quadraui/issues/3928>) and paints every
/// button as one row, `[icon label]`.
///
/// The bar asks for [`ToolbarOverflow::Menu`]: a group that doesn't fit
/// is dropped and replaced by a trailing `»` ([`overflow_priorities`]
/// says which go first). quadraui's terminal layout honours that today;
/// its pixel layout may still clip
/// (<https://github.com/JDonaghy/quadraui/issues/3929>) and picks it up
/// with no change here once it lands.
pub fn toolbar_sized(tab: &RibbonTabView, nerd_font_glyphs: bool, size: ButtonSize) -> Toolbar {
    let buttons = tab
        .groups
        .iter()
        .filter(|group| !HIDDEN_GROUPS.contains(&(tab.tab, group.group)))
        .map(|group| group_button(tab.tab, group, nerd_font_glyphs, size))
        .collect();
    Toolbar::new(WidgetId::new(format!("quadracalc-ribbon:{}", tab.tab)))
        .with_buttons(buttons)
        .with_overflow(ToolbarOverflow::Menu)
        .with_overflow_priorities(overflow_priorities(tab))
}

/// Which groups [`ToolbarOverflow::Menu`] drops first when `tab` is too
/// wide: the lowest priority goes first, and a group's priority is its
/// place in [`DROP_ORDER`]; a group not listed there outranks every one
/// that is. Home keeps Clipboard and Font to the end.
pub fn overflow_priorities(tab: &RibbonTabView) -> ToolbarOverflowPriorities {
    let mut priorities = ToolbarOverflowPriorities::new();
    let kept = DROP_ORDER.len() as i32 + 1;
    for group in &tab.groups {
        let rank = DROP_ORDER
            .iter()
            .position(|&(t, g)| t == tab.tab && g == group.group)
            .map_or(kept, |i| i as i32);
        priorities = priorities.with(group_id(tab.tab, group.group), rank);
    }
    priorities
}

/// Groups in the order a too-wide tab sheds them (first listed goes
/// first): Editing, Styles, Number, Cells, then Alignment. Clipboard and
/// Font are never in the list, so they are the last to go.
const DROP_ORDER: &[(&str, &str)] = &[
    ("Home", "Editing"),
    ("Home", "Styles"),
    ("Home", "Number"),
    ("Home", "Cells"),
    ("Home", "Alignment"),
];

const GROUP_PREFIX: &str = "quadracalc-ribbon-group:";

fn group_id(tab: &str, group: &str) -> WidgetId {
    WidgetId::new(format!("{GROUP_PREFIX}{tab}:{group}"))
}

/// `(tab, group)` when `id` is a ribbon group's own id, as the `»` menu
/// reports a hidden group.
pub fn parse_group_id(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix(GROUP_PREFIX)?.split_once(':')
}

/// Every command of `tab`'s group named `group`, in catalog order — what
/// picking the group in the `»` menu lists.
pub fn group_entries<'a>(tab: &'a RibbonTabView, group: &str) -> Vec<&'a Entry> {
    tab.groups
        .iter()
        .find(|g| g.group == group)
        .map(|g| g.items.iter().collect())
        .unwrap_or_default()
}

/// The menu a `»` click opens, from `ToolbarLayout::overflowed_items`:
/// one entry per hidden group, named for it. quadraui reports a hidden
/// `Group` as a parent item holding a submenu, but painting a submenu
/// popup is the host's job and this app's menu has none, so the entry
/// drops its submenu and keeps the group's id instead; picking it opens
/// the group's own commands ([`parse_group_id`],
/// `CalcApp::activate_ribbon_button`).
pub fn overflow_menu(items: Vec<ContextMenuItem>) -> Vec<ContextMenuItem> {
    items
        .into_iter()
        .map(|item| ContextMenuItem {
            submenu: None,
            ..item
        })
        .collect()
}

/// Groups [`toolbar`] leaves off the ribbon strip: `(tab, group)` pairs
/// whose commands stay in [`ribbon_tabs`] (so the palette and the menus
/// still list them) but would only take up room on the strip. Home's
/// Add-ins is the one today: a single "Add-ins" button that opens
/// nothing this app can run.
pub const HIDDEN_GROUPS: &[(&str, &str)] = &[("Home", "Add-ins")];

/// Which buttons of a big group stay on the strip: `(tab, group, ids)`,
/// the ids in the order they're painted. Every other command of the
/// group goes behind the group's trailing "More" button
/// ([`more_id`]), in catalog order. A group with no row here shows
/// every command as a button — right for the many groups of five
/// commands or fewer.
///
/// Chosen to match what Excel's own ribbon shows first. Every id must be
/// a real catalog entry of that tab and group
/// ([`tests::every_primary_is_a_catalog_entry_of_its_group`]).
const PRIMARY: &[(&str, &str, &[&str])] = &[
    (
        "Home",
        "Font",
        &[
            "home.bold",
            "home.italic",
            "home.underline",
            "home.increaseFontSize",
            "home.decreaseFontSize",
            "home.borders",
            "home.fillColor",
            "home.fontColor",
        ],
    ),
    (
        "Home",
        "Alignment",
        &[
            "home.alignLeft",
            "home.alignCenter",
            "home.alignRight",
            "home.decreaseIndent",
            "home.increaseIndent",
            "home.wrapText",
            "home.mergeCenter",
        ],
    ),
    (
        "Home",
        "Styles",
        &[
            "home.conditionalFormat",
            "home.formatAsTable",
            "home.cellStyle",
        ],
    ),
    (
        "Home",
        "Cells",
        &[
            "home.insertRows",
            "home.insertColumns",
            "home.deleteRows",
            "home.deleteColumns",
            "home.formatCells",
        ],
    ),
    (
        "Home",
        "Editing",
        &[
            "formulas.autoSum",
            "edit.fillDown",
            "edit.clearContents",
            "data.sortAscending",
            "data.sortDescending",
            "data.filter",
            "edit.find",
            "edit.replace",
        ],
    ),
    (
        "Formulas",
        "Function Library",
        &[
            "formulas.insertFunction",
            "formulas.recentlyUsed",
            "formulas.logical",
            "formulas.text",
            "formulas.dateTime",
            "formulas.lookupReference",
            "formulas.mathTrig",
        ],
    ),
    (
        "Formulas",
        "Formula Auditing",
        &[
            "formulas.tracePrecedents",
            "formulas.traceDependents",
            "formulas.showFormulas",
            "formulas.errorChecking",
        ],
    ),
    (
        "Data",
        "Sort & Filter",
        &["data.sortAscending", "data.sortDescending", "data.filter"],
    ),
    (
        "Data",
        "Data Tools",
        &[
            "data.textToColumns",
            "data.removeDuplicates",
            "data.validation",
        ],
    ),
    (
        "View",
        "Window",
        &["view.newWindow", "view.freezePanes", "view.split"],
    ),
];

/// Prefix of every "More" button's [`WidgetId`]: `ribbon.more:<tab>:<group>`.
/// It is not a catalog id — [`parse_more_id`] picks it out before a
/// click or Enter reaches the engine, and it opens the group's overflow
/// menu instead.
const MORE_PREFIX: &str = "ribbon.more:";

/// The id of `group`'s "More" button on `tab`.
pub fn more_id(tab: &str, group: &str) -> String {
    format!("{MORE_PREFIX}{tab}:{group}")
}

/// `(tab, group)` when `id` is a "More" button's id ([`more_id`]).
pub fn parse_more_id(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix(MORE_PREFIX)?.split_once(':')
}

/// Split `group`'s commands into the ones painted as buttons and the
/// ones behind its "More" button, per [`PRIMARY`]. Primaries come in the
/// table's order, the rest in catalog order; a group with no [`PRIMARY`]
/// row has everything as a primary and nothing behind "More".
fn split_group<'a>(tab: &str, group: &'a RibbonGroupView) -> (Vec<&'a Entry>, Vec<&'a Entry>) {
    let Some(&(_, _, ids)) = PRIMARY
        .iter()
        .find(|&&(t, g, _)| t == tab && g == group.group)
    else {
        return (group.items.iter().collect(), Vec::new());
    };
    let primaries = ids
        .iter()
        .filter_map(|id| group.items.iter().find(|e| e.id == *id))
        .collect();
    let rest = group
        .items
        .iter()
        .filter(|e| !ids.contains(&e.id))
        .collect();
    (primaries, rest)
}

/// The commands behind the "More" button of `tab`'s group named `group`
/// (empty when the group shows everything, or isn't on this tab).
pub fn more_entries<'a>(tab: &'a RibbonTabView, group: &str) -> Vec<&'a Entry> {
    tab.groups
        .iter()
        .find(|g| g.group == group)
        .map(|g| split_group(tab.tab, g).1)
        .unwrap_or_default()
}

/// One [`ToolbarButton::Group`] for `group` — the per-group half of
/// [`toolbar`], split out so it stays a single expression per tab
/// above. `id` namespaces by both `tab` and the group's own name, since
/// two different tabs can otherwise share a group name (e.g. a future
/// "Styles" group on more than one tab) and `WidgetId`s are interned
/// globally, not per-`Toolbar`. A group with commands behind
/// [`PRIMARY`] ends in a "More" button.
fn group_button(
    tab: &'static str,
    group: &RibbonGroupView,
    nerd_font_glyphs: bool,
    size: ButtonSize,
) -> ToolbarButton {
    let (primaries, rest) = split_group(tab, group);
    let mut items: Vec<ToolbarButton> = primaries
        .into_iter()
        .map(|entry| action_button(entry, nerd_font_glyphs, size))
        .collect();
    if !rest.is_empty() {
        items.push(more_button(tab, group.group, size));
    }
    ToolbarButton::Group {
        id: group_id(tab, group.group),
        items,
        exclusive: false,
        // Never painted (the caption is). Read by assistive technology,
        // and by quadraui as the entry's name when the whole group is
        // shed into the overflow menu.
        label: Some(group.group.to_string()),
        caption: Some(group.group.to_string()),
    }
}

/// The trailing "More" button of one group: same look as every other
/// ribbon button, always enabled (the menu it opens greys out what can't
/// run, with the palette's reasons).
fn more_button(tab: &str, group: &str, size: ButtonSize) -> ToolbarButton {
    ToolbarButton::Action {
        id: WidgetId::new(more_id(tab, group)),
        label: "More…".into(),
        icon: None,
        key_hint: None,
        enabled: true,
        is_active: false,
        tooltip: format!("More {group} commands"),
        spec: Some({
            let mut spec = ButtonSpec::new("More…");
            spec.size = size;
            spec.variant = ButtonVariant::Ghost;
            spec
        }),
    }
}

/// Keyboard-focusable slots in `bar`, in bar order — the `id` of every
/// enabled [`ToolbarButton::Action`], whether it sits at the top level
/// or (as [`toolbar`] always builds it today) nested inside one of its
/// [`ToolbarButton::Group`]s. `CalcApp`'s own Tab/arrow-key ribbon
/// navigation (issue #98) walks this list rather than `Toolbar`'s own
/// (private) `enabled_item_indices`, since a `Group` child has no
/// `Toolbar::focused_index` slot of its own to land on (see [`toolbar`]'s
/// own doc) — `CalcApp` tracks the focused button by `WidgetId` instead
/// and paints it through [`with_highlighted_action`].
pub fn focus_stops(bar: &Toolbar) -> Vec<WidgetId> {
    fn enabled_id(button: &ToolbarButton) -> Option<WidgetId> {
        match button {
            ToolbarButton::Action {
                id, enabled: true, ..
            } => Some(*id),
            _ => None,
        }
    }
    let mut stops = Vec::new();
    for button in &bar.buttons {
        match button {
            ToolbarButton::Group { items, .. } => {
                stops.extend(items.iter().filter_map(enabled_id));
            }
            other => stops.extend(enabled_id(other)),
        }
    }
    stops
}

/// Mark `id` as `ToolbarButton::Action::is_active` wherever it lives in
/// `bar` — nested inside one of [`toolbar`]'s own [`ToolbarButton::Group`]s,
/// where every ribbon button lives today, or a bare top-level `Action`,
/// so this still works if that ever changes back — clearing it on every
/// other button. `CalcApp::render`'s own replacement for
/// `Toolbar::focused_index`/`hovered_index`, neither of which can ever
/// name a `Group` child (see [`toolbar`]'s own doc for why), built on a
/// field both painters already read identically for a top-level action
/// and a `Group` child alike. `id: None` just clears every button — the
/// state once nothing is focused or hovered.
pub fn with_highlighted_action(mut bar: Toolbar, id: Option<WidgetId>) -> Toolbar {
    fn highlight(button: &mut ToolbarButton, id: Option<WidgetId>) {
        if let ToolbarButton::Action {
            id: button_id,
            is_active,
            ..
        } = button
        {
            *is_active = Some(*button_id) == id;
        }
    }
    for button in &mut bar.buttons {
        highlight(button, id);
        if let ToolbarButton::Group { items, .. } = button {
            for item in items {
                highlight(item, id);
            }
        }
    }
    bar
}

/// One [`ToolbarButton::Action`] for `entry` — the per-button half of
/// [`toolbar`], split out so it stays a single expression per group
/// above. Always carries a [`ButtonSpec`] set to [`ButtonSize::Large`]
/// (see [`toolbar`]'s own doc for which backends actually stack on it
/// today) and [`ButtonVariant::Ghost`] (no fill at rest — the same flat
/// look the plain `spec: None` pill this replaced already had; only a
/// hover/press tints it), so this module's own ribbon buttons never
/// pick up a solid, accent-filled look `ButtonSpec::new`'s own
/// `ButtonVariant::Primary` default would otherwise give every one of
/// them on a pixel backend.
fn action_button(entry: &Entry, nerd_font_glyphs: bool, size: ButtonSize) -> ToolbarButton {
    // No icon at all when nerd fonts are off, rather than `icon_for`'s
    // ASCII fallback: that fallback exists for a caller painting icon
    // and label side by side (see `icon_for`'s own doc), but this
    // button's `label` is already the full, human-readable text —
    // painting a short fallback glyph in front of it would either read
    // as unexplained noise ("B Bold") or, for ids whose old fallback
    // literally repeated the label, as the doubled-up text this exact
    // code used to paint ("Paste Paste", "Format Painter Format
    // Painter").
    let icon = nerd_font_glyphs.then(|| icon_for(entry.id)).flatten();
    ToolbarButton::Action {
        id: WidgetId::new(entry.id),
        label: entry.label.into(),
        icon: icon.as_ref().map(|icon| icon.glyph.clone()),
        key_hint: None,
        enabled: entry.enabled,
        is_active: false,
        tooltip: entry.disabled_reason.clone().unwrap_or_default(),
        spec: Some({
            let mut spec = ButtonSpec::new(entry.label);
            spec.size = size;
            spec.variant = ButtonVariant::Ghost;
            // A button with a `spec` paints `spec.icon`, not the
            // action's own `icon` field above.
            spec.icon = icon;
            spec
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridcraft_engine::catalog::CATALOG;
    use quadraui::StyledText;

    fn session() -> Session {
        let mut s = Session::new();
        s.new_workbook();
        s
    }

    #[test]
    fn every_primary_is_a_catalog_entry_of_its_group() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        for &(tab, group, ids) in PRIMARY {
            let g = tabs
                .iter()
                .find(|t| t.tab == tab)
                .and_then(|t| t.groups.iter().find(|g| g.group == group))
                .unwrap_or_else(|| panic!("PRIMARY names a missing group {tab}/{group}"));
            for id in ids {
                assert!(
                    g.items.iter().any(|e| e.id == *id),
                    "{id} is not in {tab}/{group}"
                );
            }
        }
    }

    #[test]
    fn every_command_is_a_button_or_behind_more_except_hidden_groups() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        for tab in &tabs {
            let bar = toolbar(tab, false);
            for group in &tab.groups {
                let hidden = HIDDEN_GROUPS.contains(&(tab.tab, group.group));
                let (primaries, rest) = split_group(tab.tab, group);
                assert_eq!(
                    primaries.len() + rest.len(),
                    group.items.len(),
                    "{}/{} loses or duplicates a command",
                    tab.tab,
                    group.group
                );
                let has_more = bar.buttons.iter().any(|b| match b {
                    ToolbarButton::Group { items, .. } => items.iter().any(|i| {
                        matches!(i, ToolbarButton::Action { id, .. }
                            if id.as_str() == more_id(tab.tab, group.group))
                    }),
                    _ => false,
                });
                assert_eq!(has_more, !rest.is_empty() && !hidden);
            }
        }
    }

    #[test]
    fn the_ribbon_is_curated_down_to_a_few_buttons_per_group() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        for tab in &tabs {
            for button in &toolbar(tab, false).buttons {
                if let ToolbarButton::Group { items, id, .. } = button {
                    assert!(
                        items.len() <= 9,
                        "{} has {} buttons",
                        id.as_str(),
                        items.len()
                    );
                }
            }
        }
    }

    #[test]
    fn home_drops_add_ins_from_the_strip_but_keeps_it_in_the_model() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").expect("Home");
        assert!(home.groups.iter().any(|g| g.group == "Add-ins"));
        let captions: Vec<String> = toolbar(home, false)
            .buttons
            .iter()
            .filter_map(|b| match b {
                ToolbarButton::Group { caption, .. } => caption.clone(),
                _ => None,
            })
            .collect();
        assert!(!captions.iter().any(|c| c == "Add-ins"));
        assert!(captions.iter().any(|c| c == "Font"));
    }

    #[test]
    fn overflow_menu_names_each_hidden_group_and_drops_its_submenu() {
        let group = ContextMenuItem {
            id: Some(group_id("Home", "Editing")),
            label: StyledText::plain("Editing"),
            submenu: Some(vec![ContextMenuItem::default()]),
            ..Default::default()
        };
        let menu = overflow_menu(vec![group]);
        assert_eq!(menu.len(), 1);
        assert!(menu[0].submenu.is_none());
        let id = menu[0].id.as_ref().expect("keeps the group's id").as_str();
        assert_eq!(parse_group_id(id), Some(("Home", "Editing")));
        assert_eq!(parse_group_id("home.bold"), None);
    }

    #[test]
    fn a_narrow_home_sheds_editing_first_and_never_clipboard_or_font_before_them() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").expect("Home");
        let p = overflow_priorities(home);
        let rank = |g: &str| p.get(&group_id("Home", g));
        for first in ["Editing", "Styles", "Number", "Cells", "Alignment"] {
            assert!(rank(first) < rank("Font"), "{first} should go before Font");
            assert!(rank(first) < rank("Clipboard"));
        }
        assert!(rank("Editing") < rank("Styles"));
        assert!(rank("Styles") < rank("Number"));
        assert!(rank("Number") < rank("Cells"));
    }

    #[test]
    fn the_toolbar_asks_for_a_menu_overflow_and_sizes_every_button_as_told() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").expect("Home");
        let bar = toolbar_sized(home, false, ButtonSize::Normal);
        assert_eq!(bar.overflow, ToolbarOverflow::Menu);
        for button in &bar.buttons {
            let ToolbarButton::Group { items, .. } = button else {
                panic!("expected a Group");
            };
            for item in items {
                let ToolbarButton::Action { spec, .. } = item else {
                    panic!("expected an Action");
                };
                assert_eq!(spec.as_ref().unwrap().size, ButtonSize::Normal);
            }
        }
    }

    #[test]
    fn more_ids_round_trip_and_catalog_ids_are_not_more_ids() {
        let id = more_id("Data", "Sort & Filter");
        assert_eq!(parse_more_id(&id), Some(("Data", "Sort & Filter")));
        assert_eq!(parse_more_id("home.bold"), None);
    }

    #[test]
    fn font_more_holds_the_commands_that_are_not_buttons() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").expect("Home");
        let more: Vec<&str> = more_entries(home, "Font").iter().map(|e| e.id).collect();
        assert!(more.contains(&"home.strikethrough"));
        assert!(more.contains(&"home.fontName"));
        assert!(!more.contains(&"home.bold"));
    }

    #[test]
    fn every_curated_tabs_catalog_entry_lands_in_exactly_one_group() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let total: usize = tabs
            .iter()
            .flat_map(|t| t.groups.iter())
            .map(|g| g.items.len())
            .sum();
        let curated_total = CATALOG
            .iter()
            .filter(|&&(_, tab, _, _)| crate::menu::TABS.iter().any(|&(t, _)| t == tab))
            .count();
        assert_eq!(total, curated_total);
    }

    #[test]
    fn home_has_a_font_group_with_bold_inside() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").expect("a Home tab");
        let font = home
            .groups
            .iter()
            .find(|g| g.group == "Font")
            .expect("a Font group");
        assert!(font.items.iter().any(|e| e.id == "home.bold"));
    }

    #[test]
    fn contextual_tabs_outside_menus_curated_list_are_filtered_out() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        // `crate::menu::TABS` deliberately leaves out contextual tabs
        // (Page Layout, Review, Draw, Automate, Developer — see that
        // module's own top doc) to keep the dropdown menu bar small.
        // `ribbon_tabs` now curates down to that exact same set, so none
        // of them — "Developer" included — show up in the ribbon either.
        assert!(!tabs.iter().any(|t| t.tab == "Developer"));
        assert!(!tabs.iter().any(|t| t.tab == "Page Layout"));
        assert!(!tabs.iter().any(|t| t.tab == "Review"));
        assert!(!tabs.iter().any(|t| t.tab == "Draw"));
        assert!(!tabs.iter().any(|t| t.tab == "Automate"));
    }

    #[test]
    fn ribbon_tabs_match_menus_curated_list_exactly() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let got: Vec<&str> = tabs.iter().map(|t| t.tab).collect();
        let want: Vec<&str> = crate::menu::TABS.iter().map(|&(tab, _)| tab).collect();
        assert_eq!(
            got, want,
            "the ribbon's tab strip should show exactly `crate::menu::TABS`'s \
             curated set, in the same order, so the ribbon and the dropdown \
             menu bar agree on what \"the tabs\" are"
        );
    }

    #[test]
    fn a_disabled_entry_carries_the_same_reason_the_palette_would_show() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let insert = tabs
            .iter()
            .find(|t| t.tab == "Insert")
            .expect("an Insert tab");
        let equation = insert
            .groups
            .iter()
            .flat_map(|g| g.items.iter())
            .find(|e| e.id == "insert.equation")
            .expect("insert.equation is in the catalog");
        let palette_entry = palette::entries(&s)
            .into_iter()
            .find(|e| e.id == "insert.equation")
            .unwrap();
        assert_eq!(equation.enabled, palette_entry.enabled);
        assert_eq!(equation.disabled_reason, palette_entry.disabled_reason);
        assert!(!equation.enabled);
    }

    #[test]
    fn groups_preserve_catalog_order_within_a_tab() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let catalog_order: Vec<&str> = CATALOG
            .iter()
            .filter(|&&(_, tab, _, _)| tab == "Home")
            .map(|&(_, _, group, _)| group)
            .collect();
        let mut seen = Vec::new();
        for group in &catalog_order {
            if !seen.contains(group) {
                seen.push(*group);
            }
        }
        let got: Vec<&str> = home.groups.iter().map(|g| g.group).collect();
        assert_eq!(got, seen);
    }

    /// Every [`ICONS`] row names a real `CATALOG` id and a real codicon
    /// (so [`icon_for`] can't panic at runtime), with a non-empty glyph
    /// and a fallback that is short and never the button's own label.
    #[test]
    fn every_icon_names_a_real_catalog_id_and_codicon() {
        for &(id, _, _) in ICONS {
            let label = CATALOG
                .iter()
                .find(|&&(catalog_id, _, _, _)| catalog_id == id)
                .map(|&(_, _, _, label)| label)
                .unwrap_or_else(|| panic!("{id} is not in CATALOG"));
            let icon = icon_for(id).unwrap_or_else(|| panic!("icon_for({id}) is None"));
            assert!(!icon.glyph.is_empty(), "{id}'s glyph is empty");
            assert!(!icon.fallback.is_empty(), "{id}'s fallback is empty");
            assert_ne!(icon.fallback, label, "{id}'s fallback repeats its label");
        }
    }

    /// A button with a `spec` paints `spec.icon` on a pixel backend, not
    /// the action's own `icon`, so the glyph must land in both — and only
    /// when the glyph flag is on.
    #[test]
    fn a_curated_button_carries_its_icon_in_the_spec_only_when_glyphs_are_on() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let entry = tabs
            .iter()
            .flat_map(|t| t.groups.iter())
            .flat_map(|g| g.items.iter())
            .find(|e| e.id == "home.bold")
            .unwrap();
        for (on, want) in [(true, true), (false, false)] {
            let ToolbarButton::Action { icon, spec, .. } =
                action_button(entry, on, ButtonSize::Large)
            else {
                panic!("expected an Action");
            };
            assert_eq!(icon.is_some(), want);
            assert_eq!(spec.unwrap().icon.is_some(), want);
        }
    }

    /// The two ids that used to borrow a non-codicon glyph are text-only.
    #[test]
    fn underline_and_autosum_have_no_icon() {
        assert_eq!(icon_for("home.underline"), None);
        assert_eq!(icon_for("formulas.autoSum"), None);
    }

    /// An id this first pass hasn't curated an icon for falls back to
    /// `None`, not a panic or a placeholder glyph — `insert.equation` is
    /// in `CATALOG` but outside the issue's own coverage list.
    #[test]
    fn an_uncurated_id_has_no_icon() {
        assert_eq!(icon_for("insert.equation"), None);
    }

    #[test]
    fn tab_strip_marks_only_the_active_tab() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let bar = tab_strip(&tabs, "Insert");
        assert_eq!(bar.tabs.len(), tabs.len());
        for (view, item) in tabs.iter().zip(bar.tabs.iter()) {
            assert_eq!(item.is_active, view.tab == "Insert");
        }
    }

    #[test]
    fn tab_strip_leaves_every_tab_unmarked_for_an_unknown_active_name() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let bar = tab_strip(&tabs, "Nonexistent");
        assert!(bar.tabs.iter().all(|t| !t.is_active));
    }

    /// Finds the `Action` named `id` in `bar`, wherever it lives — at
    /// the top level or (as `toolbar` always builds it today) nested
    /// inside one of its own `Group`s.
    fn find_action<'a>(bar: &'a Toolbar, id: &str) -> Option<&'a ToolbarButton> {
        fn matches_id(button: &ToolbarButton, id: &str) -> bool {
            matches!(button, ToolbarButton::Action { id: bid, .. } if bid.as_str() == id)
        }
        bar.buttons.iter().find_map(|b| match b {
            _ if matches_id(b, id) => Some(b),
            ToolbarButton::Group { items, .. } => items.iter().find(|i| matches_id(i, id)),
            _ => None,
        })
    }

    #[test]
    fn toolbar_has_one_captioned_group_per_ribbon_group_each_with_one_action_per_entry() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let bar = toolbar(home, false);
        let shown: Vec<_> = home
            .groups
            .iter()
            .filter(|g| !HIDDEN_GROUPS.contains(&("Home", g.group)))
            .collect();
        assert_eq!(bar.buttons.len(), shown.len());
        for (button, group) in bar.buttons.iter().zip(shown) {
            let ToolbarButton::Group {
                items,
                caption,
                exclusive,
                ..
            } = button
            else {
                panic!("every top-level ribbon button should be a Group, got {button:?}");
            };
            assert_eq!(caption.as_deref(), Some(group.group));
            assert!(!exclusive, "a ribbon group is never a radio group");
            let (primaries, rest) = split_group("Home", group);
            assert_eq!(
                items.len(),
                primaries.len() + usize::from(!rest.is_empty()),
                "one Action per primary, plus one More when anything is left over"
            );
            assert!(
                items
                    .iter()
                    .all(|i| matches!(i, ToolbarButton::Action { .. })),
                "a ribbon group holds only Actions"
            );
        }
    }

    /// Every `Action` [`toolbar`] builds is sized [`ButtonSize::Large`]
    /// via its own `spec` — the icon-over-label stack Excel's own ribbon
    /// paints every button with.
    #[test]
    fn every_toolbar_action_is_sized_large() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let bar = toolbar(home, false);
        for button in &bar.buttons {
            let ToolbarButton::Group { items, .. } = button else {
                panic!("expected a Group, got {button:?}");
            };
            for item in items {
                let ToolbarButton::Action { spec, .. } = item else {
                    panic!("expected an Action, got {item:?}");
                };
                assert_eq!(
                    spec.as_ref().map(|s| s.size),
                    Some(ButtonSize::Large),
                    "{item:?} should carry a Large spec"
                );
            }
        }
    }

    #[test]
    fn toolbar_action_carries_the_entrys_enabled_state_and_id() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let insert = tabs.iter().find(|t| t.tab == "Insert").unwrap();
        let bar = toolbar(insert, false);
        let found = find_action(&bar, "insert.equation").map(|b| match b {
            ToolbarButton::Action { enabled, .. } => *enabled,
            _ => unreachable!(),
        });
        assert_eq!(found, Some(false));
    }

    /// `nerd_font_glyphs` picks the real codicon glyph when `true` and
    /// omits the icon entirely (`None`, not the ASCII fallback) when
    /// `false` — see `action_button`'s own doc for why painting the
    /// fallback next to `label` would look like the exact "Bold Bold"
    /// double-text this issue's own report complained about.
    #[test]
    fn toolbar_shows_the_codicon_glyph_only_when_nerd_fonts_are_enabled() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let find_icon = |bar: &Toolbar| -> Option<Option<String>> {
            find_action(bar, "home.bold").map(|b| match b {
                ToolbarButton::Action { icon, .. } => icon.clone(),
                _ => unreachable!(),
            })
        };
        assert_eq!(
            find_icon(&toolbar(home, true)),
            Some(Some("\u{eaa3}".to_string())),
            "nerd fonts enabled should paint the real \"bold\" codicon glyph"
        );
        assert_eq!(
            find_icon(&toolbar(home, false)),
            Some(None),
            "nerd fonts disabled should omit the icon rather than paint a fallback \
             that repeats \"Bold\" right next to the button's own label"
        );
    }

    /// [`focus_stops`] lists every enabled `Action`'s id and skips
    /// disabled ones — the exact slots issue #98's own Left/Right/Tab
    /// ribbon navigation in `CalcApp` lands on.
    #[test]
    fn focus_stops_lists_only_enabled_actions() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let insert = tabs.iter().find(|t| t.tab == "Insert").unwrap();
        let bar = toolbar(insert, false);
        let stops = focus_stops(&bar);
        assert!(!stops.is_empty());
        for id in &stops {
            assert!(matches!(
                find_action(&bar, id.as_str()),
                Some(ToolbarButton::Action { enabled: true, .. })
            ));
        }
        let disabled_equation = WidgetId::new("insert.equation");
        assert!(matches!(
            find_action(&bar, "insert.equation"),
            Some(ToolbarButton::Action { enabled: false, .. })
        ));
        assert!(!stops.contains(&disabled_equation));
    }

    /// [`with_highlighted_action`] sets `is_active` on exactly the
    /// named button, wherever it lives — nested inside a `Group`, where
    /// every ribbon button lives today — and clears it everywhere else,
    /// so a stale highlight from a previous frame never lingers once
    /// the hovered/focused button changes.
    #[test]
    fn with_highlighted_action_marks_exactly_the_named_button() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let bar = toolbar(home, false);
        let bold_id = WidgetId::new("home.bold");
        let bar = with_highlighted_action(bar, Some(bold_id));
        for button in &bar.buttons {
            let ToolbarButton::Group { items, .. } = button else {
                panic!("expected a Group, got {button:?}");
            };
            for item in items {
                let ToolbarButton::Action { id, is_active, .. } = item else {
                    panic!("expected an Action, got {item:?}");
                };
                assert_eq!(
                    *is_active,
                    *id == bold_id,
                    "only home.bold should be marked active"
                );
            }
        }

        // `None` clears every button, including one a previous call
        // marked active.
        let bar = with_highlighted_action(bar, None);
        assert!(bar.buttons.iter().all(|b| {
            let ToolbarButton::Group { items, .. } = b else {
                return false;
            };
            items.iter().all(|i| match i {
                ToolbarButton::Action { is_active, .. } => !is_active,
                _ => false,
            })
        }));
    }
}

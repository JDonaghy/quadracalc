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
use quadraui::{Icon, TabBar, TabItem, Toolbar, ToolbarButton, WidgetId};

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

/// A ribbon button's icon for a `CATALOG` id, or `None` for every id this
/// first pass hasn't curated an icon for yet — a ribbon widget falls back
/// to a text-only button in that case, the same way Excel's own ribbon
/// never leaves a button glyph-less by drawing an empty box.
///
/// Resolved through [`Icon::codicon`] wherever quadraui's bundled codicon
/// table (`quadraui::codicon_names`, audited for ribbon vocabulary by
/// <https://github.com/JDonaghy/quadraui/issues/3255>) now has a matching
/// name — `"bold"`, `"italic"`, `"filter"`, `"arrow-up"`/`"arrow-down"`
/// (the closest upstream icons to sort-ascending/sort-descending, which
/// have no dedicated codicon of their own), `"clippy"` (closest to a
/// dedicated paste glyph, which codicon also lacks), `"paintcan"`
/// (closest to format-painter/paint-brush) and `"percentage"`. `name`
/// below is always one of that table's real entries — every one is
/// covered by [`tests::every_mapped_id_is_a_real_catalog_id`], which
/// calls every entry below and would panic on the first bad name — so
/// the `Icon::codicon` call can't actually return `None` at runtime;
/// `expect` documents that invariant instead of threading another
/// `Option` back out through this already-`Option`-returning function.
///
/// Two ids still fall back to a direct Private-Use-Area codepoint from
/// the wider Nerd Font glyph union (which bundles Font Awesome, Material
/// Design Icons and Codicon into one patched font, not just quadraui's
/// own bundled subset): `home.underline`, confirmed by #3255's own audit
/// to have no codicon at all, and `formulas.autoSum`, which has no
/// dedicated glyph worth hunting for and instead uses the plain Unicode
/// `Σ` character as its own "glyph" (basic Unicode, not Nerd-Font PUA —
/// the one id here that paints identically whichever way
/// `nerd_font_glyphs` is set).
///
/// Every fallback string below is short and distinct from the button's
/// own `label` — e.g. `"B"` for Bold, not `"Bold"` — never literally
/// repeating it: [`action_button`] only ever paints *one* of
/// `icon`/`label` at a time (the icon only when `nerd_font_glyphs` is
/// set), but a future caller painting both side by side (as
/// `quadraui::primitives::toolbar::action_text`'s `"{icon} {label}"`
/// format does) still gets a real two-part button rather than the same
/// word twice.
pub fn icon_for(id: &str) -> Option<Icon> {
    enum Source {
        /// A name in quadraui's bundled codicon table.
        Codicon(&'static str),
        /// A direct Nerd-Font-union / plain-Unicode codepoint, for an id
        /// with no codicon match at all — see this fn's own doc.
        Glyph(&'static str),
    }
    let (source, fallback) = match id {
        "home.bold" => (Source::Codicon("bold"), "B"),
        "home.italic" => (Source::Codicon("italic"), "I"),
        "home.underline" => (Source::Glyph("\u{f0cd}"), "U"),
        "home.percent" => (Source::Codicon("percentage"), "%"),
        "data.filter" => (Source::Codicon("filter"), "▽"),
        "data.sortAscending" => (Source::Codicon("arrow-up"), "▲"),
        "data.sortDescending" => (Source::Codicon("arrow-down"), "▼"),
        "edit.paste" => (Source::Codicon("clippy"), "Clip"),
        "edit.formatPainter" => (Source::Codicon("paintcan"), "Paint"),
        "formulas.autoSum" => (Source::Glyph("\u{3a3}"), "Σ"),
        _ => return None,
    };
    Some(match source {
        Source::Codicon(name) => Icon::codicon(name, fallback).unwrap_or_else(|| {
            panic!("{name:?} should be a real quadraui codicon name (icon_for({id:?}))")
        }),
        Source::Glyph(glyph) => Icon::new(glyph, fallback),
    })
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
/// [`ToolbarButton::Action`] per [`Entry`] — `enabled`/`disabled_reason`
/// carried straight through, so a button greys out for the same reason
/// the palette's own row for the same id would — with a
/// [`ToolbarButton::Separator`] between groups and no painted caption.
///
/// Deliberately flat rather than one [`ToolbarButton::Group`] per
/// [`RibbonGroupView`] (the boxed, captioned-group shape
/// <https://github.com/JDonaghy/quadraui/issues/3253> added in quadraui
/// 0.18.0, and the shape an earlier pass of this function used before
/// that landed) — three gaps in that primitive's own 0.18.0 contract
/// each independently rule it out for this app specifically, which
/// drives every ribbon interaction itself rather than through
/// `quadraui::Interactive` (mouse hit-testing included — see
/// `CalcApp::handle`'s own ribbon click arm):
///
/// 1. **Hover/focus visuals silently stop working.** A top-level
///    `Action`'s hover/focus ring falls back to `Toolbar::hovered_index`/
///    `focused_index` directly (`native_surface_paint::paint`'s own
///    `Action` arm, shared by every GUI backend and, via
///    `interaction_ids`, by the TUI cell painter too) whenever a host
///    sets those plain fields by hand instead of driving
///    `quadraui::Interactive`'s own `InteractionState` — exactly what
///    `CalcApp::render`/`handle` already do for issues #97/#98. A
///    `Group` *child*'s hover/press tint only ever reads the painter's
///    `hovered_id`/`pressed_id` *parameters* (`paint_group`'s own
///    `hovered_id == child.action_id.as_ref()` check) — values
///    `interaction_ids` resolves solely from `InteractionState`, with no
///    plain-field fallback at all — and gets no focus ring whatsoever,
///    at any field. Nesting every button in a `Group` would make
///    `self.ribbon_hover`/`self.ribbon_focus` (CalcApp's own,
///    `Interactive`-free hover/keyboard-cursor tracking) paint nothing.
/// 2. **The caption itself is TUI-only.** `ToolbarButton::Group::caption`'s
///    own field doc says so, and `Toolbar::measure`'s `Units::Cells` arm
///    (which reserves the extra row) is explicitly gated the same way —
///    confirmed by reading `measure`'s own doc comment inline. A GTK/
///    macOS/Windows ribbon would get the group's bracket/divider chrome
///    with no "Font"/"Clipboard" text under it at all.
/// 3. **Big/small button sizing doesn't actually size.**
///    `ButtonSize::Large`'s own doc: a `Large` *child* of a `Group`
///    "keeps its stack-sized slot but always paints that same
///    single-row fitted fallback" on every pixel backend — the
///    icon-over-label stack Excel's own "big button" look needs only
///    renders for a top-level `Action`, not a grouped one.
///
/// Until quadraui closes these (follow-ups to #3253, filed from this
/// issue), a boxed/captioned ribbon group would trade a working,
/// accessible toolbar for a prettier but silently-non-interactive one —
/// not a trade this module makes. `nerd_font_glyphs` picks [`icon_for`]'s
/// glyph half when `true` and omits the icon entirely otherwise — not
/// its ASCII fallback, which exists for a caller painting icon and label
/// side by side (see [`icon_for`]'s own doc) and would otherwise sit
/// right next to an identical-looking `label` with nothing to
/// distinguish the two. Resolved here rather than deferred to a
/// [`quadraui::ToolbarIcons`] table since `CalcApp::render` has no
/// `Backend` of its own to read `nerd_fonts_enabled()` from (unlike
/// `CalcApp::refresh`, which already threads this same flag onto
/// `backend.set_nerd_fonts` every frame).
pub fn toolbar(tab: &RibbonTabView, nerd_font_glyphs: bool) -> Toolbar {
    let mut buttons = Vec::new();
    for (i, group) in tab.groups.iter().enumerate() {
        if i > 0 {
            buttons.push(ToolbarButton::Separator);
        }
        buttons.extend(
            group
                .items
                .iter()
                .map(|entry| action_button(entry, nerd_font_glyphs)),
        );
    }
    Toolbar::new(WidgetId::new(format!("quadracalc-ribbon:{}", tab.tab))).with_buttons(buttons)
}

/// Keyboard-focusable slots in `bar` — every enabled [`ToolbarButton::Action`]
/// index into [`Toolbar::buttons`], in bar order. `CalcApp`'s own
/// Tab/arrow-key ribbon navigation (issue #98) walks this list rather
/// than `Toolbar`'s own (private) `enabled_item_indices`, since `CalcApp`
/// drives the bar's `focused_index` by hand rather than through
/// `quadraui::Interactive`.
pub fn focus_stops(bar: &Toolbar) -> Vec<usize> {
    bar.buttons
        .iter()
        .enumerate()
        .filter(|(_, b)| matches!(b, ToolbarButton::Action { enabled: true, .. }))
        .map(|(i, _)| i)
        .collect()
}

/// One [`ToolbarButton::Action`] for `entry` — the per-button half of
/// [`toolbar`], split out so it stays a single expression per group
/// above.
fn action_button(entry: &Entry, nerd_font_glyphs: bool) -> ToolbarButton {
    // No icon at all when nerd fonts are off, rather than `icon_for`'s
    // ASCII fallback: that fallback exists for a caller painting icon
    // and label side by side (see `icon_for`'s own doc), but this
    // button's `label` is already the full, human-readable text —
    // painting a short fallback glyph in front of it would either read
    // as unexplained noise ("B Bold") or, for ids whose old fallback
    // literally repeated the label, as the doubled-up text this exact
    // code used to paint ("Paste Paste", "Format Painter Format
    // Painter").
    let icon = nerd_font_glyphs
        .then(|| icon_for(entry.id))
        .flatten()
        .map(|icon| icon.glyph);
    ToolbarButton::Action {
        id: WidgetId::new(entry.id),
        label: entry.label.into(),
        icon,
        key_hint: None,
        enabled: entry.enabled,
        is_active: false,
        tooltip: entry.disabled_reason.clone().unwrap_or_default(),
        spec: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gridcraft_engine::catalog::CATALOG;

    fn session() -> Session {
        let mut s = Session::new();
        s.new_workbook();
        s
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

    /// The exact set of ids [`icon_for`] curates — shared by every test
    /// below that needs to walk them.
    const CURATED_ICON_IDS: [&str; 10] = [
        "home.bold",
        "home.italic",
        "home.underline",
        "home.percent",
        "data.filter",
        "data.sortAscending",
        "data.sortDescending",
        "edit.paste",
        "edit.formatPainter",
        "formulas.autoSum",
    ];

    /// Every [`icon_for`] mapping is a real `CATALOG` id — a typo here
    /// would silently map an icon to a button that doesn't exist.
    #[test]
    fn every_mapped_id_is_a_real_catalog_id() {
        let catalog_ids: Vec<&str> = CATALOG.iter().map(|&(id, _, _, _)| id).collect();
        for id in CURATED_ICON_IDS {
            assert!(catalog_ids.contains(&id), "{id} is not in CATALOG");
            assert!(
                icon_for(id).is_some(),
                "icon_for({id}) should map to an icon"
            );
        }
    }

    /// Every mapped icon carries a non-empty glyph and a non-empty
    /// `fallback`, and that `fallback` is never the id's own catalog
    /// label — painting `icon` and `label` side by side would otherwise
    /// literally repeat the same word twice (the exact "Paste Paste" /
    /// "Format Painter Format Painter" look this issue's own report
    /// complained about).
    #[test]
    fn every_mapped_icons_fallback_is_short_and_distinct_from_its_label() {
        for id in CURATED_ICON_IDS {
            let icon = icon_for(id).unwrap();
            assert!(!icon.glyph.is_empty(), "{id}'s glyph is empty");
            assert!(!icon.fallback.is_empty(), "{id}'s fallback is empty");
            let label = CATALOG
                .iter()
                .find(|&&(catalog_id, _, _, _)| catalog_id == id)
                .map(|&(_, _, _, label)| label)
                .unwrap_or_else(|| panic!("{id} is not in CATALOG"));
            assert_ne!(
                icon.fallback, label,
                "{id}'s fallback {:?} repeats its own label verbatim",
                icon.fallback
            );
        }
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

    #[test]
    fn toolbar_has_one_action_per_entry_with_a_separator_between_groups() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let bar = toolbar(home, false);
        // No `Label` anywhere — see `toolbar`'s own doc for why this
        // stays a flat list of `Action`s rather than one
        // `ToolbarButton::Group` (with a painted caption) per group.
        assert!(
            !bar.buttons
                .iter()
                .any(|b| matches!(b, ToolbarButton::Label { .. }))
        );
        let actions = bar
            .buttons
            .iter()
            .filter(|b| matches!(b, ToolbarButton::Action { .. }))
            .count();
        let entries: usize = home.groups.iter().map(|g| g.items.len()).sum();
        assert_eq!(actions, entries);
        // A `Separator` sits between groups, not around them.
        let separators = bar
            .buttons
            .iter()
            .filter(|b| matches!(b, ToolbarButton::Separator))
            .count();
        assert_eq!(separators, home.groups.len() - 1);
    }

    #[test]
    fn toolbar_action_carries_the_entrys_enabled_state_and_id() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let insert = tabs.iter().find(|t| t.tab == "Insert").unwrap();
        let bar = toolbar(insert, false);
        let found = bar.buttons.iter().find_map(|b| match b {
            ToolbarButton::Action { id, enabled, .. } if id.as_str() == "insert.equation" => {
                Some(*enabled)
            }
            _ => None,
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
            bar.buttons.iter().find_map(|b| match b {
                ToolbarButton::Action { id, icon, .. } if id.as_str() == "home.bold" => {
                    Some(icon.clone())
                }
                _ => None,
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

    /// [`focus_stops`] lists every enabled `Action` and skips `Label`s,
    /// `Separator`s and disabled actions — the exact slots issue #98's
    /// own Left/Right/Tab ribbon navigation in `CalcApp` lands on.
    #[test]
    fn focus_stops_lists_only_enabled_actions() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let insert = tabs.iter().find(|t| t.tab == "Insert").unwrap();
        let bar = toolbar(insert, false);
        let stops = focus_stops(&bar);
        assert!(!stops.is_empty());
        for idx in &stops {
            assert!(matches!(
                bar.buttons[*idx],
                ToolbarButton::Action { enabled: true, .. }
            ));
        }
        let disabled_equation = bar.buttons.iter().position(|b| {
            matches!(b, ToolbarButton::Action { id, enabled, .. } if id.as_str() == "insert.equation" && !enabled)
        }).expect("insert.equation is disabled with no selection");
        assert!(!stops.contains(&disabled_equation));
    }
}

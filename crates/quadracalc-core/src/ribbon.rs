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
/// Deliberately a bare `&'static str` glyph rather than [`Icon::codicon`]:
/// that constructor only resolves names in quadraui's own curated codicon
/// subset (`quadraui::codicon_names`), which has no entry for `bold`,
/// `italic`, `underline`, `filter`, `sort_up`/`sort_down`, `paste` or
/// `paintbrush` — see
/// <https://github.com/JDonaghy/quadraui/issues/3255>. Each glyph below is
/// instead the exact Private-Use-Area codepoint the wider Nerd Font glyph
/// union (which bundles Font Awesome, Material Design Icons and Codicon
/// into one patched font, not just quadraui's own bundled subset) already
/// maps to that icon — verified against an installed Nerd Font's own
/// `cmap`/`post` tables rather than guessed, the same way this crate's own
/// icon choice stays out of `gridcraft_engine` (UI-agnostic) and out of
/// quadraui (no app-specific vocabulary) by living here instead.
///
/// `formulas.autoSum` has no dedicated Nerd Font glyph worth hunting for,
/// so it uses the plain Unicode `Σ` character as its own "glyph" —
/// rendered identically whether or not nerd fonts are enabled.
pub fn icon_for(id: &str) -> Option<Icon> {
    let (glyph, fallback) = match id {
        "home.bold" => ("\u{f032}", "Bold"),
        "home.italic" => ("\u{f033}", "Italic"),
        "home.underline" => ("\u{f0cd}", "Underline"),
        "data.filter" => ("\u{f0b0}", "Filter"),
        "data.sortAscending" => ("\u{f0de}", "Sort A to Z"),
        "data.sortDescending" => ("\u{f0dd}", "Sort Z to A"),
        "edit.paste" => ("\u{f0ea}", "Paste"),
        "edit.formatPainter" => ("\u{f1fc}", "Format Painter"),
        "formulas.autoSum" => ("\u{3a3}", "AutoSum"),
        _ => return None,
    };
    Some(Icon::new(glyph, fallback))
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
/// [`ToolbarButton::Separator`] between groups and no painted caption
/// (every group's own name, e.g. "Font"/"Clipboard", is also a real
/// submenu-trigger label in `crate::menu::home_items`'s own Home
/// dropdown; painting it here too would make `click_text`/`screen_has`
/// ambiguous between the two for every backend's own conformance
/// driver — `home_menu_has_grouped_submenus_with_shortcut_hints` is
/// exactly that scenario).
///
/// Deliberately flat rather than one [`ToolbarButton::Group`] per
/// [`RibbonGroupView`] (the shape an earlier pass used): quadraui's own
/// [`Toolbar::focused_index`] focus ring and [`Toolbar::activate_focused`]
/// are documented as resolving against [`Toolbar::buttons`]'s top-level
/// slots only — a `Group` child is "never a keyboard focus target
/// today" per `cell_paint::draw_group_horizontal`'s own doc, and neither
/// of quadraui's painters (GTK/macOS/Windows's shared one or the TUI
/// cell rasteriser) passes a focus flag into their own `Group`-child
/// paint path at all. `CalcApp` drives every ribbon interaction itself
/// rather than through `quadraui::Interactive` (mouse hit-testing
/// included — see `CalcApp::handle`'s own ribbon click arm), so issue
/// #98's keyboard navigation needs every button to actually be a stop
/// `Toolbar`'s existing plain-field API supports, which means giving up
/// the bracket frame around each group — `ToolbarButton::Group` chrome
/// still can't paint a caption either
/// (<https://github.com/JDonaghy/quadraui/issues/3253>), so this isn't
/// trading one for the other.
///
/// `nerd_font_glyphs` picks [`icon_for`]'s glyph half when `true`, its
/// ASCII fallback otherwise — resolved here rather than deferred to a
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
    let icon = icon_for(entry.id).map(|icon| {
        if nerd_font_glyphs {
            icon.glyph
        } else {
            icon.fallback
        }
    });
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

    /// Every [`icon_for`] mapping is a real `CATALOG` id — a typo here
    /// would silently map an icon to a button that doesn't exist.
    #[test]
    fn every_mapped_id_is_a_real_catalog_id() {
        let catalog_ids: Vec<&str> = CATALOG.iter().map(|&(id, _, _, _)| id).collect();
        for id in [
            "home.bold",
            "home.italic",
            "home.underline",
            "data.filter",
            "data.sortAscending",
            "data.sortDescending",
            "edit.paste",
            "edit.formatPainter",
            "formulas.autoSum",
        ] {
            assert!(catalog_ids.contains(&id), "{id} is not in CATALOG");
            assert!(
                icon_for(id).is_some(),
                "icon_for({id}) should map to an icon"
            );
        }
    }

    /// Every mapped icon carries a non-empty glyph and a non-empty,
    /// human-readable `fallback` — never an empty box when nerd fonts are
    /// off (the TUI default).
    #[test]
    fn every_mapped_icon_has_a_real_fallback_label() {
        for id in [
            "home.bold",
            "home.italic",
            "home.underline",
            "data.filter",
            "data.sortAscending",
            "data.sortDescending",
            "edit.paste",
            "edit.formatPainter",
            "formulas.autoSum",
        ] {
            let icon = icon_for(id).unwrap();
            assert!(!icon.glyph.is_empty(), "{id}'s glyph is empty");
            assert!(!icon.fallback.is_empty(), "{id}'s fallback is empty");
            assert!(
                icon.fallback.is_ascii(),
                "{id}'s fallback {:?} should be a plain text label",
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
        // No `Label` anywhere — see `toolbar`'s own doc for why a
        // painted group caption would collide with the Home menu
        // dropdown's own same-named submenu triggers.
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

    #[test]
    fn toolbar_picks_the_nerd_font_glyph_or_the_ascii_fallback() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let find_icon = |bar: &Toolbar| -> Option<String> {
            bar.buttons.iter().find_map(|b| match b {
                ToolbarButton::Action { id, icon, .. } if id.as_str() == "home.bold" => {
                    icon.clone()
                }
                _ => None,
            })
        };
        assert_eq!(
            find_icon(&toolbar(home, true)),
            Some("\u{f032}".to_string())
        );
        assert_eq!(find_icon(&toolbar(home, false)), Some("Bold".to_string()));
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

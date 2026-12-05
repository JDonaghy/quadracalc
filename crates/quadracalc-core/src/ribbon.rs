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
//! `(tab, group)` grouping across every tab the catalog places an entry
//! under, in the order each tab (then each group within it) is first
//! encountered — catalog order, same as both menu groupers preserve.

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
/// classification (`palette::entries`): every catalog placement, grouped
/// first by `Entry::tab` and then by `Entry::group` within it, so a
/// ribbon button's enabled state and `disabled_reason` always match what
/// the command palette would show for the very same id.
pub fn ribbon_tabs(session: &Session) -> Vec<RibbonTabView> {
    let mut tabs: Vec<RibbonTabView> = Vec::new();
    for entry in palette::entries(session) {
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
        id: WidgetId::new("quadracalc-ribbon-tabs"),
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

/// One ribbon tab's body as a quadraui [`Toolbar`]: one bracket-frame
/// [`ToolbarButton::Group`] per [`RibbonGroupView`], each holding one
/// [`ToolbarButton::Action`] per [`Entry`] — `enabled`/`disabled_reason`
/// carried straight through, so a button greys out for the same reason
/// the palette's own row for the same id would.
///
/// `v1` ships with these primitives as-is: uniform-size buttons, a
/// bracket frame with no painted caption — captions and big/small
/// button sizing need `ToolbarButton::Group` chrome quadraui doesn't
/// have yet (<https://github.com/JDonaghy/quadraui/issues/3253>), and
/// hand-rolling that here would just be this crate reimplementing a
/// widget quadraui itself ought to own.
///
/// `nerd_font_glyphs` picks [`icon_for`]'s glyph half when `true`, its
/// ASCII fallback otherwise — resolved here rather than deferred to a
/// [`quadraui::ToolbarIcons`] table since `CalcApp::render` has no
/// `Backend` of its own to read `nerd_fonts_enabled()` from (unlike
/// `CalcApp::refresh`, which already threads this same flag onto
/// `backend.set_nerd_fonts` every frame).
pub fn toolbar(tab: &RibbonTabView, nerd_font_glyphs: bool) -> Toolbar {
    Toolbar::new(WidgetId::new(format!("quadracalc-ribbon:{}", tab.tab))).with_buttons(
        tab.groups
            .iter()
            .map(|group| ToolbarButton::Group {
                id: WidgetId::new(format!(
                    "quadracalc-ribbon-group:{}:{}",
                    tab.tab, group.group
                )),
                items: group
                    .items
                    .iter()
                    .map(|entry| action_button(entry, nerd_font_glyphs))
                    .collect(),
                exclusive: false,
                label: None,
            })
            .collect(),
    )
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
    fn every_catalog_entry_lands_in_exactly_one_group() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let total: usize = tabs
            .iter()
            .flat_map(|t| t.groups.iter())
            .map(|g| g.items.len())
            .sum();
        assert_eq!(total, CATALOG.len());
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
    fn contextual_tabs_outside_menus_curated_list_still_appear() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        // `crate::menu::TABS` deliberately leaves out contextual tabs
        // (Page Layout, Review, Draw, Automate, Developer — see that
        // module's own top doc) to keep the dropdown menu bar small.
        // `ribbon_tabs` groups every catalog placement with no such
        // curation, so one of them, e.g. "Developer", still shows up.
        assert!(tabs.iter().any(|t| t.tab == "Developer"));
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
    fn toolbar_has_one_group_per_ribbon_group_and_one_action_per_entry() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let home = tabs.iter().find(|t| t.tab == "Home").unwrap();
        let bar = toolbar(home, false);
        assert_eq!(bar.buttons.len(), home.groups.len());
        for (group, button) in home.groups.iter().zip(bar.buttons.iter()) {
            let ToolbarButton::Group { items, .. } = button else {
                panic!("expected every top-level button to be a Group");
            };
            assert_eq!(items.len(), group.items.len());
        }
    }

    #[test]
    fn toolbar_action_carries_the_entrys_enabled_state_and_id() {
        let s = session();
        let tabs = ribbon_tabs(&s);
        let insert = tabs.iter().find(|t| t.tab == "Insert").unwrap();
        let bar = toolbar(insert, false);
        let found = bar.buttons.iter().find_map(|b| match b {
            ToolbarButton::Group { items, .. } => items.iter().find_map(|i| match i {
                ToolbarButton::Action { id, enabled, .. } if id.as_str() == "insert.equation" => {
                    Some(*enabled)
                }
                _ => None,
            }),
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
                ToolbarButton::Group { items, .. } => items.iter().find_map(|i| match i {
                    ToolbarButton::Action { id, icon, .. } if id.as_str() == "home.bold" => {
                        icon.clone()
                    }
                    _ => None,
                }),
                _ => None,
            })
        };
        assert_eq!(
            find_icon(&toolbar(home, true)),
            Some("\u{f032}".to_string())
        );
        assert_eq!(find_icon(&toolbar(home, false)), Some("Bold".to_string()));
    }
}

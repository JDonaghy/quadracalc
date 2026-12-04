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
}

//! Vim keymap `/`/`?`/`n`/`N`/`*`/`#`: cell search with real vim-regex
//! semantics (`\c`/`\C`, `'smartcase'`), over both a cell's displayed
//! value and its typed formula input — mirroring Excel Find's "Look
//! in: Values" vs "Formulas" toggle by just always checking both, since
//! vim's own `/` has no room for a toggle the way `crate::find`'s
//! Ctrl+F panel does.
//!
//! *Finding* a match is new: `quadraui_vim::item_search`'s
//! [`ItemMatcher`] is the vim-regex engine ported to run over a flat
//! sequence of non-text items (here, a cell's own rendered text)
//! instead of a text buffer's lines — unblocked by quadraui#3578.
//! *Stepping* through matches and their "`M of N`" display are not:
//! both reuse [`crate::find::step`]/[`crate::find::nearest`]/
//! [`crate::find::match_info`]/[`crate::find::hits_range`] unchanged,
//! since a hit here is the exact same `(row, col)` shape `edit.find`'s
//! own hits already are.
//!
//! Display-free, like every other `vim` module — `app.rs` is the only
//! place that calls `Session::execute` (for the two `sheet.read`
//! snapshots a search tests against) or builds the `ListView` a
//! `ResultsList` paints as (`CalcApp::render`'s own "no engine calls"
//! rule, `search::results_list_view` being pure is what lets it be
//! called from there).

use quadraui::behaviour::scroll::ensure_visible;
use quadraui::{Decoration, ListItem, ListView, StyledText, WidgetId};
use quadraui_vim::item_search::{self, ItemMatcher};

use crate::vim::Occupancy;

/// A compiled `/`/`?`/`n`/`N`/`*`/`#` pattern, tested against one
/// cell's displayed value and typed input at a time.
pub(crate) struct SearchQuery {
    matcher: ItemMatcher,
}

impl SearchQuery {
    /// Compile `pattern` exactly as the user typed it after `/`/`?` (or
    /// as `VimState::last_search` remembered it for `n`/`N`) — `\c`/`\C`
    /// inside it always overrides `ignorecase`/`smartcase`
    /// ([`ItemMatcher::new`]'s own doc).
    pub(crate) fn typed(pattern: &str, ignorecase: bool, smartcase: bool) -> Result<Self, String> {
        Ok(Self {
            matcher: ItemMatcher::new(pattern, ignorecase, smartcase, true)?,
        })
    }

    /// `*`/`#`/`g*`/`g#`: the literal pattern built from `text` — a
    /// cell's own displayed value, standing in for "the word under the
    /// cursor" a text buffer would have — word-bounded unless
    /// `whole_word` is false (`g*`/`g#`). Never consults `'smartcase'`,
    /// vim's own rule for this family (`:h 'smartcase'`). Returns the
    /// pattern text alongside the compiled matcher, so the caller can
    /// remember it as `VimState::last_search` the same way a typed
    /// `/`/`?` pattern is.
    pub(crate) fn for_cell_text(
        text: &str,
        whole_word: bool,
        ignorecase: bool,
    ) -> Result<(Self, String), String> {
        let pattern = item_search::pattern_for_item_text(text, whole_word);
        let matcher = ItemMatcher::new(&pattern, ignorecase, true, false)?;
        Ok((Self { matcher }, pattern))
    }

    /// Whether this cell is a hit: its displayed value matches, or its
    /// typed input does.
    fn is_match(&self, value: &str, input: &str) -> bool {
        self.matcher.is_match(value) || self.matcher.is_match(input)
    }
}

/// Every cell `query` matches, in reading order — the exact shape
/// [`crate::find::matches`] returns, so every one of its stepping
/// helpers works on this unchanged. `values`/`inputs` are the two
/// `sheet.read` snapshots (`{"formatted": true}`, `{"formulas": true}`)
/// the caller reads once per search rather than this module reaching
/// `Session` itself — the same split every other `vim` motion already
/// follows.
pub(crate) fn hits(
    query: &SearchQuery,
    values: &Occupancy,
    inputs: &Occupancy,
) -> Vec<(usize, usize)> {
    let mut cells: Vec<(usize, usize)> =
        values.filled_cells().chain(inputs.filled_cells()).collect();
    cells.sort_unstable();
    cells.dedup();
    cells.retain(|&(r, c)| query.is_match(values.text_at(r, c), inputs.text_at(r, c)));
    cells
}

/// `:copen`'s own list: a snapshot of the current search hits plus
/// which row is selected. `j`/`k`/arrows move `selected`, Enter jumps
/// the grid there and closes the list (real vim's own quickfix
/// convention), Escape/`q` closes it without moving — see
/// `CalcApp::handle_search_results_event`. Keyboard-only: nothing here
/// drives a mouse click yet, the same scope `crate::sidebar`'s own
/// list started at before it grew click routing.
#[derive(Debug, Clone)]
pub(crate) struct ResultsList {
    pub hits: Vec<(usize, usize)>,
    /// One label per `hits` entry ("A1  Total": the cell's own address
    /// plus `CalcApp::cell_text`'s display value) — built once when the
    /// list opens, the one place with the `&mut Session` access
    /// `CalcApp::render`'s `&self` doesn't have.
    pub labels: Vec<String>,
    pub selected: usize,
    /// First visible row (`ListView::scroll_offset`'s own unit) —
    /// [`Self::move_selection`] keeps it following `selected` with
    /// [`ensure_visible`], the same scroll-into-view rule every other
    /// quadraui list/grid controller uses, so a selection moved past the
    /// results box's own ~7 visible rows (`CalcApp::search_results_rect`
    /// caps the box at 10 lines including its border and title) scrolls
    /// into view instead of going stale off-screen.
    pub scroll: usize,
}

impl ResultsList {
    pub(crate) fn new(hits: Vec<(usize, usize)>, labels: Vec<String>) -> Self {
        Self {
            hits,
            labels,
            selected: 0,
            scroll: 0,
        }
    }

    /// Move the selection by `delta` rows, clamped to the list's own
    /// bounds — no wrapping, same as real vim's quickfix list — then
    /// scroll the minimum amount needed to keep the new `selected` row
    /// inside a `page`-row-tall window (`page` is the results box's own
    /// visible row count, computed from the live rect at the call site
    /// since this module stays display-free).
    pub(crate) fn move_selection(&mut self, delta: isize, page: usize) {
        if self.hits.is_empty() {
            return;
        }
        let max = (self.hits.len() - 1) as isize;
        self.selected = (self.selected as isize + delta).clamp(0, max) as usize;
        self.scroll = ensure_visible(self.scroll, page, self.selected);
    }
}

/// The results list's own `ListView` — pure, no engine access, so
/// [`CalcApp::render`]'s `&self` can call it (see this module's own
/// doc).
///
/// [`CalcApp::render`]: crate::app::CalcApp::render
pub(crate) fn results_list_view(results: &ResultsList) -> ListView {
    let items = results
        .labels
        .iter()
        .map(|label| ListItem {
            text: StyledText::plain(label.clone()),
            icon: None,
            detail: None,
            decoration: Decoration::default(),
        })
        .collect();
    ListView {
        id: WidgetId::new("quadracalc-search-results"),
        title: Some(StyledText::plain(format!(
            "Search results ({})",
            results.hits.len()
        ))),
        items,
        selected_idx: results.selected,
        scroll_offset: results.scroll,
        has_focus: true,
        bordered: true,
        h_scroll: 0,
        max_content_width: None,
        show_v_scrollbar: true,
        striped: false,
        items_window: None,
        scroll_px: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn occ(rows: &[&[&str]]) -> Occupancy {
        Occupancy::from_rows(0, 0, rows)
    }

    #[test]
    fn hits_matches_either_value_or_input_and_dedupes() {
        // A1: value and input both say "Total" — a hit for "Total",
        // counted once. B1: the displayed value "9" never matches
        // "SUM", but its own formula does — a hit only through
        // `inputs`. Row 2 matches neither query at all.
        let values = occ(&[&["Total", "9"], &["x", "7"]]);
        let inputs = occ(&[&["Total", "=SUM(A1:A2)"], &["x", "7"]]);
        let query = SearchQuery::typed("Total", false, false).unwrap();
        assert_eq!(hits(&query, &values, &inputs), vec![(0, 0)]);
        let query = SearchQuery::typed("SUM", false, false).unwrap();
        assert_eq!(hits(&query, &values, &inputs), vec![(0, 1)]);
    }

    #[test]
    fn case_sensitive_by_default_vim_style() {
        let values = occ(&[&["Total"]]);
        let inputs = occ(&[&["Total"]]);
        let query = SearchQuery::typed("total", false, false).unwrap();
        assert!(hits(&query, &values, &inputs).is_empty());
    }

    #[test]
    fn backslash_c_forces_case_insensitive_regardless_of_options() {
        let values = occ(&[&["Total"]]);
        let inputs = occ(&[&["Total"]]);
        let query = SearchQuery::typed("\\ctotal", false, false).unwrap();
        assert_eq!(hits(&query, &values, &inputs), vec![(0, 0)]);
    }

    #[test]
    fn smartcase_goes_sensitive_only_when_the_pattern_has_uppercase() {
        let values = occ(&[&["Total"], &["total"]]);
        let inputs = occ(&[&["Total"], &["total"]]);
        let query = SearchQuery::typed("Total", true, true).unwrap();
        assert_eq!(hits(&query, &values, &inputs), vec![(0, 0)]);
        let query = SearchQuery::typed("total", true, true).unwrap();
        assert_eq!(hits(&query, &values, &inputs), vec![(0, 0), (1, 0)]);
    }

    #[test]
    fn for_cell_text_builds_a_word_bounded_literal_pattern() {
        let (query, pattern) = SearchQuery::for_cell_text("Total", true, false).unwrap();
        assert_eq!(pattern, "\\<Total\\>");
        let values = occ(&[&["Total"], &["Totals"]]);
        let inputs = occ(&[&["Total"], &["Totals"]]);
        assert_eq!(hits(&query, &values, &inputs), vec![(0, 0)]);
    }

    #[test]
    fn for_cell_text_never_consults_smartcase() {
        let (query, _) = SearchQuery::for_cell_text("Total", true, true).unwrap();
        let values = occ(&[&["total"]]);
        let inputs = occ(&[&["total"]]);
        assert_eq!(
            hits(&query, &values, &inputs),
            vec![(0, 0)],
            "ignorecase alone (no smartcase_applies) should match a lowercase cell"
        );
    }

    #[test]
    fn for_cell_text_handles_cells_that_dont_start_or_end_on_a_keyword_char() {
        // "$100" starts on `$`, a non-keyword character — `pattern_for_
        // item_text` only wraps the boundary it can actually anchor on,
        // so this must still find itself.
        let (query, _) = SearchQuery::for_cell_text("$100", true, false).unwrap();
        let values = occ(&[&["$100"]]);
        let inputs = occ(&[&["$100"]]);
        assert_eq!(hits(&query, &values, &inputs), vec![(0, 0)]);
    }

    #[test]
    fn results_list_tracks_selection_without_wrapping() {
        let mut list = ResultsList::new(
            vec![(0, 0), (1, 0), (2, 0)],
            vec!["A1".into(), "A2".into(), "A3".into()],
        );
        list.move_selection(1, 10);
        assert_eq!(list.selected, 1);
        list.move_selection(5, 10);
        assert_eq!(list.selected, 2, "should clamp at the last row, not wrap");
        list.move_selection(-10, 10);
        assert_eq!(list.selected, 0, "should clamp at the first row, not wrap");
    }

    #[test]
    fn results_list_move_selection_on_an_empty_list_is_a_no_op() {
        let mut list = ResultsList::new(Vec::new(), Vec::new());
        list.move_selection(1, 10);
        assert_eq!(list.selected, 0);
    }

    #[test]
    fn move_selection_scrolls_the_window_when_hits_outnumber_the_page() {
        // 10 hits, a 7-row page (`search_results_rect`'s own real-world
        // size: a 10-line box minus its border and title) — selecting
        // past row 6 must scroll so `selected` stays inside the window,
        // and selecting back up must scroll back.
        let hits: Vec<(usize, usize)> = (0..10).map(|r| (r, 0)).collect();
        let labels: Vec<String> = (0..10).map(|r| format!("A{}", r + 1)).collect();
        let mut list = ResultsList::new(hits, labels);
        assert_eq!(list.scroll, 0);

        for _ in 0..6 {
            list.move_selection(1, 7);
        }
        assert_eq!(list.selected, 6);
        assert_eq!(
            list.scroll, 0,
            "row 6 is still inside a 7-row window at offset 0"
        );

        list.move_selection(1, 7);
        assert_eq!(list.selected, 7);
        assert_eq!(
            list.scroll, 1,
            "row 7 just fell outside the window, so it must scroll by one"
        );

        list.move_selection(2, 7);
        assert_eq!(list.selected, 9);
        assert_eq!(
            list.scroll, 3,
            "the last row pins the window to the list's end"
        );

        for _ in 0..9 {
            list.move_selection(-1, 7);
        }
        assert_eq!(list.selected, 0);
        assert_eq!(
            list.scroll, 0,
            "scrolling back to the top must scroll the window back too"
        );
    }

    #[test]
    fn results_list_view_shows_the_match_count_and_one_item_per_hit() {
        let mut list = ResultsList::new(
            vec![(0, 0), (1, 0)],
            vec!["A1  Total".into(), "A2  9".into()],
        );
        list.scroll = 1;
        let view = results_list_view(&list);
        assert_eq!(view.items.len(), 2);
        assert_eq!(view.items[0].text.spans[0].text, "A1  Total");
        assert_eq!(view.title.unwrap().spans[0].text, "Search results (2)");
        assert_eq!(
            view.scroll_offset, 1,
            "the view must carry the list's own scroll, not always start at 0"
        );
    }
}

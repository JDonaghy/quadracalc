//! Keyboard point mode: an arrow key builds an A1 reference into the
//! formula being edited instead of moving the grid cursor, the way
//! every spreadsheet lets you point at a cell while typing `=SUM(`.
//!
//! [`is_point_position`] is a plain character test on the edit text —
//! no engine internals, no real formula parser — that `app.rs` checks
//! before handing an arrow/Shift+arrow/PageUp/PageDown key to
//! `CellGrid`, which would otherwise commit the edit in
//! `CellEditMode::Enter` (see that enum's own module doc in
//! `quadraui::primitives::cell_grid`). [`PointSession`] is the
//! per-keypress state a live point session needs: which cell it points
//! at, whether that's grown into a range, and where in the edit text
//! its own last insertion sits so the next arrow replaces it rather
//! than appending another reference. `app.rs` only routes: it owns the
//! `Option<PointSession>` field, splices [`PointSession::advance`]'s
//! returned text into [`quadraui::primitives::cell_grid::CellEditState`]
//! itself, and clears the field once a non-arrow key ends the session.

use crate::address::Address;

/// Characters that, immediately before the caret, open up a new
/// operand — almost anywhere a cell reference could go in a formula.
const TRIGGER_CHARS: &[char] = &[
    '=', '(', ',', '+', '-', '*', '/', '^', '&', '<', '>', ':', ';',
];

/// True if `caret` (a byte offset into `text`) sits inside an
/// unterminated `"`-quoted string literal — point mode never applies
/// there, even right after a character in [`TRIGGER_CHARS`], since a
/// quoted operator or colon is plain text, not a formula one.
fn inside_string_literal(text: &str, caret: usize) -> bool {
    text[..caret].matches('"').count() % 2 == 1
}

/// Whether the caret is in a point position right now — the gate
/// `app.rs` checks before an arrow/Shift+arrow/PageUp/PageDown starts
/// or continues pointing.
///
/// Point mode only ever applies while `enter_mode` is true (the
/// caller's own `grid.edit_mode == CellEditMode::Enter` test — this
/// module never touches a `quadraui` type directly, so the character
/// test above stays honest to the module doc's "no engine internals"
/// rule) and `text` starts with `=`, and either:
/// - the character right before the caret is one of [`TRIGGER_CHARS`], or
/// - the caret sits exactly at `inserted_end` — the end of the live
///   session's own last insertion ([`PointSession::inserted_end`]), so
///   a second arrow keeps pointing with no operator typed in between.
pub fn is_point_position(
    text: &str,
    caret: usize,
    enter_mode: bool,
    inserted_end: Option<usize>,
) -> bool {
    if !enter_mode || !text.starts_with('=') || caret > text.len() || !text.is_char_boundary(caret)
    {
        return false;
    }
    if inside_string_literal(text, caret) {
        return false;
    }
    if inserted_end == Some(caret) {
        return true;
    }
    text[..caret]
        .chars()
        .next_back()
        .is_some_and(|c| TRIGGER_CHARS.contains(&c))
}

/// Move `(row, col)` by `delta`, clamped to `[0, bounds.0)`×`[0,
/// bounds.1)` so an arrow at a sheet edge holds in place rather than
/// wrapping or panicking on a negative row/col.
fn clamp_move(
    pos: (usize, usize),
    delta: (isize, isize),
    bounds: (usize, usize),
) -> (usize, usize) {
    let clamp_axis = |p: usize, d: isize, count: usize| -> usize {
        let max = count.saturating_sub(1) as isize;
        (p as isize + d).clamp(0, max.max(0)) as usize
    };
    (
        clamp_axis(pos.0, delta.0, bounds.0),
        clamp_axis(pos.1, delta.1, bounds.1),
    )
}

/// `pointed` alone as `"A1"`, or `range_from`..`pointed` normalised to
/// `"A1:A3"` (top-left:bottom-right, regardless of which corner the
/// session actually moved from) once Shift has extended it.
fn reference_text(pointed: (usize, usize), range_from: Option<(usize, usize)>) -> String {
    let a1 = |pos: (usize, usize)| Address::new(pos.0 as u32, pos.1 as u32).a1();
    match range_from {
        None => a1(pointed),
        Some(from) => {
            let top = from.0.min(pointed.0);
            let bottom = from.0.max(pointed.0);
            let left = from.1.min(pointed.1);
            let right = from.1.max(pointed.1);
            format!("{}:{}", a1((top, left)), a1((bottom, right)))
        }
    }
}

/// A live keyboard point-mode session, tracked by `CalcApp` from the
/// first intercepted arrow until a non-arrow key ends it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointSession {
    /// The cell the next arrow moves from when this is the *first*
    /// arrow of a session (`advance`'s own `prev: None` case) — the one
    /// being edited, not re-derived from the inserted text.
    anchor: (usize, usize),
    /// The cell the next arrow continues from once the session already
    /// has one: the most recently pointed-at corner.
    pointed: (usize, usize),
    /// The range's other corner once Shift has extended it — `None`
    /// until the first `Shift`+arrow of this session, and left as-is
    /// (not re-fixed to `pointed`) by every `Shift`+arrow after that.
    range_from: Option<(usize, usize)>,
    /// The byte range in the edit text this session's own last
    /// insertion occupies — replaced wholesale by the next arrow
    /// ([`Self::advance`]'s `splice_at`), and what
    /// [`is_point_position`]'s "caret sits right after..." check
    /// matches the caret against via [`Self::inserted_end`].
    inserted: (usize, usize),
}

impl PointSession {
    /// The end of the session's own last insertion — `app.rs`'s own
    /// `inserted_end` argument to [`is_point_position`] on every
    /// keypress after the first.
    pub fn inserted_end(&self) -> usize {
        self.inserted.1
    }

    /// The cell currently pointed at — one corner of the range once
    /// `Shift` has extended it, or the only cell with no range. What
    /// `app.rs`'s own `grid_cell` tints, alongside [`Self::range_from`].
    pub fn pointed(&self) -> (usize, usize) {
        self.pointed
    }

    /// The range's other corner once `Shift` has extended it — `None`
    /// for a single pointed cell with no range yet.
    pub fn range_from(&self) -> Option<(usize, usize)> {
        self.range_from
    }

    /// Advance (or start) a point session for one arrow press: `prev`
    /// is the session from the previous press, `None` for the first
    /// arrow since the edit started pointing. `anchor` is the cell
    /// being edited, `delta` the row/col step (negative = up/left,
    /// `±page_rows` for PageUp/PageDown), `extend` whether `Shift` is
    /// held, `bounds` the sheet's `(row_count, col_count)`, and `caret`
    /// the edit's current caret — used as the splice point only when
    /// `prev` is `None`; an existing session instead replaces its own
    /// `inserted` range so the reference grows/shrinks in place rather
    /// than piling up new text after the old.
    ///
    /// Returns the new session, the byte range in the edit text to
    /// replace, and the reference text to put there — `app.rs` is the
    /// one that actually splices it into
    /// `quadraui::primitives::cell_grid::CellEditState::text`, this
    /// module touches no `quadraui` type at all.
    pub fn advance(
        prev: Option<PointSession>,
        anchor: (usize, usize),
        delta: (isize, isize),
        extend: bool,
        bounds: (usize, usize),
        caret: usize,
    ) -> (PointSession, (usize, usize), String) {
        let base = prev.map_or(anchor, |p| p.pointed);
        let pointed = clamp_move(base, delta, bounds);
        let range_from = if extend {
            Some(prev.and_then(|p| p.range_from).unwrap_or(base))
        } else {
            None
        };
        let text = reference_text(pointed, range_from);
        let splice_at = prev.map_or((caret, caret), |p| p.inserted);
        let inserted = (splice_at.0, splice_at.0 + text.len());
        (
            PointSession {
                anchor,
                pointed,
                range_from,
                inserted,
            },
            splice_at,
            text,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trigger_character_right_before_the_caret_is_a_point_position() {
        for text in ["=", "=SUM(", "=A1+", "=A1*", "=A1,", "=IF(A1>", "=A1&"] {
            assert!(
                is_point_position(text, text.len(), true, None),
                "{text:?} should be a point position right after its own trailing operator"
            );
        }
    }

    #[test]
    fn no_trigger_character_before_the_caret_is_not_a_point_position() {
        // Right after a value, a closing paren, or a bare reference with
        // no operator before it — none of these open up a new operand.
        for text in ["=1", "=A1", "=SUM(A1)", "hello", "=A1 "] {
            assert!(
                !is_point_position(text, text.len(), true, None),
                "{text:?} should not be a point position"
            );
        }
    }

    #[test]
    fn the_caret_right_after_an_inserted_reference_is_a_point_position() {
        // "=SUM(A1" with the caret right after "A1", which the session
        // itself just inserted (bytes 5..7) — not because '1' is a
        // trigger character, but because `inserted_end` says so.
        let text = "=SUM(A1";
        assert!(!is_point_position(text, text.len(), true, None));
        assert!(is_point_position(text, text.len(), true, Some(text.len())));
    }

    #[test]
    fn inside_a_quoted_string_is_never_a_point_position() {
        // The `(` right before the caret is inside the quoted string
        // literal "f(", not a formula operator position.
        let text = r#"=CONCAT("f("#;
        assert!(
            !is_point_position(text, text.len(), true, None),
            "a trigger character inside a quoted string must not open point mode"
        );
    }

    #[test]
    fn edit_mode_never_points() {
        assert!(!is_point_position("=SUM(", 5, false, None));
    }

    #[test]
    fn text_not_starting_with_equals_never_points() {
        assert!(!is_point_position("hello(", 6, true, None));
    }

    #[test]
    fn the_first_arrow_of_a_session_points_from_the_anchor() {
        let (session, splice_at, text) =
            PointSession::advance(None, (4, 0), (-1, 0), false, (10, 5), 5);
        assert_eq!(text, "A4"); // one row up from A5 (row 4) is A4 (row 3)
        assert_eq!(splice_at, (5, 5));
        assert_eq!(session.inserted_end(), 7);
    }

    #[test]
    fn repeated_arrows_accumulate_from_the_previous_point_not_the_anchor() {
        let (mut session, _, mut text) =
            PointSession::advance(None, (4, 0), (-1, 0), false, (10, 5), 5);
        assert_eq!(text, "A4");
        for expected in ["A3", "A2", "A1"] {
            let (next, _, next_text) =
                PointSession::advance(Some(session), (4, 0), (-1, 0), false, (10, 5), 5);
            session = next;
            text = next_text;
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn shift_extends_to_a_range_from_the_cell_before_the_first_shift_press() {
        // From A1 (row 0), Shift+Down twice should extend to A1:A3,
        // matching `arrow_pointing_builds_sum_range`'s own scenario.
        let (s1, _, t1) = PointSession::advance(None, (0, 0), (1, 0), true, (10, 5), 5);
        assert_eq!(t1, "A1:A2");
        let (s2, _, t2) = PointSession::advance(Some(s1), (0, 0), (1, 0), true, (10, 5), 5);
        assert_eq!(t2, "A1:A3");
        assert_eq!(s2.range_from, Some((0, 0)));
    }

    #[test]
    fn a_plain_arrow_after_a_shift_extend_collapses_the_range() {
        let (s1, _, _) = PointSession::advance(None, (0, 0), (1, 0), true, (10, 5), 5);
        let (s2, _, text) = PointSession::advance(Some(s1), (0, 0), (1, 0), false, (10, 5), 5);
        assert_eq!(s2.range_from, None);
        assert_eq!(text, "A3");
    }

    #[test]
    fn clamp_move_holds_at_the_sheet_edge_instead_of_going_negative() {
        assert_eq!(clamp_move((0, 0), (-1, -1), (10, 5)), (0, 0));
        assert_eq!(clamp_move((9, 4), (1, 1), (10, 5)), (9, 4));
    }
}

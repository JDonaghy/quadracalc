//! Vim keymap, normal and visual mode over the grid.
//!
//! Two halves, both display-free so they unit-test without a backend:
//!
//! - [`VimState::feed`] turns one key press into at most one
//!   [`VimCommand`], keeping vim's own multi-key state (a count prefix,
//!   a pending `g`/`m`/`'`/`f`/`F`, the `:` command line, and which
//!   [`Visual`] shape — if any — is open) between presses. `None` means
//!   "not a vim key": the caller falls through to the rest of its own
//!   key handling (Shift+arrow selection, Ctrl+S, F2, …).
//! - [`resolve`] turns a [`Motion`] plus its count into the cell the
//!   cursor lands on, against a [`MotionCtx`] snapshot of the sheet (its
//!   bounds, the visible rows and, for the data-aware motions, the used
//!   range's display text as [`Occupancy`]).
//!
//! `CalcApp` owns the one `VimState` and carries each command out
//! (`CalcApp::apply_vim_command`), reading the engine only through its
//! command surface (`sheet.read`, `formulas.tracePrecedents`, the sheet
//! switching commands).
//!
//! Visual mode (`v`/`V`/`Ctrl-v`/`gV`) is just vim's own name for a
//! grid range selection, so it's built on the `CellGrid` selection
//! `CalcApp` already carries (cursor + `selection_anchor`) rather than
//! a parallel copy of it: entering a shape widens that pair to match
//! (`v` leaves it alone, `V` snaps it to every column of the anchor's
//! and cursor's rows, `Ctrl-v`/`gV` to every row of their columns), and
//! every motion while a shape is open re-widens it the same way after
//! moving the cursor. [`VimState`] remembers *which* shape is open, in
//! [`VimState::visual`], plus — only for `V`/`Ctrl-v`/`gV`, where the
//! widening pins one axis of `cursor`/`selection_anchor` to the
//! sheet's own edge — the real, unwidened `(anchor, cursor)` pair in
//! [`VimState::logical`], so `CalcApp` can still resolve the next
//! motion, scroll the view and report the active cell against where
//! the user actually is rather than that edge.
//!
//! The `:` command line ([`parse_cmdline`]) takes a cell address, a
//! row number, an ex command (`:w`, `:q`, `:e`, `:undo`, `:set
//! keymap=…`) or a bare command id, and passes anything else to the
//! command palette as its query (the omnibar). See [`CmdLine`] for the
//! full list.
//!
//! GUI shortcut conventions: vim only ever claims plain keys and
//! `Ctrl`-chords, never `Cmd` or `Alt`, so on macOS every `Cmd` shortcut
//! keeps working unchanged. On GTK and Windows, where `Ctrl` is the GUI
//! modifier, the vim chords take priority while the vim keymap is
//! active and no edit is open: `Ctrl-d` (Excel's Fill Down), `Ctrl-f`
//! (Find), `Ctrl-o` (Open), `Ctrl-r` (Fill Right), `Ctrl-a` (Select
//! All), `Ctrl-x` (Cut), plus `Ctrl-u`/`Ctrl-b`/`Ctrl-i`, which this app
//! doesn't otherwise bind. Each displaced action stays reachable from
//! the menus, the ribbon and the command palette. Every other `Ctrl`
//! chord (`Ctrl-s`, `Ctrl-z`, `Ctrl-c`, …) falls through to the Excel
//! handling unchanged.
//!
//! ## Operators, registers, dot-repeat and macros
//!
//! `dd` means a structural **delete-with-shift**, not a clear: it
//! removes the whole row and every row below it moves up one, the same
//! as `home.deleteRows`'s own Excel/menu behaviour. `x` and `c` are the
//! other way round — they **clear** the cursor cell's content in place,
//! touching no other row or column — because vim's own `x`/`c` never
//! resize or renumber anything either; only a linewise `d`/`y` ever
//! does. `dc` is this app's own, non-standard column-wise twin of `dd`
//! (a grid has a second axis text never did; see `DeleteLines`'s own
//! doc) — there is no `yc`, only `yy`, since nothing in the issue this
//! shipped against asked for a column yank and `p`/`P` work the same
//! regardless of which axis filled the register.
//!
//! Registers (`"ayy`, `"ap`, …) hold a [`RegisterSnapshot`] — lines of
//! `sheet.read`'s own `formulas: true` rows, ready for `range.
//! setValues`. Only the *unnamed* register (`DEFAULT_REGISTER`, what a
//! plain `yy`/`dd`/`p` without a `"` prefix uses) also mirrors onto the
//! engine's own clipboard, so only it gets relative-reference
//! adjustment on paste the way Excel-mode Ctrl+C/Ctrl+V does
//! (`CalcApp::vim_capture_lines`'s own doc) — a named register's paste
//! writes its formulas back unadjusted, a documented limitation rather
//! than an oversight (adjusting them would need this app's own formula
//! parser, which doesn't exist yet).
//!
//! Dot-repeat replays a *resolved* [`LastChange`], not raw keystrokes:
//! every change-making command updates it once it has actually run, and
//! `.` re-runs the same operation, substituting a freshly typed count
//! for its own when one was given. Macros (`q`/`@`) replay raw
//! keystrokes instead, through `CalcApp::handle` itself rather than
//! `VimState::feed` alone, so a recorded `c<text><Enter>` replays
//! through the normal cell-edit keypath exactly as it was typed, not
//! just the `c` that opened it; `CalcApp` is also what appends each
//! keystroke to the recording, since the edit ones never reach
//! [`VimState::feed`] at all.
//!
//! `Ctrl-v` never reaches this module on TUI, GTK or Windows: quadraui's
//! runtime turns it into `UiEvent::ClipboardPaste` before
//! `CalcApp::handle` runs (see `feed_ctrl`'s `Ctrl-v` arm). `gV` is the
//! route to [`Visual::Block`] there.
//!
//! In visual mode `y`/`d`/`x`/`c` fill the same registers `yy`/`dd`
//! do (`"a` names one): `V` captures whole rows and `d` deletes them
//! structurally like `dd`; `Ctrl-v`/`gV` captures whole columns and
//! `d` deletes them like `dc`; `v` captures a block of cells and `d`
//! clears them in place, the way `x` does.

use std::collections::HashMap;

use quadraui::{Key, Modifiers, NamedKey};
use serde_json::Value;

use crate::address::Address;
use crate::keymap::Keymap;

/// Largest count a count prefix accumulates to; extra digits are
/// ignored rather than overflowing.
const MAX_COUNT: usize = 99_999;

/// How many entries the jumplist keeps, oldest dropped first (vim's own
/// limit).
const MAX_JUMPS: usize = 100;

/// One cursor motion. Counts travel separately (see
/// [`VimCommand::Motion`]) since several motions read "no count" and
/// "a count of 1" differently (`G` vs `1G`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Motion {
    /// `h`, Left.
    Left,
    /// `l`, Right.
    Right,
    /// `k`, Up.
    Up,
    /// `j`, Down.
    Down,
    /// `gg`: the first row, or row `count`.
    FirstRow,
    /// `G`: the last used row, or row `count`.
    LastRow,
    /// `Ctrl-d`.
    HalfPageDown,
    /// `Ctrl-u`.
    HalfPageUp,
    /// `Ctrl-f`.
    PageDown,
    /// `Ctrl-b`.
    PageUp,
    /// `H`: the top visible row (`count` rows below it).
    ScreenTop,
    /// `M`: the middle visible row.
    ScreenMiddle,
    /// `L`: the bottom visible row (`count` rows above it).
    ScreenBottom,
    /// `0`: column A.
    FirstCol,
    /// `^`: the row's first non-empty cell.
    FirstNonEmpty,
    /// `$`: the row's last non-empty cell.
    LastUsedCol,
    /// `w`: the next non-empty cell, reading left to right, top to
    /// bottom.
    NextFilled,
    /// `b`: the previous non-empty cell.
    PrevFilled,
    /// `}`: the next blank row after a block of data.
    ParagraphDown,
    /// `{`: the previous blank row before a block of data.
    ParagraphUp,
    /// `Ctrl-Up`: the data-block edge above (Excel's Ctrl+arrow rule).
    EdgeUp,
    /// `Ctrl-Down`.
    EdgeDown,
    /// `Ctrl-Left`.
    EdgeLeft,
    /// `Ctrl-Right`.
    EdgeRight,
    /// `f`/`F` + char, and `;`/`,`: the next cell in this row, in the
    /// given direction, whose text starts with `ch` (case-insensitive).
    FindInRow { ch: char, forward: bool },
}

impl Motion {
    /// Whether this motion goes on the jumplist (vim's own set: `G`,
    /// `gg`, `H`/`M`/`L`, `{`/`}`; marks, `gd` and `:` gotos are recorded
    /// by their own commands).
    pub(crate) fn is_jump(self) -> bool {
        matches!(
            self,
            Motion::FirstRow
                | Motion::LastRow
                | Motion::ScreenTop
                | Motion::ScreenMiddle
                | Motion::ScreenBottom
                | Motion::ParagraphDown
                | Motion::ParagraphUp
        )
    }

    /// Whether resolving this motion reads cell contents (an
    /// [`Occupancy`] snapshot), so the caller only pays for a
    /// `sheet.read` when it's actually needed.
    pub(crate) fn needs_data(self) -> bool {
        matches!(
            self,
            Motion::LastRow
                | Motion::FirstNonEmpty
                | Motion::LastUsedCol
                | Motion::NextFilled
                | Motion::PrevFilled
                | Motion::ParagraphDown
                | Motion::ParagraphUp
                | Motion::EdgeUp
                | Motion::EdgeDown
                | Motion::EdgeLeft
                | Motion::EdgeRight
                | Motion::FindInRow { .. }
        )
    }
}

/// Which shape a visual selection takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Visual {
    /// `v`: an ordinary cell-by-cell range, same shape as Shift+arrow.
    Char,
    /// `V`: every column of the selected rows.
    Line,
    /// `Ctrl-v`/`gV`: every row of the selected columns.
    Block,
}

/// `y`/`d`/`x`/`c`/`~`/`>` run over a visual selection, then close it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum VisualOp {
    /// `y`: copy to the clipboard.
    Yank,
    /// `d`/`x`: clear the selection's contents.
    Delete,
    /// `c`: clear the selection's contents, then open an edit on its
    /// top-left cell (vim's own "delete and start typing").
    Change,
    /// `~`: swap upper/lower case in every selected cell's text,
    /// leaving formula and non-text cells untouched.
    ToggleCase,
    /// `>`: Excel's Fill Right, from the selection's left column.
    FillRight,
}

/// What one key press asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum VimCommand {
    /// Move the cursor.
    Motion {
        motion: Motion,
        count: Option<usize>,
    },
    /// `m` + letter.
    SetMark(char),
    /// `'` or `` ` `` + letter.
    GoToMark(char),
    /// `Ctrl-o`, `count` steps back through the jumplist.
    JumpOlder(usize),
    /// `Ctrl-i` (Tab), `count` steps forward.
    JumpNewer(usize),
    /// `gt`: the next sheet, or sheet number `count` (1-based).
    NextSheet(Option<usize>),
    /// `gT`: `count` sheets back.
    PreviousSheet(usize),
    /// `gd`: the first cell the cursor cell's formula refers to.
    GoToPrecedent,
    /// `:` + text + Enter.
    Execute(String),
    /// `x`: clear `count` cells rightward from the cursor — the same
    /// "delete `count` characters under and after the cursor" vim's own
    /// `x` does, just over cells instead of characters.
    ClearCells {
        count: Option<usize>,
    },
    /// `dd`/`dc`: delete `count` lines along `axis`, shifting whatever
    /// comes after them back to close the gap — this app's own
    /// decision for what `dd` means (see the module doc): a structural
    /// removal, not a clear. `dc` is this dialect's column-wise twin,
    /// not a standard vim binding.
    DeleteLines {
        axis: Axis,
        count: Option<usize>,
        register: Option<char>,
    },
    /// `yy`: yank `count` rows into a register, left untouched.
    YankRows {
        count: Option<usize>,
        register: Option<char>,
    },
    /// `p`: put the last yank/delete after the cursor — below it for a
    /// row register, right of it for a column one.
    PasteAfter {
        register: Option<char>,
    },
    /// `P`: put it before the cursor instead.
    PasteBefore {
        register: Option<char>,
    },
    /// `c`: clear the cursor cell and open it for editing. This grid has
    /// no word/line granularity below "one cell" for `c` to target, so
    /// unlike text vim's `cw`/`cc`/… there is only this one form.
    ChangeCell,
    /// `i`/`I`/`a`/`A`: open the cursor cell for editing with its
    /// content kept. `i`/`I` put the caret at the start of the text
    /// (vim's insert before the first character), `a`/`A` at its end
    /// (append). A cell has no "current character" to insert before or
    /// after, so the lower and upper-case forms are the same here.
    EditCell {
        at_end: bool,
    },
    /// `o`: insert one blank row below the cursor row.
    InsertRowBelow,
    /// `O`: insert one blank row above the cursor row.
    InsertRowAbove,
    /// `u`.
    Undo,
    /// `Ctrl-r`.
    Redo,
    /// `Ctrl-a`: add `count` (default 1) to the cursor cell's numeric
    /// value.
    Increment {
        count: Option<usize>,
    },
    /// `Ctrl-x`: subtract it instead.
    Decrement {
        count: Option<usize>,
    },
    /// `.`: repeat the last change, substituting `count` for its own
    /// when one was typed before the `.`.
    RepeatChange {
        count: Option<usize>,
    },
    /// `q` + a register letter starts recording into it; a bare `q`
    /// while already recording stops.
    StartMacro(char),
    StopMacro,
    /// `@` + a register letter plays it back `count` times (default 1);
    /// `@@` repeats whichever register last played.
    PlayMacro {
        register: char,
        count: Option<usize>,
    },
    /// `v`/`V`/`Ctrl-v`/`gV`: [`VimState::visual`]'s new value after
    /// that key — `Some(kind)` to open a selection of `kind` or switch
    /// the open one to it, `None` when the same key pressed again while
    /// it's already that shape just closed it. `VimState` has already
    /// applied this to its own `visual` field by the time this reaches
    /// `CalcApp`; the command only tells it to catch the grid's own
    /// selection up to match.
    ToggleVisual(Option<Visual>),
    /// `o` inside a visual selection: swap which corner the cursor sits
    /// on with the anchor.
    SwapVisualCorners,
    /// `y`/`d`/`x`/`c`/`~`/`>` inside a visual selection of shape
    /// `kind`, with the register a `"` prefix named, if any.
    VisualOperator {
        op: VisualOp,
        kind: Visual,
        register: Option<char>,
    },
    /// Escape while a visual selection is open, or the `:` command line
    /// it opened emptied out without ever hitting Enter: close it
    /// without running an operator.
    ExitVisual,
    /// `/pattern<CR>`/`?pattern<CR>`: jump to the next (`/`) or previous
    /// (`?`) match of `pattern`, wrapping around the sheet — vim's own
    /// `'wrapscan'` default. An empty typed line reuses `VimState::
    /// last_search`'s own pattern instead of this one (`VimState::
    /// feed_search_line`'s own doc) — by the time this command exists,
    /// `pattern` is already whichever of the two that resolved to.
    Search {
        pattern: String,
        forward: bool,
    },
    /// `n`/`N`: repeat `VimState::last_search`, `count` times (default
    /// 1) — `n` in the direction that search itself ran, `N` reversed.
    SearchNext {
        reverse: bool,
        count: Option<usize>,
    },
    /// `*`/`#`/`g*`/`g#`: search for the cursor cell's own displayed
    /// text — vim's own "search the word under the cursor" family,
    /// here standing in for "word" with "this cell's whole value".
    /// Word-bounded (`*`/`#`) or not (`g*`/`g#`); forward (`*`/`g*`) or
    /// backward (`#`/`g#`).
    SearchWord {
        whole_word: bool,
        forward: bool,
    },
    /// The key was vim's, but only changed pending state (a count digit,
    /// a `g` prefix, command-line typing) or was deliberately swallowed
    /// (an unmapped letter must not start a cell edit in normal mode).
    Pending,
}

/// Which direction a line-wise operator or register payload runs: `dd`
/// and `V` are [`Axis::Rows`], `dc` (this app's own column-delete
/// convention, see the module doc) and `Ctrl-v`/`gV` are
/// [`Axis::Cols`]. A `v` selection is [`Axis::Cells`]: a block of cells
/// with no whole line behind it, cleared in place rather than deleted
/// and pasted over existing cells rather than inserted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Axis {
    Rows,
    Cols,
    Cells,
}

/// What a register holds after a yank/delete: which lines it came from
/// and `sheet.read`'s own `formulas: true` rows for them, ready to hand
/// straight to `range.setValues` on paste.
///
/// Only the *unnamed* register (`vim::DEFAULT_REGISTER`) also gets
/// mirrored onto the engine's own clipboard (`CalcApp::vim_capture_lines`), so
/// only it gets relative-reference adjustment on paste the way Excel-
/// mode copy/paste does — a named register's paste writes this
/// snapshot's formulas back verbatim, unadjusted. Documented scope, not
/// an oversight: adjusting a named register's formulas would need our
/// own formula parser, which this app doesn't have.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RegisterSnapshot {
    pub axis: Axis,
    pub rows: Vec<Vec<Value>>,
    /// How many blank lines a `p`/`P` needs to insert along `axis`
    /// before filling them — the *requested* capture's own structural
    /// extent (`bottom - top + 1` rows, say), not `rows.len()`. The two
    /// differ whenever `sheet.read` clipped a whole-row/whole-column
    /// read down to the sheet's used range (gridcraft's own
    /// `cmd/inspect.rs`): a `3dd` on rows the used range only partly
    /// covers still deletes — and so must still restore — 3 rows, even
    /// though `rows` itself only has the one line of real data.
    pub line_count: usize,
    /// 0-based (row, col) offset from the inserted block's own top-left
    /// to where `rows`' own top-left actually belongs. Non-zero exactly
    /// when `sheet.read`'s clip to the used range moved the capture's
    /// start away from the request's own (row 1 or column A, for the
    /// axis `rows` runs along; the request's own top/left otherwise) —
    /// e.g. data starting at column B makes a row capture's `offset`
    /// `(0, 1)`, so a verbatim paste writes into column B, not A.
    pub offset: (usize, usize),
}

/// The unnamed register `"ayy`'s `a` overrides — vim's own name for it.
pub(crate) const DEFAULT_REGISTER: char = '"';

/// A repeatable change, replayed by `.`. Yanks don't count (vim's own
/// rule: `.` only ever repeats a change, never a yank).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum LastChange {
    ClearCells {
        count: usize,
    },
    DeleteLines {
        axis: Axis,
        count: usize,
        register: char,
    },
    PasteAfter {
        register: char,
    },
    PasteBefore {
        register: char,
    },
    /// `c`'s typed replacement text, captured once the edit it opened
    /// commits.
    ChangeCell {
        text: String,
    },
    InsertRowBelow,
    InsertRowAbove,
    /// `Ctrl-a`/`Ctrl-x`: `negative` is `Ctrl-x`'s own sign, kept
    /// separate from `count` so `3.` after a `Ctrl-x` still subtracts.
    Bump {
        negative: bool,
        count: usize,
    },
}

/// The first half of a two-key command, waiting for its second key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Prefix {
    #[default]
    None,
    G,
    Mark,
    GoMark,
    Find {
        forward: bool,
    },
    /// After `"`, waiting for the register letter.
    Register,
    /// After `d`, waiting for `d` (row) or `c` (column, see the module
    /// doc).
    Delete,
    /// After `y`, waiting for `y`.
    Yank,
    /// After `q` while nothing is recording yet, waiting for the
    /// register letter to start into.
    MacroRecord,
    /// After `@`, waiting for a register letter or another `@`.
    MacroPlay,
}

/// A sheet and a cell on it — what marks and the jumplist store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Location {
    pub sheet: String,
    pub cell: (usize, usize),
}

/// Vim's jumplist: where the cursor was before each jump.
#[derive(Debug, Clone, Default)]
pub(crate) struct JumpList {
    entries: Vec<Location>,
    /// Index of the entry `Ctrl-o`/`Ctrl-i` last landed on, or
    /// `entries.len()` while not walking the list.
    pos: usize,
}

impl JumpList {
    /// Record `from` as the place a jump is leaving. An older copy of
    /// the same location is dropped first, as in vim.
    pub(crate) fn record(&mut self, from: Location) {
        self.entries.retain(|e| e != &from);
        self.entries.push(from);
        if self.entries.len() > MAX_JUMPS {
            self.entries.remove(0);
        }
        self.pos = self.entries.len();
    }

    /// `Ctrl-o`: step `n` entries back. `current` is remembered first
    /// when starting a walk from the end, so `Ctrl-i` can come back to
    /// it.
    pub(crate) fn older(&mut self, current: Location, n: usize) -> Option<Location> {
        if self.pos >= self.entries.len() {
            if self.entries.last() != Some(&current) {
                self.entries.push(current);
            }
            self.pos = self.entries.len().checked_sub(1)?;
        }
        let target = self.pos.checked_sub(n.max(1))?;
        self.pos = target;
        self.entries.get(target).cloned()
    }

    /// `Ctrl-i`: step `n` entries forward, back towards where `older`
    /// started.
    pub(crate) fn newer(&mut self, n: usize) -> Option<Location> {
        let target = self.pos.checked_add(n.max(1))?;
        let loc = self.entries.get(target)?.clone();
        self.pos = target;
        Some(loc)
    }
}

/// Everything vim mode remembers between key presses.
#[derive(Debug, Clone, Default)]
pub(crate) struct VimState {
    count: Option<usize>,
    prefix: Prefix,
    /// The last `f`/`F` search, for `;` and `,`.
    last_find: Option<(char, bool)>,
    /// The `:` command line's text while it's open.
    cmdline: Option<String>,
    /// `/`/`?`'s own line while it's open — typed the same way
    /// `cmdline` is, just with no `:` prefix and `Enter` resolving to
    /// [`VimCommand::Search`] instead of [`VimCommand::Execute`]. The
    /// `bool` is `/`'s own direction (`true` forward, `false` for `?`).
    search_line: Option<(bool, String)>,
    /// The last search run by `/`/`?`/`*`/`#`/`g*`/`g#`/`n`/`N`:
    /// whichever pattern it ran, and the direction *that* search ran
    /// in. `n` repeats it in this same direction, `N` reverses it, and
    /// an empty `/<CR>`/`?<CR>` reuses the pattern (vim's own rules).
    pub(crate) last_search: Option<(String, bool)>,
    marks: HashMap<char, Location>,
    pub(crate) jumps: JumpList,
    /// `"` + letter, waiting to be consumed by the `d`/`y`/`p`/`P` it
    /// names a register for. Dropped by [`Self::reset`] when the next
    /// key isn't one of those.
    pending_register: Option<char>,
    registers: HashMap<char, RegisterSnapshot>,
    /// `Some(reg)` while `q reg … q` is recording.
    recording: Option<char>,
    recording_buffer: Vec<(Key, Modifiers)>,
    macros: HashMap<char, Vec<(Key, Modifiers)>>,
    /// Whichever register `@`/`@@` last played, so a bare `@@` has
    /// something to repeat.
    last_macro: Option<char>,
    /// What `.` replays.
    pub(crate) last_change: Option<LastChange>,
    /// The open visual selection's shape, if any — see this module's
    /// own top doc for why that's all this tracks; the selection itself
    /// stays `CalcApp`'s `CellGrid` cursor/`selection_anchor`.
    pub(crate) visual: Option<Visual>,
    /// The real, unwidened `(anchor, cursor)` pair while `visual` is
    /// [`Visual::Line`] or [`Visual::Block`] — see this module's own top
    /// doc. `CellGrid` has only one `cursor` field, and widening pins
    /// one of its axes to the sheet's edge (row 9,999, column AX, …) to
    /// paint the whole-row/whole-column highlight, so that field alone
    /// can no longer answer "where is the user" for resolving the next
    /// motion, scrolling the view, or the active-cell address. `None`
    /// whenever `visual` is `None` or [`Visual::Char`] (which never
    /// widens anything), where `CellGrid`'s own cursor already is the
    /// real position.
    pub(crate) logical: Option<((usize, usize), (usize, usize))>,
}

impl VimState {
    /// What the status bar shows of the half-typed command: the
    /// command line (`:B7`), the `/`/`?` search line, a `recording`
    /// note, and/or a register/count/pending-prefix combination (`5`,
    /// `g`, `3m`, `"ad`). Empty when nothing is pending.
    pub(crate) fn pending_display(&self) -> String {
        if let Some(line) = &self.cmdline {
            return format!(":{line}");
        }
        if let Some((forward, line)) = &self.search_line {
            let prefix = if *forward { '/' } else { '?' };
            return format!("{prefix}{line}");
        }
        let mut out = String::new();
        if self.recording.is_some() {
            out.push_str("recording ");
        }
        if let Some(reg) = self.pending_register {
            out.push('"');
            out.push(reg);
        }
        out.push_str(&self.count.map(|n| n.to_string()).unwrap_or_default());
        match self.prefix {
            Prefix::None => {}
            Prefix::G => out.push('g'),
            Prefix::Mark => out.push('m'),
            Prefix::GoMark => out.push('\''),
            Prefix::Find { forward: true } => out.push('f'),
            Prefix::Find { forward: false } => out.push('F'),
            Prefix::Register => out.push('"'),
            Prefix::Delete => out.push('d'),
            Prefix::Yank => out.push('y'),
            Prefix::MacroRecord => out.push('q'),
            Prefix::MacroPlay => out.push('@'),
        }
        out
    }

    /// Store mark `name` at `at`.
    pub(crate) fn set_mark(&mut self, name: char, at: Location) {
        self.marks.insert(name, at);
    }

    /// Mark `name`, if set.
    pub(crate) fn mark(&self, name: char) -> Option<&Location> {
        self.marks.get(&name)
    }

    /// Store `snapshot` under register `name`, overwriting whatever was
    /// there — `name` is [`DEFAULT_REGISTER`] for a plain (unregistered)
    /// yank/delete.
    pub(crate) fn set_register(&mut self, name: char, snapshot: RegisterSnapshot) {
        self.registers.insert(name, snapshot);
    }

    /// Register `name`'s content, if any.
    pub(crate) fn register(&self, name: char) -> Option<&RegisterSnapshot> {
        self.registers.get(&name)
    }

    /// Whether `q … q` is currently recording.
    pub(crate) fn is_recording(&self) -> bool {
        self.recording.is_some()
    }

    /// Whether the `:` command line or the `/`/`?` search line is open
    /// and reading keys. While either is true, [`Self::feed`] routes
    /// every key straight to [`Self::feed_cmdline`]/[`Self::
    /// feed_search_line`] before any of the normal/visual dispatch
    /// below it runs — so a caller resolving `MapMode` (`CalcApp::
    /// active_map_mode`) needs this to report [`crate::user_keymaps::
    /// MapMode::Command`] instead of Normal/Visual, the same mode vim
    /// itself reserves for both lines. Otherwise a normal-mode mapping
    /// can swallow a key the user is trying to type into one of them
    /// (issue #140's review) — including, worst case, every key of the
    /// very `:unmap` meant to remove that mapping, or every letter of a
    /// search pattern that happens to collide with a mapped key.
    pub(crate) fn cmdline_open(&self) -> bool {
        self.cmdline.is_some() || self.search_line.is_some()
    }

    /// Whether vim is mid-sequence waiting for more keys before it can
    /// dispatch anything: a count prefix, `"`/register, `m`/mark,
    /// `'`/go-to-mark, `f`/`F`/find, or an operator (`d`/`y`) waiting on
    /// its motion. Vim itself never applies a normal-mode mapping to
    /// the argument of one of these (the register letter, mark letter,
    /// find target, or operator's motion) — it has a distinct `omap`
    /// for operator-pending instead. `CalcApp::active_map_mode` treats
    /// any of these as "not Normal" so `:map n a …` doesn't also break
    /// `ma`, `"ap`, `fx`, `dw`, and so on.
    pub(crate) fn has_pending_prefix(&self) -> bool {
        self.count.is_some() || self.prefix != Prefix::None
    }

    /// Append one keystroke to the in-progress recording. A no-op when
    /// nothing is recording, so callers can call this unconditionally on
    /// every keystroke `CalcApp::handle` sees — including the ones a
    /// cell edit swallows before they ever reach [`Self::feed`].
    pub(crate) fn record_key(&mut self, key: Key, modifiers: Modifiers) {
        if self.recording.is_some() {
            self.recording_buffer.push((key, modifiers));
        }
    }

    /// Register `reg`'s recorded macro, if any.
    pub(crate) fn macro_keys(&self, reg: char) -> Option<Vec<(Key, Modifiers)>> {
        self.macros.get(&reg).cloned()
    }

    fn reset(&mut self) {
        self.count = None;
        self.prefix = Prefix::None;
        self.pending_register = None;
    }

    /// Consumes the pending count, resetting the prefix and dropping
    /// any register `"` armed for a *different* command — a motion or
    /// any other non-register-consuming command drops a stray register
    /// prefix exactly as vim does. A command that does take a register
    /// must call [`Self::take_register`] first.
    fn take_count(&mut self) -> Option<usize> {
        let count = self.count.take();
        self.prefix = Prefix::None;
        self.pending_register = None;
        count
    }

    /// Consume whichever register `"` armed for this command. Must run
    /// before [`Self::take_count`], which drops it otherwise.
    fn take_register(&mut self) -> Option<char> {
        self.pending_register.take()
    }

    fn motion(&mut self, motion: Motion) -> Option<VimCommand> {
        let count = self.take_count();
        Some(VimCommand::Motion { motion, count })
    }

    /// `v`/`V`/`Ctrl-v`/`gV`: flips [`Self::visual`] to `kind` — closing
    /// it instead when `kind` is already the open shape, same as vim's
    /// own "press the same visual key twice" rule.
    fn toggle_visual(&mut self, kind: Visual) -> VimCommand {
        self.visual = if self.visual == Some(kind) {
            None
        } else {
            Some(kind)
        };
        VimCommand::ToggleVisual(self.visual)
    }

    /// Feed one key press. `None` means vim doesn't own this key and
    /// the caller should handle it as it would without vim — any half-
    /// typed command is dropped in that case.
    pub(crate) fn feed(&mut self, key: &Key, modifiers: &Modifiers) -> Option<VimCommand> {
        if self.cmdline.is_some() {
            return Some(self.feed_cmdline(key, modifiers));
        }
        if self.search_line.is_some() {
            return Some(self.feed_search_line(key, modifiers));
        }
        // Never claim a Cmd or Alt chord: those belong to the platform
        // (macOS shortcuts, menu mnemonics).
        if modifiers.cmd || modifiers.alt {
            self.reset();
            return None;
        }
        if modifiers.ctrl {
            return self.feed_ctrl(key, modifiers);
        }
        match key {
            Key::Char(c) => Some(self.feed_char(*c)),
            Key::Named(named) => self.feed_named(*named, modifiers),
            _ => {
                self.reset();
                None
            }
        }
    }

    fn feed_cmdline(&mut self, key: &Key, modifiers: &Modifiers) -> VimCommand {
        let line = self.cmdline.as_mut().expect("checked by feed");
        match key {
            Key::Char(c) if !modifiers.ctrl && !modifiers.cmd => line.push(*c),
            Key::Named(NamedKey::Backspace) => {
                if line.pop().is_none() {
                    self.cmdline = None;
                    if self.visual.take().is_some() {
                        return VimCommand::ExitVisual;
                    }
                }
            }
            Key::Named(NamedKey::Escape) => {
                self.cmdline = None;
                if self.visual.take().is_some() {
                    return VimCommand::ExitVisual;
                }
            }
            Key::Named(NamedKey::Enter) => {
                let line = self.cmdline.take().unwrap_or_default();
                return VimCommand::Execute(line);
            }
            _ => {}
        }
        VimCommand::Pending
    }

    /// `/`/`?`'s own typing. Unlike [`Self::feed_cmdline`]'s Escape,
    /// this never touches an open visual selection — `/`/`?` have no
    /// `:`-style `'<,'>` pre-fill to undo, so cancelling a search just
    /// closes the line and leaves the grid exactly as it was.
    fn feed_search_line(&mut self, key: &Key, modifiers: &Modifiers) -> VimCommand {
        match key {
            Key::Char(c) if !modifiers.ctrl && !modifiers.cmd => {
                self.search_line
                    .as_mut()
                    .expect("checked by feed")
                    .1
                    .push(*c);
            }
            Key::Named(NamedKey::Backspace) => {
                let emptied = self
                    .search_line
                    .as_mut()
                    .expect("checked by feed")
                    .1
                    .pop()
                    .is_none();
                if emptied {
                    self.search_line = None;
                }
            }
            Key::Named(NamedKey::Escape) => {
                self.search_line = None;
            }
            Key::Named(NamedKey::Enter) => {
                let (forward, typed) = self.search_line.take().expect("checked by feed");
                let pattern = if typed.is_empty() {
                    self.last_search
                        .as_ref()
                        .map(|(pattern, _)| pattern.clone())
                } else {
                    Some(typed)
                };
                return match pattern {
                    Some(pattern) => {
                        self.last_search = Some((pattern.clone(), forward));
                        VimCommand::Search { pattern, forward }
                    }
                    None => VimCommand::Pending,
                };
            }
            _ => {}
        }
        VimCommand::Pending
    }

    fn feed_ctrl(&mut self, key: &Key, modifiers: &Modifiers) -> Option<VimCommand> {
        if modifiers.shift {
            self.reset();
            return None;
        }
        let motion = match key {
            Key::Char('d' | 'D') => Motion::HalfPageDown,
            Key::Char('u' | 'U') => Motion::HalfPageUp,
            Key::Char('f' | 'F') => Motion::PageDown,
            Key::Char('b' | 'B') => Motion::PageUp,
            Key::Char('o' | 'O') => {
                let n = self.take_count().unwrap_or(1);
                return Some(VimCommand::JumpOlder(n));
            }
            Key::Char('i' | 'I') => {
                let n = self.take_count().unwrap_or(1);
                return Some(VimCommand::JumpNewer(n));
            }
            Key::Char('r' | 'R') => {
                self.reset();
                return Some(VimCommand::Redo);
            }
            Key::Char('a' | 'A') => {
                let n = self.take_count();
                return Some(VimCommand::Increment { count: n });
            }
            Key::Char('x' | 'X') => {
                let n = self.take_count();
                return Some(VimCommand::Decrement { count: n });
            }
            // quadraui's runtime turns Ctrl-V into `UiEvent::ClipboardPaste`
            // before `CalcApp::handle` runs on every backend whose paste
            // modifier is `Ctrl` (TUI, GTK, Windows), so this arm only
            // fires on macOS and in direct `feed` calls; `gV` is the
            // route to `Visual::Block` everywhere else.
            Key::Char('v' | 'V') => {
                self.reset();
                return Some(self.toggle_visual(Visual::Block));
            }
            Key::Named(NamedKey::Up) => Motion::EdgeUp,
            Key::Named(NamedKey::Down) => Motion::EdgeDown,
            Key::Named(NamedKey::Left) => Motion::EdgeLeft,
            Key::Named(NamedKey::Right) => Motion::EdgeRight,
            _ => {
                self.reset();
                return None;
            }
        };
        self.motion(motion)
    }

    fn feed_named(&mut self, named: NamedKey, modifiers: &Modifiers) -> Option<VimCommand> {
        // Shift+arrow keeps extending the selection through the grid.
        if modifiers.shift {
            self.reset();
            return None;
        }
        let motion = match named {
            NamedKey::Left => Motion::Left,
            NamedKey::Right => Motion::Right,
            NamedKey::Up => Motion::Up,
            NamedKey::Down => Motion::Down,
            // Tab is what a terminal sends for Ctrl-i.
            NamedKey::Tab => {
                let n = self.take_count().unwrap_or(1);
                return Some(VimCommand::JumpNewer(n));
            }
            NamedKey::Escape if self.visual.is_some() => {
                self.visual = None;
                self.reset();
                return Some(VimCommand::ExitVisual);
            }
            NamedKey::Escape if self.count.is_some() || self.prefix != Prefix::None => {
                self.reset();
                return Some(VimCommand::Pending);
            }
            _ => {
                self.reset();
                return None;
            }
        };
        self.motion(motion)
    }

    fn feed_char(&mut self, c: char) -> VimCommand {
        match self.prefix {
            Prefix::None => {}
            Prefix::G => {
                let count = self.take_count();
                return match c {
                    'g' => VimCommand::Motion {
                        motion: Motion::FirstRow,
                        count,
                    },
                    't' => VimCommand::NextSheet(count),
                    'T' => VimCommand::PreviousSheet(count.unwrap_or(1)),
                    'd' => VimCommand::GoToPrecedent,
                    'V' => self.toggle_visual(Visual::Block),
                    '*' => VimCommand::SearchWord {
                        whole_word: false,
                        forward: true,
                    },
                    '#' => VimCommand::SearchWord {
                        whole_word: false,
                        forward: false,
                    },
                    _ => VimCommand::Pending,
                };
            }
            Prefix::Mark => {
                self.reset();
                return if c.is_ascii_alphabetic() {
                    VimCommand::SetMark(c)
                } else {
                    VimCommand::Pending
                };
            }
            Prefix::GoMark => {
                self.reset();
                return if c.is_ascii_alphabetic() {
                    VimCommand::GoToMark(c)
                } else {
                    VimCommand::Pending
                };
            }
            Prefix::Find { forward } => {
                self.last_find = Some((c, forward));
                let count = self.take_count();
                return VimCommand::Motion {
                    motion: Motion::FindInRow { ch: c, forward },
                    count,
                };
            }
            Prefix::Register => {
                self.prefix = Prefix::None;
                if c.is_ascii_alphabetic() {
                    self.pending_register = Some(c.to_ascii_lowercase());
                }
                return VimCommand::Pending;
            }
            Prefix::Delete => {
                self.prefix = Prefix::None;
                let register = self.take_register();
                let count = self.take_count();
                return match c {
                    'd' => VimCommand::DeleteLines {
                        axis: Axis::Rows,
                        count,
                        register,
                    },
                    'c' => VimCommand::DeleteLines {
                        axis: Axis::Cols,
                        count,
                        register,
                    },
                    _ => VimCommand::Pending,
                };
            }
            Prefix::Yank => {
                self.prefix = Prefix::None;
                let register = self.take_register();
                let count = self.take_count();
                return if c == 'y' {
                    VimCommand::YankRows { count, register }
                } else {
                    VimCommand::Pending
                };
            }
            Prefix::MacroRecord => {
                self.prefix = Prefix::None;
                self.take_count();
                self.take_register();
                return if c.is_ascii_alphabetic() {
                    let reg = c.to_ascii_lowercase();
                    self.recording = Some(reg);
                    self.recording_buffer.clear();
                    self.last_macro = Some(reg);
                    VimCommand::StartMacro(reg)
                } else {
                    VimCommand::Pending
                };
            }
            Prefix::MacroPlay => {
                self.prefix = Prefix::None;
                let count = self.take_count();
                let reg = if c == '@' {
                    self.last_macro
                } else if c.is_ascii_alphabetic() {
                    Some(c.to_ascii_lowercase())
                } else {
                    None
                };
                return match reg {
                    Some(reg) => {
                        self.last_macro = Some(reg);
                        VimCommand::PlayMacro {
                            register: reg,
                            count,
                        }
                    }
                    None => VimCommand::Pending,
                };
            }
        }
        if let Some(digit) = c.to_digit(10)
            && (digit != 0 || self.count.is_some())
        {
            let n = self
                .count
                .unwrap_or(0)
                .saturating_mul(10)
                .saturating_add(digit as usize);
            self.count = Some(n.min(MAX_COUNT));
            return VimCommand::Pending;
        }
        // `v`/`V` always toggle a visual shape, whether or not one is
        // already open (switching shape in place, or closing it when
        // the same key repeats) — `Ctrl-v`/`gV` do the same for
        // `Visual::Block`, in `feed_ctrl`/above.
        if c == 'v' {
            self.reset();
            return self.toggle_visual(Visual::Char);
        }
        if c == 'V' {
            self.reset();
            return self.toggle_visual(Visual::Line);
        }
        // With a visual selection open, these keys act on it instead of
        // their normal-mode meanings (`dd`, `x`, `yy`, `o`, …). A `"a`
        // typed first names the register `y`/`d`/`x`/`c` fill.
        if let Some(kind) = self.visual {
            if c == 'o' || c == 'O' {
                self.reset();
                return VimCommand::SwapVisualCorners;
            }
            let op = match c {
                'y' => Some(VisualOp::Yank),
                'd' | 'x' => Some(VisualOp::Delete),
                'c' => Some(VisualOp::Change),
                '~' => Some(VisualOp::ToggleCase),
                '>' => Some(VisualOp::FillRight),
                _ => None,
            };
            if let Some(op) = op {
                let register = self.take_register();
                self.visual = None;
                self.reset();
                return VimCommand::VisualOperator { op, kind, register };
            }
            // Normal-mode edits at the cursor cell (`p`, `u`, `.`) have no
            // visual meaning here; swallow them rather than run them
            // under an open selection.
            if matches!(c, 'p' | 'P' | 'u' | 'U' | '.') {
                self.reset();
                return VimCommand::Pending;
            }
        }
        let motion = match c {
            'h' => Motion::Left,
            'l' => Motion::Right,
            'k' => Motion::Up,
            'j' => Motion::Down,
            'G' => Motion::LastRow,
            'H' => Motion::ScreenTop,
            'M' => Motion::ScreenMiddle,
            'L' => Motion::ScreenBottom,
            '0' => Motion::FirstCol,
            '^' => Motion::FirstNonEmpty,
            '$' => Motion::LastUsedCol,
            'w' => Motion::NextFilled,
            'b' => Motion::PrevFilled,
            '}' => Motion::ParagraphDown,
            '{' => Motion::ParagraphUp,
            ';' | ',' => {
                let Some((ch, forward)) = self.last_find else {
                    self.reset();
                    return VimCommand::Pending;
                };
                let forward = if c == ';' { forward } else { !forward };
                Motion::FindInRow { ch, forward }
            }
            'g' => {
                self.prefix = Prefix::G;
                return VimCommand::Pending;
            }
            'm' => {
                self.prefix = Prefix::Mark;
                return VimCommand::Pending;
            }
            '\'' | '`' => {
                self.prefix = Prefix::GoMark;
                return VimCommand::Pending;
            }
            'f' | 'F' => {
                self.prefix = Prefix::Find { forward: c == 'f' };
                return VimCommand::Pending;
            }
            ':' => {
                // Vim's own convention: `:` from a visual selection
                // pre-fills the range it covers, so the command line
                // reads `:'<,'>` the moment it opens.
                let line = if self.visual.is_some() { "'<,'>" } else { "" };
                self.reset();
                self.cmdline = Some(line.to_string());
                return VimCommand::Pending;
            }
            'x' => {
                let count = self.take_count();
                return VimCommand::ClearCells { count };
            }
            '"' => {
                self.prefix = Prefix::Register;
                return VimCommand::Pending;
            }
            'd' => {
                self.prefix = Prefix::Delete;
                return VimCommand::Pending;
            }
            'y' => {
                self.prefix = Prefix::Yank;
                return VimCommand::Pending;
            }
            'p' => {
                let register = self.take_register();
                self.reset();
                return VimCommand::PasteAfter { register };
            }
            'P' => {
                let register = self.take_register();
                self.reset();
                return VimCommand::PasteBefore { register };
            }
            'c' => {
                self.reset();
                return VimCommand::ChangeCell;
            }
            // Not in a visual selection: there vim's `i`/`a` start text
            // objects, which a grid has no equivalent of, so they fall
            // through to the swallow arm below.
            'i' | 'I' | 'a' | 'A' if self.visual.is_none() => {
                self.reset();
                return VimCommand::EditCell {
                    at_end: matches!(c, 'a' | 'A'),
                };
            }
            'o' => {
                self.reset();
                return VimCommand::InsertRowBelow;
            }
            'O' => {
                self.reset();
                return VimCommand::InsertRowAbove;
            }
            'u' => {
                self.reset();
                return VimCommand::Undo;
            }
            '.' => {
                let count = self.take_count();
                return VimCommand::RepeatChange { count };
            }
            'q' => {
                if let Some(reg) = self.recording.take() {
                    let buf = std::mem::take(&mut self.recording_buffer);
                    self.macros.insert(reg, buf);
                    self.reset();
                    return VimCommand::StopMacro;
                }
                self.prefix = Prefix::MacroRecord;
                return VimCommand::Pending;
            }
            '@' => {
                self.prefix = Prefix::MacroPlay;
                return VimCommand::Pending;
            }
            '/' => {
                self.reset();
                self.search_line = Some((true, String::new()));
                return VimCommand::Pending;
            }
            '?' => {
                self.reset();
                self.search_line = Some((false, String::new()));
                return VimCommand::Pending;
            }
            'n' => {
                let count = self.take_count();
                return VimCommand::SearchNext {
                    reverse: false,
                    count,
                };
            }
            'N' => {
                let count = self.take_count();
                return VimCommand::SearchNext {
                    reverse: true,
                    count,
                };
            }
            '*' => {
                self.reset();
                return VimCommand::SearchWord {
                    whole_word: true,
                    forward: true,
                };
            }
            '#' => {
                self.reset();
                return VimCommand::SearchWord {
                    whole_word: true,
                    forward: false,
                };
            }
            _ => {
                self.reset();
                return VimCommand::Pending;
            }
        };
        let count = self.take_count();
        VimCommand::Motion { motion, count }
    }
}

/// A snapshot of the used range's display text, from `sheet.read`.
#[derive(Debug, Clone, Default)]
pub(crate) struct Occupancy {
    top: usize,
    left: usize,
    text: Vec<Vec<String>>,
}

impl Occupancy {
    /// Parse a `sheet.read` result (`{"range": "B2:D9" | null, "values":
    /// [[...]]}`) read with `formatted: true`. Anything unexpected reads
    /// as an empty sheet.
    pub(crate) fn from_sheet_read(value: &Value) -> Self {
        let Some(range) = value.get("range").and_then(Value::as_str) else {
            return Self::default();
        };
        let start = range.split(':').next().unwrap_or_default().replace('$', "");
        let Some(start) = Address::parse(&start) else {
            return Self::default();
        };
        let text = value
            .get("values")
            .and_then(Value::as_array)
            .map(|rows| {
                rows.iter()
                    .map(|row| {
                        row.as_array()
                            .map(|cells| {
                                cells
                                    .iter()
                                    .map(|v| match v {
                                        Value::Null => String::new(),
                                        Value::String(s) => s.clone(),
                                        other => other.to_string(),
                                    })
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        Self {
            top: start.row as usize,
            left: start.col as usize,
            text,
        }
    }

    /// Build straight from rows of text whose top-left is `(top, left)`.
    #[cfg(test)]
    pub(crate) fn from_rows(top: usize, left: usize, rows: &[&[&str]]) -> Self {
        Self {
            top,
            left,
            text: rows
                .iter()
                .map(|r| r.iter().map(|s| s.to_string()).collect())
                .collect(),
        }
    }

    /// The text at `(row, col)` — `""` outside the snapshot's own
    /// bounds, same as an unfilled cell inside them. `pub(crate)`: read
    /// directly by `crate::search` (both the displayed-value and the
    /// formula-input snapshots `/`/`?` matches against are this same
    /// type), not just internally by [`resolve`]'s own data-aware
    /// motions.
    pub(crate) fn text_at(&self, row: usize, col: usize) -> &str {
        row.checked_sub(self.top)
            .and_then(|r| self.text.get(r))
            .and_then(|cells| col.checked_sub(self.left).and_then(|c| cells.get(c)))
            .map_or("", String::as_str)
    }

    fn filled(&self, row: usize, col: usize) -> bool {
        !self.text_at(row, col).is_empty()
    }

    fn width(&self) -> usize {
        self.text.iter().map(Vec::len).max().unwrap_or(0)
    }

    /// The last row/column the used range reaches, if any.
    fn bottom(&self) -> Option<usize> {
        (!self.text.is_empty()).then(|| self.top + self.text.len() - 1)
    }

    fn right(&self) -> Option<usize> {
        let w = self.width();
        (w > 0).then(|| self.left + w - 1)
    }

    fn row_blank(&self, row: usize) -> bool {
        let Some(right) = self.right() else {
            return true;
        };
        (self.left..=right).all(|c| !self.filled(row, c))
    }

    /// Every filled cell, in reading order (row by row, left to right).
    /// `pub(crate)`: `crate::search::hits` unions this snapshot's own
    /// filled cells with the other (`values`'/`inputs`') to build the
    /// set of cells worth testing a search pattern against at all.
    pub(crate) fn filled_cells(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.text.iter().enumerate().flat_map(move |(r, cells)| {
            cells
                .iter()
                .enumerate()
                .filter(|(_, t)| !t.is_empty())
                .map(move |(c, _)| (self.top + r, self.left + c))
        })
    }
}

/// What [`resolve`] needs to know about the sheet and the viewport.
#[derive(Debug, Clone, Default)]
pub(crate) struct MotionCtx {
    /// Sheet bounds: rows/columns are `0..row_count`/`0..col_count`.
    pub row_count: usize,
    pub col_count: usize,
    /// First and last fully visible scrolling row.
    pub view_top: usize,
    pub view_bottom: usize,
    /// Cell contents — empty unless the motion [`Motion::needs_data`].
    pub data: Occupancy,
}

impl MotionCtx {
    fn page(&self) -> usize {
        (self.view_bottom.saturating_sub(self.view_top) + 1).max(1)
    }

    fn clamp(&self, (row, col): (usize, usize)) -> (usize, usize) {
        (
            row.min(self.row_count.saturating_sub(1)),
            col.min(self.col_count.saturating_sub(1)),
        )
    }
}

/// Where `motion`, repeated or targeted by `count`, takes a cursor at
/// `from`. Always inside the sheet's bounds.
pub(crate) fn resolve(
    motion: Motion,
    count: Option<usize>,
    from: (usize, usize),
    ctx: &MotionCtx,
) -> (usize, usize) {
    let n = count.unwrap_or(1).max(1);
    let (row, col) = from;
    let data = &ctx.data;
    let target = match motion {
        Motion::Left => (row, col.saturating_sub(n)),
        Motion::Right => (row, col.saturating_add(n)),
        Motion::Up => (row.saturating_sub(n), col),
        Motion::Down => (row.saturating_add(n), col),
        Motion::FirstRow => (count.map_or(0, |c| c.saturating_sub(1)), col),
        Motion::LastRow => (
            count.map_or_else(|| data.bottom().unwrap_or(0), |c| c.saturating_sub(1)),
            col,
        ),
        Motion::HalfPageDown => (row.saturating_add((ctx.page() / 2).max(1) * n), col),
        Motion::HalfPageUp => (row.saturating_sub((ctx.page() / 2).max(1) * n), col),
        Motion::PageDown => (row.saturating_add(ctx.page() * n), col),
        Motion::PageUp => (row.saturating_sub(ctx.page() * n), col),
        Motion::ScreenTop => ((ctx.view_top + n - 1).min(ctx.view_bottom), col),
        Motion::ScreenMiddle => ((ctx.view_top + ctx.view_bottom) / 2, col),
        Motion::ScreenBottom => (ctx.view_bottom.saturating_sub(n - 1).max(ctx.view_top), col),
        Motion::FirstCol => (row, 0),
        Motion::FirstNonEmpty => {
            let first = data
                .right()
                .and_then(|right| (data.left..=right).find(|&c| data.filled(row, c)));
            (row, first.unwrap_or(0))
        }
        Motion::LastUsedCol => {
            let last = data
                .right()
                .and_then(|right| (data.left..=right).rev().find(|&c| data.filled(row, c)))
                .or_else(|| data.right());
            (row, last.unwrap_or(col))
        }
        Motion::NextFilled => {
            let mut at = from;
            for _ in 0..n {
                match data.filled_cells().find(|&cell| cell > at) {
                    Some(next) => at = next,
                    None => break,
                }
            }
            at
        }
        Motion::PrevFilled => {
            let mut at = from;
            for _ in 0..n {
                match data.filled_cells().filter(|&cell| cell < at).last() {
                    Some(prev) => at = prev,
                    None => break,
                }
            }
            at
        }
        Motion::ParagraphDown => {
            let mut r = row;
            for _ in 0..n {
                r = paragraph_down(data, r);
            }
            (r, col)
        }
        Motion::ParagraphUp => {
            let mut r = row;
            for _ in 0..n {
                r = paragraph_up(data, r);
            }
            (r, col)
        }
        Motion::EdgeUp => edge(data, from, (-1, 0), ctx),
        Motion::EdgeDown => edge(data, from, (1, 0), ctx),
        Motion::EdgeLeft => edge(data, from, (0, -1), ctx),
        Motion::EdgeRight => edge(data, from, (0, 1), ctx),
        Motion::FindInRow { ch, forward } => {
            let matches = |c: usize| {
                data.text_at(row, c)
                    .chars()
                    .next()
                    .is_some_and(|first| first.to_lowercase().eq(ch.to_lowercase()))
            };
            let mut at = col;
            for _ in 0..n {
                let next = if forward {
                    data.right()
                        .and_then(|right| (at + 1..=right).find(|&c| matches(c)))
                } else {
                    (0..at).rev().find(|&c| matches(c))
                };
                match next {
                    Some(c) => at = c,
                    None => break,
                }
            }
            (row, at)
        }
    };
    ctx.clamp(target)
}

/// `}` from `row`: past any blank rows, then past the block of data, to
/// the first blank row after it — or the last used row when the data
/// runs to the end. A cursor already at or below the last used row
/// stays put.
fn paragraph_down(data: &Occupancy, row: usize) -> usize {
    let Some(bottom) = data.bottom() else {
        return row;
    };
    if row >= bottom {
        return row;
    }
    let mut seen_data = false;
    for r in row + 1..=bottom {
        let blank = data.row_blank(r);
        if blank && seen_data {
            return r;
        }
        seen_data |= !blank;
    }
    bottom
}

/// `{` from `row`: the mirror of [`paragraph_down`], stopping at row 1
/// (index 0) when no blank row comes before the block.
fn paragraph_up(data: &Occupancy, row: usize) -> usize {
    let mut seen_data = false;
    for r in (0..row).rev() {
        let blank = data.row_blank(r);
        if blank && seen_data {
            return r;
        }
        seen_data |= !blank;
    }
    0
}

/// Excel's Ctrl+arrow rule from `from` along `(dr, dc)`: inside a block
/// of data, to the block's last cell; otherwise to the next non-empty
/// cell, or the sheet's edge when there is none.
fn edge(
    data: &Occupancy,
    from: (usize, usize),
    (dr, dc): (isize, isize),
    ctx: &MotionCtx,
) -> (usize, usize) {
    let step = |(r, c): (usize, usize)| -> Option<(usize, usize)> {
        let r = r.checked_add_signed(dr)?;
        let c = c.checked_add_signed(dc)?;
        (r < ctx.row_count && c < ctx.col_count).then_some((r, c))
    };
    let filled = |cell: (usize, usize)| data.filled(cell.0, cell.1);
    let Some(next) = step(from) else {
        return from;
    };
    if filled(from) && filled(next) {
        let mut at = next;
        while let Some(n) = step(at) {
            if !filled(n) {
                break;
            }
            at = n;
        }
        return at;
    }
    // Past the used range nothing is filled, so walking further only
    // finds the sheet's edge: jump straight there.
    let past_data = match (dr, dc) {
        (1, _) => data.bottom().is_none_or(|b| next.0 > b),
        (_, 1) => data.right().is_none_or(|r| next.1 > r),
        _ => false,
    };
    if past_data {
        return match (dr, dc) {
            (1, _) => (ctx.row_count.saturating_sub(1), from.1),
            _ => (from.0, ctx.col_count.saturating_sub(1)),
        };
    }
    let mut at = next;
    loop {
        if filled(at) {
            return at;
        }
        match step(at) {
            Some(n) => at = n,
            None => return at,
        }
    }
}

/// Reshape a visual selection's `(anchor, cursor)` corners to match
/// `kind`: [`Visual::Char`] leaves them alone, [`Visual::Line`] widens
/// them to every column of the two rows, [`Visual::Block`] to every row
/// of the two columns. Called both when the shape itself changes
/// (`v`/`V`/`Ctrl-v`/`gV` pressed again) and after every motion while a
/// shape is open — in the latter case `anchor` is the pair's own
/// *already-widened* previous value, so the axis each shape doesn't
/// touch (`Line`'s rows, `Block`'s columns) carries forward unchanged
/// across repeated motions instead of collapsing back to one row/
/// column each time.
pub(crate) fn shape_visual_selection(
    kind: Visual,
    anchor: (usize, usize),
    cursor: (usize, usize),
    row_count: usize,
    col_count: usize,
) -> ((usize, usize), (usize, usize)) {
    match kind {
        Visual::Char => (anchor, cursor),
        Visual::Line => ((anchor.0, 0), (cursor.0, col_count.saturating_sub(1))),
        Visual::Block => ((0, anchor.1), (row_count.saturating_sub(1), cursor.1)),
    }
}

/// `~`'s per-character case swap, applied to a whole cell's text rather
/// than one character under the cursor: every letter flips between
/// upper and lower case, everything else (digits, punctuation,
/// whitespace) is left alone.
pub(crate) fn toggle_case(text: &str) -> String {
    text.chars()
        .flat_map(|c| {
            if c.is_uppercase() {
                c.to_lowercase().collect::<Vec<_>>()
            } else if c.is_lowercase() {
                c.to_uppercase().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}

/// What a `:` command line asks for.
///
/// Each ex command maps onto a command id `CalcApp::run_command_id`
/// already dispatches (`file.save`, `file.saveAs`, `file.open`,
/// `edit.undo`, `edit.redo`, `crate::menu::QUIT`), so `:w` behaves
/// exactly like the File menu's Save, dirty-workbook prompts and all.
/// A bare command id (`:home.insertRows`) runs that id directly, and
/// any other text opens the command palette pre-filtered by it (the
/// omnibar), so every GridCraft command stays reachable from `:`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum CmdLine {
    /// Nothing typed.
    Empty,
    /// `:B7`, `:Sheet2!B7` — a cell, optionally on another sheet.
    Goto {
        sheet: Option<String>,
        cell: (usize, usize),
    },
    /// `:12` — row 12, keeping the column.
    Row(usize),
    /// `:w` (`file.save`), or `:w path` (`file.saveAs` to `path`).
    Write(Option<String>),
    /// `:wq` / `:x`: save, then quit.
    WriteQuit,
    /// `:q` quits through the unsaved-changes prompt; `:q!` quits
    /// without it.
    Quit { force: bool },
    /// `:e` opens the file dialog (`file.open`); `:e path` opens `path`.
    Edit(Option<String>),
    /// `:u` / `:undo` (`edit.undo`).
    Undo,
    /// `:red` / `:redo` (`edit.redo`).
    Redo,
    /// `:set keymap=excel` / `:set keymap=vim`.
    SetKeymap(Keymap),
    /// `:map` / `:map n gg :home.goTo` / `:map n gg` — everything after
    /// the verb, unparsed: `quadraui_editor::MappingTable::map_command`
    /// does the mode/lhs/rhs grammar itself (`CalcApp::run_map_command`),
    /// this only recognises the verb.
    Map(String),
    /// `:unmap n gg` — same split as [`Self::Map`], for
    /// `MappingTable::unmap_command`.
    Unmap(String),
    /// A command id (`:home.insertRows`), run as-is.
    Command(String),
    /// `:copen`/`:lopen`: open the current `/`/`?`/`n`/`N`/`*`/`#`
    /// search's matches as a quickfix-style results list
    /// (`CalcApp::open_search_results`).
    Copen,
    /// A recognised ex command used wrongly; the text is the error.
    Invalid(String),
    /// Anything else: the omnibar query.
    Unknown(String),
}

/// Parse the text typed after `:`.
pub(crate) fn parse_cmdline(line: &str) -> CmdLine {
    let line = line.trim();
    if line.is_empty() {
        return CmdLine::Empty;
    }
    if let Ok(row) = line.parse::<usize>() {
        return CmdLine::Row(row.saturating_sub(1));
    }
    let (sheet, cell) = match line.rsplit_once('!') {
        Some((sheet, cell)) => (Some(sheet.trim_matches('\'').to_string()), cell),
        None => (None, line),
    };
    if let Some(a) = Address::parse(&cell.replace('$', "")) {
        return CmdLine::Goto {
            sheet,
            cell: (a.row as usize, a.col as usize),
        };
    }
    let (word, arg) = match line.split_once(char::is_whitespace) {
        Some((word, arg)) => (word, Some(arg.trim().to_string()).filter(|a| !a.is_empty())),
        None => (line, None),
    };
    match (word, arg) {
        ("w" | "write", path) => CmdLine::Write(path),
        ("wq" | "x" | "xit", None) => CmdLine::WriteQuit,
        ("q" | "quit", None) => CmdLine::Quit { force: false },
        ("q!" | "quit!" | "qa!" | "qall!", None) => CmdLine::Quit { force: true },
        ("e" | "edit", path) => CmdLine::Edit(path),
        ("u" | "un" | "undo", None) => CmdLine::Undo,
        ("red" | "redo", None) => CmdLine::Redo,
        ("set" | "se", Some(arg)) => parse_set(&arg),
        ("set" | "se", None) => CmdLine::Invalid("Usage: :set keymap=excel|vim".into()),
        ("map", args) => CmdLine::Map(args.unwrap_or_default()),
        ("unmap", args) => CmdLine::Unmap(args.unwrap_or_default()),
        ("Keymaps", None) => CmdLine::Command(crate::user_keymaps::KEYMAPS_EDIT.to_string()),
        ("copen" | "lopen", None) => CmdLine::Copen,
        (
            "wq" | "x" | "xit" | "q" | "quit" | "q!" | "quit!" | "u" | "undo" | "red" | "redo",
            Some(_),
        ) => CmdLine::Invalid(format!("Trailing characters: {line}")),
        (id, None) if is_command_id(id) => CmdLine::Command(id.to_string()),
        _ => CmdLine::Unknown(line.to_string()),
    }
}

/// `:set`'s argument. Only `keymap` is an option today.
fn parse_set(arg: &str) -> CmdLine {
    let value = arg
        .strip_prefix("keymap=")
        .or_else(|| arg.strip_prefix("km="));
    match value {
        Some("excel") => CmdLine::SetKeymap(Keymap::Excel),
        Some("vim") => CmdLine::SetKeymap(Keymap::Vim),
        Some(other) => CmdLine::Invalid(format!("Unknown keymap: {other} (excel or vim)")),
        None => CmdLine::Invalid(format!("Unknown option: {arg}")),
    }
}

/// Whether `id` names something `CalcApp::run_command_id` can run: a
/// command the engine registers, or one of this app's own ids.
fn is_command_id(id: &str) -> bool {
    gridcraft_engine::find_command(id).is_some()
        || [
            crate::menu::QUIT,
            crate::menu::BANDED_ROWS,
            crate::menu::NERD_FONT_GLYPHS,
            crate::menu::RIBBON_VISIBLE,
            crate::menu::KEYMAP_TOGGLE,
            crate::user_keymaps::KEYMAPS_EDIT,
        ]
        .contains(&id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn press(state: &mut VimState, keys: &str) -> Vec<VimCommand> {
        keys.chars()
            .filter_map(|c| state.feed(&Key::Char(c), &Modifiers::default()))
            .collect()
    }

    fn last(state: &mut VimState, keys: &str) -> VimCommand {
        press(state, keys).pop().expect("a command")
    }

    fn ctrl() -> Modifiers {
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        }
    }

    fn motion(m: Motion, count: Option<usize>) -> VimCommand {
        VimCommand::Motion { motion: m, count }
    }

    fn ctx(data: Occupancy) -> MotionCtx {
        MotionCtx {
            row_count: 1000,
            col_count: 100,
            view_top: 10,
            view_bottom: 29,
            data,
        }
    }

    #[test]
    fn hjkl_and_counts() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "j"), motion(Motion::Down, None));
        assert_eq!(last(&mut s, "5j"), motion(Motion::Down, Some(5)));
        assert_eq!(last(&mut s, "12l"), motion(Motion::Right, Some(12)));
        assert_eq!(s.pending_display(), "");
        press(&mut s, "3");
        assert_eq!(s.pending_display(), "3");
        let c = ctx(Occupancy::default());
        assert_eq!(resolve(Motion::Down, Some(5), (0, 0), &c), (5, 0));
        assert_eq!(resolve(Motion::Left, Some(5), (0, 2), &c), (0, 0));
        assert_eq!(resolve(Motion::Right, Some(500), (0, 0), &c), (0, 99));
    }

    #[test]
    fn zero_is_first_column_unless_it_extends_a_count() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "0"), motion(Motion::FirstCol, None));
        assert_eq!(last(&mut s, "10j"), motion(Motion::Down, Some(10)));
    }

    #[test]
    fn g_prefix_commands() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "gg"), motion(Motion::FirstRow, None));
        assert_eq!(last(&mut s, "5gg"), motion(Motion::FirstRow, Some(5)));
        assert_eq!(last(&mut s, "gt"), VimCommand::NextSheet(None));
        assert_eq!(last(&mut s, "2gt"), VimCommand::NextSheet(Some(2)));
        assert_eq!(last(&mut s, "gT"), VimCommand::PreviousSheet(1));
        assert_eq!(last(&mut s, "gd"), VimCommand::GoToPrecedent);
        press(&mut s, "g");
        assert_eq!(s.pending_display(), "g");
    }

    #[test]
    fn marks_and_finds() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "ma"), VimCommand::SetMark('a'));
        assert_eq!(last(&mut s, "'a"), VimCommand::GoToMark('a'));
        assert_eq!(last(&mut s, "`b"), VimCommand::GoToMark('b'));
        assert_eq!(
            last(&mut s, "fx"),
            motion(
                Motion::FindInRow {
                    ch: 'x',
                    forward: true
                },
                None
            )
        );
        assert_eq!(
            last(&mut s, ","),
            motion(
                Motion::FindInRow {
                    ch: 'x',
                    forward: false
                },
                None
            )
        );
        assert_eq!(
            last(&mut s, "2;"),
            motion(
                Motion::FindInRow {
                    ch: 'x',
                    forward: true
                },
                Some(2)
            )
        );
    }

    #[test]
    fn ctrl_chords_and_their_fall_through() {
        let mut s = VimState::default();
        let ctrl_mods = ctrl();
        assert_eq!(
            s.feed(&Key::Char('d'), &ctrl_mods),
            Some(motion(Motion::HalfPageDown, None))
        );
        assert_eq!(
            s.feed(&Key::Char('o'), &ctrl_mods),
            Some(VimCommand::JumpOlder(1))
        );
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Tab), &Modifiers::default()),
            Some(VimCommand::JumpNewer(1))
        );
        // Ctrl+S stays Excel's.
        assert_eq!(s.feed(&Key::Char('s'), &ctrl_mods), None);
        // Cmd chords are never vim's.
        let cmd = Modifiers {
            cmd: true,
            ..Modifiers::default()
        };
        assert_eq!(s.feed(&Key::Char('d'), &cmd), None);
        // Shift+arrow extends the selection through the grid.
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(s.feed(&Key::Named(NamedKey::Down), &shift), None);
        assert_eq!(
            s.feed(&Key::Named(NamedKey::F(2)), &Modifiers::default()),
            None
        );
    }

    #[test]
    fn unmapped_letters_are_swallowed_and_escape_cancels_a_prefix() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "z"), VimCommand::Pending);
        press(&mut s, "5g");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Escape), &Modifiers::default()),
            Some(VimCommand::Pending)
        );
        assert_eq!(s.pending_display(), "");
        // With nothing pending, Escape is left to the app.
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Escape), &Modifiers::default()),
            None
        );
    }

    #[test]
    fn command_line_collects_text_until_enter() {
        let mut s = VimState::default();
        press(&mut s, ":b7");
        assert_eq!(s.pending_display(), ":b7");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Backspace), &Modifiers::default()),
            Some(VimCommand::Pending)
        );
        press(&mut s, "9");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Enter), &Modifiers::default()),
            Some(VimCommand::Execute("b9".into()))
        );
        assert_eq!(s.pending_display(), "");
        press(&mut s, ":x");
        s.feed(&Key::Named(NamedKey::Escape), &Modifiers::default());
        assert_eq!(s.pending_display(), "");
    }

    #[test]
    fn slash_and_question_mark_open_a_search_line_resolved_on_enter() {
        let mut s = VimState::default();
        press(&mut s, "/Total");
        assert_eq!(s.pending_display(), "/Total");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Enter), &Modifiers::default()),
            Some(VimCommand::Search {
                pattern: "Total".into(),
                forward: true,
            })
        );
        assert_eq!(s.pending_display(), "");
        assert_eq!(s.last_search, Some(("Total".into(), true)));

        press(&mut s, "?nine");
        assert_eq!(s.pending_display(), "?nine");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Enter), &Modifiers::default()),
            Some(VimCommand::Search {
                pattern: "nine".into(),
                forward: false,
            })
        );
        assert_eq!(s.last_search, Some(("nine".into(), false)));
    }

    #[test]
    fn backspacing_a_search_line_to_empty_closes_it_and_escape_cancels_it() {
        let mut s = VimState::default();
        press(&mut s, "/x");
        assert_eq!(s.pending_display(), "/x");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Backspace), &Modifiers::default()),
            Some(VimCommand::Pending),
            "the first backspace only empties the typed text"
        );
        assert_eq!(s.pending_display(), "/");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Backspace), &Modifiers::default()),
            Some(VimCommand::Pending)
        );
        // A second backspace on an already-empty line closes it (same
        // "pop on empty closes" rule `:`'s own `feed_cmdline` follows) —
        // and, unlike `:`'s own Backspace-to-empty, which closes a
        // pre-filled visual range too, `self.vim.visual` is untouched
        // here: `/`/`?` have no `'<,'>`-style pre-fill to undo.
        assert_eq!(s.pending_display(), "");

        press(&mut s, "/y");
        s.feed(&Key::Named(NamedKey::Escape), &Modifiers::default());
        assert_eq!(s.pending_display(), "");
        assert_eq!(s.last_search, None, "cancelling never touches last_search");
    }

    #[test]
    fn an_empty_search_line_on_enter_reuses_the_last_pattern() {
        let mut s = VimState::default();
        press(&mut s, "/Total");
        s.feed(&Key::Named(NamedKey::Enter), &Modifiers::default());
        press(&mut s, "?");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Enter), &Modifiers::default()),
            Some(VimCommand::Search {
                pattern: "Total".into(),
                forward: false,
            }),
            "a bare ?<CR> reuses the last pattern, searching in ?'s own direction"
        );
    }

    #[test]
    fn an_empty_search_line_with_no_previous_search_is_pending() {
        let mut s = VimState::default();
        press(&mut s, "/");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Enter), &Modifiers::default()),
            Some(VimCommand::Pending)
        );
    }

    #[test]
    fn n_and_shift_n_repeat_the_last_search_with_a_count() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "n"),
            VimCommand::SearchNext {
                reverse: false,
                count: None,
            }
        );
        assert_eq!(
            last(&mut s, "3N"),
            VimCommand::SearchNext {
                reverse: true,
                count: Some(3),
            }
        );
    }

    #[test]
    fn star_and_hash_search_the_cursor_cells_own_text_word_bounded() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "*"),
            VimCommand::SearchWord {
                whole_word: true,
                forward: true,
            }
        );
        assert_eq!(
            last(&mut s, "#"),
            VimCommand::SearchWord {
                whole_word: true,
                forward: false,
            }
        );
        assert_eq!(
            last(&mut s, "g*"),
            VimCommand::SearchWord {
                whole_word: false,
                forward: true,
            }
        );
        assert_eq!(
            last(&mut s, "g#"),
            VimCommand::SearchWord {
                whole_word: false,
                forward: false,
            }
        );
    }

    #[test]
    fn parse_cmdline_forms() {
        assert_eq!(parse_cmdline(""), CmdLine::Empty);
        assert_eq!(
            parse_cmdline("B7"),
            CmdLine::Goto {
                sheet: None,
                cell: (6, 1)
            }
        );
        assert_eq!(
            parse_cmdline("Sheet2!$c$3"),
            CmdLine::Goto {
                sheet: Some("Sheet2".into()),
                cell: (2, 2)
            }
        );
        assert_eq!(parse_cmdline("12"), CmdLine::Row(11));
        assert_eq!(parse_cmdline("wq"), CmdLine::WriteQuit);
    }

    #[test]
    fn parse_cmdline_ex_commands() {
        assert_eq!(parse_cmdline("w"), CmdLine::Write(None));
        assert_eq!(
            parse_cmdline("w  out.xlsx "),
            CmdLine::Write(Some("out.xlsx".into()))
        );
        assert_eq!(parse_cmdline("x"), CmdLine::WriteQuit);
        assert_eq!(parse_cmdline("q"), CmdLine::Quit { force: false });
        assert_eq!(parse_cmdline("q!"), CmdLine::Quit { force: true });
        assert_eq!(parse_cmdline("e"), CmdLine::Edit(None));
        assert_eq!(
            parse_cmdline("e book.xlsx"),
            CmdLine::Edit(Some("book.xlsx".into()))
        );
        // `e5` is a cell, not `:e` with an argument.
        assert_eq!(
            parse_cmdline("e5"),
            CmdLine::Goto {
                sheet: None,
                cell: (4, 4)
            }
        );
        assert_eq!(parse_cmdline("undo"), CmdLine::Undo);
        assert_eq!(parse_cmdline("red"), CmdLine::Redo);
        assert_eq!(
            parse_cmdline("set keymap=excel"),
            CmdLine::SetKeymap(Keymap::Excel)
        );
        assert!(matches!(
            parse_cmdline("set keymap=emacs"),
            CmdLine::Invalid(_)
        ));
        assert!(matches!(parse_cmdline("set number"), CmdLine::Invalid(_)));
        assert!(matches!(parse_cmdline("q now"), CmdLine::Invalid(_)));
        assert_eq!(parse_cmdline("copen"), CmdLine::Copen);
        assert_eq!(parse_cmdline("lopen"), CmdLine::Copen);
    }

    #[test]
    fn parse_cmdline_map_and_unmap() {
        assert_eq!(parse_cmdline("map"), CmdLine::Map(String::new()));
        assert_eq!(
            parse_cmdline("map n gg :home.goTo"),
            CmdLine::Map("n gg :home.goTo".into())
        );
        assert_eq!(parse_cmdline("unmap n gg"), CmdLine::Unmap("n gg".into()));
    }

    #[test]
    fn parse_cmdline_command_ids_and_omnibar() {
        assert_eq!(
            parse_cmdline("home.insertRows"),
            CmdLine::Command("home.insertRows".into())
        );
        assert_eq!(
            parse_cmdline("keymap.toggle"),
            CmdLine::Command("keymap.toggle".into())
        );
        assert_eq!(
            parse_cmdline("no.suchCommand"),
            CmdLine::Unknown("no.suchCommand".into())
        );
        assert_eq!(
            parse_cmdline("insert rows"),
            CmdLine::Unknown("insert rows".into())
        );
    }

    #[test]
    fn row_motions() {
        // Data in B2:D6 with a blank row 4 (index 3).
        let data = Occupancy::from_rows(
            1,
            1,
            &[
                &["a", "", "c"],
                &["", "x", ""],
                &["", "", ""],
                &["q", "", ""],
                &["", "", "z"],
            ],
        );
        let c = ctx(data);
        assert_eq!(resolve(Motion::LastRow, None, (0, 0), &c), (5, 0));
        assert_eq!(resolve(Motion::LastRow, Some(20), (0, 0), &c), (19, 0));
        assert_eq!(resolve(Motion::FirstRow, None, (9, 3), &c), (0, 3));
        assert_eq!(resolve(Motion::FirstRow, Some(3), (9, 3), &c), (2, 3));
        assert_eq!(resolve(Motion::FirstNonEmpty, None, (2, 9), &c), (2, 2));
        assert_eq!(resolve(Motion::LastUsedCol, None, (1, 0), &c), (1, 3));
        assert_eq!(resolve(Motion::FirstCol, None, (1, 3), &c), (1, 0));
        assert_eq!(resolve(Motion::NextFilled, None, (1, 1), &c), (1, 3));
        assert_eq!(resolve(Motion::NextFilled, Some(2), (1, 1), &c), (2, 2));
        assert_eq!(resolve(Motion::PrevFilled, None, (4, 1), &c), (2, 2));
        assert_eq!(resolve(Motion::ParagraphDown, None, (0, 0), &c), (3, 0));
        assert_eq!(resolve(Motion::ParagraphDown, None, (3, 0), &c), (5, 0));
        assert_eq!(resolve(Motion::ParagraphUp, None, (5, 0), &c), (3, 0));
        assert_eq!(resolve(Motion::ParagraphUp, None, (3, 0), &c), (0, 0));
    }

    #[test]
    fn screen_and_page_motions() {
        let c = ctx(Occupancy::default());
        assert_eq!(resolve(Motion::ScreenTop, None, (20, 1), &c), (10, 1));
        assert_eq!(resolve(Motion::ScreenTop, Some(3), (20, 1), &c), (12, 1));
        assert_eq!(resolve(Motion::ScreenMiddle, None, (20, 1), &c), (19, 1));
        assert_eq!(resolve(Motion::ScreenBottom, None, (20, 1), &c), (29, 1));
        assert_eq!(resolve(Motion::HalfPageDown, None, (20, 1), &c), (30, 1));
        assert_eq!(resolve(Motion::HalfPageUp, None, (20, 1), &c), (10, 1));
        assert_eq!(resolve(Motion::PageDown, None, (20, 1), &c), (40, 1));
        assert_eq!(resolve(Motion::PageUp, None, (5, 1), &c), (0, 1));
    }

    #[test]
    fn edge_jumps_follow_excel_ctrl_arrow() {
        // Column A: rows 0..=2 filled, gap, row 6 filled.
        let data =
            Occupancy::from_rows(0, 0, &[&["1"], &["2"], &["3"], &[""], &[""], &[""], &["7"]]);
        let c = ctx(data);
        assert_eq!(resolve(Motion::EdgeDown, None, (0, 0), &c), (2, 0));
        assert_eq!(resolve(Motion::EdgeDown, None, (2, 0), &c), (6, 0));
        assert_eq!(resolve(Motion::EdgeDown, None, (6, 0), &c), (999, 0));
        assert_eq!(resolve(Motion::EdgeUp, None, (6, 0), &c), (2, 0));
        assert_eq!(resolve(Motion::EdgeUp, None, (2, 0), &c), (0, 0));
        assert_eq!(resolve(Motion::EdgeRight, None, (0, 0), &c), (0, 99));
        assert_eq!(resolve(Motion::EdgeLeft, None, (0, 5), &c), (0, 0));
    }

    #[test]
    fn find_in_row() {
        let data = Occupancy::from_rows(0, 0, &[&["apple", "Banana", "berry", "cherry"]]);
        let c = ctx(data);
        let f = |ch, forward| Motion::FindInRow { ch, forward };
        assert_eq!(resolve(f('b', true), None, (0, 0), &c), (0, 1));
        assert_eq!(resolve(f('b', true), Some(2), (0, 0), &c), (0, 2));
        assert_eq!(resolve(f('a', false), None, (0, 3), &c), (0, 0));
        assert_eq!(resolve(f('z', true), None, (0, 0), &c), (0, 0));
    }

    #[test]
    fn occupancy_parses_sheet_read() {
        let data = Occupancy::from_sheet_read(&json!({
            "range": "B2:C3",
            "values": [["x", null], [null, "y"]],
        }));
        assert!(data.filled(1, 1));
        assert!(!data.filled(1, 2));
        assert!(data.filled(2, 2));
        assert_eq!(data.bottom(), Some(2));
        assert_eq!(data.right(), Some(2));
        let empty = Occupancy::from_sheet_read(&json!({"range": null, "values": []}));
        assert_eq!(empty.bottom(), None);
    }

    #[test]
    fn jumplist_walks_back_and_forward() {
        let at = |r| Location {
            sheet: "S".into(),
            cell: (r, 0),
        };
        let mut j = JumpList::default();
        j.record(at(0));
        j.record(at(10));
        // Cursor now at row 20.
        assert_eq!(j.older(at(20), 1), Some(at(10)));
        assert_eq!(j.older(at(10), 1), Some(at(0)));
        assert_eq!(j.older(at(0), 1), None);
        assert_eq!(j.newer(1), Some(at(10)));
        assert_eq!(j.newer(1), Some(at(20)));
        assert_eq!(j.newer(1), None);
    }

    #[test]
    fn clear_cells_and_change_cell() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "x"), VimCommand::ClearCells { count: None });
        assert_eq!(
            last(&mut s, "3x"),
            VimCommand::ClearCells { count: Some(3) }
        );
        assert_eq!(last(&mut s, "c"), VimCommand::ChangeCell);
    }

    /// `i`/`I` open the cell with the caret at its start, `a`/`A` at its
    /// end; under an open visual selection they stay swallowed.
    #[test]
    fn insert_and_append_open_the_cell_for_editing() {
        let mut s = VimState::default();
        for (keys, at_end) in [("i", false), ("I", false), ("a", true), ("A", true)] {
            assert_eq!(last(&mut s, keys), VimCommand::EditCell { at_end });
        }
        press(&mut s, "v");
        assert_eq!(last(&mut s, "i"), VimCommand::Pending);
    }

    #[test]
    fn dd_and_dc_delete_lines() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "dd"),
            VimCommand::DeleteLines {
                axis: Axis::Rows,
                count: None,
                register: None
            }
        );
        assert_eq!(
            last(&mut s, "3dd"),
            VimCommand::DeleteLines {
                axis: Axis::Rows,
                count: Some(3),
                register: None
            }
        );
        assert_eq!(
            last(&mut s, "dc"),
            VimCommand::DeleteLines {
                axis: Axis::Cols,
                count: None,
                register: None
            }
        );
        // An unmapped second key after `d` is swallowed, not treated as
        // a fresh command.
        assert_eq!(last(&mut s, "dz"), VimCommand::Pending);
    }

    #[test]
    fn yy_yanks_rows_only() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "yy"),
            VimCommand::YankRows {
                count: None,
                register: None
            }
        );
        assert_eq!(
            last(&mut s, "2yy"),
            VimCommand::YankRows {
                count: Some(2),
                register: None
            }
        );
        // `y` isn't an operator over anything but another `y`.
        assert_eq!(last(&mut s, "yz"), VimCommand::Pending);
    }

    #[test]
    fn named_register_before_or_after_the_count() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "\"a3yy"),
            VimCommand::YankRows {
                count: Some(3),
                register: Some('a')
            }
        );
        assert_eq!(
            last(&mut s, "3\"add"),
            VimCommand::DeleteLines {
                axis: Axis::Rows,
                count: Some(3),
                register: Some('a')
            }
        );
        assert_eq!(
            last(&mut s, "\"bp"),
            VimCommand::PasteAfter {
                register: Some('b')
            }
        );
        assert_eq!(
            last(&mut s, "\"BP"),
            VimCommand::PasteBefore {
                register: Some('b')
            }
        );
    }

    #[test]
    fn a_stray_register_prefix_is_dropped_by_an_unrelated_command() {
        let mut s = VimState::default();
        press(&mut s, "\"a");
        assert_eq!(s.pending_display(), "\"a");
        // `j` doesn't take a register, so it's dropped rather than
        // leaking into a later `yy`.
        last(&mut s, "j");
        assert_eq!(
            last(&mut s, "yy"),
            VimCommand::YankRows {
                count: None,
                register: None
            }
        );
    }

    #[test]
    fn insert_rows_undo_redo_and_bump() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "o"), VimCommand::InsertRowBelow);
        assert_eq!(last(&mut s, "O"), VimCommand::InsertRowAbove);
        assert_eq!(last(&mut s, "u"), VimCommand::Undo);
        assert_eq!(s.feed(&Key::Char('r'), &ctrl()), Some(VimCommand::Redo));
        assert_eq!(
            s.feed(&Key::Char('a'), &ctrl()),
            Some(VimCommand::Increment { count: None })
        );
        press(&mut s, "5");
        assert_eq!(
            s.feed(&Key::Char('x'), &ctrl()),
            Some(VimCommand::Decrement { count: Some(5) })
        );
    }

    #[test]
    fn dot_repeat_takes_an_optional_fresh_count() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "."), VimCommand::RepeatChange { count: None });
        assert_eq!(
            last(&mut s, "3."),
            VimCommand::RepeatChange { count: Some(3) }
        );
    }

    #[test]
    fn macro_record_and_play() {
        let mut s = VimState::default();
        assert_eq!(last(&mut s, "qa"), VimCommand::StartMacro('a'));
        assert!(s.is_recording());
        assert_eq!(s.pending_display(), "recording ");
        // Keystrokes recorded by the app (`record_key`), not `feed`
        // itself — simulated directly here, the same shape
        // `CalcApp::route_to_vim`/`handle` append in practice.
        s.record_key(Key::Char('j'), Modifiers::default());
        s.record_key(Key::Char('j'), Modifiers::default());
        assert_eq!(last(&mut s, "q"), VimCommand::StopMacro);
        assert!(!s.is_recording());
        assert_eq!(
            s.macro_keys('a'),
            Some(vec![
                (Key::Char('j'), Modifiers::default()),
                (Key::Char('j'), Modifiers::default()),
            ])
        );
        assert_eq!(
            last(&mut s, "@a"),
            VimCommand::PlayMacro {
                register: 'a',
                count: None
            }
        );
        assert_eq!(
            last(&mut s, "3@@"),
            VimCommand::PlayMacro {
                register: 'a',
                count: Some(3)
            }
        );
        // `@` doesn't know which registers actually hold a recording —
        // `CalcApp::vim_play_macro` is what reports a register that was
        // never recorded.
        assert_eq!(
            last(&mut s, "@z"),
            VimCommand::PlayMacro {
                register: 'z',
                count: None
            }
        );
    }

    #[test]
    fn a_bare_q_before_any_recording_waits_for_a_register_letter() {
        let mut s = VimState::default();
        press(&mut s, "q");
        assert_eq!(s.pending_display(), "q");
        assert!(!s.is_recording());
        // A non-letter cancels the attempt instead of recording into
        // garbage.
        assert_eq!(last(&mut s, "5"), VimCommand::Pending);
        assert!(!s.is_recording());
    }

    #[test]
    fn register_snapshot_line_count_can_exceed_its_captured_rows() {
        // `3dd` whose used range only covers the first of the 3 deleted
        // rows: `rows` has one line of real data, but `line_count` is
        // still 3 so `p` restores all 3 rows, not just the one with
        // data.
        let clipped = RegisterSnapshot {
            axis: Axis::Rows,
            rows: vec![vec![json!(1), json!(2)]],
            line_count: 3,
            offset: (0, 0),
        };
        assert_eq!(clipped.line_count, 3);
        assert_eq!(clipped.rows.len(), 1);
    }

    #[test]
    fn v_opens_a_char_visual_selection_and_closes_on_repeat() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "v"),
            VimCommand::ToggleVisual(Some(Visual::Char))
        );
        assert_eq!(s.visual, Some(Visual::Char));
        assert_eq!(last(&mut s, "v"), VimCommand::ToggleVisual(None));
        assert_eq!(s.visual, None);
    }

    #[test]
    fn upper_case_v_and_ctrl_v_open_line_and_block_shapes() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "V"),
            VimCommand::ToggleVisual(Some(Visual::Line))
        );
        assert_eq!(s.visual, Some(Visual::Line));
        // Switching shape in place (V -> Ctrl-v) keeps the selection
        // open under the new shape rather than closing it.
        assert_eq!(
            s.feed(&Key::Char('v'), &ctrl()),
            Some(VimCommand::ToggleVisual(Some(Visual::Block)))
        );
        assert_eq!(s.visual, Some(Visual::Block));
    }

    #[test]
    fn g_v_opens_block_visual_same_as_ctrl_v() {
        let mut s = VimState::default();
        assert_eq!(
            last(&mut s, "gV"),
            VimCommand::ToggleVisual(Some(Visual::Block))
        );
        assert_eq!(s.visual, Some(Visual::Block));
    }

    #[test]
    fn visual_operators_replace_the_normal_mode_bindings() {
        let mut s = VimState::default();
        // Outside visual mode these keep their normal-mode meanings:
        // `y`/`d` wait for a second key, `o` inserts a row.
        assert_eq!(last(&mut s, "y"), VimCommand::Pending);
        assert_eq!(s.pending_display(), "y");
        s.feed(&Key::Named(NamedKey::Escape), &Modifiers::default());
        assert_eq!(last(&mut s, "o"), VimCommand::InsertRowBelow);
        assert_eq!(last(&mut s, "x"), VimCommand::ClearCells { count: None });

        let op = |op, kind| VimCommand::VisualOperator {
            op,
            kind,
            register: None,
        };
        press(&mut s, "v");
        assert_eq!(last(&mut s, "y"), op(VisualOp::Yank, Visual::Char));
        // The operator closed the selection it ran over.
        assert_eq!(s.visual, None);

        press(&mut s, "V");
        assert_eq!(last(&mut s, "d"), op(VisualOp::Delete, Visual::Line));
        press(&mut s, "gV");
        assert_eq!(last(&mut s, "x"), op(VisualOp::Delete, Visual::Block));
        press(&mut s, "v");
        assert_eq!(last(&mut s, "c"), op(VisualOp::Change, Visual::Char));
        press(&mut s, "v");
        assert_eq!(last(&mut s, "~"), op(VisualOp::ToggleCase, Visual::Char));
        press(&mut s, "v");
        assert_eq!(last(&mut s, ">"), op(VisualOp::FillRight, Visual::Char));

        // `p` under an open selection is swallowed, not a paste.
        press(&mut s, "v");
        assert_eq!(last(&mut s, "p"), VimCommand::Pending);
        assert_eq!(s.visual, Some(Visual::Char));
    }

    #[test]
    fn a_named_register_reaches_the_visual_operator() {
        let mut s = VimState::default();
        press(&mut s, "V");
        assert_eq!(
            last(&mut s, "\"ay"),
            VimCommand::VisualOperator {
                op: VisualOp::Yank,
                kind: Visual::Line,
                register: Some('a'),
            }
        );
    }

    #[test]
    fn o_swaps_corners_without_closing_the_selection() {
        let mut s = VimState::default();
        press(&mut s, "v");
        assert_eq!(last(&mut s, "o"), VimCommand::SwapVisualCorners);
        assert_eq!(s.visual, Some(Visual::Char));
    }

    #[test]
    fn escape_closes_a_visual_selection_without_an_operator() {
        let mut s = VimState::default();
        press(&mut s, "v");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Escape), &Modifiers::default()),
            Some(VimCommand::ExitVisual)
        );
        assert_eq!(s.visual, None);
    }

    #[test]
    fn colon_from_visual_prefills_the_range() {
        let mut s = VimState::default();
        press(&mut s, "v");
        press(&mut s, ":");
        assert_eq!(s.pending_display(), ":'<,'>");
        assert_eq!(
            s.feed(&Key::Named(NamedKey::Enter), &Modifiers::default()),
            Some(VimCommand::Execute("'<,'>".into()))
        );
        // Closing the visual selection once that `Execute` actually runs
        // is `CalcApp::apply_vim_command`'s job (it needs to know what
        // the line parsed to first) — `VimState` on its own leaves
        // `visual` as it was, same as every other command it hands off.
        assert_eq!(s.visual, Some(Visual::Char));

        // A `:` opened from outside visual mode still has no prefix.
        s.visual = None;
        press(&mut s, ":");
        assert_eq!(s.pending_display(), ":");
    }

    #[test]
    fn backspacing_the_colon_prefix_to_empty_closes_the_selection_too() {
        let mut s = VimState::default();
        press(&mut s, "v");
        press(&mut s, ":");
        // "'<,'>" is five characters; the sixth backspace empties the
        // line and should also close the visual selection it opened
        // from.
        let mut last = VimCommand::Pending;
        for _ in 0..6 {
            last = s
                .feed(&Key::Named(NamedKey::Backspace), &Modifiers::default())
                .expect("Backspace is always vim's while the command line is open");
        }
        assert_eq!(last, VimCommand::ExitVisual);
        assert_eq!(s.visual, None);
        assert_eq!(s.pending_display(), "");
    }

    #[test]
    fn shape_visual_selection_widens_to_whole_rows_or_columns() {
        // Char leaves the pair alone.
        assert_eq!(
            shape_visual_selection(Visual::Char, (2, 3), (5, 1), 100, 20),
            ((2, 3), (5, 1))
        );
        // Line spans every column of the two rows, and a repeated call
        // with the already-widened anchor keeps the same start row.
        let (anchor, cursor) = shape_visual_selection(Visual::Line, (2, 3), (5, 1), 100, 20);
        assert_eq!((anchor, cursor), ((2, 0), (5, 19)));
        assert_eq!(
            shape_visual_selection(Visual::Line, anchor, (6, 1), 100, 20),
            ((2, 0), (6, 19))
        );
        // Block spans every row of the two columns, same "repeated call
        // keeps the start column" shape.
        let (anchor, cursor) = shape_visual_selection(Visual::Block, (2, 3), (5, 1), 100, 20);
        assert_eq!((anchor, cursor), ((0, 3), (99, 1)));
        assert_eq!(
            shape_visual_selection(Visual::Block, anchor, (5, 4), 100, 20),
            ((0, 3), (99, 4))
        );
    }

    #[test]
    fn toggle_case_flips_letters_and_leaves_everything_else() {
        assert_eq!(toggle_case("Hello World 123!"), "hELLO wORLD 123!");
        assert_eq!(toggle_case(""), "");
        assert_eq!(toggle_case("Already Mixed"), "aLREADY mIXED");
    }
}

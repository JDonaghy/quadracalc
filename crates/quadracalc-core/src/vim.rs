//! Vim keymap, normal mode over the grid.
//!
//! Two halves, both display-free so they unit-test without a backend:
//!
//! - [`VimState::feed`] turns one key press into at most one
//!   [`VimCommand`], keeping vim's own multi-key state (a count prefix,
//!   a pending `g`/`m`/`'`/`f`/`F`, the `:` command line) between
//!   presses. `None` means "not a vim key": the caller falls through to
//!   the rest of its own key handling (Shift+arrow selection, Ctrl+S,
//!   F2, …).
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
//! GUI shortcut conventions: vim only ever claims plain keys and
//! `Ctrl`-chords, never `Cmd` or `Alt`, so on macOS every `Cmd` shortcut
//! keeps working unchanged. On GTK and Windows, where `Ctrl` is the GUI
//! modifier, the vim chords take priority while the vim keymap is
//! active and no edit is open: `Ctrl-d` (Excel's Fill Down), `Ctrl-f`
//! (Find), `Ctrl-o` (Open), plus `Ctrl-u`/`Ctrl-b`/`Ctrl-i`, which this
//! app doesn't otherwise bind. Each displaced action stays reachable
//! from the menus, the ribbon and the command palette. Every other
//! `Ctrl` chord (`Ctrl-s`, `Ctrl-z`, `Ctrl-c`, …) falls through to the
//! Excel handling unchanged.

use std::collections::HashMap;

use quadraui::{Key, Modifiers, NamedKey};
use serde_json::Value;

use crate::address::Address;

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
    /// The key was vim's, but only changed pending state (a count digit,
    /// a `g` prefix, command-line typing) or was deliberately swallowed
    /// (an unmapped letter must not start a cell edit in normal mode).
    Pending,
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
    marks: HashMap<char, Location>,
    pub(crate) jumps: JumpList,
}

impl VimState {
    /// What the status bar shows of the half-typed command: the
    /// command line (`:B7`), or a count and/or pending prefix (`5`,
    /// `g`, `3m`). Empty when nothing is pending.
    pub(crate) fn pending_display(&self) -> String {
        if let Some(line) = &self.cmdline {
            return format!(":{line}");
        }
        let mut out = self.count.map(|n| n.to_string()).unwrap_or_default();
        match self.prefix {
            Prefix::None => {}
            Prefix::G => out.push('g'),
            Prefix::Mark => out.push('m'),
            Prefix::GoMark => out.push('\''),
            Prefix::Find { forward: true } => out.push('f'),
            Prefix::Find { forward: false } => out.push('F'),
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

    fn reset(&mut self) {
        self.count = None;
        self.prefix = Prefix::None;
    }

    fn take_count(&mut self) -> Option<usize> {
        let count = self.count.take();
        self.prefix = Prefix::None;
        count
    }

    fn motion(&mut self, motion: Motion) -> Option<VimCommand> {
        let count = self.take_count();
        Some(VimCommand::Motion { motion, count })
    }

    /// Feed one key press. `None` means vim doesn't own this key and
    /// the caller should handle it as it would without vim — any half-
    /// typed command is dropped in that case.
    pub(crate) fn feed(&mut self, key: &Key, modifiers: &Modifiers) -> Option<VimCommand> {
        if self.cmdline.is_some() {
            return Some(self.feed_cmdline(key, modifiers));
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
                }
            }
            Key::Named(NamedKey::Escape) => self.cmdline = None,
            Key::Named(NamedKey::Enter) => {
                let line = self.cmdline.take().unwrap_or_default();
                return VimCommand::Execute(line);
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
                self.reset();
                self.cmdline = Some(String::new());
                return VimCommand::Pending;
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

    fn text(&self, row: usize, col: usize) -> &str {
        row.checked_sub(self.top)
            .and_then(|r| self.text.get(r))
            .and_then(|cells| col.checked_sub(self.left).and_then(|c| cells.get(c)))
            .map_or("", String::as_str)
    }

    fn filled(&self, row: usize, col: usize) -> bool {
        !self.text(row, col).is_empty()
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
    fn filled_cells(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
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
                data.text(row, c)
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

/// What a `:` command line asks for.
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
    /// Anything else.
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
    match Address::parse(&cell.replace('$', "")) {
        Some(a) => CmdLine::Goto {
            sheet,
            cell: (a.row as usize, a.col as usize),
        },
        None => CmdLine::Unknown(line.to_string()),
    }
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
        assert_eq!(parse_cmdline("wq"), CmdLine::Unknown("wq".into()));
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
}

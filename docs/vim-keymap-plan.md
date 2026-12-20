# Plan: Excel and vim keymaps for quadracalc

Tracking epic: quadracalc#128 (milestone "Vim keymap"). Upstream epic: quadraui#3575.

## Decisions
- Two keymaps, `excel` and `vim`, switchable at runtime. Startup defaults to Excel; a persisted setting chooses the keymap for the next session. The runtime toggle is session-only.
- Audience: fluent vim users, and people who want to learn vim. Learner support is in scope.
- If something belongs in a quadraui crate, file it upstream and wait. No workarounds, forks or vendored copies.
- The engine is still driven only through `Session::execute` command ids.
- Keymap switching never depends on a chord. Command ids, `:set keymap=...` and a menu item always work; a chord is an ordinary default mapping.
- User key mappings follow vimcode: a list in settings, edited with `:map`, `:unmap` and `:Keymaps`.
- Light and dark themes are a separate issue (#139).

## Phase 0: in-repo groundwork
- #129 Action layer between key handling and the app, no behaviour change.
- #130 Keymap setting, runtime toggle, mode badge.

## Phase 1: upstream (quadraui epic #3575)
- #3392 publish the editor crates (quadracalc is on the crates.io quadraui release).
- #3576 grid domain for the modal engine: design, then implementation issues.
- #3577 ex-core cell and row ranges.
- #3578 per-item search over cells.
- #3579 cell editor and formula bar through the editor `Keymap`.
- #3580 shared keymap switch and user-mapping store.
- #3581 learner widgets: which-key, pending keys, hint line.

## Phase 2: grid vim keymap, after Phase 1
- #131 cell editor and formula bar.
- #132 normal-mode navigation, counts, marks, jumplist.
- #133 operators, registers, dot-repeat, macros.
- #134 Visual modes.
- #135 `:` command line and omnibar.
- #136 `/` search.
- #140 user key mappings.

## Phase 3: polish
- #137 learner support: which-key, hints, vim equivalents, `:tutor`.
- #138 chrome under the vim keymap: ribbon and menu hidden by default.

## Follow-ups in other repos
- vimcode#2307 and quadpad#50 adopt the shared switch and mapping store; vimcode is the reference implementation.

## Risks
- Phase 2 waits on Phase 1, and #3576 is the largest decision.
- The editor crates are git-only until #3392 lands.
- Type-to-edit in the Excel keymap conflicts with vim normal mode, so the keymaps stay strictly separate.
- Terminals send Alt+key as `Esc` then the key, so no TUI default binding may start with `Esc`.

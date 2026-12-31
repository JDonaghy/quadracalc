//! [`CalcApp`]: GridCraft session + view state, implemented as a quadraui
//! [`AppLogic`] so every runner (TUI, GTK, macOS, Windows) can drive it.
//!
//! Reading the engine takes `&mut Session` (everything goes through
//! `Session::execute`), but `AppLogic::render` only gets `&self`. So the app
//! refreshes a [`View`] — the visible block of cell texts (already built
//! into a quadraui [`CellGrid`]) plus the active cell's details — whenever
//! the viewport or the cursor could have moved (`setup` and every
//! `handle`), and `render` only reads [`CalcApp::view`]. Painting goes
//! through `ScreenLayout`, quadraui's canonical path, which is also what
//! makes the screen visible to the accessibility tree and agents.
//!
//! The grid itself is [`CellGrid`] — quadraui's spreadsheet primitive
//! (quadraui#2732), a widget-contract [`Interactive`] widget reached
//! through `Surface::Widget` rather than a bespoke `Surface::CellGrid`
//! variant (quadraui#2918/#2920). It owns cursor/selection/scroll/
//! frozen-pane/in-progress-edit state as plain fields a host rebuilds
//! every frame; this app owns cell content and reads only the window
//! [`CellGrid::layout`] reports is on screen, never the whole sheet.
//! `Interactive::handle` only ever has `&self` (see that trait's own
//! doc), so every navigation/edit outcome comes back as a
//! [`CellGridEvent`] for [`CalcApp::apply_grid_event`] to write onto
//! `self.grid`'s fields, rather than the grid mutating itself in place —
//! `Self::dispatch_to_grid` is this app's own hand-rolled routing into
//! it, mirroring quadraui's own `examples/common/cell_grid_demo.rs`.

use gridcraft_engine::catalog::CATALOG;
use gridcraft_engine::{Session, UiRequest};
use quadraui::control::{CommandError, CommandRegistry, CommandSpec};
use quadraui::interactive::SubTarget;
use quadraui::primitive::{LayoutCtx, Primitive, Size, Units};
use quadraui::primitives::cell_grid::{
    CellEditKeymap, CellEditMode, CellEditState, KeymapEditSlot,
};
use quadraui::primitives::context_menu::{ContextMenuEvent, ContextMenuState};
use quadraui::primitives::text_field::{TextFieldAction, TextFieldState};
use quadraui::{
    AppLogic, AppMenu, AppMenuEvent, AppMenuState, Backend, ButtonMask, Cell, CellGrid,
    CellGridEvent, CellGridHit, CellGridPrimitiveLayout, CellGridState, Chart, Color, ContextMenu,
    ContextMenuItem, DrawsPrimitives, EditOp, EventCx, EventHost, FileDialogOptions,
    FindReplaceEvent, FindReplaceField, Handled, Interactive, Key, KeyEvent, ListViewHit,
    Modifiers, MouseButton, NamedKey, Point, PointerKind, PointerShape, Reaction, Rect,
    RoutedEvent, ScreenLayout, SidebarPanelHit, StatusBar, StatusBarSegment, StyledText, Surface,
    TabBar, TabBarHit, TextField, Toolbar, ToolbarButton, ToolbarHit, ToolbarHoverTracker,
    ToolbarItemKind, ToolbarLayout, UiEvent, WidgetId, resolve_bar_height,
};
use quadraui_text::{Key as TextKey, Modifiers as TextModifiers};
use serde_json::{Value, json};

use crate::action::Action;
use crate::address::{Address, column_label};
use crate::agent;
use crate::cell_style;
use crate::chart_view;
use crate::clipboard;
use crate::file_backstage::{self, Backstage, NavItem};
use crate::find::{self, FindBar};
use crate::format_picker::{self, FormatPicker, PickerOutcome};
use crate::formula_bar::{self, Bands};
use crate::function_picker::{self, FunctionPicker, Outcome as FunctionPickerOutcome};
use crate::keymap::{self, Keymap};
use crate::menu;
use crate::palette::{CommandPalette, Outcome as PaletteOutcome};
use crate::param_prompt::{self, ParamPrompt, PromptOutcome};
use crate::point_mode::{self, PointSession};
use crate::quit_dialog::{QuitDialog, QuitOutcome};
use crate::ribbon;
use crate::search::{self, ResultsList, SearchQuery};
use crate::sheet_view::SheetView;
use crate::sheets;
use crate::sidebar::{self, Sidebar};
use crate::titlebar;
use crate::ui_requests;
use crate::user_keymaps::{
    self, BufferOutcome, KeymapsBuffer, MapMode, MappingTable, Resolution, Rhs,
};
use crate::vim::{
    self, Axis, CmdLine, LastChange, Location, Motion, MotionCtx, Occupancy, RegisterSnapshot,
    VimCommand, VimState, Visual, VisualOp,
};

/// Rows in the demo sheet — far more than any terminal or window shows at
/// once, so scrolling to a distant row exercises `CellGrid`'s own
/// two-axis virtualisation rather than anything this app does.
const ROW_COUNT: usize = 10_000;
/// Columns in the demo sheet, likewise wider than any viewport.
const COL_COUNT: usize = 50;

/// The background tint `CalcApp::refresh` paints over whichever cell(s)
/// a live keyboard point-mode session (`CalcApp::point_mode_bounds`)
/// currently points at, and `View::status_surface`'s own "Point" status
/// bar segment reuses for its background — a plain `CellStyle::bg`
/// override, since `quadraui::CellGrid` has no outline/marquee
/// primitive of its own to paint a range border with yet (future
/// quadraui work).
const POINT_TINT: Color = Color::rgb(40, 70, 110);

/// `CalcApp::refresh`'s own tint for every cell `self.search_hits`
/// currently lists — the vim keymap's `/`/`?`/`n`/`N`/`*`/`#` search,
/// vim's own `'hlsearch'`. A warm, amber tint rather than `POINT_TINT`'s
/// cool blue, so the two never read as the same kind of highlight on a
/// cell that happens to be both a search hit and point-mode's target.
const SEARCH_TINT: Color = Color::rgb(110, 90, 20);

pub struct CalcApp {
    session: Session,
    grid: CellGrid,
    /// [`CellGrid`]'s own [`Interactive::State`] — the in-progress
    /// mouse-drag anchor, the one piece of interaction state with no
    /// `CellGrid` field of its own (see that type's own doc).
    grid_state: CellGridState,
    /// Last engine error, shown in the status bar until the next action.
    error: Option<String>,
    view: View,
    /// The last title `refresh` actually wrote through `backend.window()`
    /// — skips the OSC 0/2 write (TUI) or native title-set call on every
    /// frame when nothing changed, since `refresh` runs on every cursor
    /// move, not just the `cell.set`/save calls that can change it.
    last_title: Option<String>,
    /// Whether the formula bar — rather than the grid's own in-cell
    /// editor — currently owns the in-progress edit's caret. Always
    /// `false` when no edit is active; set by a click on the formula
    /// bar, cleared the moment that edit commits or cancels (from
    /// either the bar or the grid), since both end the one shared edit
    /// `CellGrid::editing` tracks.
    formula_focused: bool,
    /// Set for the span of one [`Self::apply_grid_event`] call when a
    /// just-rejected [`CellGridEvent::CellEditCommitted`] restores the
    /// edit and the cursor onto the rejected cell — read and cleared by
    /// the [`CellGridEvent::Navigated`] [`CellGrid::handle`] emits
    /// alongside that same commit (see that event's own doc), so the
    /// move it carries never overwrites the restore.
    suppress_navigation: bool,
    /// The command palette's state while it's open (Ctrl+Shift+P, or
    /// `:` on a TUI-shaped backend); `None` the rest of the time. While
    /// `Some`, `handle` routes every event to it instead of the grid.
    palette: Option<CommandPalette>,
    /// Open while a Home-menu command that needs a parameter this app
    /// can't supply up front (a font name/size, a fill/font color, a
    /// border preset, a number format) is being picked — opened by
    /// `PaletteOutcome::Pick` in place of running that command
    /// directly. Modal exactly like `palette`: every event routes here
    /// instead of the grid while `Some`.
    format_picker: Option<FormatPicker>,
    /// Open while the Formulas tab's searchable function list is up
    /// (`formulas.insertFunction`, or a Function Library category —
    /// `function_picker::has_picker`) — opened by `PaletteOutcome::PickFunction`
    /// in place of running that id directly. Modal exactly like `palette`
    /// and `format_picker`: every event routes here instead of the grid
    /// while `Some`.
    function_picker: Option<FunctionPicker>,
    /// The `:Keymaps` buffer (`user_keymaps::KEYMAPS_EDIT`) while it's
    /// open: the user mapping table as editable text. Modal exactly like
    /// `palette`: every event routes here instead of the grid while
    /// `Some`.
    keymaps_buffer: Option<KeymapsBuffer>,
    /// Open while a catalog command whose only missing parameter
    /// `crate::param_prompt` can supply (a sheet rename, a column
    /// width, …) is being collected — opened by `PaletteOutcome::Prompt`
    /// or the equivalent menu dispatch in `run_command_id`, in place of
    /// running that command directly. Modal exactly like `palette`,
    /// `format_picker` and `function_picker`: every event routes here
    /// instead of the grid while `Some`.
    param_prompt: Option<ParamPrompt>,
    /// "Level 2" app commands an MCP client (or `quadraui::control::cli`)
    /// drives this app with — see `crate::agent`'s module doc. Swapped
    /// out for the duration of each `run_command` call per
    /// `CommandRegistry::run`'s own documented dance, then swapped back.
    commands: CommandRegistry<CalcApp>,
    /// Set by `run_command` on a successful Level 2 command, since that
    /// call has no `&mut dyn Backend` to refresh `view` with on the
    /// spot the way `handle` does. `tick` is the next hook that *does*
    /// get a backend, so it refreshes here instead — see that impl's
    /// own comment.
    agent_refresh_pending: bool,
    /// Every sheet's own `CellGrid` cursor/selection/scroll, so switching
    /// sheets and back restores exactly where the user left off — see
    /// `crate::sheets`'s module doc for why this lives here rather than
    /// in the engine.
    sheet_cursors: sheets::SheetCursors,
    /// The sheet-tabs strip's own scroll offset — the app's half of the
    /// `TabBar` backend contract (`quadraui::TabBar::layout`'s doc): the
    /// bar's `scroll_offset` field is only ever an *input*, and the
    /// caller must write back whatever the backend resolves it to each
    /// frame (`refresh` does this), or the active tab silently scrolls
    /// off the strip the first time the sheet labels overflow the bar's
    /// width.
    tab_scroll: usize,
    /// The right-hand Name Manager sidebar's open/selected state — see
    /// `crate::sidebar`'s module doc. Closed by default.
    sidebar: Sidebar,
    /// The classic menu bar — `quadraui`'s `AppMenu` widget, driven
    /// with raw events through `AppMenu::handle_ui_event`, which keeps
    /// the open/highlight view on the descriptor and the open dropdown
    /// on the modal stack; `crate::menu::menus` rebuilds its `MenuDef`s
    /// from the engine's own command catalog every `refresh`, so e.g.
    /// "Undo" greys out the moment there's nothing left to undo.
    app_menu: AppMenu,
    /// Every menu, as `menu::menus_for` last built them. `app_menu` holds a
    /// reduced copy while the ribbon shows in an in-window bar; the native
    /// bar reduces from this one so a stale reduction is never reduced twice.
    full_menus: Vec<quadraui::MenuDef>,
    /// [`AppMenu`]'s own [`Interactive::State`] — the open dropdown's
    /// type-ahead buffer.
    app_menu_state: AppMenuState,
    /// Zebra-stripe the grid's body rows ([`CellGrid::striped`]). On by
    /// default; a workbook has no setting of its own for it.
    striped: bool,
    /// Explicit opt-in for Nerd Font icon glyphs (`menu::NERD_FONT_GLYPHS`,
    /// View › Nerd Font Glyphs) — an app setting with no catalog
    /// counterpart, toggled by `run_command_id` the same way `striped` is.
    /// The resolved value: `refresh` sets it every frame from
    /// [`Self::nerd_font_override`], else from the backend's shape: on for
    /// a pixel backend (GTK/macOS/Windows each bundle the codicon font,
    /// so ribbon icons always paint), off for a terminal, where an
    /// unconfigured SSH session should be assumed glyph-less (lazygit's
    /// and yazi's own precedent). `refresh` then drives
    /// `Backend::set_nerd_fonts` from it on every backend, so this flag,
    /// not the backend's own default, decides whether any glyph-resolving
    /// widget shows the glyph or its plain-text fallback.
    nerd_font_glyphs: bool,
    /// What View › Nerd Font Glyphs last set; `None` until the user
    /// toggles it, so the backend-shaped default applies.
    nerd_font_override: Option<bool>,
    /// Whether the window was created with a client-side title bar (macOS
    /// `RunConfig::with_client_side_titlebar`): the app then owns the top
    /// row beside the traffic lights and paints its quick-access icon
    /// row there (`crate::titlebar`). Set once by the binary.
    client_titlebar: bool,
    /// Whether the ribbon (`crate::ribbon` builds its view tree; nothing
    /// paints it yet) should show expanded, from `menu::RIBBON_VISIBLE`
    /// (View › Ribbon). `None` until the user explicitly toggles it —
    /// `refresh` then falls back to `Self::default_ribbon_visible` every
    /// frame, collapsed on a narrow/short TUI viewport, rather than
    /// pinning a value computed once against whatever size the window
    /// happened to be at startup. `Some` once toggled, same as `striped`:
    /// the user's explicit choice persists regardless of viewport size
    /// from then on.
    ribbon_visible: Option<bool>,
    /// Which keyboard layer `Self::keymap`/`Self::apply_action` resolve
    /// a key chord through this session — `menu::KEYMAP_TOGGLE` (View ›
    /// Vim Keymap, and the command palette, see `crate::palette`'s own
    /// `extra_entries`) flips it through `run_command_id`. `Keymap::
    /// Excel` on every `Self::new`, on purpose, same reasoning as
    /// `recent_store`'s own doc: this field is only ever changed through
    /// `Self::set_keymap`, which each binary's `main()` also calls once
    /// at startup with whatever `crate::keymap`'s own settings file last
    /// held (`Self::default_keymap_setting_path`/`Self::
    /// load_keymap_setting`), before the first `setup`/`handle` call,
    /// exactly like `recent_store`'s own opt-in. Every user-initiated
    /// switch — `menu::KEYMAP_TOGGLE` and `:set keymap=`/`:set km=` —
    /// goes through `Self::switch_keymap` instead, which also persists
    /// the change to `keymap_setting_path` so the *next* session starts
    /// in it too.
    keymap: Keymap,
    /// Where `Self::switch_keymap` persists `keymap` as the startup
    /// default — `None` (`Self::new`'s own default) disables persistence
    /// entirely, the same "explicit opt-in" shape as
    /// `user_mappings_path`. Each of this workspace's four binaries
    /// calls `Self::set_keymap_setting_path` once at startup with
    /// `Self::default_keymap_setting_path`.
    keymap_setting_path: Option<std::path::PathBuf>,
    /// Vim normal mode's own state between key presses — a count, a
    /// pending prefix, the `:` command line, marks and the jumplist.
    /// Only read while `keymap` is `Keymap::Vim` (see `crate::vim`).
    vim: VimState,
    /// Set while `c` has cleared the cursor cell and opened it for
    /// editing — `CellEditCommitted`'s own handler reads this to decide
    /// whether to record a `LastChange::ChangeCell` for `.`, then always
    /// clears it, committed or not.
    vim_pending_change: bool,
    /// `@`'s own recursion guard: a macro that plays itself (directly or
    /// through another one) stops here instead of overflowing the
    /// stack.
    vim_macro_depth: usize,
    /// `@`'s own total-work guard, set once per top-level `@` and
    /// decremented on every key any depth of that replay dispatches —
    /// unlike `vim_macro_depth`, this bounds the branching a
    /// self-recursive macro (`qa@a@aq` doubles its own work every
    /// level) can do before `Self::vim_play_macro` gives up, not just
    /// how deep it can nest.
    vim_macro_keys_left: usize,
    /// User key mappings (`:map`/`:unmap`, issue #140) — quadraui's own
    /// shared table (`crate::user_keymaps`' own module doc), resolved
    /// against every grid key press (`Self::route_to_user_mappings`)
    /// ahead of `Self::route_to_vim`/`Self::keymap`, the same "mappings
    /// win over the active keymap" precedence `quadraui::app::
    /// EditorWidget::dispatch_key` follows. Empty (`Self::new`'s own
    /// default) means every key behaves exactly as if this table didn't
    /// exist at all — see `Self::route_to_user_mappings`'s own doc.
    mappings: MappingTable,
    /// Where `:map`/`:unmap` persist `mappings` — `None` (`Self::new`'s
    /// own default) disables persistence entirely, same "explicit
    /// opt-in" shape as `recent_store`. Each of this workspace's four
    /// binaries calls `Self::set_user_mappings_path` once at startup
    /// with `Self::default_user_mappings_path`.
    user_mappings_path: Option<std::path::PathBuf>,
    /// A growing chord of keys not yet resolved against `mappings` —
    /// `Self::route_to_user_mappings`'s own doc.
    pending_mapping_keys: Vec<(TextKey, TextModifiers)>,
    /// The [`MapMode`] `pending_mapping_keys` was buffered under.
    /// `Self::route_to_user_mappings` clears both (and restarts from
    /// just the newest key) whenever the active mode has changed since
    /// the last one, so a mapping can never span, say, leaving an edit.
    pending_mapping_mode: Option<MapMode>,
    /// Set for the duration of a mapping's own `Rhs::Keys` replay, or of
    /// replaying a buffered chord that turned out to match nothing
    /// (`Self::route_to_user_mappings`'s `Resolution::None` arm) —
    /// `Self::dispatch_key_bypassing_mappings`'s own guard, so neither
    /// kind of replay can resolve into a second mapping (the same
    /// `nnoremap`-only rule `quadraui_editor::keymap::mapping`'s own
    /// module doc describes for why `Rhs::Keys` itself never recurses).
    bypassing_user_mappings: bool,
    /// Which ribbon tab's `Toolbar` `render` paints below the tab strip
    /// — `None` until the user clicks a different tab, same shape as
    /// `ribbon_visible`. `Self::resolved_ribbon_active_tab` is the one
    /// place that falls this back to `self.view.ribbon_tabs`'s first tab
    /// whenever this names a tab that no longer exists (or hasn't been
    /// picked yet), so every other reader can assume it already agrees
    /// with what's on screen.
    ribbon_active_tab: Option<&'static str>,
    /// Which ribbon button, if any, a plain (no mouse button held)
    /// `MouseMoved` last landed on — tracked by `handle`'s own ribbon
    /// hover arm using quadraui's `compose::ToolbarHoverTracker` rather
    /// than a hand-rolled `Option<WidgetId>` + equality check. Hover is
    /// enhancement-only here: nothing in `handle`'s own ribbon click
    /// routing reads this field, so a terminal that never reports bare
    /// pointer motion (`JDonaghy/quadraui#3254`) loses nothing but the
    /// highlight — see issue #98 for the keyboard-only fallback this
    /// deliberately doesn't gate on.
    ribbon_hover: ToolbarHoverTracker,
    /// Pointer hover over the title-bar icon row (#177), same tracker the
    /// ribbon uses.
    title_hover: ToolbarHoverTracker,
    /// The ribbon's own keyboard cursor (issue #98) — `None` whenever
    /// the ribbon doesn't hold keyboard focus, so every mouse-driven
    /// ribbon interaction (clicking a tab or a button) and every
    /// shortcut elsewhere in `handle` keeps working exactly as before
    /// this field existed. F6 (outside an active edit) sets it to
    /// [`RibbonFocus::Tab`] on the active tab, mirroring `self.app_menu`'s
    /// own "closed until summoned" shape; Escape, or running a button's
    /// command, is the only thing that can clear the `Button` variant
    /// back out — see `Self::handle_ribbon_key` for the one place that
    /// reads and writes this.
    ribbon_focus: Option<RibbonFocus>,
    /// The find/replace panel while it's open — see `crate::find`.
    find: Option<FindBar>,
    /// The open find panel's matches on the active sheet, in reading
    /// order, recomputed whenever the query, its options or the sheet
    /// change.
    find_hits: Vec<(usize, usize)>,
    /// The vim keymap's own `/`/`?`/`n`/`N`/`*`/`#` search: every cell
    /// `VimState::last_search`'s pattern currently matches, recomputed
    /// each time one of those commands runs (`crate::search::hits`) —
    /// see that module's own doc for why it's a different matcher from
    /// `find_hits` above despite the same `(row, col)` shape. Painted
    /// as `SEARCH_TINT` by `Self::refresh` until the next search
    /// replaces it; there is no `:nohlsearch` yet to clear it early.
    /// These are always the sheet active at the moment the search ran
    /// (`search_hits_sheet` says which) — `Self::refresh` only paints
    /// them while that sheet is still the one on screen, so switching
    /// sheets never carries one sheet's matches onto another's grid the
    /// way real vim's `'hlsearch'` never crosses buffers either.
    search_hits: Vec<(usize, usize)>,
    /// The sheet `search_hits` was computed against — see that field's
    /// own doc.
    search_hits_sheet: String,
    /// `:copen`'s results list while it's open — see `crate::search::
    /// ResultsList` and `Self::handle_search_results_event`.
    search_results: Option<ResultsList>,
    /// The grid's right-click (or Shift+F10) menu while it's open, and
    /// the box it was placed in.
    context_menu: Option<(ContextMenu, Rect)>,
    /// [`ContextMenu`]'s own [`Interactive::State`] — its type-ahead
    /// buffer.
    context_menu_state: ContextMenuState,
    /// Wheel travel not yet turned into whole rows/columns, so a
    /// trackpad's sub-row deltas add up instead of being dropped or each
    /// rounded up to a full row.
    wheel_carry: (f32, f32),
    /// The formula bar's own [`TextField`] state — its caret and a
    /// pointer drag in progress — while the formula bar owns the edit.
    formula_state: TextFieldState,
    /// The Save/Don't Save/Cancel confirmation while it's open — asked
    /// before discarding a dirty workbook, whether that's Ctrl/Cmd+Q,
    /// File › Quit, `UiEvent::WindowClose`, or the engine's own
    /// `Dialog("saveChanges", ..)` request (see `crate::quit_dialog`'s
    /// module doc and [`CalcApp::request_quit`]). Modal exactly like
    /// `palette`: every event routes here instead of the grid while
    /// `Some`.
    quit_dialog: Option<QuitDialog>,
    /// The dirty books still to ask about after `quit_dialog` resolves,
    /// in `Session::window_list` order, each as (document uid, display
    /// title) — `Self::advance_quit` pops the next one and opens a fresh
    /// `QuitDialog` for it. Only `Self::request_quit`'s own multi-book
    /// sweep ever puts more than zero books in here; `file.close`/
    /// `window.close`'s single-book `QuitThen::Reissue` flow leaves it
    /// empty, since the book they ask about is already the active one.
    quit_queue: Vec<(u64, String)>,
    /// The document uid `quit_dialog` is currently asking about, so
    /// `QuitOutcome::Save` can `window.activate` it before calling
    /// `Self::save` — which only ever acts on `self.session`'s active
    /// document — when it isn't already the active one.
    quit_current_doc: Option<u64>,
    /// What finishes once `quit_dialog` and `quit_queue` are both
    /// resolved and empty.
    quit_then: QuitThen,
    /// Set by `Self::close_or_confirm` right before the `execute` that
    /// may have queued the engine's own `Dialog("saveChanges", ..)`
    /// request, so `crate::ui_requests::drain`'s own `"saveChanges"` arm
    /// knows to re-run this `file.close`/`window.close` call with
    /// `force: true` once the `QuitDialog` it opens resolves, rather
    /// than ending the whole process the way a lone confirmation with no
    /// such context (`Self::open_quit_dialog`) still does.
    pending_close_reissue: Option<(String, Value)>,
    /// A live keyboard point-mode session — `Some` from the
    /// first arrow/Shift+arrow/PageUp/PageDown that `point_mode::
    /// is_point_position` claims until a non-arrow key ends it. See
    /// `crate::point_mode`'s own module doc; this app only routes.
    point_mode: Option<point_mode::PointSession>,
    /// Set whenever an edit opens under `Keymap::Vim`, and cleared by
    /// [`Self::flush_vim_insert`], which feeds the grid's vim session an
    /// `i` right before the next key reaches it. `CellGrid`'s keymap
    /// session always opens in vim's Normal mode, but every way this app
    /// opens an edit (typing over a cell, F2, a double-click, a
    /// formula-bar click) means "start typing here", so the session is
    /// put in Insert mode at whatever the caret is by then (a
    /// formula-bar click may already have moved it). Deferred to the next
    /// key rather than sent on the spot, so a click that places the caret
    /// before that key still decides where Insert starts.
    vim_insert_pending: bool,
    /// The File backstage's open/selected state — `Some` from a click
    /// (or Alt+F) on the File menu, in place of that menu's own
    /// dropdown, until Back/Escape or a nav-rail/card/recent click
    /// closes it again. See `crate::file_backstage`'s own module doc.
    /// Modal exactly like `quit_dialog`: every event routes here
    /// instead of the grid while `Some`, and the whole sheet view is
    /// hidden rather than painted underneath it.
    backstage: Option<Backstage>,
    /// Where [`file_backstage::record_recent`]/[`file_backstage::load_recent`]
    /// persist the "Recent" MRU list — `None` disables it outright
    /// (always "No recent workbooks yet.", and `open_path`/`save_as`
    /// skip the write entirely). `None` in every `CalcApp` [`Self::new`]
    /// builds, on purpose: this struct has no way to tell a throwaway
    /// `CalcApp` built by a unit test or a fixture apart from one a real
    /// binary's `main()` is about to hand to `quadraui::{tui,gtk,macos,
    /// win}::run`, so persistence has to be an explicit opt-in rather
    /// than a default every caller must remember to opt back *out* of.
    /// [`Self::set_recent_store_path`] is that opt-in — each binary's own
    /// `main()` calls it once at startup with
    /// [`Self::default_recent_store_path`]; a test that wants a working
    /// "Recent" list (only the file-backstage conformance scenario does)
    /// points it at a scratch file instead.
    recent_store: Option<std::path::PathBuf>,
}

/// What finishes once every pending `CalcApp::quit_dialog`/
/// `CalcApp::quit_queue` book has been asked about — set alongside
/// whichever `QuitDialog` started the sequence, and read back by
/// `CalcApp::advance_quit` once it's empty.
enum QuitThen {
    /// Exit the whole process — `CalcApp::request_quit`'s own path
    /// (Ctrl+Q, File › Quit, the window manager's close button), which
    /// asks about every dirty book (`CalcApp::dirty_books`) before it
    /// does.
    Quit,
    /// Re-run `id` with `force: true` merged into `params` now that the
    /// one dirty book it paused on is resolved — `file.close`/
    /// `window.close`'s own `Dialog("saveChanges", ..)` request,
    /// surfaced through `CalcApp::close_or_confirm` and
    /// `crate::ui_requests::drain`.
    Reissue { id: String, params: Value },
}

/// Where the ribbon's own keyboard cursor sits — [`CalcApp::ribbon_focus`]'s
/// payload (issue #98). The two regions a mouse click can already land
/// on (`CalcApp::handle`'s own ribbon arm: the tab strip, or the active
/// tab's `Toolbar`) each get their own index space, since they're
/// different widgets with different lengths; `Self::handle_ribbon_key`
/// is the one place that moves between them (Down/Up) or within one
/// (Left/Right/Tab/Shift+Tab).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RibbonFocus {
    /// Index into `self.view.ribbon_tabs` the tab strip's own cursor
    /// sits on — not necessarily `self.ribbon_active_tab`'s own index,
    /// though every move here re-resolves `ribbon_active_tab` to match
    /// (Left/Right previews a tab's `Toolbar` live, the same way a
    /// mouse click already does).
    Tab(usize),
    /// Id of the button, within the active tab's own `ribbon::toolbar(..)`
    /// output, the toolbar's own cursor sits on — always one of
    /// `ribbon::focus_stops`' own entries. A `WidgetId`, not a
    /// `Toolbar::buttons` index: every ribbon button lives nested inside
    /// one of that `Toolbar`'s own `ToolbarButton::Group`s (see
    /// `crate::ribbon::toolbar`'s own doc), which has no
    /// `Toolbar::focused_index` slot of its own to land on.
    Button(WidgetId),
    /// Id of a button in the title-bar icon row (`crate::titlebar`), reached
    /// by F6 when the ribbon is hidden, or Up from the ribbon's tab strip.
    Title(WidgetId),
}

/// The backstage's own resolved layout: the left nav rail, and the
/// content pane's rows stacked top to bottom. `CalcApp::render_backstage`
/// paints every rect here and `CalcApp::handle_backstage_event`
/// hit-tests the exact same ones, so a click can never land on geometry
/// that frame didn't actually draw — the same discipline
/// `CalcApp::ribbon_rects` already follows for the ribbon.
struct BackstageLayout {
    nav: Rect,
    title: Rect,
    new_label: Rect,
    cards: Rect,
    recent_label: Rect,
    recent: Rect,
}

/// Everything `render` needs, rebuilt after every command or cursor move.
#[derive(Debug, Clone, Default)]
pub struct View {
    /// The fully-built grid for this frame — geometry plus the windowed
    /// cell text the engine supplied for exactly the rows/columns
    /// `CellGrid::layout` reported as visible. `None` only before the
    /// first `setup`/`handle` call ever runs.
    pub grid: Option<CellGrid>,
    /// This frame's sheet tabs — the engine's own sheet list, rebuilt by
    /// `crate::sheets::tab_bar` on every `refresh`. `None` only before
    /// the first `setup`/`handle` call ever runs, same as `grid`.
    pub tab_bar: Option<TabBar>,
    /// This frame's Name Manager rows (`formulas.nameManager`) —
    /// re-fetched on every `refresh` while `CalcApp`'s own `sidebar` is
    /// open, left empty while it's closed so a closed sidebar never
    /// pays for a query nothing is showing.
    pub sidebar_names: Vec<sidebar::NameEntry>,
    /// The cursor's address, or `top:bottom` range notation for a
    /// multi-cell selection.
    pub selection_label: String,
    /// Excel's own bottom-right status-bar summary for the current
    /// selection — `Average: … Count: … Sum: …` when the selection has at
    /// least one number, or just `Count: …` for a non-numeric selection
    /// (text/formulas-as-text/empty), same fallback Excel uses. Empty
    /// when the selection has no non-empty cells at all, so
    /// `status_surface` paints nothing rather than a bare `Count: 0`.
    pub selection_stats: String,
    /// What the user typed into the cursor cell: the formula for a
    /// formula cell.
    pub active_input: String,
    /// The engine's displayed text for the cursor cell.
    pub active_text: String,
    /// This frame's formula bar — mirrors `active_input` when no edit is
    /// in progress, or the live edit buffer while one is (see
    /// `formula_bar::build_field`).
    pub formula: TextField,
    pub error: Option<String>,
    /// What the keyboard is driving right now — the status bar's mode
    /// badge and the key hints beside it follow it.
    pub mode: Mode,
    /// This session's active keymap (`CalcApp::keymap`) — `Mode::badge`
    /// reads it to pick Excel's own badge words or vim's mode names.
    pub keymap: Keymap,
    /// Whether the current selection spans more than one cell, or a
    /// visual selection (`crate::vim::VimState::visual`) is open even
    /// on a single cell (the instant `v`/`V`/`Ctrl-v`/`gV` is pressed,
    /// before any motion widens it) — carried through so `Mode::badge`
    /// can show vim's own `VISUAL` without recomputing
    /// `grid.selection_bounds` itself. Meaningless (and unread) outside
    /// `Keymap::Vim`.
    pub selection_is_range: bool,
    /// Whether this frame is for a terminal, where `:` opens the palette.
    pub tui_shaped: bool,
    /// The active sheet's charts (`crate::chart_view::charts`), resolved
    /// fresh on every `refresh` — empty when it has none, which is also
    /// what tells [`CalcApp::grid_rect`] and [`View::screen`] not to
    /// carve out a chart panel at all. See `crate::chart_view`'s module
    /// doc for why this is a quadraui [`Chart`] already resolved to
    /// plain numbers, not the engine's own `Chart` model.
    pub charts: Vec<Chart>,
    /// This frame's ribbon model (`crate::ribbon::ribbon_tabs`),
    /// classified against the engine's current state exactly like
    /// `CalcApp::app_menu`'s own `menu::menus_for` rebuild — every
    /// catalog placement, not just `crate::menu::TABS`'s curated subset,
    /// so a contextual tab (Developer, …) still shows up here. Rebuilt
    /// unconditionally every `refresh`, whether or not the ribbon is
    /// currently visible, the same "cheap enough to always pay for" call
    /// the menu bar already makes.
    pub ribbon_tabs: Vec<crate::ribbon::RibbonTabView>,
    /// The window title (`Self::window_title`) the title row paints.
    pub title: String,
    /// Which of the title row's buttons the engine currently allows.
    pub title_availability: crate::titlebar::Availability,
    /// Whether a keyboard point-mode session (`crate::point_mode`) is
    /// live this frame — the status bar's "Point" word, shown alongside
    /// (not instead of) its own Enter/Edit indicator, since point mode
    /// only ever runs on top of `CellEditMode::Enter`.
    pub pointing: bool,
    /// The vim keymap's half-typed command (`5`, `g`, `:B7`), shown in
    /// the status bar beside the mode badge. Empty when nothing is
    /// pending, and always empty under the Excel keymap.
    pub vim_pending: String,
}

/// What the keyboard is driving, as the status bar names it.
/// The rungs of the ribbon's degrade ladder; see `CalcApp::ribbon_tier`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RibbonTier {
    Full,
    Compact,
    Hidden,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Mode {
    /// Moving around the grid.
    #[default]
    Ready,
    /// An in-progress cell edit, in the cell or the formula bar.
    Edit,
    /// The find/replace panel has the keyboard.
    Find,
}

impl Mode {
    /// The status bar's own badge text for this mode under `keymap` —
    /// Excel's own words for `Keymap::Excel`, or vim's own mode names
    /// for `Keymap::Vim`:
    /// `Ready` becomes `NORMAL` (or `VISUAL` once `is_range` — a
    /// multi-cell selection, vim's own "visual mode" shape — is true),
    /// `Edit` becomes `INSERT`, and `Find` (the find/replace panel
    /// having the keyboard, vim's own `/` search) becomes `COMMAND`.
    /// `is_range` only ever changes anything under `Keymap::Vim`: Excel
    /// has no equivalent of vim's visual mode, so a range selection
    /// still just reads `READY` there, same as it always has.
    fn badge(self, keymap: Keymap, is_range: bool) -> &'static str {
        match (keymap, self) {
            (Keymap::Excel, Mode::Ready) => " READY ",
            (Keymap::Excel, Mode::Edit) => " EDIT ",
            (Keymap::Excel, Mode::Find) => " FIND ",
            (Keymap::Vim, Mode::Ready) if is_range => " VISUAL ",
            (Keymap::Vim, Mode::Ready) => " NORMAL ",
            (Keymap::Vim, Mode::Edit) => " INSERT ",
            (Keymap::Vim, Mode::Find) => " COMMAND ",
        }
    }

    /// The keys worth knowing in this mode under `keymap` — the status
    /// bar's help line, longest first: the status bar shows the first
    /// that fits. `tui` picks the terminal's own palette key (`:`) over
    /// the chord every backend accepts. Under `Keymap::Vim` the Excel
    /// chords (`F2`, `Ctrl+F`) are the wrong thing to advertise, so
    /// Ready/Edit get vim's own lines instead — `is_range` (a
    /// multi-cell selection, which that keymap's badge reads as VISUAL)
    /// picks between the NORMAL and VISUAL ones. Find is the same panel
    /// under either keymap.
    fn hints(self, keymap: Keymap, is_range: bool, tui: bool) -> &'static [&'static str] {
        match (keymap, self) {
            (Keymap::Vim, Mode::Ready) if is_range => &[
                " hjkl extend · y yank · d delete · c change · Esc cancel · : commands ",
                " hjkl extend · y yank · d delete · Esc cancel ",
                " y yank · d delete · Esc cancel ",
            ],
            (Keymap::Vim, Mode::Ready) => &[
                " hjkl move · i/a/c edit · v select · dd delete row · u undo · / find · : commands ",
                " hjkl move · i/a/c edit · v select · / find · : commands ",
                " hjkl move · c edit · : commands ",
            ],
            // The cell editor opens in Insert, where `Esc` only steps back
            // to its own Normal mode (see the `vim_cell_editor_runs_normal_
            // mode_commands` scenario), so "cancel" would be a lie.
            (Keymap::Vim, Mode::Edit) => &[
                " Enter commit · Esc normal mode · Tab next ",
                " Enter commit · Esc normal ",
            ],
            (_, Mode::Ready) if tui => &[
                " F2 edit · Ctrl+F find · : commands · Alt+H menu · Ctrl+Q quit ",
                " F2 edit · ^F find · : cmds · ^Q quit ",
            ],
            (_, Mode::Ready) => &[
                " F2 edit · Ctrl+F find · Ctrl+Shift+P commands · Ctrl+Q quit ",
                " F2 edit · Ctrl+F find · Ctrl+Q quit ",
            ],
            (_, Mode::Edit) => &[
                " Enter commit · Esc cancel · Tab next · Ctrl+A all ",
                " Enter commit · Esc cancel ",
            ],
            (_, Mode::Find) => &[
                " Enter next · Shift+Enter prev · Esc close ",
                " Enter next · Esc close ",
            ],
        }
    }
}

impl CalcApp {
    /// A new, empty workbook.
    pub fn new() -> Self {
        let mut session = Session::new();
        session.new_workbook();
        let mut grid = CellGrid::new(WidgetId::new("quadracalc-grid"));
        grid.row_count = ROW_COUNT;
        grid.col_count = COL_COUNT;
        grid.has_focus = true;
        let full_menus = menu::menus(&session);
        let app_menu = AppMenu::new(WidgetId::new("quadracalc-menu"), full_menus.clone());
        Self {
            session,
            full_menus,
            grid,
            grid_state: CellGridState::default(),
            error: None,
            view: View::default(),
            last_title: None,
            formula_focused: false,
            suppress_navigation: false,
            palette: None,
            format_picker: None,
            function_picker: None,
            keymaps_buffer: None,
            param_prompt: None,
            commands: agent::registry(),
            agent_refresh_pending: false,
            sheet_cursors: sheets::SheetCursors::default(),
            tab_scroll: 0,
            sidebar: Sidebar::default(),
            app_menu,
            app_menu_state: AppMenuState::default(),
            striped: true,
            nerd_font_glyphs: false,
            nerd_font_override: None,
            client_titlebar: false,
            ribbon_visible: None,
            keymap: Keymap::default(),
            keymap_setting_path: None,
            vim: VimState::default(),
            vim_pending_change: false,
            vim_macro_depth: 0,
            vim_macro_keys_left: 0,
            mappings: MappingTable::new(),
            user_mappings_path: None,
            pending_mapping_keys: Vec::new(),
            pending_mapping_mode: None,
            bypassing_user_mappings: false,
            ribbon_active_tab: None,
            ribbon_hover: ToolbarHoverTracker::new(),
            title_hover: ToolbarHoverTracker::new(),
            ribbon_focus: None,
            find: None,
            find_hits: Vec::new(),
            search_hits: Vec::new(),
            search_hits_sheet: String::new(),
            search_results: None,
            context_menu: None,
            context_menu_state: ContextMenuState::default(),
            wheel_carry: (0.0, 0.0),
            formula_state: TextFieldState::default(),
            quit_dialog: None,
            quit_queue: Vec::new(),
            quit_current_doc: None,
            quit_then: QuitThen::Quit,
            pending_close_reissue: None,
            point_mode: None,
            vim_insert_pending: false,
            backstage: None,
            recent_store: None,
        }
    }

    /// Point [`Self::recent_store`] somewhere else — `None` (`new`'s own
    /// default) disables the "Recent" MRU list entirely; `Some` enables
    /// it at that path. Each of this workspace's four binaries calls
    /// this once at startup with [`Self::default_recent_store_path`];
    /// the conformance backstage scenario instead points this at a
    /// scratch file it owns, so it can assert on a real entry without
    /// ever touching the real one.
    pub fn set_recent_store_path(&mut self, path: Option<std::path::PathBuf>) {
        self.recent_store = path;
    }

    /// The real "Recent" MRU store path — under this app's own config
    /// directory, resolved from the environment (see
    /// [`file_backstage::default_recent_store_path`]'s own doc). Not
    /// wired in automatically by [`Self::new`] — see
    /// [`Self::set_recent_store_path`]'s own doc for why — so each
    /// binary's `main()` passes this to that setter itself.
    pub fn default_recent_store_path() -> Option<std::path::PathBuf> {
        file_backstage::default_recent_store_path()
    }

    /// Set this session's active [`Keymap`] — `Self::new`'s own default
    /// is always `Keymap::Excel` (see that field's own doc for why), so
    /// each binary's `main()` calls this once at startup with whatever
    /// [`keymap::load_keymap_setting`] reports for
    /// [`Self::default_keymap_setting_path`], before the first `setup`/
    /// `handle` call. This itself never persists the change — it's the
    /// primitive startup also uses — see [`Self::switch_keymap`] for the
    /// one every user-initiated switch goes through instead.
    ///
    /// Under `Keymap::Vim` the grid's inline editor and the formula bar
    /// (both of which edit through `CellGrid::handle`) run on
    /// `quadraui`'s single-line vim `Keymap` (`CellGrid::edit_keymap`).
    /// Switching drops any live keymap session, so an edit in progress
    /// carries on under the new keymap from its current text and caret.
    /// Tells the app its window has a client-side title bar, so it
    /// reserves the title row and paints the quick-access icon row there
    /// (a no-op on a terminal, which has no such row). Called once by a
    /// binary that opened its window with the matching `RunConfig`.
    pub fn set_client_titlebar(&mut self, enabled: bool) {
        self.client_titlebar = enabled;
    }

    pub fn set_keymap(&mut self, keymap: Keymap) {
        self.keymap = keymap;
        self.grid.edit_keymap = match keymap {
            Keymap::Vim => Some(CellEditKeymap::Vim),
            Keymap::Excel => None,
        };
        self.grid_state.keymap_edit = KeymapEditSlot::default();
        self.vim_insert_pending = self.grid.editing.is_some();
    }

    /// Switch this session's active [`Keymap`] *and* persist it as the
    /// next session's startup default — what every user-initiated
    /// switch calls: `run_command_id`'s own `menu::KEYMAP_TOGGLE` arm
    /// (the View menu item and the command palette, both that one
    /// command id) and `CmdLine::SetKeymap` (`:set keymap=`/`:set
    /// km=`). Calls [`Self::set_keymap`] and then
    /// [`keymap::save_keymap_setting`] at [`Self::keymap_setting_path`]
    /// — a no-op write when that's `None` (`Self::new`'s own default,
    /// and every unit test that never opts in), and never allowed to
    /// stop the switch or panic on a write failure (an unwritable path,
    /// a read-only config directory): see that function's own doc.
    /// Startup itself calls `set_keymap` directly, so applying the
    /// saved setting never writes the file straight back.
    fn switch_keymap(&mut self, keymap: Keymap) {
        self.set_keymap(keymap);
        keymap::save_keymap_setting(self.keymap_setting_path.as_deref(), keymap);
    }

    /// Feeds the grid's vim session the `i` that [`Self::vim_insert_pending`]
    /// is waiting to send, if any — see that field's own doc. A no-op
    /// outside `Keymap::Vim` or with no edit open.
    fn flush_vim_insert(&mut self, backend: &dyn Backend) {
        if !std::mem::take(&mut self.vim_insert_pending)
            || self.grid.edit_keymap.is_none()
            || self.grid.editing.is_none()
        {
            return;
        }
        let rect = self.grid_rect(backend);
        let layout = Self::grid_layout(&self.grid, backend, rect);
        let routed = RoutedEvent::Key(KeyEvent {
            key: Key::Char('i'),
            modifiers: Modifiers::default(),
            repeat: false,
        });
        self.dispatch_to_grid(routed, &layout, backend);
    }

    /// The real keymap-setting path — under this app's own config
    /// directory, resolved from the environment (see
    /// [`keymap::default_keymap_setting_path`]'s own doc). Not read by
    /// [`Self::new`] automatically, same "explicit opt-in" shape as
    /// [`Self::default_recent_store_path`]: each binary's `main()`
    /// passes this to [`keymap::load_keymap_setting`] and the result to
    /// [`Self::set_keymap`] itself.
    pub fn default_keymap_setting_path() -> Option<std::path::PathBuf> {
        keymap::default_keymap_setting_path()
    }

    /// The startup [`Keymap`] persisted at `path` — `Keymap::Excel` on
    /// anything missing, unreadable or unrecognized there (see
    /// [`keymap::load_keymap_setting`]'s own doc). Each binary's
    /// `main()` calls this once, with
    /// [`Self::default_keymap_setting_path`]'s own result, and hands
    /// what it gets back to [`Self::set_keymap`] before the app's first
    /// `setup`/`handle` call.
    pub fn load_keymap_setting(path: Option<&std::path::Path>) -> Keymap {
        keymap::load_keymap_setting(path)
    }

    /// Where [`Self::switch_keymap`] persists the startup [`Keymap`] —
    /// `None` (`Self::new`'s own default) disables persistence entirely,
    /// the same "explicit opt-in" shape as
    /// [`Self::set_user_mappings_path`]. Each of this workspace's four
    /// binaries calls this once at startup with
    /// [`Self::default_keymap_setting_path`], the same path it passed
    /// to [`Self::load_keymap_setting`].
    pub fn set_keymap_setting_path(&mut self, path: Option<std::path::PathBuf>) {
        self.keymap_setting_path = path;
    }

    /// Replace the whole user key-mapping table (`:map`/`:unmap`, issue
    /// #140) — `Self::new`'s own default is empty. Each binary's
    /// `main()` calls this once at startup with
    /// [`Self::load_user_mappings`]'s own result for
    /// [`Self::default_user_mappings_path`], before the first `setup`/
    /// `handle` call, the same "each binary opts in explicitly" shape
    /// [`Self::set_keymap`] already follows.
    pub fn set_mappings(&mut self, mappings: MappingTable) {
        self.mappings = mappings;
    }

    /// Point where `:map`/`:unmap` persist the table — `None`
    /// (`Self::new`'s own default) disables persistence entirely, the
    /// same "explicit opt-in" shape as [`Self::set_recent_store_path`].
    /// Each binary's `main()` calls this once at startup too, with the
    /// same path it passed to [`Self::load_user_mappings`].
    pub fn set_user_mappings_path(&mut self, path: Option<std::path::PathBuf>) {
        self.user_mappings_path = path;
    }

    /// The real user-mappings store path — under this app's own config
    /// directory (see [`user_keymaps::default_user_mappings_path`]'s
    /// own doc). Not read by [`Self::new`] automatically, same
    /// "explicit opt-in" shape as [`Self::default_recent_store_path`].
    pub fn default_user_mappings_path() -> Option<std::path::PathBuf> {
        user_keymaps::default_user_mappings_path()
    }

    /// Every mapping persisted at `path` — an empty table on anything
    /// missing, unreadable or unparsable (see
    /// [`user_keymaps::load_user_mappings`]'s own doc). Each binary's
    /// `main()` calls this once, with
    /// [`Self::default_user_mappings_path`]'s own result, and hands
    /// what it gets back to [`Self::set_mappings`].
    pub fn load_user_mappings(path: Option<&std::path::Path>) -> MappingTable {
        user_keymaps::load_user_mappings(path)
    }

    /// A workbook with a sample sheet worth a first look: a frozen label
    /// column, filled table headers, formulas (`SUM`, a
    /// `VLOOKUP` against a rate table, per-row products, month-on-month
    /// growth, `INDEX`/`MATCH` over the year), currency and percentage
    /// number formats, and column widths sized to their contents — every
    /// one of them set through the engine's own commands, the same ones
    /// the menu and palette run.
    ///
    /// `A1:B4` keeps its original cells and formula (`editing.rs`,
    /// `open_save.rs` and others assert on `=SUM(B2:B3)` and its typed
    /// inputs by name), as do the `A6:B8` rate table and the `D1:F2`
    /// lookup chain; the monthly table below them is additive.
    pub fn with_sample() -> anyhow::Result<Self> {
        let mut app = Self::new();
        for (cell, input) in [
            ("A1", "Item"),
            ("B1", "Cost"),
            ("A2", "Hosting"),
            ("B2", "$1,200.50"),
            ("A3", "Domains"),
            ("B3", "9"),
            ("A4", "Total"),
            ("B4", "=SUM(B2:B3)"),
            // A small discount-rate lookup table, and a chain that reads
            // the sample's own total through a VLOOKUP against it.
            ("A6", "Tier"),
            ("B6", "Discount"),
            ("A7", "Standard"),
            ("B7", "0.05"),
            ("A8", "Premium"),
            ("B8", "0.15"),
            ("D1", "Tier"),
            ("D2", "Premium"),
            ("E1", "Discount"),
            ("E2", "=VLOOKUP(D2,A7:B8,2,FALSE)"),
            ("F1", "Discounted Total"),
            ("F2", "=B4*(1-E2)"),
        ] {
            app.set_cell(cell, input)?;
        }

        // A year of sales: units and price typed in, revenue and growth
        // computed, a totals row, and a best-month lookup beside it.
        const MONTHS: [(&str, u32, f64); 12] = [
            ("Jan", 120, 24.0),
            ("Feb", 135, 24.0),
            ("Mar", 160, 24.5),
            ("Apr", 152, 24.5),
            ("May", 181, 25.0),
            ("Jun", 204, 25.0),
            ("Jul", 197, 25.5),
            ("Aug", 223, 25.5),
            ("Sep", 241, 26.0),
            ("Oct", 236, 26.0),
            ("Nov", 268, 26.5),
            ("Dec", 312, 27.0),
        ];
        for (cell, input) in [
            ("A10", "Month"),
            ("B10", "Units"),
            ("C10", "Price"),
            ("D10", "Revenue"),
            ("E10", "Growth"),
            ("F10", "Over target?"),
            ("H10", "At a glance"),
            ("H11", "Best month"),
            ("I11", "=INDEX(A11:A22,MATCH(MAX(D11:D22),D11:D22,0))"),
            ("H12", "Peak revenue"),
            ("I12", "=MAX(D11:D22)"),
            ("H13", "Avg units"),
            ("I13", "=ROUND(AVERAGE(B11:B22),1)"),
            ("H14", "Target"),
            ("I14", "5000"),
            ("H15", "Jan→Dec"),
            ("I15", "=D22/D11-1"),
            ("A23", "Total"),
            ("B23", "=SUM(B11:B22)"),
            ("C23", "=D23/B23"),
            ("D23", "=SUM(D11:D22)"),
            ("F23", "=COUNTIF(F11:F22,\"yes\")&\" of 12\""),
        ] {
            app.set_cell(cell, input)?;
        }
        for (i, (month, units, price)) in MONTHS.iter().enumerate() {
            let row = 11 + i;
            app.set_cell(&format!("A{row}"), month)?;
            app.set_cell(&format!("B{row}"), &units.to_string())?;
            app.set_cell(&format!("C{row}"), &price.to_string())?;
            app.set_cell(&format!("D{row}"), &format!("=B{row}*C{row}"))?;
            if row > 11 {
                app.set_cell(&format!("E{row}"), &format!("=D{row}/D{}-1", row - 1))?;
            }
            app.set_cell(
                &format!("F{row}"),
                &format!("=IF(D{row}>=$I$14,\"yes\",\"no\")"),
            )?;
        }

        // Header bands: bold white on an accent fill for the monthly
        // table's header. Row 1's small tables get bold labels only, so
        // the cursor's own highlight on A1 stands out at startup.
        for (range, fill) in [("A10:F10", "#2E75B6"), ("H10:I10", "#2E75B6")] {
            app.execute("home.bold", json!({ "range": range, "on": true }))?;
            app.execute("home.fillColor", json!({ "range": range, "color": fill }))?;
            app.execute(
                "home.fontColor",
                json!({ "range": range, "color": "#FFFFFF" }),
            )?;
        }
        for range in ["A1:F1", "A4:B4", "A6:B6", "A23:F23", "H11:H15"] {
            app.execute("home.bold", json!({ "range": range, "on": true }))?;
        }
        app.execute("home.alignCenter", json!({ "range": "B10:F10" }))?;
        app.execute("home.italic", json!({ "range": "D2", "on": true }))?;
        for (range, format) in [
            ("B2:B4", "Currency"),
            ("F2", "Currency"),
            ("C11:D23", "Currency"),
            ("I12", "Currency"),
            ("I14", "Currency"),
            ("E2", "Percentage"),
            ("B7:B8", "Percentage"),
            ("E11:E22", "Percentage"),
            ("I15", "Percentage"),
            ("B11:B23", "#,##0"),
        ] {
            app.execute(
                "home.numberFormat",
                json!({ "range": range, "format": format }),
            )?;
        }
        // In the engine's own 96-dpi pixels (a default column is 64px);
        // the grid scales them to its own units (see `crate::sheet_view`).
        for (cols, px) in [
            ("A:A", 80),
            ("B:B", 88),
            ("C:C", 64),
            ("D:D", 96),
            ("E:E", 80),
            ("F:F", 136),
            ("G:G", 16),
            ("H:H", 104),
            ("I:I", 88),
        ] {
            app.execute("home.columnWidth", json!({ "cols": cols, "width": px }))?;
        }
        // Column A — every block's labels — stays put while the rest
        // scrolls sideways. No row is frozen: the sheet's tables each
        // have their own header row, so no single row labels them all.
        app.execute("view.freezePanes", json!({ "cell": "B1" }))?;
        Ok(app)
    }

    /// A blank workbook with no `path`; otherwise that same blank
    /// workbook with `path` opened into it through `file.open`. An open
    /// failure (a missing file, a corrupt workbook) never panics or fails
    /// construction — it lands in `self.error`, so the first `render`
    /// reports it in the status bar exactly like a bad `cell.set` does.
    pub fn new_for_path(path: Option<&str>) -> anyhow::Result<Self> {
        let Some(path) = path else {
            return Ok(Self::new());
        };
        let mut app = Self::new();
        if let Err(e) = app.open_path(path) {
            app.error = Some(e.to_string());
        }
        Ok(app)
    }

    /// The four binaries' own `main`, built from a parsed command line:
    /// `--sample` loads the built-in demo (`with_sample()`), a path opens
    /// it (`new_for_path`'s existing behaviour), and neither starts blank
    /// — `agent::parse_args` already rejects `--sample` combined with a
    /// path, so this never has to choose between them.
    pub fn from_args(args: &agent::ParsedArgs) -> anyhow::Result<Self> {
        if args.sample {
            Self::with_sample()
        } else {
            Self::new_for_path(args.path.as_deref())
        }
    }

    /// `file.open`: load `path` into the session, replacing whatever
    /// `new()`/`with_sample()` seeded it with. Surfaces the result's own
    /// `warnings` (`gridcraft cmd::file::open`'s own doc — a lossy
    /// import, e.g. a feature `.xls`/`.ods` can't represent, or a
    /// malformed row a `.csv` tolerated by discarding) through the
    /// status line, the same slot an error would use, since `open_path`
    /// has no `backend` to show a dialog with. The engine also queues
    /// most of the same text as a `UiRequest::Message` (`open`'s own
    /// doc: every warning but its own "decrypted" notice, already
    /// joined into one string) — read `warnings` here instead and
    /// discard that queued copy unread, rather than showing both and
    /// saying everything twice; opening with a path always supplies
    /// one, so there's never a `Dialog` request to lose by discarding
    /// it unread (only a path-less call ever queues one — see
    /// `open_with_dialog`).
    pub fn open_path(&mut self, path: &str) -> anyhow::Result<()> {
        let result = self.execute("file.open", json!({ "path": path }))?;
        self.take_ui_requests();
        let warnings: Vec<&str> = result
            .get("warnings")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if !warnings.is_empty() {
            self.error = Some(warnings.join("\n\n"));
        }
        self.record_recent(path);
        Ok(())
    }

    /// Adds `path` to the File view's Recent list, made absolute first
    /// so a relative path still reopens from another working directory.
    fn record_recent(&self, path: &str) {
        let absolute = std::path::absolute(path)
            .ok()
            .and_then(|p| p.to_str().map(str::to_string))
            .unwrap_or_else(|| path.to_string());
        file_backstage::record_recent(
            self.recent_store.as_deref(),
            &absolute,
            &Self::recent_display_name(path),
        );
    }

    /// The display name [`file_backstage::record_recent`] shows in the
    /// backstage's own "Recent" list: `path`'s own file name, falling
    /// back to the whole path on the (unreachable in practice, a path
    /// this app just opened/saved to) chance it has none.
    fn recent_display_name(path: &str) -> String {
        std::path::Path::new(path)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(path)
            .to_string()
    }

    /// `file.save`: write the active workbook back to the path it was
    /// opened/saved from. With no such path yet — a workbook that was
    /// never opened from or saved to a file, or one opened from a format
    /// the engine won't save in place (e.g. `.ods`) — the engine queues a
    /// `saveAs` dialog request instead of saving anything; this answers it
    /// the same way the menu's own "Save As…" does (`save_as_with_dialog`),
    /// so Ctrl+S on a brand new book opens the save dialog instead of
    /// erroring. A cancelled dialog leaves the workbook untouched and
    /// raises no error.
    pub fn save(&mut self, backend: &mut dyn Backend) -> anyhow::Result<()> {
        if self.command_wants_dialog("file.save", "saveAs")? {
            return self.save_as_with_dialog(backend);
        }
        Ok(())
    }

    /// `file.saveAs`: write the active workbook to `path`, which becomes
    /// its file (later plain `save()` calls write back here).
    pub fn save_as(&mut self, path: &str) -> anyhow::Result<()> {
        self.execute("file.saveAs", json!({ "path": path }))?;
        self.record_recent(path);
        Ok(())
    }

    /// Every `UiRequest` the engine has queued since the last drain,
    /// removing them from `self.session.ui_requests` — `ui_requests::drain`'s
    /// own way in, since that module lives outside `app.rs` and
    /// `session` isn't `pub(crate)` itself.
    pub(crate) fn take_ui_requests(&mut self) -> Vec<UiRequest> {
        std::mem::take(&mut self.session.ui_requests)
    }

    /// Set (or clear) the status-bar line — `self.error` is the one
    /// shared slot for this, even though it isn't always a real error.
    /// `ui_requests::drain`'s way of surfacing an engine `Message` or an
    /// unhandled `Dialog` kind without reaching into a private field
    /// from outside `app.rs`.
    pub(crate) fn set_status(&mut self, text: Option<String>) {
        self.error = text;
    }

    /// True when running `id` with no parameters immediately queues a
    /// `Dialog(kind, _)` request — the engine's own way of asking this UI
    /// to supply a path it has none for (`gridcraft`'s `cmd::file::open`/
    /// `save`/`save_as`). Drains exactly that one request off the queue
    /// either way, so a cancelled dialog leaves nothing behind for
    /// anything else reading `self.session.ui_requests` to misreact to
    /// later. `id` itself still runs for real when it doesn't need a
    /// dialog (e.g. `file.save` with a path already known writes the file
    /// right here).
    fn command_wants_dialog(&mut self, id: &str, kind: &str) -> anyhow::Result<bool> {
        let before = self.session.ui_requests.len();
        self.execute(id, json!({}))?;
        let wants = self.session.ui_requests.get(before..).is_some_and(|new| {
            new.iter()
                .any(|r| matches!(r, UiRequest::Dialog(k, _) if k == kind))
        });
        self.session.ui_requests.truncate(before);
        Ok(wants)
    }

    /// The file-type filters offered by every open/save-as dialog this
    /// app shows — the formats `file.open`/`file.saveAs` actually read or
    /// write (`gridcraft`'s own `cmd::file` doc strings).
    fn file_dialog_filters() -> Vec<(String, Vec<String>)> {
        vec![
            ("Excel Workbook".to_string(), vec!["xlsx".to_string()]),
            ("CSV".to_string(), vec!["csv".to_string()]),
            ("TSV".to_string(), vec!["tsv".to_string()]),
            ("JSON".to_string(), vec!["json".to_string()]),
            (
                "OpenDocument Spreadsheet".to_string(),
                vec!["ods".to_string()],
            ),
        ]
    }

    /// `file.open` with no path: the engine has just pushed its own
    /// `Dialog("open")` request (`gridcraft cmd::file::open`), so answer
    /// it with the backend's own file-open dialog and, when a path was
    /// picked, re-run `file.open {path}` for real. A cancelled dialog
    /// leaves the current workbook untouched and raises no error.
    pub(crate) fn open_with_dialog(&mut self, backend: &mut dyn Backend) -> anyhow::Result<()> {
        if !self.command_wants_dialog("file.open", "open")? {
            return Ok(());
        }
        let opts = FileDialogOptions {
            title: Some("Open".to_string()),
            filters: Self::file_dialog_filters(),
            ..Default::default()
        };
        let Some(path) = backend.services().show_file_open_dialog(opts) else {
            return Ok(());
        };
        let Some(path) = path.to_str() else {
            anyhow::bail!("file.open: path is not valid UTF-8");
        };
        self.open_path(path)
    }

    /// `file.saveAs` with no path: answer the engine's own
    /// `Dialog("saveAs")` request (`gridcraft cmd::file::save`/`save_as`) with
    /// the backend's save dialog, then write to whatever path was picked
    /// through `save_as`, which already routes by extension
    /// (`.csv`/`.tsv`/`.json`/`.html`/`.pdf`, `.xlsx` otherwise — see
    /// `gridcraft cmd::file::save`'s own doc). A cancelled dialog leaves
    /// the workbook untouched and raises no error.
    pub(crate) fn save_as_with_dialog(&mut self, backend: &mut dyn Backend) -> anyhow::Result<()> {
        if !self.command_wants_dialog("file.saveAs", "saveAs")? {
            return Ok(());
        }
        let opts = FileDialogOptions {
            title: Some("Save As".to_string()),
            initial_filename: self
                .session
                .doc()
                .ok()
                .map(|d| Self::savable_filename(&d.display_title())),
            filters: Self::file_dialog_filters(),
            ..Default::default()
        };
        let Some(path) = backend.services().show_file_save_dialog(opts) else {
            return Ok(());
        };
        let Some(path) = path.to_str() else {
            anyhow::bail!("file.saveAs: path is not valid UTF-8");
        };
        self.save_as(path)
    }

    /// `display_title()` for a never-saved book is a bare `"Book{n}"` with
    /// no extension (`gridcraft::Session::new_workbook`), and nothing
    /// downstream appends one: neither quadraui's TUI `FilePicker` nor a
    /// native GTK/macOS save dialog adds an extension, and the engine's
    /// `io::save_bytes` rejects a path with an unknown or missing one
    /// outright. Append `.xlsx` so the dialog's pre-filled name is savable
    /// as-is; a title that already has an extension (an opened/previously
    /// saved file) is left untouched.
    fn savable_filename(title: &str) -> String {
        if std::path::Path::new(title).extension().is_some() {
            title.to_string()
        } else {
            format!("{title}.xlsx")
        }
    }

    /// `file.exportCsv`/`file.exportHtml`/`file.exportPdf` run from the
    /// menu or palette with no `path` of their own to supply: unlike
    /// `file.open`/`file.saveAs`, the engine itself never queues a
    /// dialog request for these (`gridcraft cmd::file::export`/
    /// `cmd::print::export_pdf` just require `path` or hand back bytes
    /// with nowhere to write them), so this app asks for one up front
    /// instead of running the command at all. A cancelled dialog changes
    /// nothing and raises no error.
    fn export_with_dialog(
        &mut self,
        id_str: &str,
        backend: &mut dyn Backend,
    ) -> anyhow::Result<()> {
        let (title, ext) = match id_str {
            "file.exportCsv" => ("Export as CSV", "csv"),
            "file.exportHtml" => ("Export as Web Page", "html"),
            "file.exportPdf" => ("Export as PDF", "pdf"),
            _ => anyhow::bail!("export_with_dialog: unknown export id \"{id_str}\""),
        };
        let opts = FileDialogOptions {
            title: Some(title.to_string()),
            filters: vec![(title.to_string(), vec![ext.to_string()])],
            ..Default::default()
        };
        let Some(path) = backend.services().show_file_save_dialog(opts) else {
            return Ok(());
        };
        let Some(path) = path.to_str() else {
            anyhow::bail!("{id_str}: path is not valid UTF-8");
        };
        self.sync_selection()?;
        self.execute(id_str, json!({ "path": path }))?;
        Ok(())
    }

    /// Whether the active workbook has changes since it was opened or
    /// last saved — what the window/terminal title's dirty marker shows.
    pub fn is_dirty(&self) -> bool {
        self.session
            .doc()
            .is_ok_and(gridcraft_engine::DocState::is_dirty)
    }

    /// Run one GridCraft command. The UI never changes the workbook any
    /// other way. Callers that need the view refreshed afterwards (every
    /// production caller) go through `handle`/`setup`'s own `refresh`
    /// instead, since only those have a `backend` to resolve the visible
    /// window with; this is also used directly by tests that just want the
    /// engine's own result and check `cell_text`/`cell_input` themselves.
    pub fn execute(&mut self, id: &str, params: Value) -> anyhow::Result<Value> {
        self.session
            .execute(id, params)
            .map_err(|e| anyhow::anyhow!("{id}: {e}"))
    }

    /// `cell.set`: enter text, a number or a formula into one cell.
    pub fn set_cell(&mut self, a1: &str, input: &str) -> anyhow::Result<()> {
        self.execute("cell.set", json!({ "cell": a1, "input": input }))?;
        Ok(())
    }

    /// The engine's displayed text for a cell (formatted value, not the
    /// formula) — `TRUE`/`FALSE` swapped for a checkbox glyph on a cell
    /// `insert.checkbox` formatted (see [`Self::checkbox_glyph`]'s own
    /// doc). `cell_input` doesn't get this treatment: an in-progress
    /// edit needs to see and type the literal `TRUE`/`FALSE`, not a
    /// glyph that isn't a valid boolean literal to type back in.
    pub fn cell_text(&mut self, a1: &str) -> String {
        let Ok(cell) = self.session.execute("cell.get", json!({ "cell": a1 })) else {
            return String::new();
        };
        let text = cell.get("text").and_then(Value::as_str).unwrap_or_default();
        Self::checkbox_glyph(&cell, text).unwrap_or_else(|| text.to_string())
    }

    /// The inclusive `(top, left, bottom, right)` cell bounds a live
    /// `self.point_mode` session points at right now — the single
    /// pointed cell, or the whole range once `Shift` has extended it.
    /// `None` with no session running, so `refresh`'s own cell loop
    /// tints nothing.
    fn point_mode_bounds(&self) -> Option<(usize, usize, usize, usize)> {
        let session = self.point_mode?;
        let (pr, pc) = session.pointed();
        Some(match session.range_from() {
            Some((fr, fc)) => (pr.min(fr), pc.min(fc), pr.max(fr), pc.max(fc)),
            None => (pr, pc, pr, pc),
        })
    }

    /// This cell's grid presentation: [`Self::cell_text`]'s display text
    /// plus whatever of its style [`quadraui::CellGrid`] can paint (see
    /// `crate::cell_style`), read off the same `cell.get` call
    /// `cell_text` would otherwise make a second time, so a visible
    /// cell's style costs nothing extra over its text.
    fn grid_cell(&mut self, a1: &str) -> Cell {
        let Ok(cell) = self.session.execute("cell.get", json!({ "cell": a1 })) else {
            return Cell::plain(String::new());
        };
        let text = cell.get("text").and_then(Value::as_str).unwrap_or_default();
        let text = Self::checkbox_glyph(&cell, text).unwrap_or_else(|| text.to_string());
        Cell {
            text,
            style: cell_style::from_engine(cell.get("style")),
            ..Cell::default()
        }
    }

    /// What the user typed into a cell: the formula for a formula cell.
    pub fn cell_input(&mut self, a1: &str) -> String {
        self.cell_field(a1, "input")
    }

    fn cell_field(&mut self, a1: &str, field: &str) -> String {
        self.session
            .execute("cell.get", json!({ "cell": a1 }))
            .ok()
            .and_then(|v| v.get(field).and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_default()
    }

    /// `text` (`cell.get`'s own `"text"` field) swapped for a Unicode
    /// checkbox glyph when `cell`'s style is GridCraft's own
    /// `"checkbox"` number-format sentinel (`insert.checkbox`'s doc:
    /// "TRUE/FALSE and empty cells draw as checkboxes") — `None` for
    /// every other cell, or a checkbox-formatted one whose value isn't
    /// `TRUE`/`FALSE` (a plain number or text someone typed over it
    /// still shows as itself, same as GridCraft's own egui grid). This
    /// is the terminal-appropriate placeholder #20 asks for in place of
    /// an actual checkbox widget: quadraui's `CellGrid` has no bespoke
    /// one (CLAUDE.md: "use quadraui widgets; don't build widgets
    /// here"), and plain `TRUE`/`FALSE` text is visible but reads as a
    /// boolean cell, not a control to click.
    fn checkbox_glyph(cell: &Value, text: &str) -> Option<String> {
        let is_checkbox = cell
            .get("style")
            .and_then(|s| s.get("num_fmt"))
            .and_then(Value::as_str)
            == Some("checkbox");
        if !is_checkbox {
            return None;
        }
        match text {
            "TRUE" => Some("☑".to_string()),
            "FALSE" => Some("☐".to_string()),
            _ => None,
        }
    }

    pub fn cursor(&self) -> Address {
        let (row, col) = self.vim_cursor();
        Address::new(row as u32, col as u32)
    }

    /// Where the user actually is: `self.grid.cursor`, unless a `V`/
    /// `Ctrl-v`/`gV` visual selection has widened it into a selection
    /// corner (`VimState::logical`'s own doc), in which case that real
    /// position instead.
    fn vim_cursor(&self) -> (usize, usize) {
        self.vim
            .logical
            .map(|(_, cursor)| cursor)
            .unwrap_or(self.grid.cursor)
    }

    /// The current selection's top-left corner — a single cell's own
    /// cursor for a one-cell selection, otherwise the same corner
    /// `CalcApp::handle`'s own `UiEvent::ClipboardPaste` arm already
    /// resolves for a Ctrl+V paste. `clipboard::paste_from_system`
    /// targets this, not [`Self::cursor`], so a menu-triggered paste
    /// lands on the same cell Ctrl+V would for the identical selection —
    /// the cursor alone can sit at any corner of a Shift-extended
    /// selection.
    pub fn selection_anchor(&self) -> Address {
        let (top, left, _, _) = self.grid.selection_bounds();
        Address::new(top as u32, left as u32)
    }

    /// Sheet names in workbook order, exactly as the engine has them —
    /// what the tab bar shows.
    pub fn sheet_names(&self) -> Vec<String> {
        sheets::sheet_names(&self.session)
    }

    /// The active sheet's index into `sheet_names`.
    pub fn active_sheet_index(&self) -> usize {
        sheets::active_sheet_index(&self.session)
    }

    /// `sheet.activate`: switch to the sheet at `index`, restoring that
    /// sheet's own remembered cursor/selection/scroll.
    pub fn activate_sheet(&mut self, index: usize) -> anyhow::Result<()> {
        self.switch_sheet("sheet.activate", json!({ "sheet": index }))
    }

    /// `sheet.next`: switch to the next visible sheet (skipping hidden
    /// ones), or stay put if the active sheet is already the last one.
    pub fn next_sheet(&mut self) -> anyhow::Result<()> {
        self.switch_sheet("sheet.next", json!({}))
    }

    /// `sheet.previous`: switch to the previous visible sheet (skipping
    /// hidden ones), or stay put if the active sheet is already the
    /// first one.
    pub fn previous_sheet(&mut self) -> anyhow::Result<()> {
        self.switch_sheet("sheet.previous", json!({}))
    }

    /// Run a sheet-switching command and swap `self.grid`'s cursor/
    /// selection/scroll for whichever sheet it lands on — the one piece
    /// of a sheet switch the engine has no concept of (see
    /// `crate::sheets`'s module doc). `id` must be one of
    /// `sheet.activate`/`sheet.next`/`sheet.previous`; any other command
    /// still runs, but a command that doesn't change the active sheet
    /// just saves and restores the same sheet's own state, a harmless
    /// no-op.
    fn switch_sheet(&mut self, id: &str, params: Value) -> anyhow::Result<()> {
        let leaving = sheets::active_sheet_name(&self.session);
        self.execute(id, params)?;
        if let Some(leaving) = leaving {
            self.sheet_cursors
                .save(&leaving, sheets::CursorMemory::capture(&self.grid));
        }
        if let Some(arriving) = sheets::active_sheet_name(&self.session) {
            self.sheet_cursors.get(&arriving).restore(&mut self.grid);
        }
        Ok(())
    }

    /// Push the UI's own cursor/selection (`CellGrid`, which the engine
    /// never sees) into the engine's `doc().selection` via
    /// `selection.set`, so a command run with no explicit `range`/`cell`
    /// (every palette run, `edit.undo`/`edit.redo`) resolves against what
    /// the user actually has selected instead of the engine's own
    /// `Default` (`Selection::at(CellRef::default())`, i.e. A1) — see
    /// `gridcraft_engine::cmd::target_ranges`. Called before every command
    /// the palette can run, and before snapshotting the catalog's own
    /// classification, since a precondition (`spec.info(session)`) can
    /// also depend on the selection.
    pub(crate) fn sync_selection(&mut self) -> anyhow::Result<()> {
        let a1 = self.cursor().a1();
        let (top, left, bottom, right) = self.grid.selection_bounds();
        let range = if top == bottom && left == right {
            a1.clone()
        } else {
            format!(
                "{}:{}",
                Address::new(top as u32, left as u32).a1(),
                Address::new(bottom as u32, right as u32).a1()
            )
        };
        self.execute("selection.set", json!({ "range": range, "active": a1 }))?;
        Ok(())
    }

    /// `formulas.functions`'s own rows for `id` (`crate::function_picker::query_params`
    /// resolves the category, if any, straight from the Formulas-tab id
    /// that opened the picker), turned into a `FunctionPicker`.
    fn open_function_picker(&mut self, id: &'static str) -> anyhow::Result<FunctionPicker> {
        let functions = self.execute("formulas.functions", function_picker::query_params(id))?;
        Ok(FunctionPicker::open(function_picker::parse_entries(
            &functions,
        )))
    }

    /// Types `name` plus `()` into whatever edit is active — through
    /// [`Self::type_key_into_grid`], the same per-character path a
    /// user's own typing takes, so the caret ends up right after the
    /// closing paren exactly like it would after typing the call by
    /// hand. If nothing is being edited yet, opens one on the formula
    /// bar first: seeded with the cursor cell's own raw text when that's
    /// already a formula (so picking a function from an existing one
    /// appends a nested call instead of discarding it), or with a bare
    /// `=` otherwise — same "a name starts the formula" convention
    /// `gridcraft_engine`'s own `formulas.insertFunction` follows for a
    /// supplied `name` (`={name}(`), just typed through the caret
    /// instead of replacing the cell outright. Under `Keymap::Vim` the
    /// call goes in through `CellGrid::insert_bypassing_keymap` instead
    /// of as keys, with the same resulting caret.
    fn insert_function_call(&mut self, name: &str, backend: &mut dyn Backend) {
        if self.grid.editing.is_none() {
            let a1 = self.cursor().a1();
            let existing = self.cell_input(&a1);
            let seed = if existing.starts_with('=') {
                existing
            } else {
                "=".to_string()
            };
            self.start_editing(seed);
            self.formula_focused = true;
        }
        let call = format!("{}()", name.to_ascii_uppercase());
        // Under `Keymap::Vim` the call is inserted past the keymap:
        // typed as keys it would run as vim commands whenever the
        // session sits in Normal mode.
        if self.grid.edit_keymap.is_some() {
            if let Some(edit) = self.grid.editing.clone()
                && let Handled::Event(event) =
                    self.grid
                        .insert_bypassing_keymap(&edit, &call, &mut self.grid_state)
            {
                self.apply_grid_event(event);
            }
            return;
        }
        for c in call.chars() {
            self.type_key_into_grid(Key::Char(c), backend);
        }
    }

    /// Open an edit on `self.grid.cursor`, seeded with `text` and the
    /// caret at its end — `CellGrid` has no cell content to seed itself
    /// with (see its module doc), so every edit-opening path (F2, a
    /// plain keypress, a formula-bar click, [`Self::insert_function_call`])
    /// funnels through this one place to build the [`CellEditState`].
    fn start_editing(&mut self, text: String) {
        // A fresh edit gets a fresh vim session: dropping any leftover one
        // (say, from an earlier host-ended edit of this same cell with the
        // same text and caret) means `CellGrid::keymap_session` always
        // rebuilds it in Normal mode, so `flush_vim_insert`'s `i` always
        // lands as the Insert command rather than as typed text.
        self.grid_state.keymap_edit = KeymapEditSlot::default();
        self.vim_insert_pending = true;
        let cursor = text.len();
        self.grid.editing = Some(CellEditState {
            text,
            cursor,
            selection_anchor: None,
            placeholder: None,
        });
    }

    /// Route one synthetic key into the grid's own [`CellGrid::handle`]
    /// via [`Self::dispatch_to_grid`] and apply whatever
    /// [`CellGridEvent`] it reports — the same per-character path a
    /// user's own typing takes, used where this app types on the grid's
    /// behalf ([`Self::insert_function_call`]) rather than in response
    /// to a real `UiEvent::KeyPressed`.
    fn type_key_into_grid(&mut self, key: Key, backend: &mut dyn Backend) -> Reaction {
        let rect = self.grid_rect(backend);
        let layout = Self::grid_layout(&self.grid, backend, rect);
        let routed = RoutedEvent::Key(KeyEvent {
            key,
            modifiers: Modifiers::default(),
            repeat: false,
        });
        self.dispatch_to_grid(routed, &layout, backend)
    }

    /// Forces the ribbon on or off, as View › Ribbon does. With it off the
    /// in-window menu bar carries every menu (Home, Insert, Formulas, Data
    /// as well as File/Edit/View): the floor a small terminal falls to.
    pub fn set_ribbon_visible(&mut self, visible: bool) {
        self.ribbon_visible = Some(visible);
    }

    pub fn view(&self) -> &View {
        &self.view
    }

    /// Whether the menu bar is the OS's own (macOS `NSMenu`) rather than
    /// painted in the window: never on a TUI, and only where the backend
    /// resolves its menu style to Native. Then `menu::native_menus`'s
    /// reduced set is installed and no row is reserved for it.
    fn native_menu_bar(backend: &dyn Backend) -> bool {
        !Self::is_tui_shaped(backend)
            && backend.effective_menu_style() == quadraui::ResolvedMenuStyle::Native
    }

    /// The menu bar's own rect — the viewport's top row, sized by
    /// `resolve_bar_height` (the same metric `quadraui`'s own
    /// `AppMenu` example uses: a fixed in-canvas height on a pixel
    /// backend, one cell on TUI).
    fn menu_bar_rect(&self, backend: &dyn Backend) -> Rect {
        let vp = backend.viewport();
        let top = self.title_band_height(backend).min(vp.height);
        // A native OS menu bar paints outside the window, so it takes no
        // row of ours — one shared predicate, so layout, the ribbon's
        // own offset and hit-testing can't disagree.
        if Self::native_menu_bar(backend) {
            return Rect::new(0.0, top, vp.width, 0.0);
        }
        let h = resolve_bar_height(backend.chrome_line_height()).min(vp.height - top);
        Rect::new(0.0, top, vp.width, h)
    }

    /// Height of the title row a client-side title bar reserves above
    /// every other band: tall enough to clear the traffic lights the
    /// backend reports (`titlebar_control_inset`), or a standard 34 when
    /// it reports none. Zero on a terminal and for a native title bar.
    fn title_band_height(&self, backend: &dyn Backend) -> f32 {
        if !self.client_titlebar || Self::is_tui_shaped(backend) {
            return 0.0;
        }
        let inset = backend.titlebar_control_inset();
        let h = if inset.height > 0.0 {
            inset.height + 8.0
        } else {
            34.0
        };
        h.min(backend.viewport().height)
    }

    /// The title row's quick-access toolbar rect: right of the traffic
    /// lights, full height of the title band. `None` without a title band.
    fn title_toolbar_rect(&self, backend: &dyn Backend) -> Option<Rect> {
        let band_h = self.title_band_height(backend);
        if band_h <= 0.0 {
            return None;
        }
        let vp = backend.viewport();
        let x = backend.titlebar_control_inset().width + 8.0;
        Some(Rect::new(x, 0.0, (vp.width - x - 8.0).max(0.0), band_h))
    }

    /// Everything above the ribbon: the title row plus an in-window menu bar.
    fn top_chrome_height(&self, backend: &dyn Backend) -> f32 {
        let menu = self.menu_bar_rect(backend);
        menu.y + menu.height
    }

    /// Height of all chrome above the formula bar: top chrome plus ribbon.
    fn chrome_above_grid(&self, backend: &dyn Backend) -> f32 {
        self.top_chrome_height(backend) + self.ribbon_bar_height(backend)
    }

    /// The name box's width: room for a range like `D11:D22` plus the
    /// `fx` marker.
    fn name_box_width(backend: &dyn Backend) -> f32 {
        if Self::is_tui_shaped(backend) {
            14.0
        } else {
            backend.char_width() * 16.0
        }
    }

    /// `(name box, formula field)`: the formula band split at
    /// `name_box_width` (never more than half the band).
    fn split_formula_band(band: Rect, name_box_width: f32) -> (Rect, Rect) {
        let w = name_box_width.min(band.width / 2.0).max(0.0);
        (
            Rect::new(band.x, band.y, w, band.height),
            Rect::new(band.x + w, band.y, band.width - w, band.height),
        )
    }

    /// Recovers the `&'static str` [`CATALOG`] holds for `id`, since a
    /// menu click only ever hands back a borrowed `&str` (`WidgetId::
    /// as_str`), but [`FormatPicker::open`] wants the same `'static`
    /// lifetime [`crate::palette::Entry::id`] already carries for the
    /// palette's own `PaletteOutcome::Pick` path.
    fn catalog_id(id: &str) -> Option<&'static str> {
        CATALOG
            .iter()
            .find(|&&(cid, ..)| cid == id)
            .map(|&(cid, ..)| cid)
    }

    /// This frame's [`Bands`] — formula bar, grid body, status bar —
    /// resolved from `backend`'s own viewport/line-height, offset below
    /// [`Self::menu_bar_rect`] plus `ribbon_h` (this app's own fourth and
    /// fifth chrome rows; `formula_bar::bands` only knows about the
    /// other two). `ribbon_h` is always `self.ribbon_bar_height(backend)`
    /// — a bare parameter rather than `&self` so the handful of callers
    /// that only want the menu bar's own offset (none exist today, but
    /// the split keeps this method testable on plain geometry, same as
    /// `Self::resolve_cell_size`). Called identically by `render` (to
    /// paint) and `handle` (to hit-test and to size the grid
    /// controller's own layout), so the two can never disagree on where
    /// each band sits.
    fn bands(backend: &dyn Backend, above_h: f32) -> Bands {
        let vp = backend.viewport();
        let lh = backend.line_height().max(1.0);
        let offset = above_h.min(vp.height);
        let b = formula_bar::bands(vp.width, (vp.height - offset).max(0.0), lh);
        Bands {
            formula: Rect::new(
                b.formula.x,
                b.formula.y + offset,
                b.formula.width,
                b.formula.height,
            ),
            grid: Rect::new(b.grid.x, b.grid.y + offset, b.grid.width, b.grid.height),
            status: Rect::new(
                b.status.x,
                b.status.y + offset,
                b.status.width,
                b.status.height,
            ),
        }
    }

    /// The grid body's rect — the viewport minus the formula bar, the
    /// status bar, the sheet-tabs strip, the Name Manager sidebar when
    /// it's open, and the chart panel when the active sheet has charts
    /// to show.
    fn grid_rect(&self, backend: &dyn Backend) -> Rect {
        let grid = Self::carve_tab_strip(self.content_bands(backend)).0;
        Self::carve_chart_panel(grid, self.view.charts.len()).0
    }

    /// The sheet-tabs strip's rect — narrowed the same way `grid_rect`
    /// is when the sidebar is open, so the strip never runs under it.
    /// Not further narrowed for the chart panel: the tabs strip always
    /// spans the full content width, with the chart panel (like the
    /// cell grid above it) carved from what's left above it instead.
    fn tab_bar_rect(&self, backend: &dyn Backend) -> Rect {
        Self::carve_tab_strip(self.content_bands(backend)).1
    }

    /// `(cell grid rect, chart panel rect)`: with no charts to show,
    /// `grid` passes through unchanged and the second rect is `None` —
    /// the common case costs nothing. With at least one, a third of
    /// `grid`'s own height (floored at 6 rows, and never more than
    /// leaves the cell grid itself 4 rows) is carved off the bottom for
    /// [`View::screen`] to push a `Chart` widget into, the same "one
    /// more chrome band" carving `carve_tab_strip` already does for the
    /// sheet-tabs strip.
    fn carve_chart_panel(grid: Rect, chart_count: usize) -> (Rect, Option<Rect>) {
        if chart_count == 0 {
            return (grid, None);
        }
        let panel_h = (grid.height / 3.0)
            .max(6.0)
            .min((grid.height - 4.0).max(0.0));
        if panel_h <= 0.0 {
            return (grid, None);
        }
        let cells_h = grid.height - panel_h;
        let cells = Rect::new(grid.x, grid.y, grid.width, cells_h);
        let panel = Rect::new(grid.x, grid.y + cells_h, grid.width, panel_h);
        (cells, Some(panel))
    }

    /// `Self::bands` (with this frame's own `Self::ribbon_bar_height`
    /// already folded in) with `grid` narrowed to leave room for
    /// `sidebar_rect` on the right when `self.sidebar` is open —
    /// resolved once here so `grid_rect`/`tab_bar_rect`/`render` can't
    /// disagree on how much width the sidebar actually took.
    fn content_bands(&self, backend: &dyn Backend) -> Bands {
        let mut bands = Self::bands(backend, self.chrome_above_grid(backend));
        if let Some(sidebar) = self.sidebar_rect(backend) {
            bands.grid.width -= sidebar.width;
        }
        bands
    }

    /// `(grid rect, tab-strip rect)`: `formula_bar::bands` only knows
    /// about the two chrome bands every backend's `Bands` struct has
    /// room for; this app is the only one that needs a third strip, so
    /// it carves it here instead of adding a field there. The strip
    /// takes `bands.status`'s own height off the bottom of `bands.grid`
    /// and sits directly above the status bar — the same "one chrome
    /// row" sizing the formula/status bars already use.
    fn carve_tab_strip(bands: Bands) -> (Rect, Rect) {
        let tabs_h = bands.status.height.min(bands.grid.height);
        let grid_h = bands.grid.height - tabs_h;
        let grid = Rect::new(bands.grid.x, bands.grid.y, bands.grid.width, grid_h);
        let tabs = Rect::new(
            bands.grid.x,
            bands.grid.y + grid_h,
            bands.grid.width,
            tabs_h,
        );
        (grid, tabs)
    }

    /// The Name Manager sidebar's rect, carved off the right edge of
    /// `Self::bands`'s own `grid` band — the same band `carve_tab_strip`
    /// carves its own strip out of, just the other axis. `None` while
    /// `self.sidebar` is closed, so every caller that narrows around
    /// this (`content_bands`, `render`, `handle`'s own click routing)
    /// leaves the grid exactly as wide as it was before the sidebar
    /// existed.
    fn sidebar_rect(&self, backend: &dyn Backend) -> Option<Rect> {
        if !self.sidebar.is_open() {
            return None;
        }
        let grid = Self::bands(backend, self.chrome_above_grid(backend)).grid;
        let width = Self::resolve_sidebar_width(grid.width, Self::is_tui_shaped(backend));
        Some(Rect::new(
            grid.x + grid.width - width,
            grid.y,
            width,
            grid.height,
        ))
    }

    /// The pure formula behind [`Self::sidebar_rect`]'s width, split
    /// out so it's unit-testable on plain floats — same reasoning as
    /// [`Self::resolve_cell_size`]. A fixed-ish fraction of the grid
    /// band's own width, floored at a size that still fits the
    /// toolbar's title/count/close button and a readable name list,
    /// and never wider than the band itself.
    fn resolve_sidebar_width(available_width: f32, tui_shaped: bool) -> f32 {
        let floor = if tui_shaped { 36.0 } else { 220.0 };
        (available_width * 0.4).max(floor).min(available_width)
    }

    /// The command palette's popup rect: centred, a fixed fraction of
    /// the viewport (mirrors `quadraui-gallery`'s own
    /// `PaletteDemo::popup_rect`), floored at a size the primitive can
    /// still paint a title/query row plus a few items in.
    fn palette_rect(&self, backend: &dyn Backend) -> Rect {
        let vp = backend.viewport();
        let lh = backend.line_height().max(1.0);
        // Centered within the content area below the menu bar, not the
        // full viewport — added once the menu bar introduced a 4th
        // chrome row `bands()` already accounts for; this is the same
        // "below the bar" region.
        let menu_h = self.top_chrome_height(backend);
        let content_h = (vp.height - menu_h).max(0.0);
        let w = (vp.width * 0.7).max(30.0).min(vp.width);
        let h = (content_h * 0.6).max(lh * 8.0).min(content_h);
        Rect::new((vp.width - w) / 2.0, menu_h + (content_h - h) / 2.0, w, h)
    }

    /// Whether this backend is TUI-shaped — same `chrome_line_height`
    /// convention `resolve_cell_size` uses, since every current
    /// `Backend` this workspace can build against reports `1.0` there
    /// only for the TUI shape. Used to gate the `:` palette shortcut
    /// (a character TUI users type over Vim-style command lines; on a
    /// pixel backend it's just a literal colon to enter into a cell).
    fn is_tui_shaped(backend: &dyn Backend) -> bool {
        backend.chrome_line_height() <= 1.0
    }

    /// The glyph flag: the user's View › Nerd Font Glyphs choice when
    /// there is one, else on for a pixel backend (it bundles the codicon
    /// font) and off for a terminal.
    fn resolve_nerd_font_glyphs(user_choice: Option<bool>, tui_shaped: bool) -> bool {
        user_choice.unwrap_or(!tui_shaped)
    }

    /// `Self::default_ribbon_visible`'s own narrow/short cutoff — a
    /// classic 80×24 terminal still shows the ribbon expanded; a
    /// narrower or shorter one (a half-width tmux/`screen -x` pane, a
    /// small SSH window) starts collapsed instead, since a multi-group
    /// tab strip has nowhere to go there. `backend.viewport()` reports
    /// TUI dimensions directly in terminal cells (see `Self::cell_size`'s
    /// own doc on surface-native units), so these compare straight
    /// against `vp.width`/`vp.height` with no unit conversion.
    const RIBBON_MIN_COLS: f32 = 80.0;
    const RIBBON_MIN_ROWS: f32 = 20.0;

    /// Default for `ribbon_visible` before the user ever picks one via
    /// `menu::RIBBON_VISIBLE` — always expanded on a pixel backend (a
    /// resizable GTK/macOS/Windows window has no equivalent squeeze),
    /// collapsed on a TUI viewport narrower or shorter than
    /// `Self::RIBBON_MIN_COLS`×`Self::RIBBON_MIN_ROWS`.
    fn default_ribbon_visible(backend: &dyn Backend) -> bool {
        if !Self::is_tui_shaped(backend) {
            return true;
        }
        let vp = backend.viewport();
        vp.width >= Self::RIBBON_MIN_COLS && vp.height >= Self::RIBBON_MIN_ROWS
    }

    /// `self.ribbon_visible`'s resolved value for this frame —
    /// `Self::default_ribbon_visible` until the user explicitly toggles
    /// View › Ribbon. Factored out of `refresh` and `run_command_id`'s
    /// own `menu::RIBBON_VISIBLE` arm (both used to inline this same
    /// `unwrap_or_else`) so every other caller — `Self::ribbon_rects`,
    /// `Self::bands` via `Self::ribbon_bar_height` — agrees with them on
    /// whether the ribbon is showing this frame.
    fn resolved_ribbon_visible(&self, backend: &dyn Backend) -> bool {
        self.ribbon_visible
            .unwrap_or_else(|| Self::default_ribbon_visible(backend))
    }

    /// Whether the menu bar currently has a dropdown open — the
    /// "uncontrolled menu" state `AppMenu::live`'s own doc describes:
    /// this app never calls `AppMenu::apply`, so the live view lives in
    /// `self.app_menu_state.view`, not `self.app_menu`'s own (always
    /// default) one `AppMenu::is_open` reads. `render` uses this to skip
    /// painting the ribbon while a dropdown is open — an open dropdown's
    /// own cascade paints into the exact rows the ribbon otherwise
    /// occupies (`crate::menu::TABS` names overlap `crate::ribbon`'s own
    /// tab names, and a group header like "Font" can collide with a
    /// same-named ribbon *button*, e.g. `home.fontName`), and a pixel
    /// backend's `click_text` resolves that collision to whichever ran
    /// painted first, not whichever sits visually on top.
    fn menu_dropdown_open(&self) -> bool {
        self.app_menu_state
            .view
            .as_ref()
            .is_some_and(|v| v.open_item.is_some())
    }

    /// `self.ribbon_active_tab`'s resolved value against this frame's
    /// `self.view.ribbon_tabs`: the user's own pick when it still names
    /// a tab the catalog places something under this frame, otherwise
    /// "Home" (Excel's own ribbon always opens there) when the catalog
    /// has one, otherwise whichever tab happens to be first — same
    /// "fall back rather than show nothing" reasoning as
    /// `Self::resolved_ribbon_visible`. `None` only when `ribbon_tabs`
    /// itself is empty, which a real `CATALOG` never produces.
    ///
    /// "Home" over the catalog's own first tab specifically because
    /// that first tab is "File" (`CATALOG`'s own placement order, not
    /// alphabetical or curated) — whose own ribbon group duplicates
    /// labels (`Close`, `Save`, …) the always-visible File dropdown
    /// menu already shows, so defaulting there would leave two
    /// same-text, differently-behaved click targets on screen at once.
    fn resolved_ribbon_active_tab(&self) -> Option<&'static str> {
        self.ribbon_active_tab
            .filter(|name| self.view.ribbon_tabs.iter().any(|t| t.tab == *name))
            .or_else(|| {
                self.view
                    .ribbon_tabs
                    .iter()
                    .find(|t| t.tab == "Home")
                    .or_else(|| self.view.ribbon_tabs.first())
                    .map(|t| t.tab)
            })
    }

    /// Rows `Self::ribbon_rects`' own toolbar rect reserves when the
    /// active tab's `Toolbar` actually boxes its groups — confirmed
    /// through [`Self::ribbon_tab_boxes_groups`] rather than assumed,
    /// see [`Self::ribbon_toolbar_rows`] — each
    /// `resolve_bar_height(backend.chrome_line_height())` tall — enough
    /// for `crate::ribbon::toolbar`'s own captioned `ToolbarButton::Group`s
    /// to actually show both of what they carry rather than silently
    /// degrading: one row for a group's `Large`-sized children to stack
    /// icon over label into (`quadraui`'s own
    /// `cell_paint::draw_group_horizontal` doc: a `Large` child with no
    /// second row falls back to a single-row fit instead), plus one
    /// more for the group's own caption (`group_caption_row`'s doc: a
    /// caption with no row to spare "silently doesn't paint"), plus the
    /// first content row both already share. Three, not two, since a
    /// single group that carries both — every one of `toolbar`'s own
    /// groups, by construction — needs a row each for the stacked pair
    /// and a third for the caption underneath, confirmed by quadraui's
    /// own `group_caption_row`/`cell_item_width` tests
    /// ("caption + Large child in one group needs 3 rows").
    const RIBBON_TOOLBAR_ROWS: f32 = 3.0;

    /// The toolbar's rows on a pixel backend: one of buttons and one for
    /// the group captions. quadraui's pixel painter draws every button as
    /// one row (no icon-over-label stack,
    /// <https://github.com/JDonaghy/quadraui/issues/3928>), so the third
    /// row [`Self::RIBBON_TOOLBAR_ROWS`] reserves for stacking would stay
    /// blank. Raise this back when that lands.
    const RIBBON_TOOLBAR_ROWS_PIXEL: f32 = 2.0;

    /// Toolbar rows in `RibbonTier::Compact`: the buttons on one line.
    const RIBBON_TOOLBAR_ROWS_COMPACT: f32 = 1.0;

    /// Button size for the ribbon: `Large` (stacked icon over label) on a
    /// terminal, `Normal` (one row) on a pixel backend, which can't stack.
    /// A terminal in `RibbonTier::Compact` has one toolbar row, so there
    /// is nothing to stack in: `Normal` there too.
    fn ribbon_button_size(&self, backend: &dyn Backend) -> quadraui::ButtonSize {
        if Self::is_tui_shaped(backend) && self.ribbon_tier(backend) == RibbonTier::Full {
            quadraui::ButtonSize::Large
        } else {
            quadraui::ButtonSize::Normal
        }
    }

    /// Rows a terminal needs for the `RibbonTier::Full` ribbon (tab strip
    /// plus three toolbar rows) and still leave the grid usable. Shorter
    /// than this, down to [`Self::RIBBON_MIN_ROWS`], the ribbon is
    /// `Compact`.
    const RIBBON_FULL_ROWS: f32 = 24.0;

    /// Which rung of the ribbon's degrade ladder this frame is on.
    ///
    /// - **Full**: tab strip plus a three-row toolbar of boxed, captioned
    ///   groups with stacked buttons; groups that don't fit go behind `»`.
    ///   Every pixel backend, and a terminal at least
    ///   [`Self::RIBBON_FULL_ROWS`] tall.
    /// - **Compact**: tab strip plus a one-row toolbar, buttons not
    ///   stacked, no captions; the same `»` for what doesn't fit. A
    ///   terminal from [`Self::RIBBON_MIN_ROWS`] to just under Full.
    /// - **Hidden**: no ribbon rows at all. A terminal narrower or
    ///   shorter than [`Self::RIBBON_MIN_COLS`]×[`Self::RIBBON_MIN_ROWS`]
    ///   starts here, as does View › Ribbon off or Ctrl+F1. The menu bar
    ///   (every ribbon command lives in a menu), the command palette and
    ///   the vim `:` line carry everything at every tier.
    fn ribbon_tier(&self, backend: &dyn Backend) -> RibbonTier {
        if !self.resolved_ribbon_visible(backend) {
            RibbonTier::Hidden
        } else if !Self::is_tui_shaped(backend)
            || backend.viewport().height >= Self::RIBBON_FULL_ROWS
        {
            RibbonTier::Full
        } else {
            RibbonTier::Compact
        }
    }

    /// [`Self::RIBBON_TOOLBAR_ROWS`]'s own counterpart once the active
    /// tab's `Toolbar` is too wide for even quadraui's `IconOnly` tier
    /// and flattens to `Flat` (see `Self::ribbon_tab_boxes_groups`'s own
    /// doc): no caption row (a flattened `Group` has no box left to
    /// caption), just the two rows a top-level `Large` action still
    /// stacks icon over label into. Two, not three — reclaiming the
    /// row `Full`/`IconOnly` would have spent on the caption that
    /// `Flat` never paints, rather than reserving it anyway and leaving
    /// it blank.
    const RIBBON_TOOLBAR_ROWS_FLAT: f32 = 2.0;

    /// Whether `tab`'s own [`ribbon::toolbar`] would paint its groups
    /// boxed — captioned, with a `Large` child's icon stacked over its
    /// label — at `width` cells, or collapse every group flat (no
    /// caption, no border, each child spliced in as a plain top-level
    /// item) the way quadraui's own `cell_layout::choose_group_tier`
    /// decides for a bar too wide to box at either its `Full` or
    /// `IconOnly` tier.
    ///
    /// That tier decision is private to quadraui (`cell_layout` module,
    /// not re-exported) and purely a function of `width` — not of how
    /// many rows the toolbar is offered — so this resolves it
    /// indirectly instead of reimplementing it: probe
    /// [`DrawsPrimitives::layout_primitive`] at a throwaway one-row
    /// height and read back whether any
    /// [`quadraui::ToolbarItemKind::Group`] survived in the result.
    /// `Full`/`IconOnly` keep every [`ToolbarButton::Group`] as one
    /// `Group`-kind item with its children nested under
    /// `group_children`; `Flat` has spliced every child onto
    /// `visible_items` directly, so no `Group` kind appears at all. The
    /// probe's own one-row height can't itself change which tier this
    /// reports (`choose_group_tier` never reads it), so this agrees
    /// with whatever height `Self::ribbon_rects` ultimately offers the
    /// real toolbar.
    fn ribbon_tab_boxes_groups(
        tab: &ribbon::RibbonTabView,
        nerd_font_glyphs: bool,
        backend: &dyn Backend,
        width: f32,
    ) -> bool {
        let bar = ribbon::toolbar(tab, nerd_font_glyphs);
        let probe = Rect::new(0.0, 0.0, width, 1.0);
        let layout: ToolbarLayout = backend.layout_primitive(probe, &bar).layout;
        layout
            .visible_items
            .iter()
            .any(|item| item.kind == ToolbarItemKind::Group)
    }

    /// This frame's row budget for `Self::ribbon_rects`' toolbar rect —
    /// [`Self::RIBBON_TOOLBAR_ROWS`] when the active tab's own
    /// `Toolbar` boxes its groups at this frame's width
    /// (`Self::ribbon_tab_boxes_groups`), [`Self::RIBBON_TOOLBAR_ROWS_FLAT`]
    /// once it's too wide even for `IconOnly` and flattens. Always the
    /// boxed figure on a pixel backend: quadraui's group-degrade tiers
    /// are a TUI cell-grid concept (`cell_layout`, `#[cfg(feature =
    /// "tui")]`) that a pixel surface's own toolbar layout never
    /// applies — every `Group` there always boxes, so probing would
    /// just waste a `layout_primitive` call to confirm what's already
    /// true. Falls back to the same boxed figure if the active tab
    /// can't be resolved at all (`self.view.ribbon_tabs` empty before
    /// the first `refresh`), so a missing tab never shrinks the row
    /// budget out from under a toolbar that hasn't been measured yet.
    fn ribbon_toolbar_rows(&self, backend: &dyn Backend) -> f32 {
        if !Self::is_tui_shaped(backend) {
            return Self::RIBBON_TOOLBAR_ROWS_PIXEL;
        }
        if self.ribbon_tier(backend) == RibbonTier::Compact {
            return Self::RIBBON_TOOLBAR_ROWS_COMPACT;
        }
        let boxes_groups = self
            .resolved_ribbon_active_tab()
            .and_then(|name| self.view.ribbon_tabs.iter().find(|t| t.tab == name))
            .map(|tab| {
                Self::ribbon_tab_boxes_groups(
                    tab,
                    self.nerd_font_glyphs,
                    backend,
                    backend.viewport().width,
                )
            })
            .unwrap_or(true);
        if boxes_groups {
            Self::RIBBON_TOOLBAR_ROWS
        } else {
            Self::RIBBON_TOOLBAR_ROWS_FLAT
        }
    }

    /// This frame's ribbon band height: one tab-strip row plus
    /// [`Self::ribbon_toolbar_rows`] toolbar rows, each
    /// `resolve_bar_height(backend.chrome_line_height())` tall — the
    /// same "one chrome row" sizing `Self::menu_bar_rect` already uses.
    /// `0.0` while `Self::resolved_ribbon_visible` is `false`, so
    /// `Self::bands`'s own offset collapses straight back to just the
    /// menu bar's height and every content band reclaims the room the
    /// instant the ribbon collapses.
    fn ribbon_bar_height(&self, backend: &dyn Backend) -> f32 {
        if !self.resolved_ribbon_visible(backend) {
            return 0.0;
        }
        resolve_bar_height(backend.chrome_line_height()) * (1.0 + self.ribbon_toolbar_rows(backend))
    }

    /// `(tab-strip rect, toolbar rect)`: `Self::ribbon_bar_height`'s own
    /// band, directly below `Self::menu_bar_rect`, split into its
    /// one-row tab strip and [`Self::ribbon_toolbar_rows`]-row toolbar
    /// body. `None` while the ribbon is collapsed, so `render` paints
    /// nothing and `handle`'s own click routing has nothing to
    /// hit-test against — both read this instead of re-deriving the
    /// same geometry by hand, so they can't disagree about where the
    /// ribbon sits.
    fn ribbon_rects(&self, backend: &dyn Backend) -> Option<(Rect, Rect)> {
        if !self.resolved_ribbon_visible(backend) {
            return None;
        }
        let vp = backend.viewport();
        let menu_h = self.top_chrome_height(backend);
        let row_h = resolve_bar_height(backend.chrome_line_height());
        let tabs = Rect::new(0.0, menu_h, vp.width, row_h);
        let toolbar = Rect::new(
            0.0,
            menu_h + row_h,
            vp.width,
            row_h * self.ribbon_toolbar_rows(backend),
        );
        Some((tabs, toolbar))
    }

    /// Whether the ribbon's own keyboard cursor (`self.ribbon_focus`)
    /// claims this keystroke rather than letting `handle`'s own
    /// takeover block fall through to the shortcut handlers below it
    /// (quit, find, the command palette, Ctrl+F1, and every Ctrl/Cmd
    /// engine shortcut like Ctrl+S/Ctrl+Z/Ctrl+B). Only the keys
    /// `Self::handle_ribbon_tab_key`/`Self::handle_ribbon_button_key`
    /// actually act on are claimed: unmodified arrows, Tab/Shift+Tab,
    /// Home/End, Enter, Space, Escape and F6. A Ctrl/Cmd/Alt chord is
    /// never claimed, even while the ribbon holds focus — nothing in
    /// issue #98 asks the ribbon to swallow global chords, and a real
    /// ribbon (Excel's included) doesn't either.
    fn ribbon_key_claims(key: &Key, modifiers: &Modifiers) -> bool {
        if modifiers.ctrl || modifiers.cmd || modifiers.alt {
            return false;
        }
        matches!(
            key,
            Key::Named(
                NamedKey::Left
                    | NamedKey::Right
                    | NamedKey::Up
                    | NamedKey::Down
                    | NamedKey::Tab
                    | NamedKey::Home
                    | NamedKey::End
                    | NamedKey::Enter
                    | NamedKey::Escape
                    | NamedKey::F(6)
            )
        ) || matches!(key, Key::Char(' '))
    }

    /// Dispatch one keystroke while `self.ribbon_focus` is `Some` —
    /// `handle`'s own takeover block is the only caller, and only after
    /// `Self::ribbon_key_claims` has already confirmed this specific key
    /// is one the ribbon's keyboard cursor acts on. F6 and Escape leave
    /// the ribbon's own keyboard cursor unconditionally (back to `None`,
    /// handing focus back to the grid); everything else routes to
    /// whichever of `Self::handle_ribbon_tab_key`/
    /// `Self::handle_ribbon_button_key` matches `self.ribbon_focus`'s own
    /// variant. A key neither of those recognises still returns
    /// `Reaction::Continue` rather than falling through to the grid —
    /// `Self::ribbon_key_claims` already filtered out anything meant to
    /// reach a shortcut handler instead, so what's left really is just
    /// swallowed.
    fn handle_ribbon_key(
        &mut self,
        key: &Key,
        modifiers: &Modifiers,
        backend: &mut dyn Backend,
    ) -> Reaction {
        if matches!(key, Key::Named(NamedKey::F(6))) && *modifiers == Modifiers::default()
            || matches!(key, Key::Named(NamedKey::Escape))
        {
            self.ribbon_focus = None;
            self.refresh(backend);
            return Reaction::Redraw;
        }
        match self.ribbon_focus {
            Some(RibbonFocus::Tab(idx)) => self.handle_ribbon_tab_key(idx, key, backend),
            Some(RibbonFocus::Button(id)) => {
                self.handle_ribbon_button_key(id, key, modifiers, backend)
            }
            Some(RibbonFocus::Title(id)) => self.handle_title_key(id, key, modifiers, backend),
            None => Reaction::Continue,
        }
    }

    /// Left/Right move `idx` (an index into `self.view.ribbon_tabs`) one
    /// step, clamped rather than wrapped — the same clamp
    /// `TabBar::handle_key_routed` itself uses for its own Left/Right —
    /// and immediately re-resolve `self.ribbon_active_tab` to match, the
    /// same live-preview-on-arrow behaviour a mouse click already gets
    /// (`handle`'s own ribbon tab-strip click arm). Down or Enter move
    /// into the now-active tab's own `Toolbar`, landing on its first
    /// [`ribbon::focus_stops`] entry — a tab with no enabled button at
    /// all (never true for a real catalog tab, but not assumed) leaves
    /// the cursor on the tab strip rather than panicking.
    fn handle_ribbon_tab_key(
        &mut self,
        idx: usize,
        key: &Key,
        backend: &mut dyn Backend,
    ) -> Reaction {
        let len = self.view.ribbon_tabs.len();
        if len == 0 {
            return Reaction::Continue;
        }
        match key {
            Key::Named(NamedKey::Left) => {
                let next = idx.saturating_sub(1);
                self.ribbon_focus = Some(RibbonFocus::Tab(next));
                self.ribbon_active_tab = self.view.ribbon_tabs.get(next).map(|t| t.tab);
            }
            Key::Named(NamedKey::Right) => {
                let next = (idx + 1).min(len - 1);
                self.ribbon_focus = Some(RibbonFocus::Tab(next));
                self.ribbon_active_tab = self.view.ribbon_tabs.get(next).map(|t| t.tab);
            }
            Key::Named(NamedKey::Up) => {
                let Some(first) = self.title_stops(backend).first().copied() else {
                    return Reaction::Continue;
                };
                self.ribbon_focus = Some(RibbonFocus::Title(first));
            }
            Key::Named(NamedKey::Down) | Key::Named(NamedKey::Enter) => {
                let first_stop = self
                    .view
                    .ribbon_tabs
                    .get(idx)
                    .map(|tab| {
                        ribbon::toolbar_sized(
                            tab,
                            self.nerd_font_glyphs,
                            self.ribbon_button_size(backend),
                        )
                    })
                    .and_then(|bar| ribbon::focus_stops(&bar).first().copied());
                match first_stop {
                    Some(first) => self.ribbon_focus = Some(RibbonFocus::Button(first)),
                    None => return Reaction::Continue,
                }
            }
            _ => return Reaction::Continue,
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// Left/Right (and Tab/Shift+Tab, the same alias quadraui's own
    /// `Toolbar` module doc describes: "the host advances
    /// `Toolbar::focused_index` with Tab/Shift-Tab") move `idx` among
    /// the active tab's own [`ribbon::focus_stops`], clamped at either
    /// end rather than wrapped. Home/End jump to the first/last stop.
    /// Up leaves the toolbar body back to the tab strip, landing on the
    /// active tab itself. Enter/Space run the focused button's own
    /// catalog command through [`CalcApp::run_command_id`] — the same
    /// dispatch a click on it already uses — and leave `self.ribbon_focus`
    /// untouched so a repeated Enter (or a following arrow key) keeps
    /// working without needing F6 again.
    fn handle_ribbon_button_key(
        &mut self,
        id: WidgetId,
        key: &Key,
        modifiers: &Modifiers,
        backend: &mut dyn Backend,
    ) -> Reaction {
        let Some(tab_name) = self.resolved_ribbon_active_tab() else {
            return Reaction::Continue;
        };
        if matches!(key, Key::Named(NamedKey::Up)) {
            let tab_idx = self
                .view
                .ribbon_tabs
                .iter()
                .position(|t| t.tab == tab_name)
                .unwrap_or(0);
            self.ribbon_focus = Some(RibbonFocus::Tab(tab_idx));
            self.refresh(backend);
            return Reaction::Redraw;
        }
        let Some(tab) = self.view.ribbon_tabs.iter().find(|t| t.tab == tab_name) else {
            return Reaction::Continue;
        };
        let bar =
            ribbon::toolbar_sized(tab, self.nerd_font_glyphs, self.ribbon_button_size(backend));
        let stops = ribbon::focus_stops(&bar);
        if stops.is_empty() {
            return Reaction::Continue;
        }
        let pos = stops.iter().position(|&s| s == id).unwrap_or(0);
        match key {
            Key::Named(NamedKey::Left) => {
                self.ribbon_focus = Some(RibbonFocus::Button(stops[pos.saturating_sub(1)]));
            }
            Key::Named(NamedKey::Right) => {
                self.ribbon_focus =
                    Some(RibbonFocus::Button(stops[(pos + 1).min(stops.len() - 1)]));
            }
            Key::Named(NamedKey::Tab) if modifiers.shift => {
                self.ribbon_focus = Some(RibbonFocus::Button(stops[pos.saturating_sub(1)]));
            }
            Key::Named(NamedKey::Tab) => {
                self.ribbon_focus =
                    Some(RibbonFocus::Button(stops[(pos + 1).min(stops.len() - 1)]));
            }
            Key::Named(NamedKey::Home) => {
                self.ribbon_focus = Some(RibbonFocus::Button(stops[0]));
            }
            Key::Named(NamedKey::End) => {
                self.ribbon_focus = Some(RibbonFocus::Button(
                    *stops.last().expect("checked non-empty above"),
                ));
            }
            // `self.ribbon_focus` is carried over from whichever frame
            // last set it, but `stops` is rebuilt fresh from this
            // frame's `View` on every keystroke — so the button it
            // names can have gone from enabled to disabled in between
            // (by the very command it just ran, or by some other state
            // change) while focus itself stays parked on it. `stops`
            // only ever lists enabled buttons (`focus_stops`'s own
            // doc/test), so checking membership here is the keyboard
            // twin of the click path's `ToolbarHit::Button` guarantee
            // (`handle`'s own ribbon click arm) — and of
            // `disabled_ribbon_button_refuses_to_run` for clicks.
            Key::Named(NamedKey::Enter) | Key::Char(' ') => {
                if !stops.contains(&id) {
                    return Reaction::Continue;
                }
                let anchor = self
                    .ribbon_rects(backend)
                    .map_or(Point::new(0.0, 0.0), |(_, bar)| {
                        Point::new(bar.x, bar.y + bar.height)
                    });
                return self.activate_ribbon_button(id, anchor, backend);
            }
            _ => return Reaction::Continue,
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// The title row as this frame draws it.
    fn title_bar(&self) -> Toolbar {
        titlebar::toolbar(
            &self.view.title,
            self.nerd_font_glyphs,
            self.view.title_availability,
        )
    }

    /// Enabled title-row buttons, in order: the keyboard cursor's stops.
    /// Empty when this window has no title row.
    fn title_stops(&self, backend: &dyn Backend) -> Vec<WidgetId> {
        if self.title_toolbar_rect(backend).is_none() {
            return Vec::new();
        }
        ribbon::focus_stops(&self.title_bar())
    }

    /// Run a title-row button: the palette button opens the palette, every
    /// other id is a catalog command. The one path a click and Enter share.
    fn activate_title_button(&mut self, id: WidgetId, backend: &mut dyn Backend) -> Reaction {
        if id.as_str() == titlebar::PALETTE_ID {
            self.ribbon_focus = None;
            self.open_palette(None, backend)
        } else {
            self.run_command_id(id.as_str(), backend)
        }
    }

    /// Keys while the cursor is in the title row: Left/Right/Tab/Shift+Tab
    /// and Home/End move among its enabled buttons (clamped), Down drops to
    /// the ribbon's tab strip when it shows, Enter/Space activate. F6 and
    /// Escape are handled by `handle_ribbon_key` before this.
    fn handle_title_key(
        &mut self,
        id: WidgetId,
        key: &Key,
        modifiers: &Modifiers,
        backend: &mut dyn Backend,
    ) -> Reaction {
        let stops = self.title_stops(backend);
        if stops.is_empty() {
            self.ribbon_focus = None;
            return Reaction::Redraw;
        }
        let pos = stops.iter().position(|&s| s == id).unwrap_or(0);
        let last = stops.len() - 1;
        let to = match key {
            Key::Named(NamedKey::Left) => pos.saturating_sub(1),
            Key::Named(NamedKey::Right) => (pos + 1).min(last),
            Key::Named(NamedKey::Tab) if modifiers.shift => pos.saturating_sub(1),
            Key::Named(NamedKey::Tab) => (pos + 1).min(last),
            Key::Named(NamedKey::Home) => 0,
            Key::Named(NamedKey::End) => last,
            Key::Named(NamedKey::Down) => {
                if self.ribbon_rects(backend).is_none() {
                    return Reaction::Continue;
                }
                let idx = self
                    .view
                    .ribbon_tabs
                    .iter()
                    .position(|t| Some(t.tab) == self.resolved_ribbon_active_tab())
                    .unwrap_or(0);
                self.ribbon_focus = Some(RibbonFocus::Tab(idx));
                self.refresh(backend);
                return Reaction::Redraw;
            }
            Key::Named(NamedKey::Enter) | Key::Char(' ') => {
                // Stops list only enabled buttons, so a button that went
                // grey since focus landed on it (Undo with nothing left)
                // is refused here, as it is for a click.
                if !stops.contains(&id) {
                    return Reaction::Continue;
                }
                return self.activate_title_button(id, backend);
            }
            _ => return Reaction::Continue,
        };
        self.ribbon_focus = Some(RibbonFocus::Title(stops[to]));
        self.refresh(backend);
        Reaction::Redraw
    }

    /// `(row_height, col_width)` to write onto `CellGrid::default_row_height`/
    /// `CellGrid::default_col_width`, derived from the backend's own
    /// chrome metrics. Those fields are raw surface-native
    /// units — cells on TUI, pixels everywhere else — so a pixel backend
    /// must pick real pixel sizes itself rather than inherit the
    /// TUI-shaped `1.0`/`8.0` constructor defaults, which would make
    /// GTK/macOS/Windows paint 1px rows and fetch the whole sheet as the
    /// "visible" window. Mirrors `quadraui-gallery`'s own
    /// `CellGridDemo::cell_size`.
    fn cell_size(backend: &dyn Backend) -> (f32, f32) {
        Self::resolve_cell_size(backend.chrome_line_height(), backend.char_width())
    }

    /// The pure formula behind [`Self::cell_size`], split out so it's
    /// unit-testable on plain floats — every `Backend` this workspace can
    /// build against in a headless test run reports a `chrome_line_height`
    /// of `1.0` (the TUI shape), so a test going through `&dyn Backend`
    /// alone could never reach the pixel-sizing branch a native window
    /// actually takes.
    fn resolve_cell_size(chrome_line_height: f32, char_width: f32) -> (f32, f32) {
        if chrome_line_height <= 1.0 {
            (1.0, 8.0)
        } else {
            (chrome_line_height, char_width * 10.0)
        }
    }

    /// The window/terminal title: the workbook's display name plus a
    /// trailing dirty marker when it has unsaved changes.
    fn window_title(name: &str, dirty: bool) -> String {
        if dirty {
            format!("{name} •")
        } else {
            name.to_string()
        }
    }

    /// Re-read exactly the visible window from the engine and rebuild
    /// `self.view` — called from `setup` and every `handle`, which are the
    /// only places with a `backend` to resolve `CellGrid::layout` against.
    /// Also the one place that retitles the window/terminal
    /// (`backend.window()`), since it is the same "did a command just
    /// run" cue the rest of the view uses.
    fn refresh(&mut self, backend: &mut dyn Backend) {
        // Resolved before `grid_rect` below reads `self.view.charts.len()`
        // to size the cell-grid rect it carves a chart panel out of — a
        // chart inserted this very frame must narrow that rect on the
        // same frame, not lag one behind the panel `View::screen` paints
        // it into once `self.view` is rebuilt further down.
        self.view.charts = chart_view::charts(&mut self.session);
        let (row_height, col_width) = Self::cell_size(backend);
        self.grid.default_row_height = row_height;
        self.grid.default_col_width = col_width;
        // Frozen panes, gridlines and column widths are the active
        // sheet's own (saved with the workbook, set through View/Home
        // commands); zebra striping is this app's.
        if let Some(sheet_view) = SheetView::read(&self.session, col_width) {
            sheet_view.apply(&mut self.grid);
        }
        self.grid.striped = self.striped;
        let rect = self.grid_rect(backend);
        let layout = Self::grid_layout(&self.grid, backend, rect).layout;
        // A trailing space on each visible row's number, so it doesn't
        // run straight into column A's text: the TUI painter
        // right-aligns row numbers flush against the gutter's edge.
        if Self::is_tui_shaped(backend) {
            self.grid.row_labels = layout
                .rows
                .iter()
                .map(|r| (r.index, format!("{} ", r.index + 1)))
                .collect();
        }
        let point_bounds = self.point_mode_bounds();
        // A `HashSet` rather than `self.search_hits.contains`'s own
        // linear scan: this runs once per visible cell, every frame
        // vim's search highlight is live, not just while a search
        // command itself is running. Empty on any sheet other than
        // `search_hits_sheet` — see `search_hits`'s own doc for why a
        // sheet switch must not carry another sheet's matches over.
        let search_hits: std::collections::HashSet<(usize, usize)> =
            if self.search_hits_sheet == self.active_sheet_name() {
                self.search_hits.iter().copied().collect()
            } else {
                std::collections::HashSet::new()
            };
        let cells: Vec<Vec<Cell>> = layout
            .rows
            .iter()
            .map(|r| {
                layout
                    .cols
                    .iter()
                    .map(|c| {
                        let mut cell =
                            self.grid_cell(&Address::new(r.index as u32, c.index as u32).a1());
                        if let Some((top, left, bottom, right)) = point_bounds
                            && (top..=bottom).contains(&r.index)
                            && (left..=right).contains(&c.index)
                        {
                            cell.style.bg = Some(POINT_TINT);
                        } else if search_hits.contains(&(r.index, c.index)) {
                            cell.style.bg = Some(SEARCH_TINT);
                        }
                        cell
                    })
                    .collect()
            })
            .collect();
        // `row_scroll`/`col_scroll` are ranks *past* the frozen prefix,
        // but `loaded_row_start`/`loaded_col_start` are absolute sheet
        // indices (see `CellGrid::cells_window`'s doc) — add the frozen
        // count back so the two conventions agree. Mirrors quadraui's own
        // `examples/common/cell_grid_demo.rs::CellGridDemo::render`.
        self.grid.loaded_row_start =
            self.grid.frozen_rows.min(self.grid.row_count) + self.grid.row_scroll;
        self.grid.loaded_col_start =
            self.grid.frozen_cols.min(self.grid.col_count) + self.grid.col_scroll;
        self.grid.cells = cells;
        let grid = self.grid.clone();

        let a1 = self.cursor().a1();
        let (top, left, bottom, right) = self.grid.selection_bounds();
        let selection_is_range = !(top == bottom && left == right)
            || (self.keymap == Keymap::Vim && self.vim.visual.is_some());
        let selection_label = if !selection_is_range {
            a1.clone()
        } else {
            format!(
                "{}:{}",
                Address::new(top as u32, left as u32).a1(),
                Address::new(bottom as u32, right as u32).a1()
            )
        };

        let active_input = self.cell_input(&a1);
        let active_text = self.cell_text(&a1);
        let formula = formula_bar::build_field(&active_input, &self.grid, self.formula_focused);

        // `selection.stats` reads the engine's own `d.selection.ranges`,
        // not `self.grid`'s own — `sync_selection` is what normally
        // keeps those two in step for palette/clipboard commands (see its
        // own doc), and the status bar needs it just as much, every
        // frame, so it doesn't report last frame's selection or default
        // to the engine's `A1`.
        let _ = self.sync_selection();
        let selection_stats = self
            .execute("selection.stats", json!({}))
            .map(|stats| Self::selection_stats_label(&stats))
            .unwrap_or_default();

        // `TabBar`'s contract (`TabBarPrimitiveLayout::
        // corrected_scroll_offset`'s doc): resolve this frame's scroll
        // offset against the backend's own measurements and write the
        // corrected value back before this same frame paints, rather
        // than waiting for the next one — an `activate_sheet` that lands
        // past the bar's visible range must make that tab visible
        // immediately, not after one more event. `layout.
        // resolved_scroll_offset` is not what computes this: it is only
        // the stored offset clamped to a valid index, not fitted to the
        // active tab.
        let tab_bar_rect = self.tab_bar_rect(backend);
        let provisional_bar = sheets::tab_bar(&self.session, self.tab_scroll);
        self.tab_scroll = backend
            .layout_primitive(tab_bar_rect, &provisional_bar)
            .corrected_scroll_offset;
        let tab_bar = sheets::tab_bar(&self.session, self.tab_scroll);

        // Re-fetched only while open — see `View::sidebar_names`'s own
        // doc for why a closed sidebar leaves this empty instead of
        // paying for the query every frame.
        let sidebar_names = if self.sidebar.is_open() {
            sidebar::fetch_names(&mut self.session)
        } else {
            Vec::new()
        };

        // Moved out rather than recomputed: the early assignment at the
        // top of this function already resolved it against this frame's
        // engine state, and `chart_view::charts` isn't cheap enough (one
        // `sheet.read` per series) to pay for twice a frame.
        let charts = std::mem::take(&mut self.view.charts);

        // An open find panel's matches follow edits, undo and sheet
        // switches, and its "n of m" follows the cursor.
        if self.find.is_some() {
            self.search(false, backend);
        }

        // Drives `Backend::nerd_fonts_enabled` from this app's own
        // setting every frame — see `nerd_font_glyphs`'s own doc for why
        // this, not the backend's default, is the one source of truth
        // once this field exists.
        self.nerd_font_glyphs =
            Self::resolve_nerd_font_glyphs(self.nerd_font_override, Self::is_tui_shaped(backend));
        backend.set_nerd_fonts(self.nerd_font_glyphs);
        let ribbon_visible = self.resolved_ribbon_visible(backend);
        // Re-classify against the engine's current state — e.g. "Undo"
        // greys out the instant there's nothing left to undo. Cheap
        // enough to rebuild every refresh (same cost the palette already
        // pays every time it opens) rather than tracking what changed.
        let mut menus = menu::menus_for(
            &self.session,
            self.striped,
            self.nerd_font_glyphs,
            ribbon_visible,
            self.keymap == Keymap::Vim,
        );
        // An in-window bar under a visible ribbon carries only
        // File/Edit/View: the ribbon's tab strip already lists
        // Home/Insert/Formulas/Data, and two rows of the same names is
        // what #176 removes. Hide the ribbon (or fall to the TUI's
        // Hidden tier) and the full bar is back, so menus stay the floor.
        // A native bar is reduced at paint time instead.
        self.full_menus = menus.clone();
        if ribbon_visible && !Self::native_menu_bar(backend) {
            menus = menu::native_menus(&menus);
        }
        self.app_menu.set_menus(menus);
        // Rebuilt unconditionally, same as `app_menu` just above — see
        // `View::ribbon_tabs`'s own doc for why this doesn't gate on
        // `ribbon_visible`.
        let ribbon_tabs = ribbon::ribbon_tabs(&self.session);
        let title = self
            .session
            .doc()
            .map(|doc| Self::window_title(&doc.display_title(), doc.is_dirty()))
            .unwrap_or_default();
        let enabled = |id: &str| {
            gridcraft_engine::find_command(id).is_none_or(|spec| spec.info(&self.session).enabled)
        };
        let title_availability = titlebar::Availability {
            undo: enabled("edit.undo"),
            redo: enabled("edit.redo"),
        };

        self.view = View {
            grid: Some(grid),
            tab_bar: Some(tab_bar),
            charts,
            ribbon_tabs,
            title,
            title_availability,
            sidebar_names,
            selection_label,
            selection_stats,
            active_input,
            active_text,
            formula,
            error: self.error.clone(),
            mode: self.mode(),
            keymap: self.keymap,
            selection_is_range,
            tui_shaped: Self::is_tui_shaped(backend),
            pointing: self.point_mode.is_some(),
            vim_pending: if self.keymap == Keymap::Vim {
                self.vim.pending_display()
            } else {
                String::new()
            },
        };

        if let Ok(doc) = self.session.doc() {
            let title = Self::window_title(&doc.display_title(), doc.is_dirty());
            if self.last_title.as_deref() != Some(title.as_str())
                && let Some(window) = backend.window()
                && window.set_title(&title).is_ok()
            {
                self.last_title = Some(title);
            }
        }
    }

    /// What the keyboard is driving right now — see [`Mode`].
    fn mode(&self) -> Mode {
        if self.find.as_ref().is_some_and(|f| f.focused) {
            Mode::Find
        } else if self.grid.editing.is_some() {
            Mode::Edit
        } else {
            Mode::Ready
        }
    }

    /// Formats `selection.stats`'s result (`{count, numeric, sum, min,
    /// max, average}`, `average` null when `numeric` is `0`) as Excel's
    /// own status-bar summary: `Average: … Count: … Sum: …` once the
    /// selection has at least one number, falling back to just `Count:
    /// …` for a selection that's all text/empty, same as Excel. An empty
    /// selection (`count == 0`) reports nothing, so `status_surface`
    /// paints no segment at all rather than a bare `Count: 0`.
    fn selection_stats_label(stats: &Value) -> String {
        let count = stats.get("count").and_then(Value::as_u64).unwrap_or(0);
        if count == 0 {
            return String::new();
        }
        let numeric = stats.get("numeric").and_then(Value::as_u64).unwrap_or(0);
        if numeric == 0 {
            return format!("Count: {count}");
        }
        let sum = stats.get("sum").and_then(Value::as_f64).unwrap_or(0.0);
        let average = stats.get("average").and_then(Value::as_f64).unwrap_or(0.0);
        format!(
            "Average: {}   Count: {count}   Sum: {}",
            Self::format_stat_number(average),
            Self::format_stat_number(sum)
        )
    }

    /// A whole number with no decimals, otherwise two — this is a status-
    /// bar summary, not a cell value, so it doesn't go through the
    /// engine's cell-format machinery the way `cell_text` does.
    fn format_stat_number(n: f64) -> String {
        if n.fract() == 0.0 && n.abs() < 1e15 {
            format!("{n:.0}")
        } else {
            format!("{n:.2}")
        }
    }
}

impl Default for CalcApp {
    fn default() -> Self {
        Self::new()
    }
}

/// [`EventHost`] impl backing `CalcApp`'s own hand-rolled dispatch into
/// [`CellGrid::handle`] (`CalcApp::dispatch_to_grid`) — mirrors
/// quadraui's own `examples/common/cell_grid_demo.rs::DemoHost`: this app
/// has no hit-test/focus-cycling router of its own for `request_focus`/
/// `capture_pointer`/`release_pointer`/`set_cursor`/`request_redraw` to
/// report back to (every event `dispatch_to_grid` is handed has already
/// been resolved to belong to the grid by `CalcApp::handle`'s own band
/// checks), so only [`Self::emit`] (an extra `UiEvent::CellGrid` a
/// commit's `cx.emit` call attaches alongside its own
/// `CellEditCommitted`) carries anything real.
struct WidgetHost {
    units: Units,
    emitted: Vec<UiEvent>,
}

impl WidgetHost {
    fn new(units: Units) -> Self {
        Self {
            units,
            emitted: Vec::new(),
        }
    }
}

impl EventHost for WidgetHost {
    fn is_focused(&self, _id: &WidgetId, _sub: Option<SubTarget>) -> bool {
        false
    }

    fn request_focus(&mut self, _id: &WidgetId, _sub: Option<SubTarget>) {}

    fn capture_pointer(&mut self, _id: &WidgetId) {}

    fn release_pointer(&mut self) {}

    fn set_cursor(&mut self, _cursor: PointerShape) {}

    fn request_redraw(&mut self) {}

    fn emit(&mut self, event: UiEvent) {
        self.emitted.push(event);
    }

    fn units(&self) -> Units {
        self.units
    }
}

impl View {
    /// The whole screen as `ScreenLayout` surfaces, back to front:
    /// formula bar, grid, chart panel, tab strip, status bar.
    fn screen(&self, bands: Bands, name_box_width: f32, char_width: f32) -> ScreenLayout {
        let mut layout = ScreenLayout::new();
        let (name_box, field) = CalcApp::split_formula_band(bands.formula, name_box_width);
        layout.push(Surface::Widget {
            rect: name_box,
            widget: Box::new(self.name_box()),
        });
        layout.push(Surface::Widget {
            rect: field,
            widget: Box::new(self.formula.clone()),
        });
        let (grid_rect, tab_bar_rect) = CalcApp::carve_tab_strip(bands);
        let (cell_rect, chart_rect) = CalcApp::carve_chart_panel(grid_rect, self.charts.len());
        if let Some(grid) = &self.grid {
            layout.push(Surface::Widget {
                rect: cell_rect,
                widget: Box::new(grid.clone()),
            });
        }
        // Stacked evenly within the carved-off panel — see
        // `CalcApp::carve_chart_panel`'s own doc for why there's a rect
        // here at all exactly when `self.charts` isn't empty.
        if let Some(panel) = chart_rect {
            let each = panel.height / self.charts.len() as f32;
            for (i, chart) in self.charts.iter().enumerate() {
                layout.push(Surface::Widget {
                    rect: Rect::new(panel.x, panel.y + each * i as f32, panel.width, each),
                    widget: Box::new(chart.clone()),
                });
            }
        }
        if let Some(bar) = &self.tab_bar {
            layout.push(Surface::Widget {
                rect: tab_bar_rect,
                widget: Box::new(bar.clone()),
            });
        }
        layout.push(self.status_surface(bands.status, char_width));
        layout
    }

    /// The formula bar's leading name box: the cursor's address (or the
    /// selected range) and an `fx` marker, the way a spreadsheet labels
    /// the field beside it.
    fn name_box(&self) -> StatusBar {
        StatusBar {
            id: WidgetId::new("name-box"),
            left_segments: vec![
                StatusBarSegment {
                    text: format!(" {:<8} ", self.selection_label),
                    fg: Color::rgb(255, 255, 255),
                    bg: Color::rgb(31, 78, 121),
                    bold: true,
                    action_id: None,
                },
                StatusBarSegment {
                    text: " fx ".into(),
                    fg: Color::rgb(160, 190, 220),
                    bg: Color::rgb(24, 40, 60),
                    bold: false,
                    action_id: None,
                },
            ],
            right_segments: vec![],
        }
    }

    /// The status bar: mode badge, selection, the cursor cell's formula
    /// and value (or the last error) on the left; key hints and the
    /// selection summary on the right. The hints shrink to a shorter set
    /// when the full one doesn't fit in `rect` at `char_width` per
    /// character, and are the first thing to give way entirely to an
    /// error or a long formula.
    fn status_surface(&self, rect: Rect, char_width: f32) -> Surface {
        let detail = match (&self.error, self.active_input.starts_with('=')) {
            (Some(err), _) => format!(" {err} "),
            (None, true) => format!(" {}  →  {} ", self.active_input, self.active_text),
            (None, false) => format!(" {} ", self.active_input),
        };
        let bar_bg = Color::rgb(33, 66, 110);
        let badge_bg = match (self.error.is_some(), self.mode) {
            (true, _) => Color::rgb(160, 40, 40),
            (false, Mode::Ready) => Color::rgb(20, 45, 80),
            (false, Mode::Edit) => Color::rgb(140, 90, 10),
            (false, Mode::Find) => Color::rgb(30, 110, 70),
        };
        let stats = if self.selection_stats.is_empty() {
            String::new()
        } else {
            format!(" {} ", self.selection_stats)
        };
        // Excel's own "Enter"/"Edit" status-bar word: which keyboard mode
        // the in-progress edit is running in (see `CellEditMode`'s own
        // module doc in `quadraui::primitives::cell_grid`) — distinct
        // from `self.mode`'s own " EDIT " badge, which only says *that*
        // an edit is active, not which mode it's in. `None` whenever no
        // edit is active, so this segment disappears with it.
        let edit_submode = (self.mode == Mode::Edit)
            .then_some(self.grid.as_ref())
            .flatten()
            .map(|grid| match grid.edit_mode {
                CellEditMode::Edit => " Edit ",
                _ => " Enter ",
            });
        // "Point" shows alongside the Enter/Edit word above,
        // never instead of it — point mode only ever runs on top of
        // `CellEditMode::Enter`.
        let point_label = self.pointing.then_some(" Point ");
        let badge = self.mode.badge(self.keymap, self.selection_is_range);
        let vim_pending = (!self.vim_pending.is_empty()).then(|| format!(" {} ", self.vim_pending));
        let used = badge.chars().count()
            + vim_pending.as_ref().map_or(0, |p| p.chars().count())
            + edit_submode.map_or(0, str::len)
            + point_label.map_or(0, str::len)
            + self.selection_label.chars().count()
            + 2
            + detail.chars().count()
            + stats.chars().count();
        let fits =
            |hints: &str| (used + hints.chars().count()) as f32 * char_width.max(1.0) <= rect.width;
        let hints = self
            .mode
            .hints(self.keymap, self.selection_is_range, self.tui_shaped)
            .iter()
            .copied()
            .find(|h| fits(h));
        let bar = StatusBar {
            id: WidgetId::new("status"),
            left_segments: {
                let mut left = vec![StatusBarSegment {
                    text: badge.into(),
                    fg: Color::rgb(255, 255, 255),
                    bg: badge_bg,
                    bold: true,
                    action_id: None,
                }];
                if let Some(pending) = vim_pending {
                    left.push(StatusBarSegment {
                        text: pending,
                        fg: Color::rgb(255, 255, 255),
                        bg: Color::rgb(60, 60, 90),
                        bold: true,
                        action_id: None,
                    });
                }
                if let Some(label) = edit_submode {
                    left.push(StatusBarSegment {
                        text: label.into(),
                        fg: Color::rgb(255, 255, 255),
                        bg: Color::rgb(90, 60, 20),
                        bold: false,
                        action_id: None,
                    });
                }
                if let Some(label) = point_label {
                    left.push(StatusBarSegment {
                        text: label.into(),
                        fg: Color::rgb(255, 255, 255),
                        bg: POINT_TINT,
                        bold: false,
                        action_id: None,
                    });
                }
                left.push(StatusBarSegment {
                    text: format!(" {} ", self.selection_label),
                    fg: Color::rgb(255, 255, 255),
                    bg: Color::rgb(20, 45, 80),
                    bold: true,
                    action_id: None,
                });
                left.push(StatusBarSegment {
                    text: detail.clone(),
                    fg: Color::rgb(230, 230, 230),
                    bg: bar_bg,
                    bold: false,
                    action_id: None,
                });
                left
            },
            right_segments: {
                // Least-important first, most-important (highest
                // priority to stay visible on a narrow bar) last — see
                // `StatusBarSegment`'s own doc on `right_segments`
                // ordering. The selection summary is the one Excel users
                // actually look for here, so it goes last/rightmost; the
                // key hints yield first on a narrow bar.
                let mut right = Vec::new();
                if let Some(hints) = hints {
                    right.push(StatusBarSegment {
                        text: hints.into(),
                        fg: Color::rgb(200, 210, 225),
                        bg: bar_bg,
                        bold: false,
                        action_id: None,
                    });
                }
                if !stats.is_empty() {
                    right.push(StatusBarSegment {
                        text: stats,
                        fg: Color::rgb(255, 255, 255),
                        bg: Color::rgb(20, 45, 80),
                        bold: false,
                        action_id: None,
                    });
                }
                right
            },
        };
        Surface::Widget {
            rect,
            widget: Box::new(bar),
        }
    }
}

impl AppLogic for CalcApp {
    type AreaId = ();

    fn setup(&mut self, backend: &mut dyn Backend) {
        // `snapshot`/`act`/`screenshot` (quadraui-mcp's Level 1 tools)
        // read `Backend::last_frame`, which only exists once capture is
        // turned on — see `quadraui::set_frame_capture`'s own doc.
        // `key`/`type` and this crate's own Level 2 commands don't need
        // it, but turning it on unconditionally costs nothing on a
        // backend that never gets an MCP server attached.
        quadraui::set_frame_capture(backend, true);
        self.refresh(backend);
    }

    fn render(&self, backend: &mut dyn Backend, _area: ()) {
        // The File backstage replaces the entire sheet view, the same
        // full-screen overlay Excel's own File tab shows — nothing below
        // it (grid, menu bar, ribbon, status bar) paints at all while
        // it's open. See `crate::file_backstage`'s own module doc and
        // `Self::handle_backstage_event`'s matching short-circuit in
        // `handle`.
        if let Some(backstage) = &self.backstage {
            let mut layout = ScreenLayout::new();
            self.render_backstage(backstage, &mut layout, backend);
            let _ = layout.draw(backend);
            return;
        }
        let bands = self.content_bands(backend);
        let mut layout =
            self.view
                .screen(bands, Self::name_box_width(backend), backend.char_width());
        // Docked chrome, same z-order tier as the grid/tab strip
        // `screen` just pushed — not an overlay, so it paints before
        // the palette/format-picker checks below rather than after.
        if let Some(rect) = self.sidebar_rect(backend) {
            let panel = sidebar::toolbar_panel(self.view.sidebar_names.len());
            // The same `layout_primitive` call `handle_sidebar_click`
            // hit-tests against, so the list's rect can never silently
            // drift from what's actually painted.
            let panel_layout = backend.layout_primitive(rect, &panel);
            layout.push(Surface::Widget {
                rect,
                widget: Box::new(panel),
            });
            layout.push(Surface::Widget {
                rect: panel_layout.content_bounds,
                widget: Box::new(sidebar::list_view(
                    &self.view.sidebar_names,
                    self.sidebar.selected(),
                )),
            });
        }
        // The find panel floats over the grid's top-right corner, under
        // any modal overlay below.
        if let Some(bar) = &self.find {
            let group = self.grid_rect(backend);
            let panel = bar.panel_in(group);
            layout.push(Surface::Widget {
                rect: panel.anchored_rect(backend, group),
                widget: Box::new(panel),
            });
        }
        // On top of everything else — the palette is a modal overlay,
        // so it paints last, same as `ScreenLayout`'s own
        // back-to-front push order for every other overlay surface.
        if let Some(palette) = &self.palette {
            layout.push(Surface::Widget {
                rect: self.palette_rect(backend),
                widget: Box::new(palette.palette()),
            });
        }
        // On top of the palette too (the two are mutually exclusive —
        // see `handle`'s own modal-routing order — but pushed last
        // regardless, same "overlay paints last" rule as the palette
        // itself). Pushed through the same `ScreenLayout` as everything
        // else — see `FormatPicker::render`'s own doc — so one `draw`
        // call below captures it for the accessibility tree and the MCP
        // frame-capture surface too.
        if let Some(picker) = &self.format_picker {
            picker.render(&mut layout, backend);
        }
        // Mutually exclusive with the palette and the format picker too
        // (`handle`'s own modal-routing order again) — same "paints
        // last, through the same `ScreenLayout`" reasoning as
        // `format_picker` above.
        if let Some(prompt) = &self.param_prompt {
            prompt.render(&mut layout, backend);
        }
        // Mutually exclusive with both the palette and the format picker
        // (`handle`'s own modal-routing order again), so "paints last"
        // never actually layers it over either in practice — same
        // `Palette` widget path as `palette` above, since this is the
        // same primitive over a different list.
        if let Some(picker) = &self.function_picker {
            layout.push(Surface::Widget {
                rect: self.palette_rect(backend),
                widget: Box::new(picker.palette()),
            });
        }
        if let Some(buffer) = &self.keymaps_buffer {
            self.render_keymaps_buffer(buffer, &mut layout, backend);
        }
        // `:copen`'s results list — bottom-anchored over the grid, vim's
        // own quickfix-window placement. Modal like the palette/pickers
        // above (`Self::handle_search_results_event`'s matching
        // short-circuit in `handle`), so it paints last, over all of
        // them.
        if let Some(results) = &self.search_results {
            layout.push(Surface::Widget {
                rect: self.search_results_rect(backend),
                widget: Box::new(search::results_list_view(results)),
            });
        }
        if let Some(rect) = self.title_toolbar_rect(backend) {
            layout.push(Surface::Widget {
                rect,
                widget: Box::new(ribbon::with_highlighted_action(
                    self.title_bar(),
                    // Hover wins over the keyboard cursor, as on the ribbon.
                    self.title_hover
                        .hovered_id()
                        .copied()
                        .or(match self.ribbon_focus {
                            Some(RibbonFocus::Title(id)) => Some(id),
                            _ => None,
                        }),
                )),
            });
        }
        let menu_bar_rect = self.menu_bar_rect(backend);
        // `AppMenu::build_menu_bar()` returns the bar's full declarative
        // descriptor — every item, each carrying its *entire* submenu
        // tree regardless of whether a dropdown is actually open — so
        // pushing it is what keeps the menu (not just the grid/status
        // bar) visible to the accessibility tree and to agents over MCP,
        // per this repo's CLAUDE.md: "Paint through ScreenLayout...
        // Don't call backend.draw_* directly." The bar, not the
        // `AppMenu` itself: an `AppMenu` pushed as a widget would also
        // queue its dropdown as a popup, which the runner skips while
        // the dropdown sits on the modal stack anyway (see below).
        let menu_bar = if Self::native_menu_bar(backend) {
            // The OS bar gets only File/Edit/View: the ribbon's own tab
            // strip already carries Home/Insert/Formulas/Data.
            let mut bar = self.app_menu.build_menu_bar();
            let native = menu::native_menus(&self.full_menus);
            bar.items = native
                .into_iter()
                .map(|m| quadraui::MenuBarItem {
                    id: m.id,
                    label: m.label,
                    disabled: m.disabled,
                    submenu: Some(m.items),
                })
                .collect();
            bar
        } else {
            self.app_menu.build_menu_bar()
        };
        layout.push(Surface::Widget {
            rect: menu_bar_rect,
            widget: Box::new(menu_bar),
        });
        // The ribbon: a tab-strip `Surface` plus the active tab's own
        // `Toolbar`, docked directly under the menu bar — nothing
        // paints while View › Ribbon is off, since `Self::ribbon_rects`
        // is the same check `handle`'s own click routing makes, so the
        // two can't disagree about whether (or where) the ribbon is
        // showing. No engine calls here: `self.view.ribbon_tabs` is
        // `refresh`'s own classification from this frame, and
        // `ribbon::toolbar`/`ribbon::tab_strip` just reshape it into
        // quadraui's `Toolbar`/`TabBar` values, resolving each button's
        // icon against `self.nerd_font_glyphs` the way
        // `backend.set_nerd_fonts` already governs every other glyph
        // this app paints.
        //
        // Pushed *after* the menu bar's own `Surface` above rather than
        // before it: `crate::ribbon::tab_strip`'s own tab names and the
        // menu bar's top-level labels are the same strings for every
        // curated tab (`crate::menu::TABS`), and a pixel backend's own
        // `find`/`find_bounds` test helper (`quadraui::testing::
        // PixelClickConformance`) resolves a same-text ambiguity to
        // whichever run painted *first* — the menu bar, not the ribbon
        // tab strip underneath it, has to win that race so `click_text`
        // keeps finding the menu's own dropdown trigger instead of
        // silently switching ribbon tabs instead.
        //
        // Skipped entirely while a dropdown is open (`Self::
        // menu_dropdown_open`): its own cascade — painted separately,
        // after everything below, by the direct `self.app_menu.render`
        // call near the end of this function — occupies the exact rows
        // the ribbon does, and the same first-painted-run ambiguity
        // above would otherwise let a ribbon button's label (e.g.
        // `home.fontName`'s "Font") shadow an open dropdown's own
        // same-named group header.
        if !self.menu_dropdown_open()
            && let Some((tabs_rect, toolbar_rect)) = self.ribbon_rects(backend)
        {
            let active = self.resolved_ribbon_active_tab();
            // `self.ribbon_focus` (issue #98) paints as a real focus
            // ring on whichever of the two widgets below currently owns
            // the ribbon's own keyboard cursor — `TabChrome::focused_index`
            // for the tab strip (an already-supported plain field), and
            // `ribbon::with_highlighted_action` below for the active
            // tab's own body, which has no such plain field to set (see
            // that function's own doc).
            let mut strip = ribbon::tab_strip(&self.view.ribbon_tabs, active.unwrap_or(""));
            if let Some(RibbonFocus::Tab(idx)) = self.ribbon_focus {
                strip.chrome = strip.chrome.with_focused_index(Some(idx));
            }
            layout.push(Surface::Widget {
                rect: tabs_rect,
                widget: Box::new(strip),
            });
            if let Some(tab) =
                active.and_then(|name| self.view.ribbon_tabs.iter().find(|t| t.tab == name))
            {
                let mut bar = ribbon::toolbar_sized(
                    tab,
                    self.nerd_font_glyphs,
                    self.ribbon_button_size(backend),
                );
                // Every ribbon button lives nested inside one of this
                // `Toolbar`'s own `ToolbarButton::Group`s (see
                // `ribbon::toolbar`'s own doc), which has no
                // `Toolbar::focused_index`/`hovered_index` slot of its
                // own to land on — `ribbon::with_highlighted_action` is
                // this app's own id-addressed stand-in for both,
                // painting through `ToolbarButton::Action::is_active`
                // instead, which every backend already reads
                // identically for a top-level action and a `Group`
                // child alike. Mouse hover (`self.ribbon_hover`, issue
                // #97) wins over keyboard focus (`self.ribbon_focus`,
                // issue #98) when, implausibly, both are live at once —
                // the same precedence a real pointer naturally has over
                // a keyboard cursor left parked somewhere else.
                let highlighted =
                    self.ribbon_hover
                        .hovered_id()
                        .copied()
                        .or(match self.ribbon_focus {
                            Some(RibbonFocus::Button(id)) => Some(id),
                            _ => None,
                        });
                bar = ribbon::with_highlighted_action(bar, highlighted);
                layout.push(Surface::Widget {
                    rect: toolbar_rect,
                    widget: Box::new(bar),
                });
            }
        }
        // The grid's context menu, over everything but the menu bar's
        // own dropdown (the two never show at once).
        if let Some((menu, rect)) = &self.context_menu {
            layout.push(Surface::Widget {
                rect: *rect,
                widget: Box::new(menu.clone()),
            });
        }
        // The quit-confirmation dialog is the most modal overlay this app
        // has (`handle`'s own routing intercepts every event while it's
        // open, ahead of the palette and everything else above), so it
        // paints last — topmost over all of it, including an open menu
        // dropdown, the same "overlay paints last" rule as the palette.
        if let Some(dialog) = &self.quit_dialog {
            dialog.render(&mut layout, backend);
        }
        let _ = layout.draw(backend);
        // The one thing the bar above can't carry: an open dropdown's
        // actual cascade. `AppMenu::handle_ui_event` puts an open
        // dropdown on the modal stack, and the runner's popup pass
        // paints nothing while a modal is open, so `AppMenu::render`
        // paints it (and repaints the bar itself — identical pixels).
        // Painted last, same "topmost overlay" reasoning as the palette
        // above — an open dropdown must sit over the grid/status bar
        // it's anchored above.
        //
        // Not on a native bar: `AppMenu::render` installs *its own* full
        // menu set as the OS bar, which would replace the reduced
        // `menu::native_menus` bar the `Surface` above just installed
        // (and a native menu has no painted dropdown to repaint anyway).
        if !Self::native_menu_bar(backend) {
            self.app_menu.render(backend, menu_bar_rect);
        }
    }

    fn handle(&mut self, event: UiEvent, backend: &mut dyn Backend) -> Reaction {
        self.error = None;
        // A `q`-recorded macro's own keystrokes include whatever a cell
        // edit it opened (`c<text><Enter>`) typed — those never reach
        // `VimState::feed` at all (`Self::route_to_vim`'s own `editing.
        // is_none()` guard), so this is the only place that sees them
        // uniformly. `record_key` is a no-op unless `q` is actually
        // recording, so this costs nothing the rest of the time.
        // `vim_macro_depth > 0` means these keys are themselves a `@`
        // replay, not something the user typed — recording them too
        // would double them up the next time this same recording plays.
        if let UiEvent::KeyPressed { key, modifiers, .. } = &event
            && self.grid.editing.is_some()
            && self.vim_macro_depth == 0
        {
            self.vim.record_key(key.clone(), *modifiers);
        }
        if matches!(event, UiEvent::KeyPressed { .. }) {
            self.flush_vim_insert(backend);
        }
        // The File backstage is the most modal overlay this app has —
        // more so than the quit dialog just below, since the whole sheet
        // view is hidden while it's up (see `Self::render`'s own
        // short-circuit): every event goes to it, and nothing else in
        // `handle` runs. See `crate::file_backstage`'s own module doc.
        if self.backstage.is_some() {
            return self.handle_backstage_event(&event, backend);
        }
        // The quit-confirmation dialog is modal exactly like the palette
        // below: while it's open, every key and click goes to it, and
        // nothing else in `handle` runs.
        if let Some(dialog) = self.quit_dialog.as_mut() {
            if matches!(event, UiEvent::WindowResized { .. }) {
                self.refresh(backend);
                return Reaction::Continue;
            }
            return match dialog.handle_event(&event, backend) {
                QuitOutcome::Changed => Reaction::Redraw,
                QuitOutcome::Cancel => {
                    // Cancel aborts the whole sequence, not just the one
                    // book being asked about — any other dirty book
                    // still queued (`Self::request_quit`'s sweep) stays
                    // open and unasked, exactly as if the quit had never
                    // started.
                    self.quit_dialog = None;
                    self.quit_queue.clear();
                    self.quit_current_doc = None;
                    self.refresh(backend);
                    Reaction::Redraw
                }
                QuitOutcome::DontSave => {
                    self.quit_dialog = None;
                    self.quit_current_doc = None;
                    self.advance_quit(backend)
                }
                QuitOutcome::Save => {
                    self.quit_dialog = None;
                    // `self.save` only ever acts on the active document
                    // — bring the book this dialog asked about forward
                    // first, in case `Self::request_quit`'s sweep is
                    // partway through a later, no-longer-active one.
                    if let Some(doc) = self.quit_current_doc.take() {
                        let _ = self.execute("window.activate", json!({ "doc": doc }));
                    }
                    if let Err(e) = self.save(backend) {
                        self.error = Some(e.to_string());
                        self.refresh(backend);
                        return Reaction::Redraw;
                    }
                    if self.is_dirty() {
                        // `save` opened its own Save As dialog (a
                        // never-saved book) and the user cancelled it, or
                        // the engine still has no path — either way stay
                        // open rather than quitting with unsaved changes.
                        self.refresh(backend);
                        return Reaction::Redraw;
                    }
                    self.advance_quit(backend)
                }
                QuitOutcome::Ignored => Reaction::Continue,
            };
        }
        // The `:Keymaps` buffer is modal like the palette below: every
        // key goes to its editor, and nothing else in `handle` runs —
        // user mappings included, so no mapping can lock the user out
        // of the buffer that edits it.
        if self.keymaps_buffer.is_some() {
            return self.handle_keymaps_buffer_event(&event, backend);
        }
        // `:copen`'s results list is modal the same way — see
        // `Self::handle_search_results_event`'s own doc.
        if self.search_results.is_some() {
            return self.handle_search_results_event(&event, backend);
        }
        // The palette is modal: while it's open, every key goes to it
        // (its own doc: "intercept ALL mouse and keyboard events when
        // open") and nothing else in `handle` runs — a click underneath
        // it is swallowed rather than reaching the grid, same as a
        // dialog/context-menu overlay would. A resize still needs
        // `refresh` so the grid behind the palette isn't left painting a
        // stale window once the palette closes (same reasoning as the
        // `WindowResized` arm below).
        if let Some(palette) = self.palette.as_mut() {
            if matches!(event, UiEvent::WindowResized { .. }) {
                self.refresh(backend);
                return Reaction::Continue;
            }
            let UiEvent::KeyPressed { key, modifiers, .. } = &event else {
                return Reaction::Continue;
            };
            return match palette.handle_key(key, modifiers) {
                PaletteOutcome::Changed => Reaction::Redraw,
                PaletteOutcome::Closed => {
                    self.palette = None;
                    Reaction::Redraw
                }
                PaletteOutcome::Run(id) => {
                    self.palette = None;
                    // The same dispatch a menu click takes — see
                    // `run_command_id`.
                    self.run_command_id(id, backend)
                }
                PaletteOutcome::Pick(id) => {
                    self.palette = None;
                    self.format_picker = FormatPicker::open(id);
                    Reaction::Redraw
                }
                PaletteOutcome::Prompt(id) => {
                    self.palette = None;
                    self.param_prompt = ParamPrompt::open(&self.session, id);
                    Reaction::Redraw
                }
                PaletteOutcome::PickFunction(id) => {
                    self.palette = None;
                    match self.open_function_picker(id) {
                        Ok(picker) => self.function_picker = Some(picker),
                        Err(e) => self.error = Some(e.to_string()),
                    }
                    self.refresh(backend);
                    Reaction::Redraw
                }
                PaletteOutcome::Ex(line) => {
                    self.palette = None;
                    self.vim_execute(&line, backend)
                }
                PaletteOutcome::Ignored => Reaction::Continue,
            };
        }
        // The format picker is modal exactly like the palette above —
        // every event (including a resize, so the grid behind it stays
        // sized correctly once it closes) routes here instead of
        // falling through while it's open.
        if let Some(picker) = self.format_picker.as_mut() {
            if matches!(event, UiEvent::WindowResized { .. }) {
                self.refresh(backend);
                return Reaction::Continue;
            }
            return match picker.handle_event(&event, backend) {
                PickerOutcome::Changed => Reaction::Redraw,
                PickerOutcome::Closed => {
                    self.format_picker = None;
                    Reaction::Redraw
                }
                PickerOutcome::Run(id, params) => {
                    self.format_picker = None;
                    // The selection was already synced when the palette
                    // opened this picker (`PaletteOutcome::Pick` runs
                    // right after `sync_selection`'s own palette-open
                    // call); re-running it here is a no-op in practice,
                    // but keeps this call site self-contained rather
                    // than relying on that ordering.
                    if let Err(e) = self
                        .sync_selection()
                        .and_then(|()| self.execute(id, params))
                    {
                        self.error = Some(e.to_string());
                    }
                    self.refresh(backend);
                    Reaction::Redraw
                }
                PickerOutcome::Ignored => Reaction::Continue,
            };
        }
        // The parameter prompt is modal exactly like the palette and
        // the format picker above — every event routes here instead of
        // the grid while it's open. An engine error from `execute`
        // below is shown inside the dialog (`ParamPrompt::set_error`)
        // rather than closing it, so a rejected value can be corrected
        // without retyping everything — the same "keep editing" shape
        // issue #67 gave cell editing.
        if let Some(prompt) = self.param_prompt.as_mut() {
            if matches!(event, UiEvent::WindowResized { .. }) {
                self.refresh(backend);
                return Reaction::Continue;
            }
            return match prompt.handle_event(&event, backend) {
                PromptOutcome::Changed => Reaction::Redraw,
                PromptOutcome::Closed => {
                    self.param_prompt = None;
                    Reaction::Redraw
                }
                PromptOutcome::Submit(id, params) => {
                    match self
                        .sync_selection()
                        .and_then(|()| self.execute(id, params))
                    {
                        Ok(_) => self.param_prompt = None,
                        Err(e) => {
                            if let Some(prompt) = self.param_prompt.as_mut() {
                                prompt.set_error(&e.to_string());
                            }
                        }
                    }
                    self.refresh(backend);
                    Reaction::Redraw
                }
                PromptOutcome::Ignored => Reaction::Continue,
            };
        }
        // The function picker is modal exactly like the palette and the
        // format picker above — every event routes here instead of the
        // grid while it's open.
        if let Some(picker) = self.function_picker.as_mut() {
            if matches!(event, UiEvent::WindowResized { .. }) {
                self.refresh(backend);
                return Reaction::Continue;
            }
            let UiEvent::KeyPressed { key, modifiers, .. } = &event else {
                return Reaction::Continue;
            };
            return match picker.handle_key(key, modifiers) {
                FunctionPickerOutcome::Changed => Reaction::Redraw,
                FunctionPickerOutcome::Closed => {
                    self.function_picker = None;
                    Reaction::Redraw
                }
                FunctionPickerOutcome::Insert(name) => {
                    self.function_picker = None;
                    self.insert_function_call(&name, backend);
                    self.refresh(backend);
                    Reaction::Redraw
                }
                FunctionPickerOutcome::Ignored => Reaction::Continue,
            };
        }
        // The grid's context menu is modal while open, like the palette.
        if self.context_menu.is_some() {
            return self.handle_context_menu_event(&event, backend);
        }
        // Any mouse click takes real focus away from the ribbon's own
        // keyboard cursor (`self.ribbon_focus`, issue #98) — cleared
        // unconditionally here rather than in every click handler below
        // (grid, formula bar, menu bar, the ribbon's own tab-strip/
        // toolbar click arm) individually. The ribbon's own click arm
        // sets it right back a few lines down when the click actually
        // landed on the ribbon, mirroring quadraui's own Toolbar/TabBar
        // "a click parks the keyboard cursor on what it activated"
        // convention; every other click leaves it cleared, so a
        // following arrow key reaches the grid/formula bar instead of
        // resuming a stale ribbon navigation.
        if matches!(event, UiEvent::MouseDown { .. }) {
            self.ribbon_focus = None;
        }
        // The menu bar takes priority over everything below — Alt+key
        // mnemonics and in-dropdown arrow/Enter navigation must work no
        // matter what else is focused, the same precedence `quadraui`'s
        // own `AppMenu` example gives it. While a dropdown is open
        // this also swallows every mouse event, the same modal
        // interception the palette above gives itself; `Ignored` (the
        // overwhelming majority of events — typing into a cell, grid
        // navigation) falls through to everything below unchanged.
        //
        // Guarded by "outside an active edit" like every other shortcut
        // in this function: `AppMenu::handle_ui_event` has no notion of
        // whether a cell/formula-bar edit is in progress, so an
        // unconditional call would let Alt+<mnemonic letter> open a
        // dropdown mid-edit, leaving that edit's buffer dangling with no
        // commit/cancel path reconciled against the now-open menu. A
        // mouse click on the bar itself is guarded the same way other
        // chrome clicks are below (the tab-strip click check has the
        // same guard) — clicking chrome while editing is a no-op here,
        // not a commit-then-proceed.
        if self.grid.editing.is_none() && !self.formula_focused {
            let menu_bar_rect = self.menu_bar_rect(backend);
            match self.app_menu.handle_ui_event(
                &mut self.app_menu_state,
                &event,
                backend,
                menu_bar_rect,
            ) {
                Handled::Event(AppMenuEvent::Activated(id)) => {
                    return self.run_command_id(id.as_str(), backend);
                }
                // File's own dropdown is about to open, whether from a
                // click or an Alt+F mnemonic — `crate::menu`'s own top
                // doc explains why this app shows `crate::file_backstage`'s
                // full-screen view in its place instead. `dismiss` undoes
                // the open `handle_ui_event` just applied above (the same
                // call this crate already makes before `self.palette`/
                // `self.find` take over modally, just above and below this
                // match), so no phantom dropdown is left open underneath
                // once backstage closes again.
                Handled::Event(AppMenuEvent::Changed(view))
                    if view.open_item == Some(menu::file_menu_index()) =>
                {
                    // `dismiss` alone only resets `self.app_menu`'s own
                    // (always-default, since this host never calls
                    // `AppMenu::apply`) `view` field and the modal
                    // stack — `handle_ui_event` just wrote the "File is
                    // open" view into `self.app_menu_state.view`
                    // instead (the uncontrolled-host path
                    // `AppMenuState::view`'s own doc describes), and
                    // that field is what every later click actually
                    // reads. Left alone, a second click on File would
                    // read back "File is already open" and toggle it
                    // *closed* instead of reopening backstage.
                    self.app_menu.dismiss(backend);
                    self.app_menu_state.view = None;
                    self.backstage = Some(Backstage::open(self.recent_store.as_deref()));
                    self.refresh(backend);
                    return Reaction::Redraw;
                }
                Handled::Event(_) | Handled::Consumed => {
                    self.refresh(backend);
                    return Reaction::Redraw;
                }
                Handled::Ignored => {}
            }
        }
        // A click on one of the title row's icon buttons, same guards as
        // the ribbon below; a catalog id runs through `run_command_id`
        // like a ribbon button, and the palette button opens the palette.
        if self.grid.editing.is_none()
            && !self.formula_focused
            && let UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                ..
            } = &event
            && let Some(rect) = self.title_toolbar_rect(backend)
            && rect.contains(*position)
        {
            let bar = self.title_bar();
            let hit = backend
                .layout_primitive(rect, &bar)
                .hit_test(position.x - rect.x, position.y - rect.y);
            if let ToolbarHit::Button(id) = hit {
                return self.activate_title_button(id, backend);
            }
            return Reaction::Redraw;
        }
        // A click on the ribbon — guarded "outside an active edit" like
        // the menu bar's own click handling just above, since the
        // ribbon sits in the same chrome tier. The tab-strip row
        // switches `self.ribbon_active_tab`; a button inside the active
        // tab's own `Toolbar` runs through the same `run_command_id`
        // dispatch a menu click or a palette pick already uses, so a
        // ribbon button greys out, prompts or runs exactly like its
        // menu/palette counterpart for the same catalog id. Resolved
        // against the same `Self::ribbon_rects`/`ribbon::tab_strip`/
        // `ribbon::toolbar` calls `render` just painted, so a click can
        // never land on geometry this frame didn't actually draw.
        if self.grid.editing.is_none()
            && !self.formula_focused
            && let UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                ..
            } = &event
            && let Some((tabs_rect, toolbar_rect)) = self.ribbon_rects(backend)
        {
            if tabs_rect.contains(*position) {
                let active = self.resolved_ribbon_active_tab().unwrap_or("");
                let bar = ribbon::tab_strip(&self.view.ribbon_tabs, active);
                let local_x = position.x - tabs_rect.x;
                let local_y = position.y - tabs_rect.y;
                if let TabBarHit::Tab(i) = backend
                    .layout_primitive(tabs_rect, &bar)
                    .layout
                    .hit_test(local_x, local_y)
                    && let Some(tab) = self.view.ribbon_tabs.get(i)
                {
                    self.ribbon_active_tab = Some(tab.tab);
                    // The hovered id belonged to the tab's own `Toolbar`
                    // that just got swapped out; stale hover on the
                    // newly active one would highlight a button the
                    // pointer was never actually over.
                    self.ribbon_hover.clear();
                    // Parks the ribbon's own keyboard cursor on the tab
                    // just clicked — the same click-then-keyboard
                    // continuity `Toolbar`'s own contract gives a
                    // button click (quadraui's own doc: "a click parks
                    // the keyboard cursor on what it activated") — so a
                    // following arrow/Enter (issue #98) picks up right
                    // where the mouse left off instead of needing F6
                    // again.
                    self.ribbon_focus = Some(RibbonFocus::Tab(i));
                }
                self.refresh(backend);
                return Reaction::Redraw;
            }
            if toolbar_rect.contains(*position) {
                let mut overflow_items: Vec<ContextMenuItem> = Vec::new();
                let hit = self.resolved_ribbon_active_tab().and_then(|name| {
                    let tab = self.view.ribbon_tabs.iter().find(|t| t.tab == name)?;
                    let bar = ribbon::toolbar_sized(
                        tab,
                        self.nerd_font_glyphs,
                        self.ribbon_button_size(backend),
                    );
                    let local_x = position.x - toolbar_rect.x;
                    let local_y = position.y - toolbar_rect.y;
                    let primitive_layout = backend.layout_primitive(toolbar_rect, &bar);
                    match primitive_layout.hit_test(local_x, local_y) {
                        // `ToolbarHit::Button` only ever names a
                        // clickable (enabled) button — never a disabled
                        // one (see that variant's own doc) — whether it
                        // sits at the top level or nested inside one of
                        // this bar's own `ToolbarButton::Group`s, so
                        // there's no need to look it back up in
                        // `bar.buttons` by index the way a plain
                        // `Toolbar::focused_index`/`hovered_index`
                        // would require.
                        ToolbarHit::Button(id) => Some(id),
                        // The trailing `»` of `ToolbarOverflow::Menu`:
                        // the groups the bar had no room for, as a menu.
                        ToolbarHit::Overflow => {
                            overflow_items = primitive_layout.layout.overflowed_items();
                            None
                        }
                        _ => None,
                    }
                });
                if let Some(id) = hit {
                    // Same click-then-keyboard continuity as the
                    // tab-strip arm above.
                    self.ribbon_focus = Some(RibbonFocus::Button(id));
                    let anchor = Point::new(position.x, toolbar_rect.y + toolbar_rect.height);
                    return self.activate_ribbon_button(id, anchor, backend);
                }
                if !overflow_items.is_empty() {
                    let anchor = Point::new(position.x, toolbar_rect.y + toolbar_rect.height);
                    self.open_context_menu_with(
                        ribbon::overflow_menu(overflow_items),
                        anchor,
                        backend,
                    );
                    return Reaction::Redraw;
                }
                self.refresh(backend);
                return Reaction::Redraw;
            }
        }
        // Hover over the title-bar icon row (#177): same tracker and same
        // guards as the ribbon's below, a separate instance because the row
        // is a separate toolbar.
        if self.grid.editing.is_none()
            && !self.formula_focused
            && !self.menu_dropdown_open()
            && let UiEvent::MouseMoved { position, buttons } = &event
            && *buttons == ButtonMask::default()
            && let Some(rect) = self.title_toolbar_rect(backend)
        {
            let changed = if rect.contains(*position) {
                let layout = backend.layout_primitive(rect, &self.title_bar()).layout;
                self.title_hover
                    .update(&layout, position.x - rect.x, position.y - rect.y)
            } else {
                self.title_hover.clear()
            };
            if changed {
                return Reaction::Redraw;
            }
        }
        // A plain `MouseMoved` — no mouse button held, so neither a grid
        // drag (gated on `buttons.left` at `Self::dispatch_to_grid`'s own
        // match arm) nor the formula bar's own drag (gated on
        // `self.formula_state.dragging`) ever claims it first — over the
        // ribbon's active `Toolbar` updates `self.ribbon_hover`:
        // quadraui's own `compose::ToolbarHoverTracker`, reused here
        // rather than a hand-rolled `Option<WidgetId>` + equality check.
        // Same guards as the click handling just above (outside an
        // active edit, formula focus and an open dropdown), plus the
        // ribbon's own visibility, so hover can never land on geometry
        // this frame didn't actually draw.
        //
        // Enhancement-only, per issue #97/#98: no command runs from this
        // branch, and nothing else in `handle` ever reads
        // `self.ribbon_hover` — a backend that never reports bare
        // pointer motion (`JDonaghy/quadraui#3254`) just never redraws
        // here, leaving the keyboard-only path (#98) as the only way to
        // reach the same buttons.
        if self.grid.editing.is_none()
            && !self.formula_focused
            && !self.menu_dropdown_open()
            && let UiEvent::MouseMoved { position, buttons } = &event
            && *buttons == ButtonMask::default()
            && let Some((_, toolbar_rect)) = self.ribbon_rects(backend)
        {
            let active_tab = self
                .resolved_ribbon_active_tab()
                .and_then(|name| self.view.ribbon_tabs.iter().find(|t| t.tab == name));
            let changed = match active_tab {
                Some(tab) if toolbar_rect.contains(*position) => {
                    let bar = ribbon::toolbar_sized(
                        tab,
                        self.nerd_font_glyphs,
                        self.ribbon_button_size(backend),
                    );
                    let layout = backend.layout_primitive(toolbar_rect, &bar).layout;
                    self.ribbon_hover.update(
                        &layout,
                        position.x - toolbar_rect.x,
                        position.y - toolbar_rect.y,
                    )
                }
                _ => self.ribbon_hover.clear(),
            };
            if changed {
                return Reaction::Redraw;
            }
        }
        // Collapsing the ribbon (View › Ribbon, Ctrl+F1) while its own
        // keyboard cursor is live would otherwise leave `self.ribbon_focus`
        // `Some` with nothing on screen for it to name — every key would
        // still take the takeover branch below, swallowed for no visible
        // reason. `Self::ribbon_rects` is the one check `render`'s own
        // ribbon `Surface`s and `handle`'s own click routing already
        // agree on for "is the ribbon showing this frame", so this uses
        // it too rather than re-deriving the same fact.
        match self.ribbon_focus {
            Some(RibbonFocus::Title(_)) if self.title_toolbar_rect(backend).is_none() => {
                self.ribbon_focus = None;
            }
            Some(RibbonFocus::Title(_)) => {}
            _ if self.ribbon_rects(backend).is_none() => self.ribbon_focus = None,
            _ => {}
        }
        // F6 is this app's own entry point into the ribbon's own
        // keyboard cursor (`self.ribbon_focus`) — issue #98's "mandatory
        // degradation path" for a backend that can't report any-motion
        // mouse hover at all (`JDonaghy/quadraui#3254`), repurposing
        // Excel's real "move focus to the next pane" key as a simple
        // ribbon/grid toggle since quadracalc has no other keyboard-
        // focusable chrome pane for F6 to otherwise cycle through.
        // Checked after the menu bar (Alt mnemonics always win, same
        // guard as the ribbon's own click handling above) and after the
        // ribbon's own mouse click arm, so a click still parks the
        // cursor the way the comment above it describes. Once
        // `self.ribbon_focus` is `Some`, every key here routes through
        // `Self::handle_ribbon_key` rather than falling through to the
        // grid/formula bar below — a soft takeover, the same shape the
        // palette/pickers above give themselves, so "every ribbon
        // action must be fully reachable with mouse absent" holds for
        // every key, not just the ones this match recognises.
        if self.grid.editing.is_none()
            && !self.formula_focused
            && !self.menu_dropdown_open()
            && (self.ribbon_rects(backend).is_some() || self.title_toolbar_rect(backend).is_some())
            && let UiEvent::KeyPressed { key, modifiers, .. } = &event
        {
            if self.ribbon_focus.is_none()
                && matches!(key, Key::Named(NamedKey::F(6)))
                && *modifiers == Modifiers::default()
                && self.ribbon_rects(backend).is_none()
            {
                // Ribbon hidden: F6 goes straight to the title row, if any.
                if let Some(first) = self.title_stops(backend).first().copied() {
                    self.ribbon_focus = Some(RibbonFocus::Title(first));
                    self.refresh(backend);
                    return Reaction::Redraw;
                }
            }
            if self.ribbon_focus.is_none()
                && matches!(key, Key::Named(NamedKey::F(6)))
                && *modifiers == Modifiers::default()
                && self.ribbon_rects(backend).is_some()
            {
                let idx = self
                    .view
                    .ribbon_tabs
                    .iter()
                    .position(|t| Some(t.tab) == self.resolved_ribbon_active_tab())
                    .unwrap_or(0);
                self.ribbon_focus = Some(RibbonFocus::Tab(idx));
                self.refresh(backend);
                return Reaction::Redraw;
            }
            if self.ribbon_focus.is_some() && Self::ribbon_key_claims(key, modifiers) {
                return self.handle_ribbon_key(key, modifiers, backend);
            }
        }
        // Ctrl+Q (Cmd+Q on macOS) quits, asking first when there are
        // unsaved changes — outside an active edit, and ahead of the find
        // panel so it works while the panel has the keyboard.
        if self.grid.editing.is_none() && Self::is_quit_chord(&event) {
            return self.request_quit(backend);
        }
        // The window-manager/OS close button (the "×", Alt-F4, Cmd+W's
        // platform-native equivalent) asks the same way. quadraui's own
        // GTK/Windows runners treat any reaction other than `Exit` as a
        // veto and leave the window open (`UiEvent::WindowClose`'s own
        // doc) — opening the confirmation dialog here and returning
        // `Reaction::Redraw` keeps the window up exactly as if the close
        // had been cancelled, and a later `Reaction::Exit` from the
        // dialog's own Save/Don't Save still closes it for real.
        if matches!(event, UiEvent::WindowClose) {
            return self.request_quit(backend);
        }
        // User key mappings (`:map`/`:unmap`, issue #140) win over
        // everything below — the find panel's own keys, vim's grammar
        // and Excel's chords alike — the same precedence quadraui's own
        // `EditorWidget::dispatch_key` gives `ExState::mappings` over
        // its active keymap. Skipped mid-replay (`Self::
        // dispatch_key_bypassing_mappings`'s own guard) so a mapping can
        // never resolve into a second one. On an empty `self.mappings`
        // (`Self::new`'s own default, and every test that never opts
        // in) this always returns `None` on the first key of any chord,
        // so nothing below ever runs differently than before this
        // existed.
        if !self.bypassing_user_mappings
            && let Some(reaction) = self.route_to_user_mappings(&event, backend)
        {
            return reaction;
        }
        if self.find.is_some()
            && self.grid.editing.is_none()
            && !self.formula_focused
            && let Some(reaction) = self.route_to_find(&event, backend)
        {
            return reaction;
        }
        // Every chord `Self::keymap` recognizes — find/palette/ribbon/
        // sidebar, Escape/Delete/Backspace, Ctrl+S/O/Z/Y, sheet paging,
        // the clipboard chords, F2's mid-edit toggle and point mode's own
        // arrows — resolves to an `Action` here and nowhere else; see
        // `crate::action`'s own module doc for why the two are split.
        // Safe to check this late (after the find panel above and ahead
        // of the clicks/ribbon-adjacent checks below): every chord it
        // matches either guards on `self.grid.editing.is_none()` — the
        // same guard `route_to_find` above already gated on to decide
        // whether to run at all — or is a shortcut chord `route_to_find`
        // always declines (`Self::is_shortcut_chord`), so moving this
        // check here changes nothing about which of the two ever claims a
        // given key.
        if let Some(reaction) = self.route_to_vim(&event, backend) {
            return reaction;
        }
        if let Some(action) = self.keymap(&event, backend) {
            return self.apply_action(action, backend);
        }
        // A click on the formula bar opens the same in-progress edit F2
        // would, just with the caret rendered in the bar instead of over
        // the cell (`quadraui`'s own `cell_grid_demo` does the same). A
        // click that lands anywhere else falls through to the checks
        // below unchanged.
        if let UiEvent::MouseDown {
            button: MouseButton::Left,
            position,
            ..
        } = &event
            && Self::split_formula_band(
                Self::bands(backend, self.chrome_above_grid(backend)).formula,
                Self::name_box_width(backend),
            )
            .1
            .contains(*position)
        {
            if self.grid.editing.is_none() {
                let a1 = self.cursor().a1();
                let text = self.cell_input(&a1);
                self.start_editing(text);
                // A formula-bar click starts the same caret-moves-in-text
                // mode F2 and a double-click do (see the module doc's
                // "Edit modes" in `quadraui::primitives::cell_grid`).
                self.grid.edit_mode = CellEditMode::Edit;
            }
            self.formula_focused = true;
            // The press itself places the caret (and starts a drag-select)
            // through the field's own pointer handling.
            self.route_to_formula_field(&event, backend);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // A drag that started in the formula bar keeps extending its
        // selection until the button comes up, wherever the pointer goes.
        if self.formula_focused
            && self.formula_state.dragging
            && matches!(event, UiEvent::MouseMoved { .. } | UiEvent::MouseUp { .. })
        {
            self.route_to_formula_field(&event, backend);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // A click on the sheet-tabs strip switches sheets, resolved
        // against the same `TabBar` `View::screen` just painted so the
        // hit always matches what's on screen this frame. Guarded by
        // "outside an active edit" like every other shortcut below, so a
        // stray click there doesn't abandon an in-progress edit.
        if self.grid.editing.is_none()
            && let UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                ..
            } = &event
        {
            let rect = self.tab_bar_rect(backend);
            if rect.contains(*position) {
                if let Some(bar) = self.view.tab_bar.clone() {
                    let local_x = position.x - rect.x;
                    let local_y = position.y - rect.y;
                    if let TabBarHit::Tab(i) = backend
                        .layout_primitive(rect, &bar)
                        .layout
                        .hit_test(local_x, local_y)
                        && let Err(e) = self.activate_sheet(i)
                    {
                        self.error = Some(e.to_string());
                    }
                }
                self.refresh(backend);
                return Reaction::Redraw;
            }
        }
        // A click inside the Name Manager sidebar — the toolbar's close
        // button, or a row in the name list — routed through the same
        // `SidebarPanel`/`ListView` layouts `render` just painted (see
        // `handle_sidebar_click`'s own doc). Guarded by "outside an
        // active edit" and checked before the grid's own dispatch below,
        // same reasoning as the sheet-tabs click above: without this, a
        // click here would fall through to `self.grid.handle` and be
        // mis-resolved against a grid column that isn't actually under
        // the cursor once the sidebar has narrowed the grid's own rect.
        if self.grid.editing.is_none()
            && let UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                ..
            } = &event
            && let Some(rect) = self.sidebar_rect(backend)
            && rect.contains(*position)
        {
            self.handle_sidebar_click(*position, rect, backend);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // Right-click on the grid (or Shift+F10 / the Menu key) opens
        // its context menu — outside an active edit, so it never
        // abandons one.
        if self.grid.editing.is_none() && !self.formula_focused {
            if let UiEvent::MouseDown {
                button: MouseButton::Right,
                position,
                ..
            } = &event
                && self.grid_rect(backend).contains(*position)
            {
                self.open_context_menu_at_pointer(*position, backend);
                self.refresh(backend);
                return Reaction::Redraw;
            }
            if let UiEvent::KeyPressed { key, modifiers, .. } = &event
                && (matches!(key, Key::Named(NamedKey::Menu))
                    || (modifiers.shift && matches!(key, Key::Named(NamedKey::F(10)))))
            {
                self.open_context_menu_at_cursor(backend);
                self.refresh(backend);
                return Reaction::Redraw;
            }
        }
        // The wheel scrolls the grid under the pointer without moving the
        // cursor, the way a spreadsheet does.
        if let UiEvent::Scroll {
            delta, position, ..
        } = &event
            && self.grid_rect(backend).contains(*position)
        {
            self.scroll_grid(delta.x, delta.y, backend);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // Double-click a cell to edit it in place, like F2.
        if self.grid.editing.is_none()
            && let UiEvent::DoubleClick {
                button: MouseButton::Left,
                position,
                ..
            } = &event
        {
            let rect = self.grid_rect(backend);
            if rect.contains(*position) {
                let layout = Self::grid_layout(&self.grid, backend, rect);
                if let CellGridHit::Cell(row, col) = layout.hit_test(position.x, position.y) {
                    self.grid.cursor = (row, col);
                    self.grid.selection_anchor = None;
                    self.forget_vim_visual();
                    let text = self.cell_input(&Address::new(row as u32, col as u32).a1());
                    self.start_editing(text);
                    // Like F2 and a formula-bar click — see the comment
                    // on that site.
                    self.grid.edit_mode = CellEditMode::Edit;
                }
                self.refresh(backend);
                return Reaction::Redraw;
            }
        }
        // `CellGrid::handle` has no notion of `WindowResized` (it owns no
        // viewport-size state of its own, only scroll/cursor), and the
        // conversion to `RoutedEvent` below has no arm for it either, so
        // `refresh` below would never run. Without this, `render` keeps
        // painting the cached `View::grid`, whose loaded window was sized
        // for the old viewport — enlarging the terminal or window leaves
        // the newly revealed rows/columns blank until the next cursor
        // move. Refresh explicitly instead.
        if let UiEvent::WindowResized { .. } = &event {
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // Point mode: while editing in `CellEditMode::Enter` with the caret
        // in a point position (`point_mode::is_point_position`'s own doc
        // spells out the rule), an arrow, Shift+arrow, PageUp or PageDown
        // builds or extends an A1 reference into the edit text instead of
        // being handed to `CellGrid::handle` — which would otherwise commit
        // the edit and move the grid cursor, same as any other
        // `CellEditMode::Enter` arrow; resolved through `Self::keymap`'s own
        // `Action::PointAdvance`, already checked (and, on a match, already
        // returned) in the single `Self::keymap` call above. Any other key
        // while a session is live ends it here instead (but leaves the text
        // it already inserted alone) without otherwise changing how that
        // key is handled below — this part isn't itself an `Action`, since
        // it's invalidating now-stale state before falling through to
        // whatever handles the key next, not a user-facing effect of its
        // own.
        if self.grid.editing.is_some()
            && self.grid.edit_mode == CellEditMode::Enter
            && self.point_mode.is_some()
            && let UiEvent::KeyPressed { key, .. } = &event
            && !matches!(
                key,
                Key::Named(
                    NamedKey::Up
                        | NamedKey::Down
                        | NamedKey::Left
                        | NamedKey::Right
                        | NamedKey::PageUp
                        | NamedKey::PageDown
                )
            )
        {
            self.point_mode = None;
        }
        // Ctrl+V (Cmd on macOS): quadraui's runtime intercepts the native
        // paste keypress before it ever reaches `handle` as a `KeyPressed`
        // — it arrives here as `UiEvent::ClipboardPaste` instead, with no
        // `RoutedEvent` counterpart `CellGrid::handle` would recognize, so
        // this app resolves it directly. While an edit is active the
        // pasted text is inserted into its buffer, the same
        // `TextField::apply_edit_op` bridge typing a character uses
        // (`Self::apply_edit_op`); with no edit active it's handed to
        // `edit.paste` at the selection's top-left corner, same anchor
        // convention a menu/palette paste (`clipboard::paste_from_system`)
        // resolves for an identical selection.
        if let UiEvent::ClipboardPaste(text) = &event {
            if self.grid.editing.is_some() {
                // A paste can insert or replace text anywhere in the
                // buffer, not just at a live session's own `inserted`
                // range, so that range may no longer even be in bounds.
                // End the session rather than let the next arrow splice
                // at a byte range this paste just invalidated.
                self.point_mode = None;
                self.apply_edit_op(EditOp::InsertText(text.clone()));
                self.refresh(backend);
                return Reaction::Redraw;
            }
            if self.grid.row_count > 0 && self.grid.col_count > 0 {
                let (top, left, ..) = self.grid.selection_bounds();
                let anchor = Address::new(top as u32, left as u32).a1();
                if let Err(e) = clipboard::paste(self, &anchor, text) {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                return Reaction::Redraw;
            }
            return Reaction::Continue;
        }
        // Alt+<letter> is reserved for a menu-bar mnemonic — none exist
        // yet, but the `RoutedEvent` conversion below has no notion of
        // modifiers at all for a plain `Key::Char`, so one with `alt` set
        // would otherwise start an edit and insert that bare letter into
        // the active cell (e.g. Alt+A on an idle cell silently replacing
        // its content with "a"). Every other shortcut guard above already
        // checks `modifiers.ctrl || modifiers.cmd` before letting a
        // keypress fall through to typing; this is the same guard for
        // `alt`, swallowing the keypress instead of mistyping it. Outside
        // an active edit only, like every guard above — while editing,
        // Alt+<letter> reaches the edit buffer unchanged, same as any
        // other character.
        //
        // Narrowed to ASCII alphanumerics with no Ctrl held, because
        // `alt` is not only a mnemonic modifier on every backend this
        // crate runs on:
        // - On macOS, Option is the *composition* modifier (no Alt/Option
        //   menu mnemonics exist there at all — Cocoa menus use Cmd), so
        //   Option+<letter> arrives as `Key::Char` with `alt: true` and a
        //   composed non-ASCII character (e.g. Option+A -> 'å'). Only
        //   ASCII alphanumerics are plausible mnemonics, so a composed
        //   character always falls through to the grid untouched.
        // - On Windows, AltGr is reported as Ctrl+Alt, and AltGr-composed
        //   characters (e.g. '@', '{', '€' on European layouts) still
        //   arrive as a normal `Key::Char`. Requiring `!modifiers.ctrl`
        //   lets those reach the grid instead of being swallowed.
        if self.grid.editing.is_none()
            && let UiEvent::KeyPressed { key, modifiers, .. } = &event
            && modifiers.alt
            && !modifiers.ctrl
            && matches!(key, Key::Char(c) if c.is_ascii_alphanumeric())
        {
            return Reaction::Continue;
        }
        // Every other event the grid might care about — a key (whether
        // the formula bar or the grid itself visually owns the caret;
        // `CellGrid::handle` branches on `CellGrid::editing` alone, so
        // typing/committing/cancelling is identical either way, same as
        // quadraui's own `examples/common/cell_grid_demo.rs`), a click or
        // drag inside the grid body — converted to the `RoutedEvent`
        // shape `Interactive::handle` expects and dispatched through
        // `Self::dispatch_to_grid`. Anything else (a click elsewhere that
        // no earlier check claimed) is left alone.
        let rect = self.grid_rect(backend);
        let layout = Self::grid_layout(&self.grid, backend, rect);
        let routed = match &event {
            UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                modifiers,
                ..
            } if rect.contains(*position) => Some(RoutedEvent::Pointer {
                kind: PointerKind::Down(MouseButton::Left),
                sub: None,
                local: Point::new(position.x - rect.x, position.y - rect.y),
                mods: *modifiers,
            }),
            UiEvent::MouseMoved {
                position,
                buttons: ButtonMask { left: true, .. },
            } => Some(RoutedEvent::Pointer {
                kind: PointerKind::Move,
                sub: None,
                local: Point::new(position.x - rect.x, position.y - rect.y),
                mods: Modifiers::default(),
            }),
            UiEvent::MouseUp {
                button: MouseButton::Left,
                position,
                ..
            } => Some(RoutedEvent::Pointer {
                kind: PointerKind::Up(MouseButton::Left),
                sub: None,
                local: Point::new(position.x - rect.x, position.y - rect.y),
                mods: Modifiers::default(),
            }),
            UiEvent::KeyPressed {
                key,
                modifiers,
                repeat,
            } => Some(RoutedEvent::Key(KeyEvent {
                key: key.clone(),
                modifiers: *modifiers,
                repeat: *repeat,
            })),
            _ => None,
        };
        match routed {
            Some(routed) => {
                let reaction = self.dispatch_to_grid(routed, &layout, backend);
                if matches!(reaction, Reaction::Redraw) {
                    self.refresh(backend);
                }
                reaction
            }
            None => Reaction::Continue,
        }
    }

    /// Picks up the refresh `run_command` couldn't do itself (see
    /// `commands`'s field doc) — the next point in the per-frame loop
    /// that hands this app a `&mut dyn Backend`. One extra frame of
    /// delay between an agent-run command and its repaint, the same
    /// kind of delay `quadraui-mcp`'s own round-trip test polls
    /// `snapshot` to ride out.
    fn tick(&mut self, backend: &mut dyn Backend) -> Reaction {
        if self.agent_refresh_pending {
            self.agent_refresh_pending = false;
            self.refresh(backend);
            Reaction::Redraw
        } else {
            Reaction::Continue
        }
    }

    fn command_specs(&self) -> Vec<CommandSpec> {
        self.commands.specs()
    }

    fn run_command(&mut self, name: &str, args: Value) -> Result<Value, CommandError> {
        // `CommandRegistry::run`'s documented dance: swap the registry
        // out so its closures can take `&mut self` without aliasing the
        // field that holds them, then swap it back.
        let mut commands = std::mem::take(&mut self.commands);
        let result = commands.run(self, name, args);
        self.commands = commands;
        if result.is_ok() {
            self.agent_refresh_pending = true;
        }
        result
    }
}

/// `Ctrl-a`/`Ctrl-x`'s own number-to-input-text step: a whole number
/// types back as a plain integer (`5`, not `5.0`) so a repeated bump
/// doesn't grow a `.0` tail the cell never had; anything else keeps
/// its full precision.
fn vim_format_number(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        n.to_string()
    }
}

/// The engine range string `bounds` (inclusive, 0-based `(top, left,
/// bottom, right)`) covers along `axis`: whole rows (`"2:3"`), whole
/// columns (`"B:C"`) or the block of cells itself (`"A1:B3"`).
fn vim_range(axis: Axis, bounds: (usize, usize, usize, usize)) -> String {
    let (top, left, bottom, right) = bounds;
    match axis {
        Axis::Rows => format!("{}:{}", top + 1, bottom + 1),
        Axis::Cols => format!(
            "{}:{}",
            column_label(left as u32),
            column_label(right as u32)
        ),
        Axis::Cells => format!(
            "{}:{}",
            Address::new(top as u32, left as u32).a1(),
            Address::new(bottom as u32, right as u32).a1()
        ),
    }
}

impl CalcApp {
    /// The unit system `backend` lays primitives out in — what
    /// [`CellGrid::handle`]'s host reports through
    /// [`EventHost::units`]. Resolved from the same chrome row height
    /// `DrawsPrimitives::layout_primitive` hands every widget, so it
    /// always agrees with [`Self::grid_layout`]. Mirrors quadraui's own
    /// `examples/common/cell_grid_demo.rs::layout_ctx`.
    fn units(backend: &dyn Backend) -> Units {
        Self::layout_ctx(backend).units()
    }

    /// A [`LayoutCtx`] matching the one `DrawsPrimitives::layout_primitive`
    /// builds — rebuilt here because quadraui keeps that one crate-private.
    fn layout_ctx(backend: &dyn Backend) -> LayoutCtx<'_> {
        LayoutCtx::new(
            LayoutCtx::resolve_row_height(backend.chrome_line_height(), &backend.style()),
            backend.char_width(),
            backend.nerd_fonts_enabled(),
        )
    }

    /// `grid`'s layout at `rect`, resolved through the backend's own
    /// `layout_primitive` — the same ctx (measurer, style, row-height
    /// floor) the `Surface::Widget` `View::screen` pushes is painted
    /// with, so a click or a viewport window computed here always
    /// matches what's on screen.
    fn grid_layout(grid: &CellGrid, backend: &dyn Backend, rect: Rect) -> CellGridPrimitiveLayout {
        backend.layout_primitive(rect, grid)
    }

    /// Route one already-converted [`RoutedEvent`] into `self.grid`'s own
    /// [`CellGrid::handle`] and apply whatever [`CellGridEvent`] it
    /// reports (plus every extra event [`WidgetHost::emit`] collected — see
    /// that type's own doc for why nothing else it carries matters here).
    /// Mirrors quadraui's own
    /// `examples/common/cell_grid_demo.rs::CellGridDemo::dispatch_to_grid`.
    fn dispatch_to_grid(
        &mut self,
        routed: RoutedEvent,
        layout: &CellGridPrimitiveLayout,
        backend: &dyn Backend,
    ) -> Reaction {
        let mut host = WidgetHost::new(Self::units(backend));
        let handled = {
            let mut cx = EventCx::new(self.grid.id, &mut host);
            self.grid
                .handle(&mut self.grid_state, &routed, layout, &mut cx)
        };
        let mut reaction = match handled {
            Handled::Event(event) => self.apply_grid_event(event),
            Handled::Consumed => Reaction::Redraw,
            Handled::Ignored => Reaction::Continue,
        };
        // A copy/cut out of the in-progress edit's selection.
        self.copy_emitted_text(&host.emitted, backend);
        let grid_id = self.grid.id;
        for extra in host.emitted {
            if let UiEvent::CellGrid(id, event) = extra
                && id == grid_id
            {
                reaction = reaction.merge(self.apply_grid_event(event));
            }
        }
        reaction
    }

    /// Apply one [`CellGridEvent`] from [`Self::dispatch_to_grid`]'s own
    /// `CellGrid::handle` call. `Interactive::handle` only ever has
    /// `&self` (that trait's own doc), so every navigation/edit outcome
    /// — a plain arrow, a click, a drag, F2, a commit, a cancel — comes
    /// back as an event instead of being applied in place; this writes
    /// it onto `self.grid`'s own fields, and a commit is also this app's
    /// cue to write the cell through the engine, the one way the UI ever
    /// changes a workbook.
    fn apply_grid_event(&mut self, event: CellGridEvent) -> Reaction {
        match event {
            CellGridEvent::Navigated {
                cursor,
                selection_anchor,
                row_scroll,
                col_scroll,
            } => {
                // A rejected commit just emitted alongside this exact
                // `Navigated` already put the cursor back on the
                // rejected cell — this move is the one it's undoing, so
                // skip it rather than carry the cursor straight back off
                // again.
                if std::mem::take(&mut self.suppress_navigation) {
                    return Reaction::Redraw;
                }
                if (cursor, selection_anchor) != (self.grid.cursor, self.grid.selection_anchor) {
                    self.forget_vim_visual();
                }
                self.grid.cursor = cursor;
                self.grid.selection_anchor = selection_anchor;
                self.grid.row_scroll = row_scroll;
                self.grid.col_scroll = col_scroll;
                Reaction::Redraw
            }
            // F2: seed the inline editor with this cell's current raw
            // input — `CellGrid` has no cell content to seed it with
            // itself (see its module doc).
            CellGridEvent::CellEditRequested { row, col } => {
                let a1 = Address::new(row as u32, col as u32).a1();
                let text = self.cell_input(&a1);
                self.start_editing(text);
                // Like a double-click or a formula-bar click — see the
                // comment on those sites.
                self.grid.edit_mode = CellEditMode::Edit;
                Reaction::Redraw
            }
            // A fresh edit started — a plain keypress with none active
            // yet (`CellGrid::begin_typing`). Typing over a cell is
            // always Enter mode, so the arrow keys still commit and
            // move, matching a plain spreadsheet.
            CellGridEvent::CellEditStarted { edit, .. } => {
                self.grid.editing = Some(edit);
                self.vim_insert_pending = true;
                self.grid.edit_mode = CellEditMode::Enter;
                self.point_mode = None;
                Reaction::Redraw
            }
            // The in-progress edit's text buffer changed
            // (insert/delete/select) — `edit` is what `CellGrid::editing`
            // becomes next frame. Leaves `edit_mode` as whichever site
            // that started this edit already picked.
            CellGridEvent::CellEditChanged { edit, .. } => {
                self.grid.editing = Some(edit);
                Reaction::Redraw
            }
            // Enter/Tab/an arrow key committed the in-progress edit — hand
            // the raw text to the engine's own `cell.set`. A rejection
            // (a malformed formula, for example) gives the typed text
            // back rather than discarding it: the edit reopens right on
            // the rejected cell, with the formula bar's focus kept if
            // that's where the edit was, and `suppress_navigation` stops
            // the `Navigated` event `CellGrid::handle` fired alongside
            // this same commit (see that event's own doc) from carrying
            // the cursor off again once this call returns.
            CellGridEvent::CellEditCommitted { row, col, text } => {
                let a1 = Address::new(row as u32, col as u32).a1();
                match self.set_cell(&a1, &text) {
                    Ok(()) => {
                        if std::mem::take(&mut self.vim_pending_change) {
                            self.vim.last_change = Some(LastChange::ChangeCell { text });
                        }
                        self.grid.editing = None;
                        self.grid.edit_mode = CellEditMode::Enter;
                        self.point_mode = None;
                        self.formula_focused = false;
                        self.formula_state = TextFieldState::default();
                    }
                    Err(e) => {
                        self.error = Some(e.to_string());
                        // Reopens the same edit rather than ending it, so
                        // `edit_mode` is left exactly as it was — the one
                        // exception to "every edit end resets the mode to
                        // Enter" below, since this isn't one.
                        self.grid.editing = Some(CellEditState {
                            cursor: text.len(),
                            text,
                            selection_anchor: None,
                            placeholder: None,
                        });
                        self.grid.cursor = (row, col);
                        self.grid.selection_anchor = None;
                        self.forget_vim_visual();
                        self.suppress_navigation = true;
                        self.vim_insert_pending = true;
                    }
                }
                Reaction::Redraw
            }
            // Escape cancelled the edit — whether it was typed through
            // the grid or the formula bar, neither owns the (now gone)
            // caret any more.
            CellGridEvent::CellEditCancelled { .. } => {
                // Escape leaves whatever `.` last replayed alone — a
                // cancelled `c` never counts as the change it opened.
                self.vim_pending_change = false;
                self.grid.editing = None;
                self.grid.edit_mode = CellEditMode::Enter;
                self.point_mode = None;
                self.formula_focused = false;
                self.formula_state = TextFieldState::default();
                Reaction::Redraw
            }
            // `CellsRequested` needs no action of its own: `Self::refresh`
            // always rebuilds `self.grid.cells` fresh for the current
            // `row_scroll`/`col_scroll` on the very next frame, never
            // trying to avoid that recompute the way a host windowing a
            // genuinely expensive data source might.
            _ => Reaction::Redraw,
        }
    }

    /// Which [`MapMode`] a key press resolves against right now, built
    /// from this app's own state rather than from a `quadraui_editor`
    /// vim session (quadracalc has none) — and, unlike `quadraui::app::
    /// EditorWidget::active_map_mode`, the same for either [`Keymap`]:
    /// `:map`/`:unmap`'s whole point is a table that "works in both the
    /// Excel and vim keymaps" (issue #140), so this never consults
    /// `self.keymap` at all, only `self.mode`/the current selection.
    /// Editing a cell or the formula bar is `MapMode::Insert`; vim's `:`
    /// command line being open or the find panel having the keyboard is
    /// `MapMode::Command` (vim's own `/` search, which `Mode::Find`
    /// already covers — see `Mode::badge`'s own doc); vim mid-sequence
    /// on a count/register/mark/find/operator prefix
    /// (`VimState::has_pending_prefix`) is also `MapMode::Command`, so
    /// a normal-mode mapping never swallows the argument half of one of
    /// those (`ma`, `"ap`, `fx`, `dw`, …) — vim itself never applies a
    /// normal-mode mapping there either, reserving a distinct `omap`
    /// for operator-pending instead; a multi-cell selection is
    /// `MapMode::Visual`; anything else is `MapMode::Normal`.
    /// [`MapMode::Any`] is never returned here — it's
    /// [`MappingTable::resolve`]'s own job to also match an
    /// `Any`-scoped mapping regardless of which of the four this
    /// reports.
    ///
    /// Checking [`VimState::cmdline_open`] here (rather than leaving
    /// the command line to read as `Normal`/`Visual`) matters even
    /// though `:map`/`:unmap` apply in both keymaps: without it, a
    /// normal-mode mapping can eat a key the user is typing into the
    /// `:` line — including every key of the `:unmap` meant to remove
    /// that very mapping, leaving it stuck (issue #140's review).
    fn active_map_mode(&self) -> MapMode {
        if self.grid.editing.is_some() || self.formula_focused {
            MapMode::Insert
        } else if self.find.is_some() || self.vim.cmdline_open() || self.vim.has_pending_prefix() {
            MapMode::Command
        } else if self.selection_is_range() {
            MapMode::Visual
        } else {
            MapMode::Normal
        }
    }

    /// Whether the current selection spans more than one cell — the
    /// same check `Self::refresh` builds `View::selection_is_range`
    /// from, factored out so [`Self::active_map_mode`] doesn't have to
    /// re-derive it from `self.grid.selection_bounds()` and
    /// `self.vim.visual` separately.
    fn selection_is_range(&self) -> bool {
        let (top, left, bottom, right) = self.grid.selection_bounds();
        !(top == bottom && left == right)
            || (self.keymap == Keymap::Vim && self.vim.visual.is_some())
    }

    /// Resolves one key press against `self.mappings` before anything
    /// else in `handle` sees it — the same "mappings win over the
    /// active keymap" precedence `quadraui::app::EditorWidget::
    /// dispatch_key` follows, mirrored here since quadracalc drives its
    /// own grid/vim dispatch rather than that widget (`crate::
    /// user_keymaps`' own module doc). Buffers a growing chord across
    /// calls in `self.pending_mapping_keys` while
    /// [`Resolution::Pending`] keeps it open (a multi-key lhs like
    /// `gcc`), restarting the buffer whenever [`Self::active_map_mode`]
    /// has changed since the last key (leaving an edit mid-chord, say).
    ///
    /// `None` means nothing here claims this key: either it's the first
    /// of a chord and matches no mapping at all (the common case, and
    /// the only one on an empty `self.mappings` — this function then
    /// costs one `Vec` push and a linear scan of an empty table, the
    /// same as not being here), in which case the caller falls through
    /// to `Self::route_to_vim`/`Self::keymap` completely unchanged. A
    /// longer buffered chord that turns out to match nothing instead
    /// replays every one of its keys through
    /// [`Self::dispatch_key_bypassing_mappings`] — the same keys
    /// `Self::route_to_vim`/`Self::keymap` would have seen one at a
    /// time had no table ever been in the way.
    fn route_to_user_mappings(
        &mut self,
        event: &UiEvent,
        backend: &mut dyn Backend,
    ) -> Option<Reaction> {
        let UiEvent::KeyPressed { key, modifiers, .. } = event else {
            return None;
        };
        let mode = self.active_map_mode();
        if self.pending_mapping_mode != Some(mode) {
            self.pending_mapping_keys.clear();
        }
        self.pending_mapping_mode = Some(mode);
        let mut keys = std::mem::take(&mut self.pending_mapping_keys);
        keys.push((key.clone().into(), (*modifiers).into()));
        match self.mappings.resolve(mode, &keys) {
            Resolution::Pending => {
                self.pending_mapping_keys = keys;
                Some(Reaction::Continue)
            }
            Resolution::None if keys.len() == 1 => {
                self.pending_mapping_mode = None;
                None
            }
            Resolution::None => {
                self.pending_mapping_mode = None;
                let mut reaction = Reaction::Continue;
                for (key, modifiers) in keys {
                    reaction =
                        self.dispatch_key_bypassing_mappings(key.into(), modifiers.into(), backend);
                }
                Some(reaction)
            }
            Resolution::Matched(rhs) => {
                self.pending_mapping_mode = None;
                Some(self.run_mapping_rhs(&rhs, backend))
            }
        }
    }

    /// Runs one key straight through `Self::route_to_vim`/`Self::keymap`
    /// (and, failing both, whatever `Self::handle`'s own grid dispatch
    /// does with it — cell/formula-bar typing included), bypassing
    /// `self.mappings` entirely for the duration: the one path
    /// [`Self::route_to_user_mappings`] and [`Self::run_mapping_rhs`]'s
    /// own [`Rhs::Keys`] replay both use, so a mapping can never resolve
    /// into a second one (`quadraui_editor::keymap::mapping`'s own
    /// module doc explains why that's the rule every mapping follows).
    /// Re-enters `Self::handle` itself — the same recursive-replay shape
    /// `Self::vim_play_macro` already uses for `@`.
    fn dispatch_key_bypassing_mappings(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        backend: &mut dyn Backend,
    ) -> Reaction {
        self.bypassing_user_mappings = true;
        let reaction = self.handle(
            UiEvent::KeyPressed {
                key,
                modifiers,
                repeat: false,
            },
            backend,
        );
        self.bypassing_user_mappings = false;
        reaction
    }

    /// Carries out one [`Resolution::Matched`] mapping: an [`Rhs::Ex`]
    /// line runs through [`Self::vim_execute`] exactly as if the user
    /// had typed it at the `:` command line — the same resolver from an
    /// ex line to this app's own `Action`s/GridCraft command ids
    /// `Self::vim_execute_line` already is, reused rather than
    /// duplicated (issue #140's own "do not reimplement" scope) — and an
    /// [`Rhs::Keys`] sequence replays through
    /// [`Self::dispatch_key_bypassing_mappings`], one key at a time.
    fn run_mapping_rhs(&mut self, rhs: &Rhs, backend: &mut dyn Backend) -> Reaction {
        let reaction = match rhs {
            Rhs::Ex(line) => self.vim_execute(line, backend),
            Rhs::Keys(keys) => {
                let mut reaction = Reaction::Continue;
                for (key, modifiers) in keys {
                    reaction = self.dispatch_key_bypassing_mappings(
                        key.clone().into(),
                        (*modifiers).into(),
                        backend,
                    );
                }
                reaction
            }
        };
        self.refresh(backend);
        reaction
    }

    /// `:map` (`vim::CmdLine::Map`): `args` is everything after the verb,
    /// handed straight to [`MappingTable::map_command`] — the mode/lhs/
    /// rhs grammar and the bare/one-argument listing forms are all its
    /// own, not reimplemented here (issue #140's own scope). Every
    /// [`quadraui_text::Effect::Message`] it reports (a listing, or one
    /// mapping's own line) joins `self.error`, the same general
    /// status-line slot `vim::CmdLine::Invalid` already uses; a real
    /// `Err` (a bad mode letter, a missing key) lands there too. A
    /// successful add/redefine reports nothing and persists immediately
    /// through [`Self::persist_user_mappings`] — see that method's own
    /// doc for why this doesn't wait for some later "save" step.
    fn run_map_command(&mut self, args: &str, backend: &mut dyn Backend) -> Reaction {
        match self.mappings.map_command(args) {
            Ok(effects) => {
                let messages: Vec<String> = effects
                    .into_iter()
                    .filter_map(|effect| match effect {
                        quadraui_text::Effect::Message(text) => Some(text),
                        _ => None,
                    })
                    .collect();
                self.error = (!messages.is_empty()).then(|| messages.join("\n"));
                if self.error.is_none() {
                    self.persist_user_mappings();
                }
            }
            Err(message) => self.error = Some(message),
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// `:unmap` (`vim::CmdLine::Unmap`) — see [`Self::run_map_command`]'s
    /// own doc for the general shape; [`MappingTable::unmap_command`]
    /// never reports a message on success, only `Err` (`E31`, no such
    /// mapping, or a bad mode letter), so this clears `self.error` on
    /// success rather than joining an always-empty list.
    fn run_unmap_command(&mut self, args: &str, backend: &mut dyn Backend) -> Reaction {
        match self.mappings.unmap_command(args) {
            Ok(_) => {
                self.error = None;
                self.persist_user_mappings();
            }
            Err(message) => self.error = Some(message),
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// `:Keymaps` (`user_keymaps::KEYMAPS_EDIT`): opens the whole
    /// mapping table as an editable buffer, with vim keys under the vim
    /// keymap and VS Code-style keys under Excel.
    fn open_keymaps_buffer(&mut self, backend: &mut dyn Backend) -> Reaction {
        self.app_menu.dismiss(backend);
        self.pending_mapping_keys.clear();
        self.pending_mapping_mode = None;
        let mut buffer = KeymapsBuffer::open(&self.mappings, self.keymap == Keymap::Vim);
        let (_, editor) = self.keymaps_rects(backend);
        let (rows, cols) = Self::keymaps_editor_cells(editor, backend);
        buffer.set_viewport_size(rows, cols);
        self.keymaps_buffer = Some(buffer);
        self.refresh(backend);
        Reaction::Redraw
    }

    /// `(title line, editor)` rects for the `:Keymaps` buffer: the whole
    /// sheet area from the formula bar down to the status bar, leaving
    /// the menu bar and ribbon above it and the status bar below it (for
    /// a save error) visible.
    fn keymaps_rects(&self, backend: &dyn Backend) -> (Rect, Rect) {
        let vp = backend.viewport();
        let bands = self.content_bands(backend);
        let top = bands.formula.y;
        let bottom = bands.status.y.max(top);
        let title_h = backend.line_height().max(1.0).min(bottom - top);
        (
            Rect::new(0.0, top, vp.width, title_h),
            Rect::new(
                0.0,
                top + title_h,
                vp.width,
                (bottom - top - title_h).max(0.0),
            ),
        )
    }

    /// `rect` in text rows/columns — the unit the editor's own viewport
    /// is measured in, whatever the backend's own units are.
    fn keymaps_editor_cells(rect: Rect, backend: &dyn Backend) -> (usize, usize) {
        let rows = (rect.height / backend.line_height().max(1.0)).floor() as usize;
        let cols = (rect.width / backend.char_width().max(1.0)).floor() as usize;
        (rows.max(1), cols.max(1))
    }

    /// Paints the `:Keymaps` buffer: a title line (the open `:` prompt,
    /// the editor's last message, or how to save and close) above the
    /// editor itself.
    fn render_keymaps_buffer(
        &self,
        buffer: &KeymapsBuffer,
        layout: &mut ScreenLayout,
        backend: &dyn Backend,
    ) {
        let (title_rect, editor_rect) = self.keymaps_rects(backend);
        let hint = if buffer.is_vim() {
            ":w saves, :q closes"
        } else {
            "Ctrl+S saves, Esc closes"
        };
        let detail = buffer
            .prompt_line()
            .or_else(|| buffer.message().map(str::to_string))
            .unwrap_or_else(|| hint.to_string());
        let bar_bg = Color::rgb(30, 60, 100);
        let title = StatusBar {
            id: WidgetId::new("keymaps-title"),
            left_segments: vec![
                StatusBarSegment {
                    text: " Key Mappings ".into(),
                    fg: Color::rgb(255, 255, 255),
                    bg: bar_bg,
                    bold: true,
                    action_id: None,
                },
                StatusBarSegment {
                    text: format!(" {detail}"),
                    fg: Color::rgb(230, 230, 230),
                    bg: bar_bg,
                    bold: false,
                    action_id: None,
                },
            ],
            right_segments: if buffer.is_vim() {
                vec![StatusBarSegment {
                    text: format!(" {} ", buffer.mode_label()),
                    fg: Color::rgb(200, 210, 225),
                    bg: bar_bg,
                    bold: false,
                    action_id: None,
                }]
            } else {
                Vec::new()
            },
        };
        layout.push(Surface::Widget {
            rect: title_rect,
            widget: Box::new(title),
        });
        layout.push(Surface::Widget {
            rect: editor_rect,
            widget: Box::new(buffer.descriptor(
                editor_rect,
                backend.char_width().max(1.0),
                backend.line_height().max(1.0),
            )),
        });
    }

    /// Every event while the `:Keymaps` buffer is open. A save parses
    /// the whole buffer with `MappingTable::load_from_text` before
    /// touching the live table, so a bad line leaves both the table and
    /// the file on disk as they were and reports which line failed.
    fn handle_keymaps_buffer_event(
        &mut self,
        event: &UiEvent,
        backend: &mut dyn Backend,
    ) -> Reaction {
        if matches!(event, UiEvent::WindowResized { .. }) {
            let (_, editor) = self.keymaps_rects(backend);
            let (rows, cols) = Self::keymaps_editor_cells(editor, backend);
            if let Some(buffer) = self.keymaps_buffer.as_mut() {
                buffer.set_viewport_size(rows, cols);
            }
            self.refresh(backend);
            return Reaction::Redraw;
        }
        let UiEvent::KeyPressed { key, modifiers, .. } = event else {
            return Reaction::Continue;
        };
        let Some(buffer) = self.keymaps_buffer.as_mut() else {
            return Reaction::Continue;
        };
        match buffer.handle_key(key, modifiers) {
            BufferOutcome::Continue => {}
            BufferOutcome::Close => self.keymaps_buffer = None,
            BufferOutcome::Message(message) => self.error = Some(message),
            BufferOutcome::Save { close } => {
                let mut table = MappingTable::new();
                match table.load_from_text(&buffer.text()) {
                    Ok(()) => {
                        buffer.mark_saved();
                        self.mappings = table;
                        self.persist_user_mappings();
                        if close {
                            self.keymaps_buffer = None;
                        }
                    }
                    Err(errors) => self.error = Some(errors.join("; ")),
                }
            }
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// Writes `self.mappings` to `self.user_mappings_path` — a no-op
    /// when that's `None` (`Self::new`'s own default, and every unit
    /// test that never opts in). Called after every successful `:map`/
    /// `:unmap`, not just at startup: editing the table *is* the user's
    /// save action, the same reasoning `crate::file_backstage::
    /// record_recent` already follows for "Recent" — and the same
    /// "switch is persisted immediately" shape `Self::switch_keymap`
    /// follows for `crate::keymap`'s own settings file.
    fn persist_user_mappings(&self) {
        user_keymaps::save_user_mappings(self.user_mappings_path.as_deref(), &self.mappings);
    }

    /// The vim keymap's normal mode (`crate::vim`): while `Keymap::Vim`
    /// is active and nothing else owns the keyboard (no edit, no
    /// formula-bar focus, no ribbon keyboard focus), feed a key press to
    /// [`VimState::feed`] and carry out what it resolves to. `None` hands
    /// the key on to the rest of `handle` unchanged — Shift+arrow
    /// selection, F2, Enter, Delete, and every `Ctrl` chord vim doesn't
    /// own (see `crate::vim`'s module doc for which ones it does).
    fn route_to_vim(&mut self, event: &UiEvent, backend: &mut dyn Backend) -> Option<Reaction> {
        if self.keymap != Keymap::Vim
            || self.grid.editing.is_some()
            || self.formula_focused
            || self.ribbon_focus.is_some()
        {
            return None;
        }
        let UiEvent::KeyPressed { key, modifiers, .. } = event else {
            return None;
        };
        // Captured before `feed` runs, since a key that starts
        // recording (`q` + a register letter) or ends it (a bare `q`)
        // isn't itself part of what gets replayed — see
        // `VimState::record_key`'s own doc.
        let was_recording = self.vim.is_recording();
        let command = self.vim.feed(key, modifiers);
        if was_recording
            && !matches!(command, Some(VimCommand::StopMacro))
            && self.vim_macro_depth == 0
        {
            self.vim.record_key(key.clone(), *modifiers);
        }
        let command = command?;
        let reaction = self.apply_vim_command(command, backend);
        self.refresh(backend);
        Some(reaction)
    }

    /// Carry out one [`VimCommand`]. Failures (an unset mark, a cell
    /// with no precedents, a command line that isn't an address) land
    /// in the status bar's error slot.
    fn apply_vim_command(&mut self, command: VimCommand, backend: &mut dyn Backend) -> Reaction {
        match command {
            VimCommand::Pending => {}
            VimCommand::Motion { motion, count } => self.vim_motion(motion, count, backend),
            VimCommand::SetMark(name) => {
                let here = self.vim_location();
                self.vim.set_mark(name, here);
            }
            VimCommand::GoToMark(name) => match self.vim.mark(name).cloned() {
                Some(target) => self.vim_jump(target, backend),
                None => self.error = Some(format!("Mark not set: {name}")),
            },
            VimCommand::JumpOlder(n) => {
                let here = self.vim_location();
                if let Some(target) = self.vim.jumps.older(here, n) {
                    self.vim_go_to(&target, backend);
                }
            }
            VimCommand::JumpNewer(n) => {
                if let Some(target) = self.vim.jumps.newer(n) {
                    self.vim_go_to(&target, backend);
                }
            }
            VimCommand::NextSheet(index) => {
                let result = match index {
                    Some(n) if n >= 1 && n <= self.sheet_names().len() => {
                        self.activate_sheet(n - 1)
                    }
                    Some(_) => Ok(()),
                    None => self.next_sheet(),
                };
                if let Err(e) = result {
                    self.error = Some(e.to_string());
                }
            }
            VimCommand::PreviousSheet(n) => {
                for _ in 0..n {
                    if let Err(e) = self.previous_sheet() {
                        self.error = Some(e.to_string());
                        break;
                    }
                }
            }
            VimCommand::GoToPrecedent => self.vim_go_to_precedent(backend),
            VimCommand::Execute(line) => return self.vim_execute(&line, backend),
            VimCommand::ToggleVisual(new_visual) => self.vim_set_visual(new_visual, backend),
            VimCommand::SwapVisualCorners => {
                if let Some(anchor) = self.grid.selection_anchor {
                    self.grid.selection_anchor = Some(self.grid.cursor);
                    self.grid.cursor = anchor;
                    let reveal_target = if let Some((true_anchor, true_cursor)) = self.vim.logical {
                        self.vim.logical = Some((true_cursor, true_anchor));
                        true_anchor
                    } else {
                        anchor
                    };
                    self.reveal(reveal_target, backend);
                }
            }
            VimCommand::VisualOperator { op, kind, register } => {
                self.vim_visual_operator(op, kind, register, backend)
            }
            VimCommand::ExitVisual => self.close_visual_selection(backend),
            VimCommand::ClearCells { count } => self.vim_clear_cells(count.unwrap_or(1)),
            VimCommand::DeleteLines {
                axis,
                count,
                register,
            } => self.vim_delete_lines(axis, count.unwrap_or(1), register, backend),
            VimCommand::YankRows { count, register } => {
                self.vim_yank_rows(count.unwrap_or(1), register, backend)
            }
            VimCommand::PasteAfter { register } => self.vim_paste(register, true, backend),
            VimCommand::PasteBefore { register } => self.vim_paste(register, false, backend),
            VimCommand::ChangeCell => self.vim_change_cell(),
            VimCommand::EditCell { at_end } => self.vim_edit_cell(at_end),
            VimCommand::InsertRowBelow => self.vim_insert_row(true, backend),
            VimCommand::InsertRowAbove => self.vim_insert_row(false, backend),
            VimCommand::Undo => self.vim_undo_redo(true),
            VimCommand::Redo => self.vim_undo_redo(false),
            VimCommand::Increment { count } => self.vim_bump(false, count.unwrap_or(1)),
            VimCommand::Decrement { count } => self.vim_bump(true, count.unwrap_or(1)),
            VimCommand::RepeatChange { count } => self.vim_repeat_change(count, backend),
            VimCommand::StartMacro(_) | VimCommand::StopMacro => {}
            VimCommand::PlayMacro { register, count } => {
                self.vim_play_macro(register, count.unwrap_or(1), backend);
            }
            VimCommand::Search { pattern, forward } => self.vim_search(pattern, forward, backend),
            VimCommand::SearchNext { reverse, count } => {
                self.vim_search_next(reverse, count.unwrap_or(1), backend);
            }
            VimCommand::SearchWord {
                whole_word,
                forward,
            } => self.vim_search_word(whole_word, forward, backend),
        }
        Reaction::Redraw
    }

    /// Run a `:` command line (`vim::parse_cmdline`). The ex commands
    /// go through the same command ids the menus and palette run, so
    /// `:w`, `:e` and `:q` behave exactly like Save, Open and Quit, and
    /// text that is neither an address, an ex command nor a command id
    /// opens the command palette filtered by it.
    ///
    /// `:` opened from a visual selection pre-fills `'<,'>`
    /// (`VimState::feed_char`'s own doc). It's stripped before parsing,
    /// since `parse_cmdline` has no ex-range grammar; the selection that
    /// opened it closes once the line has run, as an ex command from
    /// visual mode does in vim.
    fn vim_execute(&mut self, line: &str, backend: &mut dyn Backend) -> Reaction {
        let was_visual = self.vim.visual.is_some();
        let rest = line.strip_prefix("'<,'>").unwrap_or(line);
        let reaction = self.vim_execute_line(rest, backend);
        if was_visual {
            self.vim.visual = None;
            self.close_visual_selection(backend);
        }
        reaction
    }

    /// [`Self::vim_execute`] once any `'<,'>` prefix is stripped.
    fn vim_execute_line(&mut self, line: &str, backend: &mut dyn Backend) -> Reaction {
        match vim::parse_cmdline(line) {
            CmdLine::Empty => {}
            CmdLine::Row(row) => {
                let target = Location {
                    sheet: self.active_sheet_name(),
                    cell: (row, self.vim_cursor().1),
                };
                self.vim_jump(target, backend);
            }
            CmdLine::Goto { sheet, cell } => {
                let sheet = sheet.unwrap_or_else(|| self.active_sheet_name());
                self.vim_jump(Location { sheet, cell }, backend);
            }
            CmdLine::Write(None) => return self.run_command_id("file.save", backend),
            CmdLine::Write(Some(path)) => {
                if let Err(e) = self.save_as(&path) {
                    self.error = Some(e.to_string());
                }
            }
            CmdLine::WriteQuit => {
                if let Err(e) = self.save(backend) {
                    self.error = Some(e.to_string());
                    return Reaction::Redraw;
                }
                return self.run_command_id(menu::QUIT, backend);
            }
            CmdLine::Quit { force: false } => return self.run_command_id(menu::QUIT, backend),
            CmdLine::Quit { force: true } => return Reaction::Exit,
            CmdLine::Edit(None) => return self.run_command_id("file.open", backend),
            CmdLine::Edit(Some(path)) => {
                if let Err(e) = self.open_path(&path) {
                    self.error = Some(e.to_string());
                }
            }
            CmdLine::Undo => self.vim_undo_redo(true),
            CmdLine::Redo => self.vim_undo_redo(false),
            // A user-initiated switch, like `keymap.toggle`:
            // `switch_keymap` persists it as the next session's startup
            // default too.
            CmdLine::SetKeymap(keymap) => self.switch_keymap(keymap),
            CmdLine::Map(args) => return self.run_map_command(&args, backend),
            CmdLine::Unmap(args) => return self.run_unmap_command(&args, backend),
            CmdLine::Command(id) => return self.run_command_id(&id, backend),
            CmdLine::Copen => self.open_search_results(),
            CmdLine::Invalid(message) => self.error = Some(message),
            CmdLine::Unknown(text) => return self.open_palette(Some(&text), backend),
        }
        Reaction::Redraw
    }

    /// `v`/`V`/`Ctrl-v`/`gV`: `VimState::feed` has already set
    /// `self.vim.visual` (`VimCommand::ToggleVisual`'s own doc); this
    /// catches the grid's selection up to it. `None` closes it,
    /// `Some(kind)` opens one on the cursor cell or reshapes the open
    /// one in place through `vim::shape_visual_selection`.
    fn vim_set_visual(&mut self, new_visual: Option<Visual>, backend: &dyn Backend) {
        match new_visual {
            None => self.close_visual_selection(backend),
            Some(kind) => {
                self.grid.selection_anchor.get_or_insert(self.grid.cursor);
                self.reshape_visual_selection(kind, backend);
            }
        }
    }

    /// Drops vim's visual state without touching the grid, for every
    /// path that collapses or replaces the selection outside vim (a
    /// click, an Excel-keymap move, a jump through `go_to_cell`): the
    /// badge then stops reading VISUAL and the next motion is a plain
    /// move rather than re-anchoring a selection at the new cell.
    fn forget_vim_visual(&mut self) {
        self.vim.visual = None;
        self.vim.logical = None;
    }

    /// Closes whatever visual selection is open. When `V`/`Ctrl-v`/`gV`
    /// had widened `self.grid.cursor` into a selection corner, the real
    /// position in `self.vim.logical` is put back and scrolled to, so
    /// the cursor doesn't stay stuck at the sheet's edge.
    fn close_visual_selection(&mut self, backend: &dyn Backend) {
        self.grid.selection_anchor = None;
        if let Some((_, cursor)) = self.vim.logical.take() {
            self.grid.cursor = cursor;
            self.reveal(cursor, backend);
        }
    }

    /// Reshapes the current selection to `kind` through
    /// `vim::shape_visual_selection`: `self.grid`'s
    /// `(selection_anchor, cursor)` pair gets the widened corners for
    /// painting and `selection_bounds`, `self.vim.logical` keeps the
    /// real pair, and the view scrolls to the real cursor.
    fn reshape_visual_selection(&mut self, kind: Visual, backend: &dyn Backend) {
        let anchor = self
            .vim
            .logical
            .map(|(anchor, _)| anchor)
            .unwrap_or_else(|| self.grid.selection_anchor.unwrap_or(self.grid.cursor));
        let cursor = self.vim_cursor();
        let (new_anchor, new_cursor) = vim::shape_visual_selection(
            kind,
            anchor,
            cursor,
            self.grid.row_count,
            self.grid.col_count,
        );
        self.grid.selection_anchor = Some(new_anchor);
        self.grid.cursor = new_cursor;
        self.vim.logical = (kind != Visual::Char).then_some((anchor, cursor));
        self.reveal(cursor, backend);
    }

    /// `y`/`d`/`x`/`c`/`~`/`>` over the visual selection that was open as
    /// `kind`, then land on its top-left corner with the selection
    /// closed, as vim does.
    ///
    /// `y`, `d`/`x` and `c` fill `register` (or the unnamed one) the
    /// same way `yy`/`dd` do, so `p`/`P` put the capture back: `V`
    /// captures whole rows and `d` deletes them structurally (`dd` over
    /// the selected rows); `Ctrl-v`/`gV` captures whole columns and `d`
    /// deletes them (`dc` over the selected columns); `v` captures a
    /// block of cells and `d` clears them in place. `c` always clears in
    /// place, then opens an edit on the top-left cell.
    fn vim_visual_operator(
        &mut self,
        op: VisualOp,
        kind: Visual,
        register: Option<char>,
        backend: &mut dyn Backend,
    ) {
        let bounds = self.grid.selection_bounds();
        let (top, left, bottom, right) = bounds;
        let axis = match kind {
            Visual::Char => Axis::Cells,
            Visual::Line => Axis::Rows,
            Visual::Block => Axis::Cols,
        };
        let reg = register.unwrap_or(vim::DEFAULT_REGISTER);
        match op {
            VisualOp::Yank => {
                if let Err(e) = self.vim_capture_lines(reg, axis, bounds, backend) {
                    self.error = Some(e.to_string());
                }
            }
            VisualOp::Delete if axis != Axis::Cells => {
                let count = match axis {
                    Axis::Cols => right - left + 1,
                    _ => bottom - top + 1,
                };
                self.go_to_cell((top, left), backend);
                self.vim_delete_lines(axis, count, Some(reg), backend);
                return;
            }
            VisualOp::Delete | VisualOp::Change => {
                let result = self
                    .vim_capture_lines(reg, axis, bounds, backend)
                    .and_then(|range| {
                        self.execute("edit.clearContents", json!({ "range": range }))
                    });
                if let Err(e) = result {
                    self.error = Some(e.to_string());
                }
            }
            VisualOp::ToggleCase => self.vim_toggle_case(&vim_range(axis, bounds)),
            VisualOp::FillRight => {
                if let Err(e) = clipboard::fill_right(self, backend) {
                    self.error = Some(e.to_string());
                }
            }
        }
        self.go_to_cell((top, left), backend);
        if op == VisualOp::Change {
            self.start_editing(String::new());
        }
    }

    /// `~` over `range`: one `sheet.read`/`range.setValues` round trip
    /// rather than a cell-by-cell loop, so it's a single undo step.
    /// `sheet.read` clips a whole-row/whole-column `range` to the used
    /// range, and the write goes to the range it reports back, so a
    /// `gV~` touches only the cells that hold data. `formulas: true`
    /// reports a formula cell as its `=...` text; [`vim::toggle_case`]
    /// only runs on a plain-text string that doesn't start with `=`, so
    /// formulas, numbers, booleans and blanks round-trip unchanged.
    fn vim_toggle_case(&mut self, range: &str) {
        let read = match self.execute("sheet.read", json!({ "range": range, "formulas": true })) {
            Ok(v) => v,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        let Some(rows) = read.get("values").and_then(Value::as_array) else {
            self.error = Some("sheet.read returned no values".to_string());
            return;
        };
        if rows
            .iter()
            .all(|row| row.as_array().is_none_or(Vec::is_empty))
        {
            return;
        }
        let read_range = read
            .get("range")
            .and_then(Value::as_str)
            .unwrap_or(range)
            .to_string();
        let toggled: Vec<Vec<Value>> = rows
            .iter()
            .map(|row| {
                row.as_array()
                    .map(|cells| {
                        cells
                            .iter()
                            .map(|v| match v {
                                Value::String(s) if !s.starts_with('=') => {
                                    Value::String(vim::toggle_case(s))
                                }
                                other => other.clone(),
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        if let Err(e) = self.execute(
            "range.setValues",
            json!({ "range": read_range, "values": toggled }),
        ) {
            self.error = Some(e.to_string());
        }
    }

    /// The active sheet's name, or empty for a workbook with none.
    fn active_sheet_name(&self) -> String {
        sheets::active_sheet_name(&self.session).unwrap_or_default()
    }

    /// Where the cursor is now, as a mark/jumplist entry.
    fn vim_location(&self) -> Location {
        Location {
            sheet: self.active_sheet_name(),
            cell: self.vim_cursor(),
        }
    }

    /// Jump to `target`, recording the current location on the jumplist
    /// first (vim's own rule for marks, `gd`, `:` gotos, `G`, …).
    fn vim_jump(&mut self, target: Location, backend: &dyn Backend) {
        let here = self.vim_location();
        if here != target {
            self.vim.jumps.record(here);
        }
        self.vim_go_to(&target, backend);
    }

    /// Move to `target`, switching sheets first when it's on another
    /// one. A sheet that no longer exists is reported, not guessed at.
    fn vim_go_to(&mut self, target: &Location, backend: &dyn Backend) {
        if target.sheet != self.active_sheet_name() {
            let Some(index) = self.sheet_names().iter().position(|s| *s == target.sheet) else {
                self.error = Some(format!("No sheet named {}", target.sheet));
                return;
            };
            if let Err(e) = self.activate_sheet(index) {
                self.error = Some(e.to_string());
                return;
            }
        }
        let cell = (
            target.cell.0.min(self.grid.row_count.saturating_sub(1)),
            target.cell.1.min(self.grid.col_count.saturating_sub(1)),
        );
        self.go_to_cell(cell, backend);
    }

    /// `gd`: the first range `formulas.tracePrecedents` reports for the
    /// cursor cell, on whichever sheet it lives.
    fn vim_go_to_precedent(&mut self, backend: &dyn Backend) {
        let a1 = self.cursor().a1();
        let first = self
            .execute("formulas.tracePrecedents", json!({ "cell": a1 }))
            .ok()
            .and_then(|v| v.as_array().and_then(|a| a.first().cloned()));
        let Some(first) = first else {
            self.error = Some(format!("No precedents for {a1}"));
            return;
        };
        let start = first
            .get("range")
            .and_then(Value::as_str)
            .and_then(|r| r.split(':').next())
            .map(|r| r.replace('$', ""))
            .and_then(|r| Address::parse(&r));
        let Some(start) = start else {
            self.error = Some(format!("No precedents for {a1}"));
            return;
        };
        let sheet = first
            .get("sheet")
            .and_then(Value::as_str)
            .map_or_else(|| self.active_sheet_name(), str::to_owned);
        self.vim_jump(
            Location {
                sheet,
                cell: (start.row as usize, start.col as usize),
            },
            backend,
        );
    }

    /// Both `sheet.read` snapshots `crate::search::hits` needs — the
    /// displayed text (`formatted: true`, what `/`'s own "Look in:
    /// Values" checks) and the typed input (`formulas: true`, a
    /// formula cell's own source) — read fresh every time a search
    /// command runs rather than cached, so an edit between two
    /// searches is picked up, the same trade-off `crate::find`'s own
    /// `search` already makes for its `edit.find` call.
    fn search_occupancy(&mut self) -> (Occupancy, Occupancy) {
        let values = self
            .execute("sheet.read", json!({ "formatted": true }))
            .map(|v| Occupancy::from_sheet_read(&v))
            .unwrap_or_default();
        let inputs = self
            .execute("sheet.read", json!({ "formulas": true }))
            .map(|v| Occupancy::from_sheet_read(&v))
            .unwrap_or_default();
        (values, inputs)
    }

    /// Record a freshly computed `crate::search::hits` result together
    /// with the sheet it was computed against (always the active one,
    /// since `Self::search_occupancy` reads the active sheet) — see
    /// `search_hits`'s own doc for why `Self::refresh` needs both.
    fn set_search_hits(&mut self, hits: Vec<(usize, usize)>) {
        self.search_hits = hits;
        self.search_hits_sheet = self.active_sheet_name();
    }

    /// `/pattern<CR>`/`?pattern<CR>`: compile `pattern` with vim's own
    /// defaults (case-sensitive unless `\c` says otherwise — there is
    /// no `:set ignorecase`/`:set smartcase` yet), recompute
    /// `self.search_hits`, and jump to the next (`forward`) or previous
    /// match strictly past the cursor, wrapping — `crate::find::step`'s
    /// own semantics, shared with the Ctrl+F panel.
    fn vim_search(&mut self, pattern: String, forward: bool, backend: &mut dyn Backend) {
        let query = match SearchQuery::typed(&pattern, false, false) {
            Ok(query) => query,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let (values, inputs) = self.search_occupancy();
        self.set_search_hits(search::hits(&query, &values, &inputs));
        match find::step(&self.search_hits, self.grid.cursor, forward) {
            Some(hit) => self.vim_jump(
                Location {
                    sheet: self.active_sheet_name(),
                    cell: hit,
                },
                backend,
            ),
            None => self.error = Some(format!("E486: Pattern not found: {pattern}")),
        }
    }

    /// `n`/`N`: repeat `VimState::last_search`, `count` times — `n`
    /// (`reverse: false`) in the direction that search itself ran,
    /// `N` reversed.
    fn vim_search_next(&mut self, reverse: bool, count: usize, backend: &mut dyn Backend) {
        let Some((pattern, last_forward)) = self.vim.last_search.clone() else {
            self.error = Some("E35: No previous regular expression".into());
            return;
        };
        let query = match SearchQuery::typed(&pattern, false, false) {
            Ok(query) => query,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let (values, inputs) = self.search_occupancy();
        self.set_search_hits(search::hits(&query, &values, &inputs));
        let forward = last_forward != reverse;
        let mut cursor = self.grid.cursor;
        let mut landed = None;
        for _ in 0..count.max(1) {
            match find::step(&self.search_hits, cursor, forward) {
                Some(hit) => {
                    cursor = hit;
                    landed = Some(hit);
                }
                None => break,
            }
        }
        match landed {
            Some(hit) => self.vim_jump(
                Location {
                    sheet: self.active_sheet_name(),
                    cell: hit,
                },
                backend,
            ),
            None => self.error = Some(format!("E486: Pattern not found: {pattern}")),
        }
    }

    /// `*`/`#`/`g*`/`g#`: search for the cursor cell's own displayed
    /// text, remembering the built pattern as `VimState::last_search`
    /// so a later `n`/`N` repeats it. An empty cell has no "word" to
    /// search for, vim's own `E348`.
    fn vim_search_word(&mut self, whole_word: bool, forward: bool, backend: &mut dyn Backend) {
        let text = self.cell_text(&self.cursor().a1());
        if text.trim().is_empty() {
            self.error = Some("E348: No string under cursor".into());
            return;
        }
        let (query, pattern) = match SearchQuery::for_cell_text(&text, whole_word, false) {
            Ok(result) => result,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        self.vim.last_search = Some((pattern.clone(), forward));
        let (values, inputs) = self.search_occupancy();
        self.set_search_hits(search::hits(&query, &values, &inputs));
        match find::step(&self.search_hits, self.grid.cursor, forward) {
            Some(hit) => self.vim_jump(
                Location {
                    sheet: self.active_sheet_name(),
                    cell: hit,
                },
                backend,
            ),
            None => self.error = Some(format!("E486: Pattern not found: {pattern}")),
        }
    }

    /// `:copen`/`:lopen`: recompute `VimState::last_search`'s own hits
    /// and open them as a results list (`Self::handle_search_results_event`
    /// is where the keys to navigate it live). Errors the same way a
    /// search with no matches does when there's no previous search at
    /// all, or this one turns up nothing.
    fn open_search_results(&mut self) {
        let Some((pattern, _)) = self.vim.last_search.clone() else {
            self.error = Some("E35: No previous regular expression".into());
            return;
        };
        let query = match SearchQuery::typed(&pattern, false, false) {
            Ok(query) => query,
            Err(e) => {
                self.error = Some(e);
                return;
            }
        };
        let (values, inputs) = self.search_occupancy();
        self.set_search_hits(search::hits(&query, &values, &inputs));
        if self.search_hits.is_empty() {
            self.error = Some(format!("E486: Pattern not found: {pattern}"));
            return;
        }
        let hits = self.search_hits.clone();
        let labels = hits
            .iter()
            .map(|&(row, col)| {
                let addr = Address::new(row as u32, col as u32);
                format!("{}  {}", addr.a1(), self.cell_text(&addr.a1()))
            })
            .collect();
        self.search_results = Some(ResultsList::new(hits, labels));
    }

    /// Every event while `:copen`'s results list is open — modal like
    /// the `:Keymaps` buffer (`Self::handle_keymaps_buffer_event`'s own
    /// doc): every key goes to it, nothing else in `handle` runs.
    /// `j`/`k`/arrows move the selection, Enter jumps the grid there
    /// and closes the list, Escape/`q` closes it without moving.
    /// Keyboard-only — see `crate::search::ResultsList`'s own doc.
    fn handle_search_results_event(
        &mut self,
        event: &UiEvent,
        backend: &mut dyn Backend,
    ) -> Reaction {
        if matches!(event, UiEvent::WindowResized { .. }) {
            self.refresh(backend);
            return Reaction::Continue;
        }
        let UiEvent::KeyPressed { key, modifiers, .. } = event else {
            return Reaction::Continue;
        };
        let page = self.search_results_page_rows(backend);
        let Some(results) = self.search_results.as_mut() else {
            return Reaction::Continue;
        };
        match key {
            Key::Char('j') | Key::Named(NamedKey::Down) if !modifiers.ctrl && !modifiers.cmd => {
                results.move_selection(1, page);
            }
            Key::Char('k') | Key::Named(NamedKey::Up) if !modifiers.ctrl && !modifiers.cmd => {
                results.move_selection(-1, page);
            }
            Key::Named(NamedKey::Enter) => {
                if let Some(&hit) = results.hits.get(results.selected) {
                    self.search_results = None;
                    self.go_to_cell(hit, backend);
                }
            }
            Key::Named(NamedKey::Escape) | Key::Char('q') => {
                self.search_results = None;
            }
            _ => {}
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// Resolve and apply one motion: build the [`MotionCtx`] it needs
    /// (reading the used range through `sheet.read` only when the motion
    /// looks at cell contents), move the cursor, and keep it on screen.
    /// The page motions scroll the view by the same number of rows the
    /// cursor moves, as vim's `Ctrl-d`/`Ctrl-f` do.
    fn vim_motion(&mut self, motion: Motion, count: Option<usize>, backend: &dyn Backend) {
        let layout = Self::grid_layout(&self.grid, backend, self.grid_rect(backend)).layout;
        let visible: Vec<usize> = layout
            .rows
            .iter()
            .skip(layout.frozen_rows)
            .filter(|r| r.start + r.size <= layout.viewport_height + 0.01)
            .map(|r| r.index)
            .collect();
        let (row, col) = self.vim_cursor();
        let data = if motion.needs_data() {
            self.execute("sheet.read", json!({ "formatted": true }))
                .map(|v| Occupancy::from_sheet_read(&v))
                .unwrap_or_default()
        } else {
            Occupancy::default()
        };
        let ctx = MotionCtx {
            row_count: self.grid.row_count,
            col_count: self.grid.col_count,
            view_top: visible.first().copied().unwrap_or(row),
            view_bottom: visible.last().copied().unwrap_or(row),
            data,
        };
        let target = vim::resolve(motion, count, (row, col), &ctx);
        if motion.is_jump() && target != (row, col) {
            let here = self.vim_location();
            self.vim.jumps.record(here);
        }
        if matches!(
            motion,
            Motion::HalfPageDown | Motion::HalfPageUp | Motion::PageDown | Motion::PageUp
        ) {
            let max_scroll = self
                .grid
                .row_count
                .saturating_sub(self.grid.frozen_rows + 1);
            self.grid.row_scroll = if target.0 >= row {
                self.grid.row_scroll + (target.0 - row)
            } else {
                self.grid.row_scroll.saturating_sub(row - target.0)
            }
            .min(max_scroll);
        }
        // A visual selection stays open across a motion: the anchor
        // holds, the cursor moves to `target`, and the pair is re-shaped
        // for `V`/`Ctrl-v`'s whole-row/whole-column selections — see
        // `vim::shape_visual_selection`'s own doc. Otherwise this is an
        // ordinary cursor move, which collapses any selection.
        match self.vim.visual {
            Some(kind) => {
                let anchor = self
                    .vim
                    .logical
                    .map(|(anchor, _)| anchor)
                    .unwrap_or_else(|| self.grid.selection_anchor.unwrap_or((row, col)));
                let (new_anchor, new_cursor) = vim::shape_visual_selection(
                    kind,
                    anchor,
                    target,
                    self.grid.row_count,
                    self.grid.col_count,
                );
                self.grid.selection_anchor = Some(new_anchor);
                self.grid.cursor = new_cursor;
                self.vim.logical = (kind != Visual::Char).then_some((anchor, target));
                self.reveal(target, backend);
            }
            None => self.go_to_cell(target, backend),
        }
    }

    /// `x`: clear `count` cells rightward from the cursor, in place —
    /// never a structural delete (see `crate::vim`'s module doc).
    fn vim_clear_cells(&mut self, count: usize) {
        let (row, col) = self.grid.cursor;
        let last_col = (col + count - 1).min(self.grid.col_count.saturating_sub(1));
        let range = if last_col == col {
            Address::new(row as u32, col as u32).a1()
        } else {
            format!(
                "{}:{}",
                Address::new(row as u32, col as u32).a1(),
                Address::new(row as u32, last_col as u32).a1()
            )
        };
        if let Err(e) = self.execute("edit.clearContents", json!({ "range": range })) {
            self.error = Some(e.to_string());
            return;
        }
        self.vim.last_change = Some(LastChange::ClearCells { count });
    }

    /// Snapshot `bounds` (inclusive, 0-based `(top, left, bottom,
    /// right)`) into register `reg` as a [`RegisterSnapshot`], and
    /// return the row/column range string (`"5:5"`/`"B:C"`) the caller
    /// needs for its own structural command.
    ///
    /// The unnamed register also arms the engine's own clipboard
    /// (`edit.copy`, called with this *same* whole-line range string —
    /// not a cell-range built from `self.grid`'s own cursor/selection,
    /// which `Self::sync_selection` bounds to `self.grid.col_count`'s
    /// UI window, not the sheet's real width — so the engine's own
    /// `RangeRef::is_full_rows`/`is_full_cols` sees a genuine whole
    /// line and `home.insertCopiedCells` inserts a whole row/column
    /// rather than shifting a `col_count`-wide block of cells). That's
    /// what lets `Self::vim_paste` get the engine's own relative-
    /// reference adjustment on paste the way Excel-mode Ctrl+C/Ctrl+V
    /// does; a named register's own paste can't (see `crate::vim`'s
    /// module doc).
    fn vim_capture_lines(
        &mut self,
        reg: char,
        axis: Axis,
        bounds: (usize, usize, usize, usize),
        backend: &mut dyn Backend,
    ) -> anyhow::Result<String> {
        let (top, left, bottom, right) = bounds;
        let range = vim_range(axis, bounds);
        let value = self.execute("sheet.read", json!({ "range": range, "formulas": true }))?;
        let rows = value
            .get("values")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|row| row.as_array().cloned().unwrap_or_default())
            .collect();
        // `sheet.read` cuts a whole-row/whole-column `range` down to the
        // sheet's used range (gridcraft's `cmd/inspect.rs`), so the
        // `"range"` it hands back — not the `range` string above, which
        // is what we *asked* for — is where `rows` actually starts. Use
        // that to offset the capture from `bounds`'s own top-left,
        // instead of assuming `rows` starts at row 1 / column A.
        let got_start = value
            .get("range")
            .and_then(Value::as_str)
            .and_then(|a1| Address::parse(a1.split(':').next().unwrap_or(a1)));
        let offset = match got_start {
            Some(a) => (
                (a.row as usize).saturating_sub(top),
                (a.col as usize).saturating_sub(left),
            ),
            None => (0, 0),
        };
        let line_count = match axis {
            Axis::Rows | Axis::Cells => bottom - top + 1,
            Axis::Cols => right - left + 1,
        };
        self.vim.set_register(
            reg,
            RegisterSnapshot {
                axis,
                rows,
                line_count,
                offset,
            },
        );
        if reg == vim::DEFAULT_REGISTER {
            let result = self.execute("edit.copy", json!({ "range": range }))?;
            if let Some(text) = result.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                backend.services().clipboard().write_text(text);
            }
        }
        Ok(range)
    }

    /// `dd`/`dc`: delete `count` lines along `axis` (see `crate::vim`'s
    /// module doc for why this means a structural shift, not a clear),
    /// first capturing them into `register` (or the unnamed one) the
    /// same way `Self::vim_yank_rows` does.
    fn vim_delete_lines(
        &mut self,
        axis: Axis,
        count: usize,
        register: Option<char>,
        backend: &mut dyn Backend,
    ) {
        let reg = register.unwrap_or(vim::DEFAULT_REGISTER);
        let (orig_row, orig_col) = self.grid.cursor;
        let bounds = match axis {
            Axis::Rows => {
                let last = (orig_row + count - 1).min(self.grid.row_count.saturating_sub(1));
                (orig_row, 0, last, self.grid.col_count.saturating_sub(1))
            }
            Axis::Cols => {
                let last = (orig_col + count - 1).min(self.grid.col_count.saturating_sub(1));
                (0, orig_col, self.grid.row_count.saturating_sub(1), last)
            }
            Axis::Cells => {
                let last = (orig_col + count - 1).min(self.grid.col_count.saturating_sub(1));
                (orig_row, orig_col, orig_row, last)
            }
        };
        let range = match self.vim_capture_lines(reg, axis, bounds, backend) {
            Ok(range) => range,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        let result = match axis {
            Axis::Rows => self.execute("home.deleteRows", json!({ "rows": range })),
            Axis::Cols => self.execute("home.deleteColumns", json!({ "cols": range })),
            Axis::Cells => self.execute("edit.clearContents", json!({ "range": range })),
        };
        if let Err(e) = result {
            self.error = Some(e.to_string());
            return;
        }
        let cursor_after = (
            orig_row.min(self.grid.row_count.saturating_sub(1)),
            orig_col.min(self.grid.col_count.saturating_sub(1)),
        );
        self.go_to_cell(cursor_after, backend);
        self.vim.last_change = Some(LastChange::DeleteLines {
            axis,
            count,
            register: reg,
        });
    }

    /// `yy`: yank `count` rows into `register` (or the unnamed one),
    /// leaving the sheet untouched. There is no column-wise `yc` — see
    /// `crate::vim`'s module doc for why.
    fn vim_yank_rows(&mut self, count: usize, register: Option<char>, backend: &mut dyn Backend) {
        let reg = register.unwrap_or(vim::DEFAULT_REGISTER);
        let (orig_row, orig_col) = self.grid.cursor;
        let last = (orig_row + count - 1).min(self.grid.row_count.saturating_sub(1));
        let bounds = (orig_row, 0, last, self.grid.col_count.saturating_sub(1));
        if let Err(e) = self.vim_capture_lines(reg, Axis::Rows, bounds, backend) {
            self.error = Some(e.to_string());
            return;
        }
        // A yank never moves the cursor.
        self.go_to_cell((orig_row, orig_col), backend);
    }

    /// `p`/`P`: put register `register` (or the unnamed one)'s last
    /// yank/delete after (`after`) or before the cursor. A row register
    /// inserts blank rows and fills them; a column one does the same
    /// across columns; a block of cells from `v` overwrites the cells
    /// starting right of the cursor (`p`) or at it (`P`), inserting
    /// nothing. When the unnamed register's capture is still the
    /// thing the engine's own internal clipboard holds (a plain `yy`,
    /// with no structural edit in between), the fill goes through
    /// `home.insertCopiedCells` so a formula's relative references
    /// shift the way Excel-mode Ctrl+V's does; otherwise — a named
    /// register, or an unnamed one whose `dd`/`dc` already ran a
    /// structural delete and so cancelled that clipboard (see
    /// `cancel_copy_mode` in the engine's own `sheet.rs`) — the fill
    /// writes the captured formulas back verbatim through
    /// `range.setValues` instead, which also happens to match Excel's
    /// own cut-paste semantics (see `crate::vim`'s module doc for why).
    fn vim_paste(&mut self, register: Option<char>, after: bool, backend: &mut dyn Backend) {
        let reg = register.unwrap_or(vim::DEFAULT_REGISTER);
        let Some(snapshot) = self.vim.register(reg).cloned() else {
            self.error = Some(format!("Register \"{reg} is empty"));
            return;
        };
        let count = snapshot.line_count.max(1);
        let (orig_row, orig_col) = self.grid.cursor;
        let (row0, col0) = match snapshot.axis {
            Axis::Rows => (if after { orig_row + 1 } else { orig_row }, 0),
            Axis::Cols => (0, if after { orig_col + 1 } else { orig_col }),
            Axis::Cells => (orig_row, if after { orig_col + 1 } else { orig_col }),
        };
        let at = Address::new(row0 as u32, col0 as u32).a1();
        // The unnamed register's own insert-and-fill is one atomic
        // engine command, not "insert blank lines, then paste over
        // them" (`home.insertRows`/`Cols` would otherwise cancel the
        // engine's own clipboard the moment it runs), so try it first;
        // if the clipboard it needs is already gone, fall back to the
        // snapshot below instead of surfacing that as an error.
        let result = if reg == vim::DEFAULT_REGISTER {
            let pasted = match snapshot.axis {
                Axis::Rows => self.execute(
                    "home.insertCopiedCells",
                    json!({ "at": at, "shift": "down" }),
                ),
                Axis::Cols => self.execute(
                    "home.insertCopiedCells",
                    json!({ "at": at, "shift": "right" }),
                ),
                Axis::Cells => self.execute("edit.paste", json!({ "at": at })),
            };
            match pasted {
                Err(e) if e.to_string().contains("the clipboard is empty") => {
                    self.vim_paste_from_snapshot(&snapshot, row0, col0, count)
                }
                other => other,
            }
        } else {
            self.vim_paste_from_snapshot(&snapshot, row0, col0, count)
        };
        if let Err(e) = result {
            self.error = Some(e.to_string());
            return;
        }
        self.go_to_cell((row0, col0), backend);
        self.vim.last_change = Some(if after {
            LastChange::PasteAfter { register: reg }
        } else {
            LastChange::PasteBefore { register: reg }
        });
    }

    /// The verbatim half of `Self::vim_paste`: insert `count` blank
    /// lines along `snapshot`'s axis at `(row0, col0)` and fill them
    /// with its captured formulas/values as-is, through the engine's
    /// own `range.setValues` — no relative-reference adjustment, since
    /// there is no live clipboard behind this register to adjust from.
    ///
    /// `snapshot.rows` can start partway into the `count` inserted
    /// lines, and short of filling all of them, whenever the original
    /// capture's `sheet.read` clipped to the sheet's used range
    /// (`snapshot.offset`'s own doc) — so the write lands at
    /// `(row0, col0) + snapshot.offset`, sized to `rows`' own
    /// dimensions, not at `(row0, col0)` itself sized to `count`.
    fn vim_paste_from_snapshot(
        &mut self,
        snapshot: &RegisterSnapshot,
        row0: usize,
        col0: usize,
        count: usize,
    ) -> anyhow::Result<Value> {
        let insert = match snapshot.axis {
            // A block of cells pastes over what's there; nothing to insert.
            Axis::Cells => Ok(json!({})),
            Axis::Rows => self.execute(
                "home.insertRows",
                json!({ "rows": format!("{}:{}", row0 + 1, row0 + count) }),
            ),
            Axis::Cols => self.execute(
                "home.insertColumns",
                json!({
                    "cols": format!(
                        "{}:{}",
                        column_label(col0 as u32),
                        column_label((col0 + count - 1) as u32)
                    )
                }),
            ),
        };
        insert.and_then(|_| {
            if snapshot.rows.is_empty() || snapshot.rows.iter().all(Vec::is_empty) {
                // Nothing real was captured (every deleted/yanked line
                // was outside the used range) — the blank lines just
                // inserted are already the right restore.
                return Ok(json!({}));
            }
            let height = snapshot.rows.len();
            let width = snapshot.rows.first().map_or(0, Vec::len);
            let (row_off, col_off) = snapshot.offset;
            let dest_row0 = row0 + row_off;
            let dest_col0 = col0 + col_off;
            let dest = format!(
                "{}:{}",
                Address::new(dest_row0 as u32, dest_col0 as u32).a1(),
                Address::new(
                    (dest_row0 + height - 1) as u32,
                    (dest_col0 + width - 1) as u32
                )
                .a1()
            );
            self.execute(
                "range.setValues",
                json!({ "range": dest, "values": snapshot.rows.clone(), "parse": false }),
            )
        })
    }

    /// `c`: clear the cursor cell and open it for editing. The typed
    /// replacement's own capture for `.` happens later, in
    /// `Self::apply_grid_event`'s `CellEditCommitted` arm, once the text
    /// actually exists — `self.vim_pending_change` is the flag that
    /// tells that arm a vim change opened the edit it's committing.
    fn vim_change_cell(&mut self) {
        let a1 = self.cursor().a1();
        if let Err(e) = self.execute("edit.clearContents", json!({ "range": a1 })) {
            self.error = Some(e.to_string());
            return;
        }
        self.start_editing(String::new());
        self.grid.edit_mode = CellEditMode::Enter;
        self.vim_pending_change = true;
    }

    /// `i`/`I`/`a`/`A`: open the cursor cell for editing with its
    /// content kept, the caret at the start (`at_end` false) or the end.
    /// Unlike `c` this clears nothing, and it doesn't feed `.`: replaying
    /// "the text typed" isn't the same as replaying an insert at a caret
    /// position, so `.` keeps repeating whichever change came before.
    fn vim_edit_cell(&mut self, at_end: bool) {
        let a1 = self.cursor().a1();
        let text = self.cell_input(&a1);
        self.start_editing(text);
        if !at_end && let Some(edit) = self.grid.editing.as_mut() {
            edit.cursor = 0;
        }
        // Like F2: arrows move the caret inside the text rather than
        // committing the edit.
        self.grid.edit_mode = CellEditMode::Edit;
    }

    /// `o`/`O`: insert one blank row below/above the cursor row, moving
    /// the cursor there. Unlike text vim's `o`/`O`, this never opens an
    /// edit — "insert row" is literally all the issue this shipped
    /// against asked for.
    fn vim_insert_row(&mut self, below: bool, backend: &mut dyn Backend) {
        let row0 = self.grid.cursor.0;
        let at = if below { row0 + 1 } else { row0 };
        let range = format!("{}:{}", at + 1, at + 1);
        if let Err(e) = self.execute("home.insertRows", json!({ "rows": range })) {
            self.error = Some(e.to_string());
            return;
        }
        self.go_to_cell((at, self.grid.cursor.1), backend);
        self.vim.last_change = Some(if below {
            LastChange::InsertRowBelow
        } else {
            LastChange::InsertRowAbove
        });
    }

    /// `u`/`Ctrl-r`: whatever undo/redo the engine's own command surface
    /// provides — the same `edit.undo`/`edit.redo` Excel-mode's Ctrl+Z/
    /// Ctrl+Y already run (`Action::Undo`/`Action::Redo`).
    fn vim_undo_redo(&mut self, undo: bool) {
        let command = if undo { "edit.undo" } else { "edit.redo" };
        if let Err(e) = self.execute(command, json!({})) {
            self.error = Some(e.to_string());
        }
    }

    /// `Ctrl-a`/`Ctrl-x`: add (or, when `negative`, subtract) `count` to
    /// the cursor cell's own numeric value. A cell that isn't a plain
    /// number is reported, not guessed at.
    fn vim_bump(&mut self, negative: bool, count: usize) {
        let a1 = self.cursor().a1();
        let current = match self.execute("cell.get", json!({ "cell": a1 })) {
            Ok(v) => v,
            Err(e) => {
                self.error = Some(e.to_string());
                return;
            }
        };
        let Some(value) = current.get("value").and_then(Value::as_f64) else {
            self.error = Some(format!("{a1} isn't a number"));
            return;
        };
        let delta = count as f64;
        let next = if negative {
            value - delta
        } else {
            value + delta
        };
        if let Err(e) = self.set_cell(&a1, &vim_format_number(next)) {
            self.error = Some(e.to_string());
            return;
        }
        self.vim.last_change = Some(LastChange::Bump { negative, count });
    }

    /// `.`: replay `self.vim.last_change`, substituting `count_override`
    /// for its own recorded count when one was typed before the `.`.
    fn vim_repeat_change(&mut self, count_override: Option<usize>, backend: &mut dyn Backend) {
        let Some(change) = self.vim.last_change.clone() else {
            return;
        };
        match change {
            LastChange::ClearCells { count } => {
                self.vim_clear_cells(count_override.unwrap_or(count));
            }
            LastChange::DeleteLines {
                axis,
                count,
                register,
            } => {
                self.vim_delete_lines(
                    axis,
                    count_override.unwrap_or(count),
                    Some(register),
                    backend,
                );
            }
            LastChange::PasteAfter { register } => self.vim_paste(Some(register), true, backend),
            LastChange::PasteBefore { register } => self.vim_paste(Some(register), false, backend),
            LastChange::ChangeCell { text } => {
                let a1 = self.cursor().a1();
                if let Err(e) = self.set_cell(&a1, &text) {
                    self.error = Some(e.to_string());
                }
            }
            LastChange::InsertRowBelow => self.vim_insert_row(true, backend),
            LastChange::InsertRowAbove => self.vim_insert_row(false, backend),
            LastChange::Bump { negative, count } => {
                self.vim_bump(negative, count_override.unwrap_or(count));
            }
        }
    }

    /// `@`: replay register `reg`'s recorded keystrokes `count` times,
    /// through `Self::handle` itself — not `VimState::feed` alone — so a
    /// recorded cell edit (`c<text><Enter>`) replays through the normal
    /// edit keypath instead of being silently dropped (`VimState::
    /// record_key` is what captured those keystrokes in the first
    /// place; see `crate::vim`'s module doc). `vim_macro_depth` caps how
    /// deep a macro that plays itself can nest; `vim_macro_keys_left`
    /// caps the total keys it can dispatch across that whole nested
    /// replay — depth alone doesn't stop a macro like `qa@a@aq`, which
    /// nests only 100 deep but does `2^100` keys of work getting there.
    fn vim_play_macro(&mut self, reg: char, count: usize, backend: &mut dyn Backend) {
        const MAX_MACRO_DEPTH: usize = 100;
        const MAX_TOTAL_KEYS: usize = 100_000;
        if self.vim_macro_depth >= MAX_MACRO_DEPTH {
            self.error = Some("Macro recursion limit reached".to_string());
            return;
        }
        let Some(keys) = self.vim.macro_keys(reg) else {
            self.error = Some(format!("Register \"{reg} has no recorded macro"));
            return;
        };
        if self.vim_macro_depth == 0 {
            self.vim_macro_keys_left = MAX_TOTAL_KEYS;
        }
        self.vim_macro_depth += 1;
        'replay: for _ in 0..count {
            for (key, modifiers) in &keys {
                if self.vim_macro_keys_left == 0 {
                    self.error = Some("Macro replay did too much work; aborted".to_string());
                    break 'replay;
                }
                self.vim_macro_keys_left -= 1;
                self.handle(
                    UiEvent::KeyPressed {
                        key: key.clone(),
                        modifiers: *modifiers,
                        repeat: false,
                    },
                    backend,
                );
            }
        }
        self.vim_macro_depth -= 1;
    }

    /// Excel-style keymap: classifies one `UiEvent` into an [`Action`], or
    /// `None` for anything a different part of `handle` owns. Pure — no
    /// mutation, no `Session::execute` — so a second keymap (a different
    /// set of chords resolving to the same `Action`s) is just another
    /// method with this same `&self` signature, dropped in at `handle`'s
    /// one call site with no change to [`Self::apply_action`].
    ///
    /// Each arm's own guard is this app's single source of truth for
    /// whether that chord applies — `handle`'s one call site into this
    /// method never re-checks or reorders what's decided here.
    fn keymap(&self, event: &UiEvent, backend: &dyn Backend) -> Option<Action> {
        let UiEvent::KeyPressed { key, modifiers, .. } = event else {
            return None;
        };
        // Ctrl+F / Ctrl+H (Cmd on macOS) open find / find-and-replace over
        // the sheet — or, already open, take the keyboard back. Outside an
        // active edit, like every other shortcut below.
        if self.grid.editing.is_none()
            && (modifiers.ctrl || modifiers.cmd)
            && !modifiers.shift
            && matches!(key, Key::Char('f' | 'F' | 'h' | 'H'))
        {
            return Some(Action::OpenFind {
                replace: matches!(key, Key::Char('h' | 'H')),
            });
        }
        // Ctrl+Shift+P (Cmd+Shift+P on macOS), or a bare `:` on a
        // TUI-shaped backend, opens the palette — outside an active edit,
        // so neither shortcut fights with typing a literal `:` or capital
        // `P` into a cell.
        if self.grid.editing.is_none() && !self.formula_focused {
            let ctrl_shift_p = (modifiers.ctrl || modifiers.cmd)
                && modifiers.shift
                && matches!(key, Key::Char('p') | Key::Char('P'));
            let colon_on_tui = Self::is_tui_shaped(backend) && matches!(key, Key::Char(':'));
            if ctrl_shift_p || colon_on_tui {
                return Some(Action::OpenPalette);
            }
        }
        // Ctrl+F1 (Cmd+F1 on macOS) toggles the ribbon — Excel's own
        // shortcut for it.
        if self.grid.editing.is_none()
            && (modifiers.ctrl || modifiers.cmd)
            && matches!(key, Key::Named(NamedKey::F(1)))
        {
            return Some(Action::ToggleRibbon);
        }
        // Ctrl+F3 (Cmd+F3 on macOS) toggles the Name Manager sidebar.
        if self.grid.editing.is_none()
            && (modifiers.ctrl || modifiers.cmd)
            && matches!(key, Key::Named(NamedKey::F(3)))
        {
            return Some(Action::ToggleSidebar);
        }
        // Escape outside an edit collapses a range selection to the cursor
        // and otherwise does nothing — it never quits. (While editing,
        // `CellGrid::handle` cancels the edit with it instead.)
        if self.grid.editing.is_none() && matches!(key, Key::Named(NamedKey::Escape)) {
            return Some(Action::CollapseSelection);
        }
        // Delete clears the whole selection's contents; guarded to outside
        // an active edit and the formula bar, and to no modifiers, so
        // Ctrl+Delete/Shift+Delete etc. stay free for the grid or a future
        // shortcut.
        if self.grid.editing.is_none()
            && !self.formula_focused
            && matches!(key, Key::Named(NamedKey::Delete))
            && *modifiers == Modifiers::default()
        {
            return Some(Action::ClearSelection);
        }
        // Backspace clears the active cell alone — not the whole
        // selection — and opens an empty edit on it, matching Excel. Same
        // "outside an active edit, no modifiers" guard as Delete above.
        if self.grid.editing.is_none()
            && !self.formula_focused
            && matches!(key, Key::Named(NamedKey::Backspace))
            && *modifiers == Modifiers::default()
        {
            return Some(Action::ClearActiveCellAndEdit);
        }
        // Ctrl+S (Cmd+S on macOS) saves; Ctrl+Shift+S runs Save As — both
        // only outside an active edit.
        if self.grid.editing.is_none()
            && (modifiers.ctrl || modifiers.cmd)
            && matches!(key, Key::Char('s') | Key::Char('S'))
        {
            return Some(Action::Save {
                save_as: modifiers.shift,
            });
        }
        // Ctrl+O (Cmd+O on macOS) opens — same "outside an active edit"
        // guard as Ctrl+S above.
        if self.grid.editing.is_none()
            && (modifiers.ctrl || modifiers.cmd)
            && matches!(key, Key::Char('o') | Key::Char('O'))
        {
            return Some(Action::Open);
        }
        // Ctrl+Z/Ctrl+Y (Cmd+Z/Cmd+Y on macOS) undo/redo through the
        // engine's own history — same "outside an active edit" guard as
        // Ctrl+S, so the shortcut never fights with typing a literal "z"
        // or "y" into a cell.
        if self.grid.editing.is_none() && (modifiers.ctrl || modifiers.cmd) {
            if matches!(key, Key::Char('z') | Key::Char('Z')) {
                return Some(Action::Undo);
            }
            if matches!(key, Key::Char('y') | Key::Char('Y')) {
                return Some(Action::Redo);
            }
        }
        // Ctrl+PageUp/PageDown (Cmd on macOS) switch sheets through
        // `sheet.previous`/`sheet.next` — checked before `self.grid.handle`
        // further down, whose own `PageUp`/`PageDown` arms page the grid
        // regardless of modifiers; same "outside an active edit" guard as
        // every other shortcut above.
        if self.grid.editing.is_none() && (modifiers.ctrl || modifiers.cmd) {
            if matches!(key, Key::Named(NamedKey::PageUp)) {
                return Some(Action::PreviousSheet);
            }
            if matches!(key, Key::Named(NamedKey::PageDown)) {
                return Some(Action::NextSheet);
            }
        }
        // Ctrl+C/X (Cmd on macOS) copy/cut the selection; Ctrl+D/Ctrl+R
        // fill the selection down/right. Same "outside an active edit"
        // guard as every other shortcut above, so none of these fight with
        // typing a literal c/x/d/r into a cell. Ctrl+V has no arm here:
        // quadraui's runtime intercepts the native paste keypress before it
        // ever reaches `handle` as a `KeyPressed` — it arrives as its own
        // `UiEvent::ClipboardPaste` arm instead.
        if self.grid.editing.is_none() && (modifiers.ctrl || modifiers.cmd) {
            if matches!(key, Key::Char('c') | Key::Char('C')) {
                return Some(Action::Copy);
            }
            if matches!(key, Key::Char('x') | Key::Char('X')) {
                return Some(Action::Cut);
            }
            if matches!(key, Key::Char('d') | Key::Char('D')) {
                return Some(Action::FillDown);
            }
            if matches!(key, Key::Char('r') | Key::Char('R')) {
                return Some(Action::FillRight);
            }
        }
        // F2 pressed while an edit is already active toggles its keyboard
        // mode instead of starting a new one — `CellGrid::handle` never
        // claims F2 mid-edit (it answers `Handled::Ignored` so it bubbles
        // here, see `CellEditMode`'s own module doc), precisely so the
        // host gets to make this call.
        if self.grid.editing.is_some() && matches!(key, Key::Named(NamedKey::F(2))) {
            return Some(Action::ToggleEditMode);
        }
        // Point mode: while editing in `CellEditMode::Enter` with the caret
        // in a point position (`point_mode::is_point_position`'s own doc
        // spells out the rule), an arrow, Shift+arrow, PageUp or PageDown
        // builds or extends an A1 reference into the edit text instead of
        // being handed to `CellGrid::handle`.
        // Under `Keymap::Vim`, a key that would finish a pending vim
        // chord or count is the keymap's, never point mode's: stealing it
        // would strand the chord (`CellGrid::edit_keymap_has_pending_input`).
        // Likewise whenever the session is in any mode but Insert (Normal
        // after `Esc`, or a Visual sub-mode): a vim user expects an arrow
        // there to move the caret or extend the selection like any other
        // motion, not insert a cell reference. `edit_keymap_mode_label`
        // reports `""` for a non-vim keymap or no session yet, which point
        // mode still takes, so this only ever narrows the vim case.
        if let Some(edit) = &self.grid.editing
            && self.grid.edit_mode == CellEditMode::Enter
            && !self.grid.edit_keymap_has_pending_input(&self.grid_state)
            && matches!(
                self.grid.edit_keymap_mode_label(&self.grid_state),
                m if m.is_empty() || m.eq_ignore_ascii_case("insert")
            )
        {
            let page_rows = self
                .grid
                .cells
                .len()
                .saturating_sub(self.grid.frozen_rows)
                .max(1) as isize;
            let delta = match key {
                Key::Named(NamedKey::Up) => Some((-1, 0)),
                Key::Named(NamedKey::Down) => Some((1, 0)),
                Key::Named(NamedKey::Left) => Some((0, -1)),
                Key::Named(NamedKey::Right) => Some((0, 1)),
                Key::Named(NamedKey::PageUp) => Some((-page_rows, 0)),
                Key::Named(NamedKey::PageDown) => Some((page_rows, 0)),
                _ => None,
            };
            if let Some(delta) = delta {
                let inserted_end = self.point_mode.map(|p| p.inserted_end());
                if point_mode::is_point_position(&edit.text, edit.cursor, true, inserted_end) {
                    return Some(Action::PointAdvance {
                        delta,
                        extend: modifiers.shift,
                    });
                }
            }
        }
        None
    }

    /// Open the command palette, optionally with `query` already typed
    /// (the vim `:` omnibar's hand-off).
    fn open_palette(&mut self, query: Option<&str>, backend: &mut dyn Backend) -> Reaction {
        // Classification (`spec.info(session)`'s own preconditions)
        // reads the engine's selection, so it must already match
        // the UI's before `CommandPalette::open` snapshots it — see
        // `sync_selection`'s own doc.
        if let Err(e) = self.sync_selection() {
            self.error = Some(e.to_string());
        }
        // `AppMenu::handle_ui_event` routes no closed-menu key but
        // an Alt mnemonic, and no open-menu key matches this chord
        // either, so it falls through here `Ignored` even while a
        // dropdown is open (no mnemonic/arrow/Enter/mouse shape
        // matches it). Without this, the menu's own `open_item`
        // would stay `Some` underneath — and, once the palette
        // later closes, interactive again — while the palette is
        // modally open on top of it.
        self.app_menu.dismiss(backend);
        self.palette = Some(match query {
            Some(query) => CommandPalette::open_with_query(&self.session, query),
            None => CommandPalette::open(&self.session),
        });
        Reaction::Redraw
    }

    /// The one place an [`Action`] a keymap produced turns into engine
    /// commands and app-state updates — see `crate::action`'s own module
    /// doc for why the two are split.
    fn apply_action(&mut self, action: Action, backend: &mut dyn Backend) -> Reaction {
        match action {
            Action::OpenFind { replace } => {
                self.open_find(replace, backend);
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::OpenPalette => self.open_palette(None, backend),
            Action::ToggleRibbon => self.run_command_id(menu::RIBBON_VISIBLE, backend),
            Action::ToggleSidebar => {
                self.sidebar.toggle();
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::CollapseSelection => {
                self.grid.selection_anchor = None;
                self.forget_vim_visual();
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::ClearSelection => {
                let result = self
                    .sync_selection()
                    .and_then(|()| self.execute("edit.clearContents", json!({})));
                if let Err(e) = result {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::ClearActiveCellAndEdit => {
                // Scoped to this one cell with an explicit `range` rather
                // than going through `sync_selection`, so a Shift-extended
                // selection's other cells are untouched; it's still its
                // own undo step, same as any other `edit.clearContents`
                // call. `start_editing` leaves `selection_anchor` as-is,
                // so a Shift-extended range stays selected around the one
                // cell now being edited — Excel does the same, and
                // committing with Enter afterwards advances within that
                // range like any other edit.
                let a1 = self.cursor().a1();
                if let Err(e) = self.execute("edit.clearContents", json!({ "range": a1 })) {
                    self.error = Some(e.to_string());
                }
                self.start_editing(String::new());
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::Save { save_as } => {
                let result = if save_as {
                    self.save_as_with_dialog(backend)
                } else {
                    self.save(backend)
                };
                if let Err(e) = result {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::Open => {
                if let Err(e) = self.open_with_dialog(backend) {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::Undo | Action::Redo => {
                let command = if matches!(action, Action::Undo) {
                    "edit.undo"
                } else {
                    "edit.redo"
                };
                if let Err(e) = self.execute(command, json!({})) {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::PreviousSheet | Action::NextSheet => {
                let result = if matches!(action, Action::PreviousSheet) {
                    self.previous_sheet()
                } else {
                    self.next_sheet()
                };
                if let Err(e) = result {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::Copy | Action::Cut | Action::FillDown | Action::FillRight => {
                type ClipboardFn = fn(&mut CalcApp, &mut dyn Backend) -> anyhow::Result<()>;
                let f: ClipboardFn = match action {
                    Action::Copy => clipboard::copy,
                    Action::Cut => clipboard::cut,
                    Action::FillDown => clipboard::fill_down,
                    _ => clipboard::fill_right,
                };
                if let Err(e) = f(self, backend) {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::ToggleEditMode => {
                self.grid.edit_mode = match self.grid.edit_mode {
                    CellEditMode::Edit => CellEditMode::Enter,
                    // `CellEditMode` is `#[non_exhaustive]`, so a mode this
                    // app doesn't know about yet (and `CellEditMode::Enter`
                    // itself) both toggle to `Edit`.
                    _ => CellEditMode::Edit,
                };
                // Edit mode never points (`point_mode`'s own module doc),
                // so a session live when F2 switches into it has nothing
                // left to continue; switching back out of Edit couldn't
                // have one running either. Either way, end it rather than
                // let a stale session outlive the mode that started it.
                self.point_mode = None;
                self.refresh(backend);
                Reaction::Redraw
            }
            Action::PointAdvance { delta, extend } => {
                // `Self::keymap` only returns this `Action` with
                // `self.grid.editing` already `Some`, one call stack frame
                // away from here.
                let edit = self
                    .grid
                    .editing
                    .clone()
                    .expect("keymap checked editing.is_some()");
                let anchor = self.grid.cursor;
                let bounds = (self.grid.row_count, self.grid.col_count);
                let (session, splice_at, text) = PointSession::advance(
                    self.point_mode,
                    anchor,
                    delta,
                    extend,
                    bounds,
                    edit.cursor,
                );
                if self.grid.edit_keymap.is_some() {
                    // Under `Keymap::Vim` the reference goes in through
                    // `CellGrid::replace_range_bypassing_keymap`, never as
                    // keys and never by rewriting `editing` directly
                    // (which would make the grid rebuild its vim session
                    // in Normal mode, losing Insert mode, undo and the
                    // `.` register). `splice_at` names the exact byte
                    // range `PointSession::advance` wants replaced — the
                    // first arrow's own `(cursor, cursor)` for a plain
                    // insert, a later arrow's wider range to extend or
                    // move the reference it already inserted — so this
                    // single call covers every step, not just the first.
                    if let Handled::Event(event) = self.grid.replace_range_bypassing_keymap(
                        &edit,
                        splice_at.0..splice_at.1,
                        &text,
                        &mut self.grid_state,
                    ) {
                        self.apply_grid_event(event);
                    }
                    self.point_mode = Some(session);
                    self.refresh(backend);
                    return Reaction::Redraw;
                }
                let mut new_text = edit.text.clone();
                new_text.replace_range(splice_at.0..splice_at.1, &text);
                let cursor = session.inserted_end();
                self.grid.editing = Some(CellEditState {
                    text: new_text,
                    cursor,
                    selection_anchor: None,
                    placeholder: edit.placeholder,
                });
                self.point_mode = Some(session);
                self.refresh(backend);
                Reaction::Redraw
            }
        }
    }

    /// Open the find panel — with the replace row when `replace` — or,
    /// already open, give it the keyboard back. Any open context menu or
    /// menu dropdown closes first.
    fn open_find(&mut self, replace: bool, backend: &mut dyn Backend) {
        self.app_menu.dismiss(backend);
        match &mut self.find {
            Some(bar) => bar.refocus(replace),
            None => self.find = Some(FindBar::open(replace, String::new())),
        }
        self.search(false, backend);
    }

    /// Re-run the search for the panel's current query and options,
    /// jumping to the nearest match when `jump` (a query edit), and
    /// update the panel's match count.
    fn search(&mut self, jump: bool, backend: &mut dyn Backend) {
        let Some(params) = self.find.as_ref().map(FindBar::find_all_params) else {
            return;
        };
        let sheet = sheets::active_sheet_name(&self.session).unwrap_or_default();
        self.find_hits = match params {
            // `edit.find` errors on no match ("We couldn't find…"); that's
            // an empty list here, not an error to show.
            Some(params) => self
                .execute("edit.find", params)
                .map(|r| find::matches(&r, &sheet))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        if jump && let Some(hit) = find::nearest(&self.find_hits, self.grid.cursor) {
            self.go_to_cell(hit, backend);
        }
        self.update_match_info();
    }

    fn update_match_info(&mut self) {
        let cursor = self.grid.cursor;
        if let Some(bar) = &mut self.find {
            bar.panel.match_info = bar.note.clone().unwrap_or_else(|| {
                find::match_info(&self.find_hits, cursor, bar.panel.query.is_empty())
            });
            bar.panel.rebuild_hit_regions();
        }
    }

    /// Step to the next (`forward`) or previous match.
    fn find_step(&mut self, forward: bool, backend: &mut dyn Backend) {
        if let Some(hit) = find::step(&self.find_hits, self.grid.cursor, forward) {
            self.go_to_cell(hit, backend);
        }
        self.update_match_info();
    }

    /// Replace the match under the cursor (then step to the next one), or
    /// every listed match when `all`, through `edit.replace`. Replace All
    /// selects exactly the listed hits and replaces within that
    /// selection, so it can never rewrite a cell the panel didn't count;
    /// with no hits it does nothing.
    fn find_replace(&mut self, all: bool, backend: &mut dyn Backend) {
        let Some(bar) = &self.find else { return };
        if bar.panel.query.is_empty() {
            return;
        }
        let params = bar.replace_params(all);
        if !all && !self.find_hits.contains(&self.grid.cursor) {
            self.find_step(true, backend);
            return;
        }
        let result = if all {
            let Some(range) = find::hits_range(&self.find_hits) else {
                return;
            };
            let replaced = self
                .execute("selection.set", json!({ "range": range }))
                .and_then(|_| self.execute("edit.replace", params));
            // Put the engine's selection back to the grid's either way.
            let restored = self.sync_selection();
            replaced.and_then(|r| restored.map(|()| r))
        } else {
            self.sync_selection()
                .and_then(|()| self.execute("edit.replace", params))
        };
        match result {
            Ok(r) => {
                let replaced = r.get("replaced").and_then(Value::as_u64).unwrap_or(0);
                self.search(false, backend);
                if all {
                    if let Some(bar) = &mut self.find {
                        bar.note = Some(format!("Replaced {replaced}"));
                    }
                    self.update_match_info();
                } else {
                    self.find_step(true, backend);
                }
            }
            Err(e) => self.error = Some(e.to_string()),
        }
    }

    /// Move the cursor to `cell` (collapsing any selection) and scroll it
    /// into view — where a find step lands.
    fn go_to_cell(&mut self, cell: (usize, usize), backend: &dyn Backend) {
        self.grid.cursor = cell;
        self.grid.selection_anchor = None;
        self.forget_vim_visual();
        self.reveal(cell, backend);
    }

    /// Scroll so `cell` is on screen. A cell in a frozen row/column is
    /// always on screen along that axis. `CellGrid` resolves this itself
    /// for its own navigation, but keeps that private, so this walks the
    /// scroll offset against the same layout `render` paints.
    fn reveal(&mut self, (row, col): (usize, usize), backend: &dyn Backend) {
        let rect = self.grid_rect(backend);
        let (fr, fc) = (self.grid.frozen_rows, self.grid.frozen_cols);
        if row >= fr && row < fr + self.grid.row_scroll {
            self.grid.row_scroll = row - fr;
        }
        if col >= fc && col < fc + self.grid.col_scroll {
            self.grid.col_scroll = col - fc;
        }
        // Bounded: each step brings the target at least one row/column
        // closer, and a sheet is at most `row_count`/`col_count` away.
        for _ in 0..(self.grid.row_count + self.grid.col_count) {
            let layout = Self::grid_layout(&self.grid, backend, rect).layout;
            let fully_visible = |spans: &[quadraui::ResolvedSpan], index: usize, extent: f32| {
                spans
                    .iter()
                    .any(|s| s.index == index && s.start + s.size <= extent + 0.01)
            };
            let row_ok = row < fr
                || fully_visible(&layout.rows, row, layout.viewport_height)
                || layout.rows.len() <= layout.frozen_rows + 1;
            let col_ok = col < fc
                || fully_visible(&layout.cols, col, layout.viewport_width)
                || layout.cols.len() <= layout.frozen_cols + 1;
            if row_ok && col_ok {
                break;
            }
            if !row_ok {
                self.grid.row_scroll += 1;
            }
            if !col_ok {
                self.grid.col_scroll += 1;
            }
        }
    }

    /// The find panel's box this frame: top-right of the grid.
    fn find_rect(&self, backend: &dyn Backend) -> Option<Rect> {
        let bar = self.find.as_ref()?;
        let group = self.grid_rect(backend);
        Some(bar.panel_in(group).anchored_rect(backend, group))
    }

    /// `:copen`'s results list box: the bottom strip of the grid, up to
    /// 10 lines tall (real vim's quickfix window default height) or
    /// half the grid's own, whichever is smaller.
    fn search_results_rect(&self, backend: &dyn Backend) -> Rect {
        let grid = self.grid_rect(backend);
        let line = backend.line_height().max(1.0);
        let height = (line * 10.0).min(grid.height * 0.5);
        Rect::new(grid.x, grid.y + grid.height - height, grid.width, height)
    }

    /// How many hit rows `:copen`'s results box actually shows at once —
    /// [`Self::search_results_rect`]'s own height in lines, minus the
    /// border (top + bottom) and title rows `ListView` reserves (see
    /// that method's doc: a 10-line box shows about 7). Fed to
    /// [`ResultsList::move_selection`] as `page` so it can scroll a
    /// moved selection back into view, the same `ensure_visible` rule
    /// quadraui's own list widgets use internally.
    fn search_results_page_rows(&self, backend: &dyn Backend) -> usize {
        let rect = self.search_results_rect(backend);
        let line = backend.line_height().max(1.0);
        let total_rows = (rect.height / line).floor();
        (total_rows - 3.0).max(1.0) as usize
    }

    /// Route `event` to the open find panel when it's the panel's:
    /// a press inside its box (which also gives it the keyboard), and
    /// every key and paste while it has the keyboard. A press anywhere
    /// else hands the keyboard back to the grid and falls through; with
    /// the grid holding the keyboard, Escape closes the panel. Every
    /// other pointer gesture inside the box — a double-click (the
    /// runtime folds a quick second press into one), a right or middle
    /// press, the wheel — stays with the panel rather than reaching the
    /// grid cell underneath it. A shortcut chord the panel ignores falls
    /// through to the app's own shortcuts. `None` for an event the panel
    /// doesn't take.
    fn route_to_find(&mut self, event: &UiEvent, backend: &mut dyn Backend) -> Option<Reaction> {
        let rect = self.find_rect(backend)?;
        let focused = self.find.as_ref().is_some_and(|f| f.focused);
        let left_press = match event {
            UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                modifiers,
                ..
            } => Some((*position, *modifiers)),
            UiEvent::DoubleClick {
                button: MouseButton::Left,
                position,
                ..
            } => Some((*position, Modifiers::default())),
            _ => None,
        };
        let press_inside = left_press.filter(|(position, _)| rect.contains(*position));
        let routed = if let Some((position, mods)) = press_inside {
            if let Some(bar) = &mut self.find {
                bar.focused = true;
            }
            RoutedEvent::Pointer {
                kind: PointerKind::Down(MouseButton::Left),
                sub: None,
                local: Point::new(position.x - rect.x, position.y - rect.y),
                mods,
            }
        } else {
            match event {
                UiEvent::MouseDown { position, .. } | UiEvent::Scroll { position, .. }
                    if rect.contains(*position) =>
                {
                    return Some(Reaction::Continue);
                }
                UiEvent::MouseDown { .. } => {
                    if let Some(bar) = &mut self.find {
                        bar.focused = false;
                    }
                    return None;
                }
                UiEvent::WindowResized { .. } => return None,
                UiEvent::KeyPressed { key, .. }
                    if !focused
                        && self.grid.editing.is_none()
                        && matches!(key, Key::Named(NamedKey::Escape)) =>
                {
                    self.close_find();
                    self.refresh(backend);
                    return Some(Reaction::Redraw);
                }
                _ if !focused => return None,
                UiEvent::KeyPressed {
                    key,
                    modifiers,
                    repeat,
                } => RoutedEvent::Key(KeyEvent {
                    key: key.clone(),
                    modifiers: *modifiers,
                    repeat: *repeat,
                }),
                UiEvent::ClipboardPaste(text) => RoutedEvent::Text(text.clone()),
                UiEvent::CharTyped(c) => RoutedEvent::Text(c.to_string()),
                _ => return None,
            }
        };
        let bar = self.find.as_ref()?;
        let panel = bar.panel_in(self.grid_rect(backend));
        let layout = backend.layout_primitive(rect, &panel);
        let mut host = WidgetHost::new(Self::units(backend));
        let handled = {
            let mut cx = EventCx::new(panel.id, &mut host);
            panel.handle(&mut (), &routed, &layout, &mut cx)
        };
        self.copy_emitted_text(&host.emitted, backend);
        let reaction = match handled {
            Handled::Event(e) => self.handle_find_event(e, backend),
            Handled::Consumed => Reaction::Redraw,
            Handled::Ignored if Self::is_shortcut_chord(event) => return None,
            Handled::Ignored => Reaction::Continue,
        };
        self.refresh(backend);
        Some(reaction)
    }

    /// Ctrl+Q, or Cmd+Q on macOS.
    fn is_quit_chord(event: &UiEvent) -> bool {
        matches!(
            event,
            UiEvent::KeyPressed { key: Key::Char('q' | 'Q'), modifiers, .. }
                if (modifiers.ctrl || modifiers.cmd) && !modifiers.shift && !modifiers.alt
        )
    }

    /// Quit — at once with nothing unsaved anywhere; otherwise ask about
    /// every dirty book in turn (`Self::dirty_books`, in
    /// `Session::window_list` order), opening the first book's
    /// Save/Don't Save/Cancel confirmation (`self.quit_dialog`) and
    /// letting `handle`'s own routing of it (above) and
    /// `Self::advance_quit` work through the rest before actually
    /// exiting — `gridcraft_engine::Session` holds one `DocState` per
    /// open workbook (`file.new`, reachable from the command palette,
    /// adds another rather than replacing the active one), so quitting
    /// with a second book open and dirty must not silently drop it the
    /// moment the first book's "Don't Save" is clicked.
    fn request_quit(&mut self, backend: &mut dyn Backend) -> Reaction {
        let mut dirty = self.dirty_books();
        if dirty.is_empty() {
            return Reaction::Exit;
        }
        let (doc, title) = dirty.remove(0);
        self.quit_dialog = Some(QuitDialog::open(&title));
        self.quit_current_doc = Some(doc);
        self.quit_queue = dirty;
        self.quit_then = QuitThen::Quit;
        self.refresh(backend);
        Reaction::Redraw
    }

    /// Every open workbook with unsaved changes, in `Session::window_list`
    /// order, each as its own document uid alongside the title that
    /// order's entry displays it with. `window_list` lists windows, not
    /// documents — this keeps only the first (lowest-indexed) window of
    /// each dirty document, since this app never opens a second window
    /// on one workbook itself. `Self::request_quit`'s own sweep is the
    /// only caller.
    fn dirty_books(&mut self) -> Vec<(u64, String)> {
        let Ok(list) = self.execute("window.list", json!({})) else {
            return Vec::new();
        };
        let mut seen = std::collections::HashSet::new();
        list.as_array()
            .into_iter()
            .flatten()
            .filter(|w| w.get("dirty").and_then(Value::as_bool).unwrap_or(false))
            .filter_map(|w| {
                let doc = w.get("doc")?.as_u64()?;
                if !seen.insert(doc) {
                    return None;
                }
                let title = w.get("title")?.as_str()?.to_string();
                Some((doc, title))
            })
            .collect()
    }

    /// Open the quit-confirmation dialog titled for `title`, finishing
    /// (once it and any further book resolve) by exiting outright —
    /// `crate::ui_requests::drain`'s own fallback for a
    /// `Dialog("saveChanges", ..)` request it has no more context for
    /// than a title. [`Self::open_quit_dialog_reissue`] is the one
    /// `drain` actually uses for `file.close`/`window.close`, which
    /// queue that request with `Self::close_or_confirm` remembering
    /// which command to finish rather than exiting the whole process
    /// over closing one window.
    pub(crate) fn open_quit_dialog(&mut self, title: &str) {
        self.quit_dialog = Some(QuitDialog::open(title));
        self.quit_queue.clear();
        self.quit_current_doc = self.session.doc().ok().map(|d| d.uid);
        self.quit_then = QuitThen::Quit;
    }

    /// Open the quit-confirmation dialog titled for `title`, finishing by
    /// re-running `id` with `force: true` merged into `params` instead of
    /// exiting the whole process — `crate::ui_requests::drain`'s own
    /// `"saveChanges"` handling when `Self::close_or_confirm` left a
    /// [`QuitThen::Reissue`] target for it to use.
    pub(crate) fn open_quit_dialog_reissue(&mut self, title: &str, id: String, params: Value) {
        self.quit_dialog = Some(QuitDialog::open(title));
        self.quit_queue.clear();
        self.quit_current_doc = self.session.doc().ok().map(|d| d.uid);
        self.quit_then = QuitThen::Reissue { id, params };
    }

    /// The reissue target `Self::close_or_confirm` left for
    /// `crate::ui_requests::drain` to pick up, if any — `drain`'s own way
    /// in, since `pending_close_reissue` isn't `pub(crate)` itself.
    pub(crate) fn take_pending_reissue(&mut self) -> Option<(String, Value)> {
        self.pending_close_reissue.take()
    }

    /// `file.close`/`window.close`: runs `id` once. When the window
    /// wasn't dirty (or was already closed by a prior force), the engine
    /// closes it right there and there's nothing more to do. When it
    /// was, the engine instead queues its own `Dialog("saveChanges",
    /// {title})` and leaves the window open — remembered here
    /// (`self.pending_close_reissue`) so `crate::ui_requests::drain`'s
    /// `"saveChanges"` arm knows to re-run `id` with `force: true` once
    /// the confirmation it opens resolves, rather than ending the whole
    /// process the way a lone confirmation with no such context
    /// (`Self::open_quit_dialog`) still does — `id_str`'s own window may
    /// not be this app's last one open (`file.new` from the palette adds
    /// a second), so finishing it must not assume quitting is correct.
    fn close_or_confirm(&mut self, id_str: &str) -> anyhow::Result<()> {
        self.sync_selection()?;
        let params = json!({});
        let result = self.execute(id_str, params.clone())?;
        if result.get("dirty").and_then(Value::as_bool) == Some(true) {
            self.pending_close_reissue = Some((id_str.to_string(), params));
        }
        Ok(())
    }

    /// After resolving one book in a quit/close sequence (`Don't Save`,
    /// or `Save` finishing cleanly), either open the next dirty book's
    /// own confirmation (`self.quit_queue`) or finish `self.quit_then` —
    /// the Cancel/Save/Don't Save routing in `Self::handle`'s own
    /// `quit_dialog` arm is the only caller.
    fn advance_quit(&mut self, backend: &mut dyn Backend) -> Reaction {
        if !self.quit_queue.is_empty() {
            let (doc, title) = self.quit_queue.remove(0);
            self.quit_dialog = Some(QuitDialog::open(&title));
            self.quit_current_doc = Some(doc);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        match std::mem::replace(&mut self.quit_then, QuitThen::Quit) {
            QuitThen::Quit => Reaction::Exit,
            QuitThen::Reissue { id, params } => self.finish_close(&id, params, backend),
        }
    }

    /// Re-runs `id` with `force: true` so it actually closes the window
    /// this time rather than asking again, now that
    /// `Self::advance_quit`'s sequence resolved the one book it was
    /// waiting on. Exits the whole process only once this closed the
    /// last open document — closing one window out of several (another
    /// `file.new` from the palette left open) must leave the rest of the
    /// app running.
    fn finish_close(&mut self, id: &str, mut params: Value, backend: &mut dyn Backend) -> Reaction {
        if let Value::Object(map) = &mut params {
            map.insert("force".to_string(), Value::Bool(true));
        }
        if let Err(e) = self.execute(id, params) {
            self.error = Some(e.to_string());
        }
        if self.session.documents().is_empty() {
            return Reaction::Exit;
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// A key that reads as an app shortcut rather than text or field
    /// navigation: anything held with Ctrl/Cmd/Alt, or a function key.
    /// The find panel lets these through when it doesn't use them itself.
    fn is_shortcut_chord(event: &UiEvent) -> bool {
        matches!(
            event,
            UiEvent::KeyPressed { key, modifiers, .. }
                if modifiers.ctrl
                    || modifiers.cmd
                    || modifiers.alt
                    || matches!(key, Key::Named(NamedKey::F(_)))
        )
    }

    fn handle_find_event(
        &mut self,
        event: FindReplaceEvent,
        backend: &mut dyn Backend,
    ) -> Reaction {
        if let Some(bar) = &mut self.find {
            bar.note = None;
        }
        match &event {
            FindReplaceEvent::Close => {
                self.close_find();
                return Reaction::Redraw;
            }
            FindReplaceEvent::NextMatch => self.find_step(true, backend),
            FindReplaceEvent::PrevMatch => self.find_step(false, backend),
            FindReplaceEvent::ReplaceCurrent => self.find_replace(false, backend),
            FindReplaceEvent::ReplaceAll => self.find_replace(true, backend),
            FindReplaceEvent::FieldEdited { .. } | FindReplaceEvent::Toggled { .. } => {}
        }
        let requery = match &event {
            FindReplaceEvent::FieldEdited { field, text, .. } => {
                *field == FindReplaceField::Find
                    && self.find.as_ref().is_some_and(|f| f.panel.query != *text)
            }
            FindReplaceEvent::Toggled { .. } => true,
            _ => false,
        };
        if let Some(bar) = &mut self.find {
            bar.panel.apply_event(&event);
        }
        if requery {
            self.search(true, backend);
        }
        Reaction::Redraw
    }

    fn close_find(&mut self) {
        self.find = None;
        self.find_hits.clear();
    }

    /// Hand any text a widget copied (a selection in a field, Ctrl+C) to
    /// the system clipboard.
    fn copy_emitted_text(&self, emitted: &[UiEvent], backend: &dyn Backend) {
        for event in emitted {
            if let UiEvent::TextCopied(text) = event {
                backend.services().clipboard().write_text(text);
            }
        }
    }

    /// Route a pointer event on the formula bar through its
    /// [`TextField`]'s own handling — click to place the caret, drag (or
    /// Shift+click) to select — and write the resulting caret, selection
    /// and text back onto the in-progress edit both the bar and the cell
    /// show.
    fn route_to_formula_field(&mut self, event: &UiEvent, backend: &mut dyn Backend) {
        let Some(edit) = self.grid.editing.clone() else {
            return;
        };
        // A press, drag or select in the formula bar moves the caret (or
        // the selection) independently of any live point-mode session's
        // own arrows, so the session's `inserted` byte range no longer
        // tracks where the caret actually is. End it rather than let the
        // next arrow splice at a stale range.
        self.point_mode = None;
        let rect = Self::split_formula_band(
            Self::bands(backend, self.chrome_above_grid(backend)).formula,
            Self::name_box_width(backend),
        )
        .1;
        let local = |p: Point| Point::new(p.x - rect.x, p.y - rect.y);
        let routed = match event {
            UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                modifiers,
                ..
            } => RoutedEvent::Pointer {
                kind: PointerKind::Down(MouseButton::Left),
                sub: None,
                local: local(*position),
                mods: *modifiers,
            },
            UiEvent::MouseMoved { position, .. } => RoutedEvent::Pointer {
                kind: PointerKind::Move,
                sub: None,
                local: local(*position),
                mods: Modifiers::default(),
            },
            UiEvent::MouseUp {
                button: MouseButton::Left,
                position,
                ..
            } => RoutedEvent::Pointer {
                kind: PointerKind::Up(MouseButton::Left),
                sub: None,
                local: local(*position),
                mods: Modifiers::default(),
            },
            _ => return,
        };
        let field = formula_bar::build_field(&edit.text, &self.grid, true);
        let layout = backend.layout_primitive(rect, &field);
        self.formula_state.cursor = Some(edit.cursor);
        self.formula_state.anchor = edit.selection_anchor;
        let mut host = WidgetHost::new(Self::units(backend));
        let handled = {
            let mut cx = EventCx::new(field.id, &mut host);
            field.handle(&mut self.formula_state, &routed, &layout, &mut cx)
        };
        let text = match handled {
            Handled::Event(TextFieldAction::Changed(text)) => text,
            _ => edit.text.clone(),
        };
        let cursor = self
            .formula_state
            .cursor
            .unwrap_or(edit.cursor)
            .min(text.len());
        let selection_anchor = self
            .formula_state
            .anchor
            .filter(|&a| a != cursor && a <= text.len());
        let changed =
            (&text, cursor, selection_anchor) != (&edit.text, edit.cursor, edit.selection_anchor);
        self.grid.editing = Some(CellEditState {
            text,
            cursor,
            selection_anchor,
            placeholder: edit.placeholder,
        });
        // A click or drag here moves the caret/selection directly,
        // bypassing `CellGrid::handle` and its vim session entirely.
        // When that leaves `(text, cursor, selection_anchor)` unchanged
        // (a click at the caret, past the end of the text, or the
        // `MouseUp` after a press) the live session still matches and
        // stays in whatever mode it was in, so nothing is resynced — an
        // `i` sent then would be typed into the cell. When it does
        // change them, the session is dropped outright (so it is
        // deterministically rebuilt in Normal mode, even if a later drag
        // lands back on its old caret) and `flush_vim_insert` puts it
        // back in Insert at the new caret on the very next keypress.
        if changed && self.grid.edit_keymap.is_some() {
            self.grid_state.keymap_edit = KeymapEditSlot::default();
            self.vim_insert_pending = true;
        }
    }

    /// Scroll the grid by a wheel `delta` (positive `y` = toward the top),
    /// three rows or one column per notch, carrying any fraction over to
    /// the next event. The cursor stays where it is.
    ///
    /// `delta` is in the backend's own unit — notches on TUI, GTK and
    /// Windows, points on macOS — so it goes through
    /// [`Backend::wheel_delta_rows`] first, against one line of the
    /// backend's text (the size macOS gives one wheel notch), to land in
    /// notches everywhere.
    fn scroll_grid(&mut self, dx: f32, dy: f32, backend: &dyn Backend) {
        const ROWS_PER_NOTCH: f32 = 3.0;
        let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
        let line = backend.line_height();
        let notches = |v: f32| finite(backend.wheel_delta_rows(finite(v), line));
        // Positive `y` scrolls toward the top; positive `x` toward the
        // right (`quadraui::ScrollDelta`).
        let rows = self.wheel_carry.1 + quadraui::wheel_delta(notches(dy), ROWS_PER_NOTCH);
        let cols = self.wheel_carry.0 + notches(dx);
        let (whole_rows, whole_cols) = (rows.trunc(), cols.trunc());
        self.wheel_carry = (cols - whole_cols, rows - whole_rows);
        let max_row = self
            .grid
            .row_count
            .saturating_sub(self.grid.frozen_rows)
            .saturating_sub(1);
        let max_col = self
            .grid
            .col_count
            .saturating_sub(self.grid.frozen_cols)
            .saturating_sub(1);
        let step = |at: usize, by: f32, max: usize| -> usize {
            ((at as f32 + by).max(0.0) as usize).min(max)
        };
        self.grid.row_scroll = step(self.grid.row_scroll, whole_rows, max_row);
        self.grid.col_scroll = step(self.grid.col_scroll, whole_cols, max_col);
    }

    /// The grid's right-click menu: clipboard, row/column structure,
    /// clearing and formatting, and find — each item a catalog id
    /// [`Self::run_command_id`] runs exactly as the menu bar would.
    fn context_menu_items(&self) -> Vec<ContextMenuItem> {
        let item = |id: &str, label: &str, detail: Option<&str>| ContextMenuItem {
            id: Some(WidgetId::new(id)),
            label: StyledText::plain(label),
            detail: detail.map(StyledText::plain),
            ..Default::default()
        };
        let sep = ContextMenuItem::default;
        vec![
            item("edit.cut", "Cut", Some("Ctrl+X")),
            item("edit.copy", "Copy", Some("Ctrl+C")),
            item("edit.paste", "Paste", Some("Ctrl+V")),
            sep(),
            item("home.insertRows", "Insert Row", None),
            item("home.deleteRows", "Delete Row", None),
            item("home.insertColumns", "Insert Column", None),
            item("home.deleteColumns", "Delete Column", None),
            sep(),
            item("edit.clearContents", "Clear Contents", Some("Delete")),
            item("home.bold", "Bold", None),
            item("home.numberFormat", "Number Format…", None),
            sep(),
            item("edit.find", "Find…", Some("Ctrl+F")),
        ]
    }

    /// Open the context menu with its top-left at `at`, nudged to stay on
    /// screen.
    fn open_context_menu(&mut self, at: Point, backend: &mut dyn Backend) {
        let items = self.context_menu_items();
        self.open_context_menu_with(items, at, backend);
    }

    /// [`Self::open_context_menu`] for any item list — the ribbon's "More"
    /// buttons open it with their group's leftover commands.
    fn open_context_menu_with(
        &mut self,
        items: Vec<ContextMenuItem>,
        at: Point,
        backend: &mut dyn Backend,
    ) {
        self.app_menu.dismiss(backend);
        let mut menu = ContextMenu {
            id: WidgetId::new("quadracalc-context-menu"),
            items,
            selected_idx: 0,
            bg: None,
            placement: Default::default(),
            glyphs: Default::default(),
        };
        menu.selected_idx = menu.first_selectable();
        let vp = backend.viewport();
        let ctx = Self::layout_ctx(backend);
        let size = Primitive::measure(&menu, &ctx, Size::new(vp.width, vp.height));
        let w = size.width.unwrap_or(vp.width / 3.0).min(vp.width);
        let h = size.height.unwrap_or(vp.height / 2.0).min(vp.height);
        // Whole cells on a terminal: the menu paints snapped to the cell
        // grid, so its hit-test rect must be snapped the same way.
        let at = if Self::is_tui_shaped(backend) {
            Point::new(at.x.floor(), at.y.floor())
        } else {
            at
        };
        let x = at.x.min(vp.width - w).max(0.0);
        let y = at.y.min(vp.height - h).max(0.0);
        self.context_menu = Some((menu, Rect::new(x, y, w, h)));
        self.context_menu_state = ContextMenuState::default();
    }

    /// Right-click: a click outside the current selection moves the
    /// cursor there first (one inside it keeps the selection, so the menu
    /// acts on the whole range), then the menu opens at the pointer.
    fn open_context_menu_at_pointer(&mut self, at: Point, backend: &mut dyn Backend) {
        let rect = self.grid_rect(backend);
        let layout = Self::grid_layout(&self.grid, backend, rect);
        if let CellGridHit::Cell(row, col) = layout.hit_test(at.x, at.y) {
            let (top, left, bottom, right) = self.grid.selection_bounds();
            if !(top..=bottom).contains(&row) || !(left..=right).contains(&col) {
                self.grid.cursor = (row, col);
                self.grid.selection_anchor = None;
                self.forget_vim_visual();
            }
        }
        self.open_context_menu(at, backend);
    }

    /// Shift+F10 / the Menu key: the menu opens at the cursor cell.
    fn open_context_menu_at_cursor(&mut self, backend: &mut dyn Backend) {
        let rect = self.grid_rect(backend);
        let layout = Self::grid_layout(&self.grid, backend, rect).layout;
        let (row, col) = self.grid.cursor;
        let y = layout
            .rows
            .iter()
            .find(|s| s.index == row)
            .map_or(0.0, |s| s.start + s.size);
        let x = layout
            .cols
            .iter()
            .find(|s| s.index == col)
            .map_or(0.0, |s| s.start);
        self.open_context_menu(Point::new(rect.x + x, rect.y + y), backend);
    }

    /// Every event while the context menu is open: keys and pointer
    /// gestures go to the menu, a press outside it dismisses it.
    fn handle_context_menu_event(
        &mut self,
        event: &UiEvent,
        backend: &mut dyn Backend,
    ) -> Reaction {
        let Some((menu, rect)) = self.context_menu.clone() else {
            return Reaction::Continue;
        };
        let local = |p: Point| Point::new(p.x - rect.x, p.y - rect.y);
        let routed = match event {
            UiEvent::WindowResized { .. } => {
                self.context_menu = None;
                self.refresh(backend);
                return Reaction::Redraw;
            }
            UiEvent::MouseDown { position, .. } if !rect.contains(*position) => {
                self.context_menu = None;
                return Reaction::Redraw;
            }
            UiEvent::MouseDown {
                button: MouseButton::Left,
                position,
                modifiers,
                ..
            } => RoutedEvent::Pointer {
                kind: PointerKind::Down(MouseButton::Left),
                sub: None,
                local: local(*position),
                mods: *modifiers,
            },
            UiEvent::MouseMoved { position, .. } if rect.contains(*position) => {
                RoutedEvent::Pointer {
                    kind: PointerKind::Move,
                    sub: None,
                    local: local(*position),
                    mods: Modifiers::default(),
                }
            }
            UiEvent::KeyPressed {
                key,
                modifiers,
                repeat,
            } => RoutedEvent::Key(KeyEvent {
                key: key.clone(),
                modifiers: *modifiers,
                repeat: *repeat,
            }),
            _ => return Reaction::Continue,
        };
        let layout = backend.layout_primitive(rect, &menu);
        let mut host = WidgetHost::new(Self::units(backend));
        let handled = {
            let mut cx = EventCx::new(menu.id, &mut host);
            menu.handle(&mut self.context_menu_state, &routed, &layout, &mut cx)
        };
        match handled {
            Handled::Event(ContextMenuEvent::Activated { item }) => {
                self.context_menu = None;
                // An overflowed group's own "More…" button is an item here
                // too, and opens its menu in place of this one.
                self.activate_ribbon_button(item, Point::new(rect.x, rect.y), backend)
            }
            Handled::Event(ContextMenuEvent::SelectionChanged { idx }) => {
                if let Some((menu, _)) = &mut self.context_menu {
                    menu.selected_idx = idx;
                }
                Reaction::Redraw
            }
            Handled::Event(ContextMenuEvent::Dismissed | ContextMenuEvent::SubmenuClosed) => {
                self.context_menu = None;
                Reaction::Redraw
            }
            Handled::Event(_) | Handled::Consumed => Reaction::Redraw,
            Handled::Ignored => Reaction::Continue,
        }
    }

    /// A click or Enter on a ribbon button: a group's "More" button opens
    /// its leftover commands as a menu at `anchor` (under the ribbon), a
    /// group picked in the `»` overflow menu opens all of its commands,
    /// and every other button runs its catalog command.
    fn activate_ribbon_button(
        &mut self,
        id: WidgetId,
        anchor: Point,
        backend: &mut dyn Backend,
    ) -> Reaction {
        let (tab, group, whole_group) = match (
            ribbon::parse_more_id(id.as_str()),
            ribbon::parse_group_id(id.as_str()),
        ) {
            (Some((tab, group)), _) => (tab, group, false),
            (None, Some((tab, group))) => (tab, group, true),
            (None, None) => return self.run_command_id(id.as_str(), backend),
        };
        let items: Vec<ContextMenuItem> = self
            .view
            .ribbon_tabs
            .iter()
            .find(|t| t.tab == tab)
            .map(|t| {
                if whole_group {
                    ribbon::group_entries(t, group)
                } else {
                    ribbon::more_entries(t, group)
                }
            })
            .unwrap_or_default()
            .into_iter()
            .map(|e| ContextMenuItem {
                id: Some(WidgetId::new(e.id)),
                label: StyledText::plain(e.label),
                detail: e.disabled_reason.as_deref().map(StyledText::plain),
                disabled: !e.enabled,
                ..Default::default()
            })
            .collect();
        if items.is_empty() {
            return Reaction::Continue;
        }
        self.open_context_menu_with(items, anchor, backend);
        Reaction::Redraw
    }

    /// Run one command a menu item, a context-menu item or the palette
    /// names: the few ids this app handles itself (quit, find/replace,
    /// banded rows, Nerd Font Glyphs, the ribbon's visibility, the
    /// Excel/vim keymap switch), a parameter picker for the ids that
    /// need one, and every other catalog id through the engine.
    fn run_command_id(&mut self, id_str: &str, backend: &mut dyn Backend) -> Reaction {
        if id_str == menu::QUIT {
            return self.request_quit(backend);
        }
        if id_str == menu::BANDED_ROWS {
            self.striped = !self.striped;
            self.refresh(backend);
            return Reaction::Redraw;
        }
        if id_str == menu::NERD_FONT_GLYPHS {
            self.nerd_font_override = Some(!self.nerd_font_glyphs);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        if id_str == menu::RIBBON_VISIBLE {
            let resolved = self.resolved_ribbon_visible(backend);
            self.ribbon_visible = Some(!resolved);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // A user-initiated switch (the View menu item and the command
        // palette both resolve to this one command id): `switch_keymap`
        // persists it as the next session's startup default too.
        if id_str == menu::KEYMAP_TOGGLE {
            self.switch_keymap(self.keymap.toggled());
            self.refresh(backend);
            return Reaction::Redraw;
        }
        if id_str == user_keymaps::KEYMAPS_EDIT {
            return self.open_keymaps_buffer(backend);
        }
        if id_str == "edit.find" || id_str == "edit.replace" {
            self.open_find(id_str == "edit.replace", backend);
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // Same "open a picker instead of running it" branch the
        // palette's own `PaletteOutcome::Pick` uses — a menu
        // click on Font/Font Size/Fill Color/Font Color/Borders/
        // Draw Border/Number Format needs the same parameter
        // dialog, just reached from the menu instead of the
        // palette. `catalog_id` recovers the `&'static str` the
        // catalog's own id table holds, since `WidgetId` only
        // ever gives back a borrowed `&str` and `FormatPicker::
        // open` wants the former.
        if format_picker::has_picker(id_str) {
            match Self::catalog_id(id_str) {
                Some(cid) => self.format_picker = FormatPicker::open(cid),
                // Unreachable today — `menu::tab_items` only ever
                // builds items from `CATALOG` itself, so every id
                // it hands back resolves here by construction.
                // Surfaced rather than silently dropped in case a
                // future catalog id rename ever desyncs the two.
                None => {
                    self.error = Some(format!("no catalog entry for \"{id_str}\""));
                }
            }
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // Same "open a dialog instead of running it" branch the
        // palette's own `PaletteOutcome::Prompt` uses — a menu click on
        // Rename Sheet/Column Width/Row Height/Default Width needs the
        // same parameter prompt, just reached from the menu instead of
        // the palette.
        if param_prompt::has_prompt(id_str) {
            match Self::catalog_id(id_str) {
                Some(cid) => self.param_prompt = ParamPrompt::open(&self.session, cid),
                // Unreachable today, for the same reason as the
                // `format_picker::has_picker` arm above.
                None => {
                    self.error = Some(format!("no catalog entry for \"{id_str}\""));
                }
            }
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // Same "open a picker instead of running it" branch
        // the palette's own `PaletteOutcome::PickFunction`
        // uses — the seven Function Library category ids
        // are `cmd!(query ...)` wrappers whose result would
        // be discarded by the generic arm below, and
        // `formulas.insertFunction` only pushes a
        // `UiRequest::Dialog` nothing in this crate reads.
        // `function_picker::has_picker` and
        // `open_function_picker` already exist for exactly
        // this; see their own docs.
        if function_picker::has_picker(id_str) {
            match Self::catalog_id(id_str) {
                Some(cid) => match self.open_function_picker(cid) {
                    Ok(picker) => self.function_picker = Some(picker),
                    Err(e) => self.error = Some(e.to_string()),
                },
                // Unreachable today, for the same reason as
                // the `format_picker::has_picker` arm above.
                None => {
                    self.error = Some(format!("no catalog entry for \"{id_str}\""));
                }
            }
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // `sync_selection` before running a catalog command
        // against no explicit range, same as the palette run
        // above — except for the ids this crate wraps in its
        // own helper instead of a bare `execute`: "Paste" needs
        // the system clipboard (see `menu::tab_items`'s and
        // `clipboard::paste_from_system`'s own docs), "Copy"/
        // "Cut" need `clipboard::copy`/`cut`'s mirror onto the
        // system clipboard (the same one `CalcApp::handle`'s
        // own Ctrl+C/X dispatch uses — a bare `execute` here
        // would silently stop populating the OS clipboard), and
        // "Save"/"Open…"/"Save As…" and the Save-As-backed exports
        // need a `backend` to answer the engine's own file-dialog
        // request with (`CalcApp::save`/`open_with_dialog`/
        // `save_as_with_dialog`/`export_with_dialog` — the same ones
        // the Ctrl+S/O/Shift+S dispatch above uses). Keeping all of
        // these in step with the keyboard path matters most on
        // macOS: a native `NSMenu` key equivalent (see
        // `menu::accelerator`'s own doc) bypasses `handle`'s
        // `KeyPressed` arms entirely and lands here instead, so this
        // arm is that shortcut's only path to the engine on that
        // platform.
        // The generic arm below is the only one that still runs a bare
        // catalog command through `execute` and gets a real result
        // back — every other arm already reports through its own
        // `anyhow::Result<()>` — so it's the only one with a `Value` to
        // summarise. `summary` is filled in there and shown only if
        // nothing else (an error, or a `Message`/`Dialog` the
        // `ui_requests::drain` call below answers) already claimed the
        // status line this run.
        let mut summary: Option<String> = None;
        let result = if id_str == "edit.paste" {
            clipboard::paste_from_system(self, backend)
        } else if id_str == "edit.copy" {
            clipboard::copy(self, backend)
        } else if id_str == "edit.cut" {
            clipboard::cut(self, backend)
        } else if id_str == "file.save" {
            self.save(backend)
        } else if id_str == "file.open" {
            self.open_with_dialog(backend)
        } else if id_str == "file.saveAs" {
            self.save_as_with_dialog(backend)
        } else if matches!(
            id_str,
            "file.exportCsv" | "file.exportHtml" | "file.exportPdf"
        ) {
            self.export_with_dialog(id_str, backend)
        } else if id_str == "file.close" || id_str == "window.close" {
            self.close_or_confirm(id_str)
        } else {
            self.sync_selection()
                .and_then(|()| self.execute(id_str, json!({})))
                .map(|value| summary = ui_requests::summarize_result(&value))
        };
        if let Err(e) = result {
            self.error = Some(e.to_string());
        }
        ui_requests::drain(self, backend);
        if self.error.is_none() {
            self.error = summary;
        }
        self.refresh(backend);
        Reaction::Redraw
    }

    /// Apply `op` to the in-progress cell edit's text buffer — used for
    /// `UiEvent::ClipboardPaste` while editing, the one text-buffer
    /// mutation that reaches this app directly rather than through
    /// `CellGrid::handle`/`Self::dispatch_to_grid` (quadraui's runtime
    /// resolves a native paste keypress to `UiEvent::ClipboardPaste`
    /// before `handle` ever sees it as a `KeyPressed`, and `RoutedEvent`
    /// has no counterpart for it — see `handle`'s own `ClipboardPaste`
    /// arm). Bridges through a scratch [`TextField`] and its own
    /// `apply_edit_op`, the same flat byte-offset editor `CellGrid`'s
    /// internal `apply_edit` uses, since `CellGrid` exposes no public
    /// edit-buffer-mutation entry point of its own.
    ///
    /// Under `Keymap::Vim` this goes through
    /// `CellGrid::replace_range_bypassing_keymap` instead, never through
    /// the scratch `TextField` above: that path writes `self.grid.editing`
    /// directly, and the live vim session treats any caret/selection it
    /// didn't itself produce as stale, rebuilding from scratch in Normal
    /// mode — exactly the desync a paste mid-Insert must not cause. The
    /// only caller passes `EditOp::InsertText`, a paste that can replace
    /// an active selection rather than only insert at the caret, which is
    /// why `replace_range_bypassing_keymap` (an explicit byte range) is
    /// used here rather than `insert_bypassing_keymap` (always the
    /// session's own current selection).
    fn apply_edit_op(&mut self, op: EditOp) {
        if self.grid.edit_keymap.is_some()
            && let EditOp::InsertText(text) = &op
            && let Some(edit) = self.grid.editing.clone()
        {
            let range = match edit.selection_anchor {
                Some(anchor) if anchor < edit.cursor => anchor..edit.cursor,
                Some(anchor) => edit.cursor..anchor,
                None => edit.cursor..edit.cursor,
            };
            if let Handled::Event(event) =
                self.grid
                    .replace_range_bypassing_keymap(&edit, range, text, &mut self.grid_state)
            {
                self.apply_grid_event(event);
            }
            return;
        }
        let Some(edit) = self.grid.editing.take() else {
            return;
        };
        let mut field = TextField::new(WidgetId::new("quadracalc-grid:editor"))
            .with_value(edit.text)
            .with_cursor(Some(edit.cursor))
            .with_selection_anchor(edit.selection_anchor);
        field.apply_edit_op(op);
        self.grid.editing = Some(CellEditState {
            text: field.value,
            cursor: field.cursor.unwrap_or(0),
            selection_anchor: field.selection_anchor,
            placeholder: edit.placeholder,
        });
    }

    /// Resolves a click already known to land inside `rect` (`handle`'s
    /// own `self.sidebar_rect(backend)` check) against the same
    /// `SidebarPanel`/`ListView` layouts `render` paints this panel
    /// with, and applies it: the toolbar's close button closes the
    /// sidebar, a content row selects it. Anything else (the toolbar's
    /// title/count labels, the gap past the last row) is a no-op.
    fn handle_sidebar_click(&mut self, position: Point, rect: Rect, backend: &dyn Backend) {
        let panel = sidebar::toolbar_panel(self.view.sidebar_names.len());
        let layout = backend.layout_primitive(rect, &panel);
        match layout.hit_test(position.x, position.y) {
            SidebarPanelHit::ToolbarButton(id) if id == sidebar::close_button_id() => {
                self.sidebar.close();
            }
            SidebarPanelHit::Content { x, y } => {
                let list = sidebar::list_view(&self.view.sidebar_names, self.sidebar.selected());
                // `layout_primitive`, not a bare `line_height`-only
                // `ListView::layout` call: `line_height` is the *editor*
                // font metric, while the list paints rows at the
                // backend's own resolved row pitch (a whole cell on TUI;
                // `Style::row_height` floored at the chrome font on
                // GTK/macOS/Win) and reserves a scrollbar column once it
                // overflows — the same ctx the `Surface::Widget` `render`
                // pushes for it is painted with.
                let area = Rect::new(
                    0.0,
                    0.0,
                    layout.content_bounds.width,
                    layout.content_bounds.height,
                );
                let list_layout = backend.layout_primitive(area, &list).layout;
                if let ListViewHit::Item(idx) = list_layout.hit_test(x, y) {
                    self.sidebar.select(idx, self.view.sidebar_names.len());
                }
            }
            SidebarPanelHit::ToolbarButton(_)
            | SidebarPanelHit::ToolbarEmpty
            | SidebarPanelHit::Empty => {}
        }
    }

    /// This frame's [`BackstageLayout`] — the nav rail at the left, one
    /// "chrome row" (the same metric [`Self::menu_bar_rect`] sizes
    /// itself with) for the title and each section label, and a fixed
    /// four-row band for the card grid between the "New" label and the
    /// "Recent" one. Every height is floored/clamped against the
    /// viewport so a tiny TUI window still gets a sensible (if cramped)
    /// layout instead of a negative or overflowing rect.
    fn backstage_layout(backend: &dyn Backend) -> BackstageLayout {
        let vp = backend.viewport();
        let row = resolve_bar_height(backend.chrome_line_height()).min(vp.height);
        let nav_width = if Self::is_tui_shaped(backend) {
            18.0
        } else {
            backend.char_width() * 22.0
        }
        .min(vp.width);
        let content_x = nav_width;
        let content_width = (vp.width - nav_width).max(0.0);
        let mut y = 0.0;
        let next_row = |y: &mut f32| -> Rect {
            let h = row.min((vp.height - *y).max(0.0));
            let r = Rect::new(content_x, *y, content_width, h);
            *y += h;
            r
        };
        let title = next_row(&mut y);
        let new_label = next_row(&mut y);
        let cards_h = (row * 4.0).min((vp.height - y).max(0.0));
        let cards = Rect::new(content_x, y, content_width, cards_h);
        y += cards_h;
        let recent_label = next_row(&mut y);
        let recent = Rect::new(content_x, y, content_width, (vp.height - y).max(0.0));
        BackstageLayout {
            nav: Rect::new(0.0, 0.0, nav_width, vp.height),
            title,
            new_label,
            cards,
            recent_label,
            recent,
        }
    }

    /// A plain one-line label row — the backstage's own title and
    /// section headers — built the same way [`sidebar::toolbar_panel`]'s
    /// own title label is: a single [`ToolbarButton::Label`], no
    /// interactive buttons.
    fn backstage_label(id: &str, text: &str) -> Toolbar {
        Toolbar::new(WidgetId::new(id)).with_buttons(vec![ToolbarButton::Label {
            text: text.to_string(),
            fg: None,
        }])
    }

    /// Paint the backstage over the whole viewport, per
    /// [`Self::backstage_layout`]: the nav rail, the selected row's own
    /// label as the content pane's title, the "New" card grid, and the
    /// "Recent" list (or its "No recent workbooks yet." placeholder).
    fn render_backstage(
        &self,
        backstage: &Backstage,
        layout: &mut ScreenLayout,
        backend: &dyn Backend,
    ) {
        let bl = Self::backstage_layout(backend);
        layout.push(Surface::Widget {
            rect: bl.nav,
            widget: Box::new(file_backstage::nav_rail(backstage.selected)),
        });
        layout.push(Surface::Widget {
            rect: bl.title,
            widget: Box::new(Self::backstage_label(
                "backstage:title",
                backstage.selected.label(),
            )),
        });
        layout.push(Surface::Widget {
            rect: bl.new_label,
            widget: Box::new(Self::backstage_label("backstage:new_label", "New")),
        });
        layout.push(Surface::Widget {
            rect: bl.cards,
            widget: Box::new(file_backstage::card_grid()),
        });
        layout.push(Surface::Widget {
            rect: bl.recent_label,
            widget: Box::new(Self::backstage_label("backstage:recent_label", "Recent")),
        });
        layout.push(Surface::Widget {
            rect: bl.recent,
            widget: Box::new(file_backstage::recent_list(&backstage.recent)),
        });
    }

    /// Every event while [`Self::backstage`] is open: Escape and a click
    /// on "Back" both close it back to the sheet view (Excel's own
    /// convention — see `crate::file_backstage`'s module doc); a click
    /// on another nav row either switches [`Backstage::selected`] (Home/
    /// New) or runs that row's own [`file_backstage::NavItem::command_id`]
    /// through [`Self::run_command_id`] — the exact same dispatch a menu
    /// click already uses, so e.g. a dirty-workbook confirmation before
    /// Close still shows up exactly as it would from the old dropdown; a
    /// click on a card runs `file.new` and, for a real template, seeds it
    /// through [`crate::file_backstage::Template::seed`]; a click on a
    /// `Recent` row opens that path. Every dispatch closes the backstage
    /// first (`self.backstage = None`) and then calls into the normal
    /// command/open path, rather than keeping backstage state around
    /// through a call that might itself need to show another modal (the
    /// quit dialog on a dirty Close) — the same "close, then act" order
    /// `handle`'s own File › Quit path already uses before `request_quit`
    /// can show its own dialog.
    fn handle_backstage_event(&mut self, event: &UiEvent, backend: &mut dyn Backend) -> Reaction {
        if matches!(event, UiEvent::WindowResized { .. }) {
            self.refresh(backend);
            return Reaction::Redraw;
        }
        if let UiEvent::KeyPressed {
            key: Key::Named(NamedKey::Escape),
            ..
        } = event
        {
            self.backstage = None;
            self.refresh(backend);
            return Reaction::Redraw;
        }
        // The File view is a screen, not a modal: the window's close
        // button and Ctrl+Q / Cmd+Q still quit from it. GTK and Windows
        // treat anything but `Exit` from `WindowClose` as a veto, so this
        // must not fall through to `Reaction::Continue`. Close the view
        // first so a dirty-workbook confirmation paints over the sheet.
        if matches!(event, UiEvent::WindowClose) || Self::is_quit_chord(event) {
            self.backstage = None;
            return self.request_quit(backend);
        }
        // Two clicks landing close together positionally and in time (as
        // happens in tests, and when a user double-clicks a nav row) get
        // delivered as `DoubleClick` instead of a second `MouseDown` — treat
        // both the same way, as `quit_dialog`'s own hit-testing does.
        let (UiEvent::MouseDown {
            button: MouseButton::Left,
            position,
            ..
        }
        | UiEvent::DoubleClick {
            button: MouseButton::Left,
            position,
            ..
        }) = event
        else {
            return Reaction::Continue;
        };
        let bl = Self::backstage_layout(backend);
        if bl.nav.contains(*position) {
            let rail = file_backstage::nav_rail(
                self.backstage
                    .as_ref()
                    .map(|b| b.selected)
                    .unwrap_or(NavItem::Home),
            );
            let local = Rect::new(0.0, 0.0, bl.nav.width, bl.nav.height);
            let row_layout = backend.layout_primitive(local, &rail).layout;
            if let ListViewHit::Item(row) =
                row_layout.hit_test(position.x - bl.nav.x, position.y - bl.nav.y)
                && let Some(hit) = file_backstage::nav_item_at(row)
            {
                return self.apply_backstage_nav(hit, backend);
            }
            return Reaction::Continue;
        }
        if bl.cards.contains(*position) {
            let grid = file_backstage::card_grid();
            let local = Rect::new(0.0, 0.0, bl.cards.width, bl.cards.height);
            let grid_layout = backend.layout_primitive(local, &grid).layout;
            if let ListViewHit::Item(idx) =
                grid_layout.hit_test(position.x - bl.cards.x, position.y - bl.cards.y)
                && let Some(&template) = file_backstage::TEMPLATES.get(idx)
            {
                return self.apply_backstage_template(template, backend);
            }
            return Reaction::Continue;
        }
        if bl.recent.contains(*position)
            && let Some(backstage) = &self.backstage
            && !backstage.recent.is_empty()
        {
            let list = file_backstage::recent_list(&backstage.recent);
            let local = Rect::new(0.0, 0.0, bl.recent.width, bl.recent.height);
            let list_layout = backend.layout_primitive(local, &list).layout;
            if let ListViewHit::Item(idx) =
                list_layout.hit_test(position.x - bl.recent.x, position.y - bl.recent.y)
                && let Some(entry) = backstage.recent.get(idx)
            {
                let path = entry.path.clone();
                self.backstage = None;
                if let Err(e) = self.open_path(&path) {
                    self.error = Some(e.to_string());
                }
                self.refresh(backend);
                return Reaction::Redraw;
            }
        }
        Reaction::Continue
    }

    /// Resolve one [`file_backstage::nav_item_at`] hit: `None` is "Back"
    /// (close); `Home`/`New` just switch [`Backstage::selected`] without
    /// closing; everything else closes backstage and runs its own
    /// [`file_backstage::NavItem::command_id`] — `unreachable` only in
    /// the sense that [`file_backstage::NavItem::command_id`] always
    /// returns `Some` for every variant but those two (asserted by that
    /// module's own `every_nav_item_except_home_and_new_has_a_command_id`
    /// test), so this never actually falls through with nothing to run.
    fn apply_backstage_nav(&mut self, hit: Option<NavItem>, backend: &mut dyn Backend) -> Reaction {
        let Some(item) = hit else {
            self.backstage = None;
            self.refresh(backend);
            return Reaction::Redraw;
        };
        match item {
            NavItem::Home | NavItem::New => {
                if let Some(backstage) = self.backstage.as_mut() {
                    backstage.selected = item;
                }
                Reaction::Redraw
            }
            _ => {
                self.backstage = None;
                match item.command_id() {
                    Some(id) => self.run_command_id(id, backend),
                    None => {
                        self.refresh(backend);
                        Reaction::Redraw
                    }
                }
            }
        }
    }

    /// Resolve a card click: close backstage, run `file.new` (every
    /// card's own first step — see `crate::file_backstage`'s module doc)
    /// through the same [`Self::run_command_id`] dispatch a menu click
    /// uses, then seed the picked [`Template`](file_backstage::Template)'s
    /// own cells, if any, on the fresh document it just switched to —
    /// but only when `file.new` actually left no error behind.
    /// `run_command_id` always returns `Reaction::Redraw` whether or not
    /// the command it ran succeeded, so `self.error` (which it sets on
    /// failure, and `refresh` would otherwise just show) is the only
    /// signal here; skipping the seed on a failure keeps a template pick
    /// from ever overwriting the still-active document instead of the
    /// fresh one `file.new` was supposed to have switched to.
    fn apply_backstage_template(
        &mut self,
        template: file_backstage::Template,
        backend: &mut dyn Backend,
    ) -> Reaction {
        self.backstage = None;
        let reaction = self.run_command_id("file.new", backend);
        if self.error.is_none() {
            template.seed(&mut self.session);
        }
        self.refresh(backend);
        reaction
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use quadraui::tui::TuiBackend;
    use quadraui::{Modifiers, Viewport};

    fn backend() -> TuiBackend {
        let mut b = TuiBackend::new();
        b.begin_frame(Viewport::new(40.0, 20.0, 1.0));
        b
    }

    fn key(named: NamedKey, modifiers: Modifiers) -> UiEvent {
        UiEvent::KeyPressed {
            key: Key::Named(named),
            modifiers,
            repeat: false,
        }
    }

    fn shift() -> Modifiers {
        Modifiers {
            shift: true,
            ..Default::default()
        }
    }

    #[test]
    fn engine_recalculates_through_the_command_surface() {
        let mut app = CalcApp::with_sample().unwrap();
        assert_eq!(app.cell_input("B4"), "=SUM(B2:B3)");
        let before = app.cell_text("B4");
        app.set_cell("B3", "10").unwrap();
        let after = app.cell_text("B4");
        assert_ne!(before, after, "B4 should recalculate when B3 changes");
        assert!(
            after.contains("1210.5") || after.contains("1,210.50"),
            "got {after}"
        );
    }

    /// #20: `insert.checkbox` already changed what the cell displays
    /// (`TRUE`/`FALSE`, same as any boolean cell) before this glyph
    /// swap existed — this asserts the swap itself, not that the
    /// command is visible at all.
    #[test]
    fn a_checkbox_formatted_cell_shows_a_glyph_not_true_false() {
        let mut app = CalcApp::new();
        app.execute("insert.checkbox", json!({"range": "A1"}))
            .unwrap();
        assert_eq!(app.cell_text("A1"), "☐");
        app.execute("cell.toggleCheckbox", json!({"cell": "A1"}))
            .unwrap();
        assert_eq!(app.cell_text("A1"), "☑");
    }

    /// A plain boolean cell — no checkbox formatting — keeps showing
    /// the literal `TRUE`/`FALSE` text, confirming the glyph swap is
    /// gated on the cell's own style, not just its boolean value.
    #[test]
    fn a_plain_boolean_cell_is_unaffected() {
        let mut app = CalcApp::new();
        app.set_cell("A1", "TRUE").unwrap();
        assert_eq!(app.cell_text("A1"), "TRUE");
    }

    #[test]
    fn cursor_starts_at_the_origin() {
        let app = CalcApp::new();
        assert_eq!(app.cursor(), Address::new(0, 0));
    }

    #[test]
    fn arrow_keys_move_the_cursor_and_refresh_the_view() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        app.handle(key(NamedKey::Down, Modifiers::default()), &mut b);
        app.handle(key(NamedKey::Right, Modifiers::default()), &mut b);
        assert_eq!(app.cursor(), Address::new(1, 1));
        assert_eq!(app.view().selection_label, "B2");
        assert_eq!(app.view().active_text, "$1,200.50");
    }

    #[test]
    fn cursor_clamps_at_the_sheet_edge() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        app.handle(key(NamedKey::Up, Modifiers::default()), &mut b);
        app.handle(key(NamedKey::Left, Modifiers::default()), &mut b);
        assert_eq!(app.cursor(), Address::new(0, 0));
    }

    #[test]
    fn shift_arrow_extends_the_selection() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        app.handle(key(NamedKey::Down, Modifiers::default()), &mut b);
        app.handle(key(NamedKey::Right, shift()), &mut b);
        app.handle(key(NamedKey::Right, shift()), &mut b);
        assert_eq!(app.cursor(), Address::new(1, 2));
        assert_eq!(app.grid.selection_bounds(), (1, 0, 1, 2));
        assert_eq!(app.view().selection_label, "A2:C2");

        // A plain arrow afterwards collapses the selection back to one cell.
        app.handle(key(NamedKey::Down, Modifiers::default()), &mut b);
        assert_eq!(app.grid.selection_anchor, None);
    }

    #[test]
    fn selecting_numeric_cells_shows_average_count_and_sum() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        // B2:B3 — the sample's two numeric cells, 1200.50 and 9.
        app.handle(key(NamedKey::Down, Modifiers::default()), &mut b);
        app.handle(key(NamedKey::Right, Modifiers::default()), &mut b);
        app.handle(key(NamedKey::Down, shift()), &mut b);
        assert_eq!(app.view().selection_label, "B2:B3");
        assert_eq!(
            app.view().selection_stats,
            "Average: 604.75   Count: 2   Sum: 1209.50"
        );
    }

    #[test]
    fn selecting_text_only_cells_falls_back_to_just_a_count() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        // A2:A3 — the sample's two text cells, "Hosting" and "Domains".
        app.handle(key(NamedKey::Down, Modifiers::default()), &mut b);
        app.handle(key(NamedKey::Down, shift()), &mut b);
        assert_eq!(app.view().selection_label, "A2:A3");
        assert_eq!(app.view().selection_stats, "Count: 2");
    }

    #[test]
    fn selecting_an_empty_cell_shows_no_stats_at_all() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        assert_eq!(app.view().selection_label, "A1");
        assert_eq!(app.view().selection_stats, "");
    }

    #[test]
    fn sample_table_header_renders_bold_and_filled_but_the_row_below_does_not() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        let grid = app.view().grid.as_ref().unwrap();

        // Row 1's labels are bold but unfilled, so the startup cursor on
        // A1 keeps its own highlight.
        let a1 = &grid.cells[0][0];
        assert_eq!(a1.text, "Item");
        assert_eq!(a1.style.bold, Some(true));
        assert_eq!(a1.style.bg, None, "A1 carries no fill");

        // (9, 0) and (9, 1) are A10/B10, the monthly table's header —
        // `home.bold`/`home.fillColor`'s target range — with no scroll.
        let a10 = &grid.cells[9][0];
        let b10 = &grid.cells[9][1];
        assert_eq!(a10.text, "Month");
        assert_eq!(a10.style.bold, Some(true));
        assert!(a10.style.bg.is_some(), "A10 should carry the header fill");
        assert_eq!(b10.style.bold, Some(true), "the range is A10:F10");
        assert_eq!(b10.style.bg, a10.style.bg);

        // A11, one row down, has no fill.
        let a11 = &grid.cells[10][0];
        assert_eq!(a11.text, "Jan");
        assert_eq!(a11.style.bold, Some(false));
        assert_eq!(a11.style.bg, None);
    }

    #[test]
    fn window_resized_refreshes_the_loaded_window() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        let rows_before = app.view().grid.as_ref().unwrap().cells.len();

        // Grow the viewport well past the original 20 rows and re-dispatch
        // through `handle`, the way a real resize reaches the app —
        // without an explicit `WindowResized` arm, the `RoutedEvent`
        // conversion ahead of `CellGrid::handle` has no arm for it either
        // and `refresh` never runs, so the cached `View` stays sized for
        // the old, smaller viewport.
        let grown = Viewport::new(40.0, 200.0, 1.0);
        b.begin_frame(grown);
        let reaction = app.handle(UiEvent::WindowResized { viewport: grown }, &mut b);
        assert_eq!(reaction, Reaction::Redraw);
        let rows_after = app.view().grid.as_ref().unwrap().cells.len();
        assert!(
            rows_after > rows_before,
            "resize should load more rows: before={rows_before} after={rows_after}"
        );
    }

    #[test]
    fn window_resize_refreshes_the_view_even_while_the_palette_is_open() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        app.palette = Some(CommandPalette::open(&app.session));
        let rows_before = app.view().grid.as_ref().unwrap().cells.len();

        let grown = Viewport::new(40.0, 200.0, 1.0);
        b.begin_frame(grown);
        let reaction = app.handle(UiEvent::WindowResized { viewport: grown }, &mut b);
        // Swallowed from the grid's own dispatch, same as every other
        // event while the palette is modal, but the view behind it is
        // still refreshed.
        assert_eq!(reaction, Reaction::Continue);
        assert!(app.palette.is_some(), "the palette should stay open");
        let rows_after = app.view().grid.as_ref().unwrap().cells.len();
        assert!(
            rows_after > rows_before,
            "resize should load more rows: before={rows_before} after={rows_after}"
        );
    }

    #[test]
    fn cell_size_is_tui_shaped_below_one_chrome_line_and_pixel_scaled_above_it() {
        assert_eq!(CalcApp::resolve_cell_size(1.0, 1.0), (1.0, 8.0));
        assert_eq!(CalcApp::resolve_cell_size(18.0, 7.0), (18.0, 70.0));
    }

    #[test]
    fn window_title_adds_a_dirty_marker_only_when_dirty() {
        assert_eq!(CalcApp::window_title("Book1", false), "Book1");
        assert_eq!(CalcApp::window_title("Book1", true), "Book1 •");
    }

    #[test]
    fn editing_a_cell_marks_the_workbook_dirty_until_it_is_saved() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "quadracalc-dirty-{}-{}.xlsx",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = path.to_str().unwrap();

        let mut app = CalcApp::new();
        let mut b = backend();
        app.save_as(path).unwrap();
        assert!(!app.is_dirty(), "a freshly saved workbook should be clean");

        app.set_cell("A1", "hello").unwrap();
        assert!(app.is_dirty(), "cell.set should mark the workbook dirty");

        app.save(&mut b).unwrap();
        assert!(!app.is_dirty(), "save() should clear the dirty marker");

        let _ = std::fs::remove_file(path);
    }

    /// `is_dirty` only ever sees the active document (`Session::doc`), so
    /// a second, inactive book's own unsaved changes must still surface
    /// through `CalcApp::dirty_books` (`Self::request_quit`'s sweep) —
    /// `file.new` makes the second book active without clearing the
    /// first book's dirty flag, the gap `CalcApp::dirty_books` exists to
    /// close.
    #[test]
    fn dirty_books_includes_a_dirty_book_that_is_no_longer_active() {
        let mut app = CalcApp::new();
        app.set_cell("A1", "x").unwrap();
        assert!(app.is_dirty(), "cell.set should mark book1 dirty");

        app.execute("file.new", json!({})).unwrap();
        assert!(
            !app.is_dirty(),
            "the freshly created second book should be clean, and now active"
        );

        let dirty = app.dirty_books();
        assert_eq!(
            dirty.len(),
            1,
            "only the first, inactive book has unsaved changes: {dirty:?}"
        );
        assert!(
            dirty[0].1.starts_with("Book1"),
            "the dirty book reported should be the first one, not the active second: {dirty:?}"
        );
    }

    /// `save()` on a never-saved workbook opens the save dialog instead
    /// of erroring; with no dialog surface wired, that dialog cancels
    /// immediately (`TuiBackend`'s own "no surface" contract), so this
    /// leaves the workbook untouched and reports no error either — not
    /// the "nothing to save to yet" error `save()` used to raise.
    #[test]
    fn save_without_a_file_opens_save_as_instead_of_erroring() {
        let mut app = CalcApp::new();
        let mut b = backend();
        assert!(app.save(&mut b).is_ok());
        assert!(!app.is_dirty());
    }

    /// The Save As dialog seeds its filename from `display_title()`,
    /// which for a never-saved book is a bare `"Book1"` with no
    /// extension — nothing downstream appends one, and the engine
    /// rejects a path with no recognised extension outright, so
    /// accepting that seeded name as-is must still be savable.
    #[test]
    fn savable_filename_appends_an_extension_when_the_title_has_none() {
        assert_eq!(CalcApp::savable_filename("Book1"), "Book1.xlsx");
        assert_eq!(CalcApp::savable_filename("Book2"), "Book2.xlsx");
    }

    /// A title that already carries an extension — an opened or
    /// previously saved file's real file name — is left untouched
    /// rather than getting a second extension tacked on.
    #[test]
    fn savable_filename_leaves_an_existing_extension_alone() {
        assert_eq!(CalcApp::savable_filename("report.csv"), "report.csv");
        assert_eq!(CalcApp::savable_filename("notes.tar.gz"), "notes.tar.gz");
    }

    /// `file.options` always queues `Dialog("options")` — a catalog id
    /// `ui_requests::drain` has no special case for, so it falls to the
    /// "not available yet" branch instead of silently doing nothing.
    #[test]
    fn an_unknown_dialog_kind_shows_the_not_available_message() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.run_command_id("file.options", &mut b);
        assert_eq!(
            app.error.as_deref(),
            Some("\"options\" is not available yet")
        );
    }

    /// Every `run_command_id` call drains `session.ui_requests` down to
    /// empty, whether or not anything handled what was in it — nothing
    /// should be left for the next command to misinterpret as its own.
    #[test]
    fn ui_requests_queue_is_empty_after_run_command_id() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.run_command_id("file.options", &mut b);
        assert!(app.session.ui_requests.is_empty());
    }

    /// `file.close`'s own `Dialog("saveChanges", {title})` (pushed when
    /// the active document is dirty and `force` isn't set) opens the
    /// same confirmation `Ctrl+Q`/File › Quit do — `ui_requests::drain`'s
    /// `"saveChanges"` arm, not the engine's own id-specific handling
    /// `request_quit` has.
    #[test]
    fn file_close_save_changes_request_opens_the_quit_dialog() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.set_cell("A1", "x").unwrap();
        assert!(app.is_dirty());

        app.run_command_id("file.close", &mut b);
        assert!(
            app.quit_dialog.is_some(),
            "file.close's saveChanges request should have opened the quit dialog"
        );
        assert!(app.session.ui_requests.is_empty());
    }

    /// The window's close button exits from the File view when nothing
    /// is unsaved, rather than the view swallowing it (a veto on GTK
    /// and Windows).
    #[test]
    fn window_close_from_the_file_view_exits_a_clean_workbook() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.backstage = Some(Backstage::open(None));
        let reaction = app.handle(UiEvent::WindowClose, &mut b);
        assert!(matches!(reaction, Reaction::Exit), "got {reaction:?}");
        assert!(app.backstage.is_none());
    }

    /// With unsaved changes, closing the window from the File view
    /// leaves the view and asks to save first.
    #[test]
    fn window_close_from_the_file_view_asks_about_a_dirty_workbook() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.set_cell("A1", "x").unwrap();
        app.backstage = Some(Backstage::open(None));
        let reaction = app.handle(UiEvent::WindowClose, &mut b);
        assert!(matches!(reaction, Reaction::Redraw), "got {reaction:?}");
        assert!(app.backstage.is_none());
        assert!(app.quit_dialog.is_some());
    }

    /// Ctrl+Q quits from the File view too.
    #[test]
    fn ctrl_q_from_the_file_view_quits() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.backstage = Some(Backstage::open(None));
        let ctrl = Modifiers {
            ctrl: true,
            ..Default::default()
        };
        let reaction = app.handle(
            UiEvent::KeyPressed {
                key: Key::Char('q'),
                modifiers: ctrl,
                repeat: false,
            },
            &mut b,
        );
        assert!(matches!(reaction, Reaction::Exit), "got {reaction:?}");
        assert!(app.backstage.is_none());
    }

    /// `file.open`'s own `warnings` land on the status line through
    /// `open_path`, which has no `backend` to show a dialog with —
    /// built from a hand-crafted CSV whose first column holds both a
    /// day-first date (`13/02/2024`: 13 can't be a month) and a
    /// month-first one (`02/25/2024`: 25 can't be a day), which the
    /// engine's own CSV reader can't pick an order for and reports as
    /// a `Conflict` (`gridcraft_xlsx::csv::date_warnings`), keeping
    /// every value in that column as text instead of guessing wrong.
    #[test]
    fn opening_a_file_with_import_warnings_shows_them() {
        let path = std::env::temp_dir().join(format!(
            "quadracalc-import-warning-{}.csv",
            std::process::id()
        ));
        std::fs::write(&path, "A,B\n13/02/2024,x\n02/25/2024,y\n").unwrap();

        let mut app = CalcApp::new();
        app.open_path(path.to_str().unwrap()).unwrap();
        assert!(
            app.error.is_some(),
            "a CSV with a malformed quoted field should report an import warning"
        );

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn ctrl_s_saves_through_handle_and_clears_the_title_dirty_marker() {
        let dir = std::env::temp_dir();
        let path = dir.join(format!(
            "quadracalc-ctrl-s-{}-{}.xlsx",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = path.to_str().unwrap();

        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        app.save_as(path).unwrap();
        // `set_cell` rather than typing through the controller — only the
        // Ctrl+S path under test needs to go through `handle`.
        app.set_cell("A1", "hello").unwrap();
        app.refresh(&mut b);
        assert!(
            app.last_title.as_deref().unwrap().ends_with('•'),
            "dirty workbook should show the marker before saving: {:?}",
            app.last_title
        );

        let ctrl_s = UiEvent::KeyPressed {
            key: Key::Char('s'),
            modifiers: Modifiers {
                ctrl: true,
                ..Default::default()
            },
            repeat: false,
        };
        let reaction = app.handle(ctrl_s, &mut b);

        assert_eq!(reaction, Reaction::Redraw);
        assert!(
            app.view().error.is_none(),
            "Ctrl+S should not error: {:?}",
            app.view().error
        );
        assert!(
            !app.last_title.as_deref().unwrap().ends_with('•'),
            "save() through Ctrl+S should clear the title's dirty marker: {:?}",
            app.last_title
        );

        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn new_for_path_reports_a_bad_path_in_the_error_field_without_panicking() {
        let app = CalcApp::new_for_path(Some("/no/such/workbook.xlsx")).unwrap();
        assert!(app.view.error.is_none(), "no render has run yet");
        // `open_path` itself failed, so the error lives on `self.error`
        // before the first `refresh` ever copies it into `view.error`.
        assert!(app.error.is_some());
    }

    #[test]
    fn new_for_path_with_no_path_starts_blank() {
        let mut app = CalcApp::new_for_path(None).unwrap();
        assert_eq!(app.cell_text("A1"), "");
    }

    #[test]
    fn from_args_with_sample_loads_the_demo() {
        let args = agent::parse_args(std::iter::once("--sample".to_string())).unwrap();
        let mut app = CalcApp::from_args(&args).unwrap();
        assert_eq!(app.cell_text("A1"), "Item");
    }

    #[test]
    fn alt_letter_is_swallowed_instead_of_typed_into_the_active_cell() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        let before = app.cell_text("A1");

        let alt_a = UiEvent::KeyPressed {
            key: Key::Char('a'),
            modifiers: Modifiers {
                alt: true,
                ..Default::default()
            },
            repeat: false,
        };
        let reaction = app.handle(alt_a, &mut b);

        assert_eq!(
            reaction,
            Reaction::Continue,
            "Alt+letter should be swallowed, not start an edit"
        );
        assert!(
            app.grid.editing.is_none(),
            "Alt+letter must not start an in-cell edit"
        );
        assert_eq!(
            app.cell_text("A1"),
            before,
            "Alt+letter must not clobber the active cell's content"
        );
    }

    #[test]
    fn option_composed_character_still_reaches_the_active_cell() {
        // macOS Option-composition: Option+A arrives as `Key::Char('å')`
        // with `alt: true`, since Cocoa has no Alt/Option menu mnemonics
        // at all. 'å' is not ASCII alphanumeric, so it must not be
        // swallowed by the mnemonic guard.
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);

        let option_a = UiEvent::KeyPressed {
            key: Key::Char('å'),
            modifiers: Modifiers {
                alt: true,
                ..Default::default()
            },
            repeat: false,
        };
        let reaction = app.handle(option_a, &mut b);

        assert_eq!(
            reaction,
            Reaction::Redraw,
            "an Option-composed character must start an edit, not be swallowed"
        );
        assert!(
            app.grid.editing.is_some(),
            "Option+A must start editing the active cell on macOS"
        );
    }

    // No end-to-end test for the AltGr (Ctrl+Alt) carve-out: `Key::Char`
    // with `ctrl: true` already falls to `CellGrid::handle_key_idle`'s own
    // `jump = modifiers.ctrl || modifiers.cmd` guard, which treats *any*
    // `ctrl` as a navigation modifier and skips `begin_typing` regardless
    // of this app's own mnemonic guard — so an end-to-end `app.handle`
    // test can't yet observe the `!modifiers.ctrl` condition doing
    // anything, and would pass or fail for a reason unrelated to this
    // file. That conflation lives in quadraui's `primitives/cell_grid.rs`,
    // out of scope here. `!modifiers.ctrl` is kept anyway, both because
    // it's the narrow, correct condition and so a future quadraui fix
    // doesn't silently regress through this guard.

    /// Ribbon icons need the glyph flag: on by default for a pixel
    /// backend, off by default in a terminal, and the explicit View
    /// toggle wins either way.
    #[test]
    fn nerd_font_glyphs_default_on_for_pixel_backends_and_off_for_tui() {
        assert!(CalcApp::resolve_nerd_font_glyphs(None, false));
        assert!(!CalcApp::resolve_nerd_font_glyphs(None, true));
        assert!(!CalcApp::resolve_nerd_font_glyphs(Some(false), false));
        assert!(CalcApp::resolve_nerd_font_glyphs(Some(true), true));
    }

    /// View › Nerd Font Glyphs toggles `nerd_font_glyphs` and drives
    /// `Backend::set_nerd_fonts` from it on the very next `refresh` —
    /// confirmed through `backend.nerd_fonts_enabled()`, the same getter
    /// `Self::layout_ctx` reads every frame, rather than the private
    /// field directly.
    #[test]
    fn nerd_font_glyphs_toggles_and_drives_the_backend_flag() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        assert!(
            !b.nerd_fonts_enabled(),
            "Nerd Font Glyphs starts off, on every backend"
        );

        app.run_command_id(menu::NERD_FONT_GLYPHS, &mut b);
        assert!(app.nerd_font_glyphs);
        assert!(
            b.nerd_fonts_enabled(),
            "toggling it on should flip the backend's own flag too"
        );

        app.run_command_id(menu::NERD_FONT_GLYPHS, &mut b);
        assert!(!app.nerd_font_glyphs);
        assert!(!b.nerd_fonts_enabled());
    }

    /// `default_ribbon_visible`'s own narrow/short TUI cutoff: a classic
    /// 80×24 terminal (and anything bigger) stays expanded, a smaller one
    /// (half a split tmux pane, a small SSH window) starts collapsed.
    #[test]
    fn default_ribbon_visible_collapses_on_a_narrow_or_short_tui_viewport() {
        let mut wide = TuiBackend::new();
        wide.begin_frame(Viewport::new(80.0, 24.0, 1.0));
        assert!(CalcApp::default_ribbon_visible(&wide));

        let narrow = {
            let mut b = TuiBackend::new();
            b.begin_frame(Viewport::new(60.0, 24.0, 1.0));
            b
        };
        assert!(!CalcApp::default_ribbon_visible(&narrow));

        let short = {
            let mut b = TuiBackend::new();
            b.begin_frame(Viewport::new(80.0, 15.0, 1.0));
            b
        };
        assert!(!CalcApp::default_ribbon_visible(&short));
    }

    /// View › Ribbon toggles away from whatever `default_ribbon_visible`
    /// picked for this viewport, and the user's explicit choice then
    /// stays pinned — it doesn't snap back to the viewport-derived
    /// default on the next `refresh` the way the unset `None` state does.
    #[test]
    fn ribbon_visible_toggle_overrides_the_viewport_default_and_stays_pinned() {
        let mut app = CalcApp::new();
        let mut b = backend(); // 40x20: narrower than `RIBBON_MIN_COLS`.
        app.setup(&mut b);
        assert!(
            !CalcApp::default_ribbon_visible(&b),
            "this fixture's own viewport should start collapsed"
        );
        assert!(app.ribbon_visible.is_none(), "unset until toggled");

        app.run_command_id(menu::RIBBON_VISIBLE, &mut b);
        assert_eq!(
            app.ribbon_visible,
            Some(true),
            "toggling should flip away from the collapsed default"
        );

        // A later `refresh` (any command runs one) must not snap this
        // back to the viewport default now that it's explicitly set.
        app.run_command_id(menu::BANDED_ROWS, &mut b);
        assert_eq!(app.ribbon_visible, Some(true));
    }

    /// Ctrl+F1 — Excel's own convention for toggling the ribbon — drives
    /// the exact same `menu::RIBBON_VISIBLE` id as View › Ribbon, through
    /// `handle` rather than `run_command_id` directly, and the grid band
    /// grows back into the rows the ribbon vacates: `Self::bands` gives
    /// every row not spent on fixed chrome to the grid, so expanding and
    /// collapsing the ribbon must move `content_bands(..).grid.y`, not
    /// add a fixed row the grid never gets back.
    #[test]
    fn ctrl_f1_toggles_the_ribbon_and_the_grid_band_reclaims_its_rows() {
        let mut app = CalcApp::new();
        let mut b = wide_backend();
        app.setup(&mut b);
        assert!(
            CalcApp::default_ribbon_visible(&b),
            "this fixture's own viewport should start expanded"
        );
        let grid_y_with_ribbon = app.content_bands(&b).grid.y;

        let reaction = app.handle(
            key(
                NamedKey::F(1),
                Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            ),
            &mut b,
        );

        assert_eq!(reaction, Reaction::Redraw);
        assert_eq!(app.ribbon_visible, Some(false));
        assert_eq!(
            app.ribbon_rects(&b),
            None,
            "a collapsed ribbon paints nothing"
        );
        let grid_y_without_ribbon = app.content_bands(&b).grid.y;
        assert!(
            grid_y_without_ribbon < grid_y_with_ribbon,
            "the grid band should reclaim the ribbon's rows once it collapses"
        );

        // Pressing it again expands the ribbon back.
        app.handle(
            key(
                NamedKey::F(1),
                Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            ),
            &mut b,
        );
        assert_eq!(app.ribbon_visible, Some(true));
        assert_eq!(app.content_bands(&b).grid.y, grid_y_with_ribbon);
    }

    /// A TUI viewport wide/tall enough that `default_ribbon_visible`
    /// leaves the ribbon expanded with no explicit toggle — the fixture
    /// every ribbon-geometry test below needs, since the bare `backend()`
    /// helper above is deliberately narrower than `RIBBON_MIN_COLS`.
    fn wide_backend() -> TuiBackend {
        let mut b = TuiBackend::new();
        b.begin_frame(Viewport::new(80.0, 24.0, 1.0));
        b
    }

    /// `Self::ribbon_rects`/`Self::bands` agree on where the ribbon sits:
    /// the formula band starts exactly `Self::ribbon_bar_height` below the
    /// menu bar, and the ribbon's own tab-strip/toolbar rows fill that gap
    /// — no gap and no overlap between the two, on every frame `render`
    /// and `handle` resolve this from.
    #[test]
    fn ribbon_rects_exactly_fill_the_gap_bands_leaves_for_them() {
        let mut app = CalcApp::new();
        let mut b = wide_backend();
        app.setup(&mut b);

        let (tabs_rect, toolbar_rect) = app.ribbon_rects(&b).expect("ribbon should be visible");
        let formula_top = app.content_bands(&b).formula.y;
        assert_eq!(tabs_rect.y + tabs_rect.height, toolbar_rect.y);
        assert_eq!(
            toolbar_rect.y + toolbar_rect.height,
            formula_top,
            "the formula band should start right where the toolbar row ends"
        );
    }

    /// `Self::resolved_ribbon_active_tab` falls back to "Home" until the
    /// user clicks a different tab, and to "Home" again once the picked
    /// name no longer exists — not the catalog's own first tab ("File",
    /// see that method's own doc for why).
    #[test]
    fn resolved_ribbon_active_tab_falls_back_to_home() {
        let mut app = CalcApp::new();
        let mut b = wide_backend();
        app.setup(&mut b);
        assert_eq!(app.resolved_ribbon_active_tab(), Some("Home"));

        app.ribbon_active_tab = Some("Insert");
        assert_eq!(app.resolved_ribbon_active_tab(), Some("Insert"));

        app.ribbon_active_tab = Some("Nonexistent");
        assert_eq!(app.resolved_ribbon_active_tab(), Some("Home"));
    }

    /// A click on the ribbon tab-strip switches `ribbon_active_tab` to
    /// the clicked tab — the same `TabBarHit::Tab(i)` dispatch
    /// `tab_bar_rect`'s own sheet-tabs click handling already uses.
    #[test]
    fn clicking_the_ribbon_tab_strip_switches_the_active_tab() {
        let mut app = CalcApp::new();
        let mut b = wide_backend();
        app.setup(&mut b);
        let (tabs_rect, _) = app.ribbon_rects(&b).unwrap();

        let bar = ribbon::tab_strip(&app.view.ribbon_tabs, "Home");
        let insert_idx = app
            .view
            .ribbon_tabs
            .iter()
            .position(|t| t.tab == "Insert")
            .expect("Insert should be a ribbon tab");
        let item = *b
            .layout_primitive(tabs_rect, &bar)
            .layout
            .visible_tabs
            .get(insert_idx)
            .expect("the Insert tab should be laid out");
        let position = Point::new(
            tabs_rect.x + item.bounds.x + item.bounds.width / 2.0,
            tabs_rect.y + item.bounds.y + item.bounds.height / 2.0,
        );

        let reaction = app.handle(
            UiEvent::MouseDown {
                widget: None,
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
            },
            &mut b,
        );

        assert_eq!(reaction, Reaction::Redraw);
        assert_eq!(app.resolved_ribbon_active_tab(), Some("Insert"));
    }

    /// A click on a ribbon button runs its catalog command through the
    /// same `run_command_id` dispatch a menu click or a palette pick
    /// already uses — verified against the engine's own state (`cell.get`)
    /// rather than anything painted, since the actual command here
    /// (`home.bold`) changes a cell's style, not its text.
    #[test]
    fn clicking_a_ribbon_button_runs_its_catalog_command() {
        let mut app = CalcApp::new();
        // Wider than `wide_backend`'s own 80 columns: Home's own
        // Clipboard and Font groups together put "Bold" well past
        // column 80, and the ribbon's `ToolbarOverflow::Menu` hides
        // whatever group doesn't fit behind a `»`.
        let mut b = TuiBackend::new();
        b.begin_frame(Viewport::new(300.0, 24.0, 1.0));
        app.setup(&mut b);
        // Home isn't necessarily the ribbon's own default active tab
        // (catalog order, not alphabetical or curated) — pin it
        // explicitly so the coordinates this test computes below match
        // the same tab `render`/`handle` actually paint/hit-test.
        app.ribbon_active_tab = Some("Home");
        let (_, toolbar_rect) = app.ribbon_rects(&b).unwrap();

        let tab = app
            .view
            .ribbon_tabs
            .iter()
            .find(|t| t.tab == "Home")
            .expect("Home should be a ribbon tab")
            .clone();
        let bar = ribbon::toolbar(&tab, false);
        let bold_id = WidgetId::new("home.bold");
        let layout = b.layout_primitive(toolbar_rect, &bar).layout;
        // A bar this wide (Home's own ~90 catalog placements) may still
        // not fit even at this fixture's width, in which case
        // `Toolbar::layout`'s own TUI resolver flattens every `Group`'s
        // children onto `visible_items` directly instead of nesting them
        // under `group_children` (`cell_layout::choose_group_tier`'s own
        // `Flat` tier) — check both shapes rather than assume one.
        let bounds = layout
            .visible_items
            .iter()
            .find_map(|vis| {
                if vis.action_id == Some(bold_id) {
                    return Some(vis.bounds);
                }
                vis.group_children
                    .iter()
                    .find(|c| c.action_id == Some(bold_id))
                    .map(|c| c.bounds)
            })
            .expect("home.bold should be a visible, clickable ribbon button");
        let position = Point::new(
            toolbar_rect.x + bounds.x + bounds.width / 2.0,
            toolbar_rect.y + bounds.y + bounds.height / 2.0,
        );

        let before = app.execute("cell.get", json!({"cell": "A1"})).unwrap();
        assert_ne!(
            before["style"]["font"]["bold"],
            serde_json::Value::Bool(true),
            "A1 should start out not bold"
        );

        let reaction = app.handle(
            UiEvent::MouseDown {
                widget: None,
                button: MouseButton::Left,
                position,
                modifiers: Modifiers::default(),
            },
            &mut b,
        );
        assert_eq!(reaction, Reaction::Redraw);

        let after = app.execute("cell.get", json!({"cell": "A1"})).unwrap();
        assert_eq!(
            after["style"]["font"]["bold"],
            serde_json::Value::Bool(true),
            "clicking Bold on the ribbon should run home.bold against the active cell"
        );
    }

    /// Issue #98's own keyboard-only path to the outcome
    /// `clicking_a_ribbon_button_runs_its_catalog_command` reaches with
    /// a mouse: F6 parks `self.ribbon_focus` on the active tab, Down
    /// steps into its own `Toolbar`, Right walks to `home.bold` (Home's
    /// own group order isn't this test's concern), and Enter runs it —
    /// verified the same way, against the engine's own state, since the
    /// actual command here changes a cell's style rather than its text.
    #[test]
    fn keyboard_navigation_reaches_and_activates_a_ribbon_button() {
        let mut app = CalcApp::new();
        let mut b = TuiBackend::new();
        b.begin_frame(Viewport::new(200.0, 24.0, 1.0));
        app.setup(&mut b);
        app.ribbon_active_tab = Some("Home");
        app.refresh(&mut b);

        let home_idx = app
            .view
            .ribbon_tabs
            .iter()
            .position(|t| t.tab == "Home")
            .expect("Home should be a ribbon tab");

        let reaction = app.handle(key(NamedKey::F(6), Modifiers::default()), &mut b);
        assert_eq!(reaction, Reaction::Redraw);
        assert_eq!(app.ribbon_focus, Some(RibbonFocus::Tab(home_idx)));

        app.handle(key(NamedKey::Down, Modifiers::default()), &mut b);
        assert!(
            matches!(app.ribbon_focus, Some(RibbonFocus::Button(_))),
            "Down from the tab strip should move into the Home toolbar's \
             own first focus stop"
        );

        let tab = app
            .view
            .ribbon_tabs
            .iter()
            .find(|t| t.tab == "Home")
            .unwrap()
            .clone();
        let bar = ribbon::toolbar(&tab, false);
        let stops = ribbon::focus_stops(&bar);
        let bold_id = WidgetId::new("home.bold");
        assert!(
            stops.contains(&bold_id),
            "home.bold is a Home ribbon button"
        );
        for _ in 0..stops.len() {
            if app.ribbon_focus == Some(RibbonFocus::Button(bold_id)) {
                break;
            }
            app.handle(key(NamedKey::Right, Modifiers::default()), &mut b);
        }
        assert_eq!(
            app.ribbon_focus,
            Some(RibbonFocus::Button(bold_id)),
            "Right should eventually walk the ribbon's own keyboard \
             cursor onto home.bold"
        );

        let before = app.execute("cell.get", json!({"cell": "A1"})).unwrap();
        assert_ne!(
            before["style"]["font"]["bold"],
            serde_json::Value::Bool(true),
            "A1 should start out not bold"
        );

        let reaction = app.handle(key(NamedKey::Enter, Modifiers::default()), &mut b);
        assert_eq!(reaction, Reaction::Redraw);

        let after = app.execute("cell.get", json!({"cell": "A1"})).unwrap();
        assert_eq!(
            after["style"]["font"]["bold"],
            serde_json::Value::Bool(true),
            "Enter on the focused ribbon button should run home.bold, \
             same as clicking it"
        );

        // Escape leaves the ribbon's own keyboard cursor, handing focus
        // back to the grid.
        let reaction = app.handle(key(NamedKey::Escape, Modifiers::default()), &mut b);
        assert_eq!(reaction, Reaction::Redraw);
        assert_eq!(app.ribbon_focus, None);
    }

    /// The keyboard twin of `disabled_ribbon_button_refuses_to_run`
    /// (the click-path conformance scenario): `self.ribbon_focus` is
    /// only ever updated by this frame's own navigation, so it can
    /// still name a button that has since gone from enabled to
    /// disabled — here forced directly, standing in for a state
    /// change the focused button's own command caused, or any other
    /// way the button under a parked focus can flip. Enter on a
    /// `ribbon_focus` like that must not reach `run_command_id`:
    /// "insert.equation" needs a `latex` param nothing here supplies,
    /// so if it ran, `self.error` would end up `Some`.
    #[test]
    fn keyboard_enter_on_a_disabled_focused_button_does_not_run_it() {
        let mut app = CalcApp::new();
        let mut b = wide_backend();
        app.setup(&mut b);
        app.ribbon_active_tab = Some("Insert");
        app.refresh(&mut b);

        let tab = app
            .view
            .ribbon_tabs
            .iter()
            .find(|t| t.tab == "Insert")
            .unwrap()
            .clone();
        let bar = ribbon::toolbar(&tab, false);
        let equation_id = WidgetId::new("insert.equation");
        assert!(
            !ribbon::focus_stops(&bar).contains(&equation_id),
            "insert.equation has no latex param supplied, so it should \
             start out disabled and absent from focus_stops"
        );

        // Stands in for `self.ribbon_focus` surviving from an earlier
        // frame in which this button was still enabled.
        app.ribbon_focus = Some(RibbonFocus::Button(equation_id));

        let reaction = app.handle(key(NamedKey::Enter, Modifiers::default()), &mut b);
        assert_eq!(
            reaction,
            Reaction::Continue,
            "Enter on a focused id that isn't in this frame's own \
             focus_stops must be swallowed, not run"
        );
        assert_eq!(
            app.error, None,
            "insert.equation running would have set self.error, since \
             it has no latex param to run with"
        );
        assert_eq!(
            app.ribbon_focus,
            Some(RibbonFocus::Button(equation_id)),
            "the guard should leave ribbon_focus untouched"
        );
    }

    /// `self.ribbon_focus` being `Some` must only claim the keys the
    /// ribbon's own keyboard cursor acts on (`Self::ribbon_key_claims`)
    /// — every Ctrl/Cmd chord still has to fall through to `handle`'s
    /// own shortcut handlers below the takeover block. F6 parks the
    /// cursor on the active tab the same way
    /// `keyboard_navigation_reaches_and_activates_a_ribbon_button` does,
    /// and Ctrl+F1 (the ribbon-visibility toggle) must still collapse
    /// the ribbon from there rather than being swallowed as an
    /// unrecognised ribbon key.
    #[test]
    fn ribbon_focus_still_lets_ctrl_f1_toggle_the_ribbon() {
        let mut app = CalcApp::new();
        let mut b = wide_backend();
        app.setup(&mut b);

        let reaction = app.handle(key(NamedKey::F(6), Modifiers::default()), &mut b);
        assert_eq!(reaction, Reaction::Redraw);
        assert!(
            app.ribbon_focus.is_some(),
            "F6 should park the ribbon's own keyboard cursor"
        );

        let reaction = app.handle(
            key(
                NamedKey::F(1),
                Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
            ),
            &mut b,
        );
        assert_eq!(
            reaction,
            Reaction::Redraw,
            "Ctrl+F1 must still reach the ribbon-visibility toggle while \
             the ribbon's own keyboard cursor is active"
        );
        assert_eq!(
            app.ribbon_visible,
            Some(false),
            "Ctrl+F1 should have collapsed the ribbon, not been \
             swallowed by the keyboard takeover"
        );
    }

    /// Clicking a ribbon tab also parks `self.ribbon_focus` (`handle`'s
    /// own tab-strip click arm), and that must not block Ctrl+Q from
    /// reaching `Self::request_quit` afterwards — the mouse-user
    /// counterpart to
    /// `ribbon_focus_still_lets_ctrl_f1_toggle_the_ribbon`.
    #[test]
    fn ribbon_focus_from_a_click_still_lets_ctrl_q_quit() {
        let mut app = CalcApp::new();
        let mut b = wide_backend();
        app.setup(&mut b);
        app.ribbon_focus = Some(RibbonFocus::Tab(0));

        let reaction = app.handle(
            UiEvent::KeyPressed {
                key: Key::Char('q'),
                modifiers: Modifiers {
                    ctrl: true,
                    ..Default::default()
                },
                repeat: false,
            },
            &mut b,
        );
        assert_eq!(
            reaction,
            Reaction::Exit,
            "Ctrl+Q should still quit (nothing unsaved) even while the \
             ribbon's own keyboard cursor is parked from a click"
        );
    }

    /// Under `Keymap::Vim` the status bar's help line names vim keys,
    /// never the Excel chords (`F2`, `Ctrl+F`, `Ctrl+Q`); Excel and the
    /// shared Find panel are unchanged.
    #[test]
    fn vim_status_hints_never_advertise_excel_chords() {
        for is_range in [false, true] {
            for mode in [Mode::Ready, Mode::Edit] {
                for tui in [false, true] {
                    for h in mode.hints(Keymap::Vim, is_range, tui) {
                        assert!(
                            !h.contains("F2") && !h.contains("Ctrl+F") && !h.contains("Ctrl+Q"),
                            "{mode:?} (range {is_range}) hint {h:?} names an Excel chord"
                        );
                    }
                }
            }
        }
        assert!(Mode::Ready.hints(Keymap::Vim, false, false)[0].contains("hjkl move"));
        assert!(Mode::Ready.hints(Keymap::Vim, true, false)[0].contains("y yank"));
        // Excel is untouched, and Find is the same panel under both.
        assert!(Mode::Ready.hints(Keymap::Excel, true, false)[0].contains("F2 edit"));
        assert_eq!(
            Mode::Find.hints(Keymap::Vim, false, false),
            Mode::Find.hints(Keymap::Excel, false, false)
        );
    }

    /// `Mode::badge`'s own mapping from Excel's badge words to vim's
    /// mode names — `Keymap::Excel` keeps every word unchanged, and
    /// `Keymap::Vim` renames `Ready`/`Edit`/`Find` to `NORMAL`/
    /// `INSERT`/`COMMAND`, with `Ready` becoming `VISUAL` instead once
    /// `is_range` (a multi-cell selection) is true.
    #[test]
    fn mode_badge_maps_excel_words_to_vim_mode_names() {
        assert_eq!(Mode::Ready.badge(Keymap::Excel, false), " READY ");
        assert_eq!(Mode::Edit.badge(Keymap::Excel, false), " EDIT ");
        assert_eq!(Mode::Find.badge(Keymap::Excel, false), " FIND ");
        // Excel has no visual-mode equivalent — a range selection still
        // reads plain "READY" under this keymap.
        assert_eq!(Mode::Ready.badge(Keymap::Excel, true), " READY ");

        assert_eq!(Mode::Ready.badge(Keymap::Vim, false), " NORMAL ");
        assert_eq!(Mode::Ready.badge(Keymap::Vim, true), " VISUAL ");
        assert_eq!(Mode::Edit.badge(Keymap::Vim, false), " INSERT ");
        assert_eq!(Mode::Find.badge(Keymap::Vim, false), " COMMAND ");
    }

    /// View › Vim Keymap (and the palette's own "Toggle Vim Keymap" row)
    /// both run `menu::KEYMAP_TOGGLE` through `run_command_id` — this
    /// flips `CalcApp::keymap` in memory and drives the status bar's
    /// mode badge from it on the very next `refresh`, without touching
    /// cursor, selection or undo history.
    #[test]
    fn keymap_toggle_flips_the_active_keymap_and_the_status_badge() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        app.handle(key(NamedKey::Down, Modifiers::default()), &mut b);
        let cursor_before = app.cursor();
        let selection_before = app.view().selection_label.clone();

        assert_eq!(app.view().keymap, Keymap::Excel, "Excel is the default");
        assert_eq!(app.view().mode, Mode::Ready);

        app.run_command_id(menu::KEYMAP_TOGGLE, &mut b);
        assert_eq!(app.view().keymap, Keymap::Vim);
        assert_eq!(
            app.cursor(),
            cursor_before,
            "switching keymaps must not move the cursor"
        );
        assert_eq!(app.view().selection_label, selection_before);

        app.run_command_id(menu::KEYMAP_TOGGLE, &mut b);
        assert_eq!(
            app.view().keymap,
            Keymap::Excel,
            "toggling twice returns to Excel"
        );
    }

    /// A multi-cell selection reads `VISUAL` instead of `NORMAL` once
    /// the vim keymap is active — `Mode::badge`'s own `is_range` arm,
    /// driven end to end through `CalcApp::refresh`'s own
    /// `View::selection_is_range`.
    #[test]
    fn a_range_selection_under_the_vim_keymap_reads_visual() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);
        app.run_command_id(menu::KEYMAP_TOGGLE, &mut b);
        assert!(!app.view().selection_is_range);

        app.handle(key(NamedKey::Right, shift()), &mut b);
        assert!(app.view().selection_is_range);
    }

    /// A restart-style assertion that the persisted setting selects the
    /// keymap on the next launch: `keymap::save_keymap_setting` writes
    /// the startup default, and a *fresh* `CalcApp` fed
    /// `CalcApp::load_keymap_setting`'s result through
    /// `CalcApp::set_keymap` (exactly what every binary's own `main()`
    /// does) starts in that keymap — never Excel's own default,
    /// confirming this round-trips through a whole new `CalcApp`, not
    /// just `keymap`'s own already-tested load/save pair.
    #[test]
    fn the_persisted_keymap_setting_selects_the_keymap_on_the_next_launch() {
        let path = std::env::temp_dir().join(format!(
            "quadracalc-keymap-restart-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        crate::keymap::save_keymap_setting(Some(&path), Keymap::Vim);

        let mut app = CalcApp::new();
        app.set_keymap(CalcApp::load_keymap_setting(Some(&path)));
        let mut b = backend();
        app.setup(&mut b);
        assert_eq!(
            app.view().keymap,
            Keymap::Vim,
            "the next launch should start in whatever keymap was persisted"
        );

        let _ = std::fs::remove_file(&path);
    }

    /// A scratch `keymap_setting_path` for the tests below — same shape
    /// as `crate::keymap`'s own `scratch_path` test helper, just local
    /// to this module.
    fn scratch_keymap_setting_path(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "quadracalc-app-keymap-{name}-{}-{}.json",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ))
    }

    /// Toggling the keymap (`menu::KEYMAP_TOGGLE`, run by both the View
    /// menu item and the command palette) persists the choice through
    /// `CalcApp::switch_keymap`, not just in this session's own memory:
    /// a fresh `CalcApp` built from the same `keymap_setting_path`
    /// starts in whatever this session last toggled to, and toggling
    /// back changes the *next* session's startup default too.
    #[test]
    fn keymap_toggle_persists_the_setting_for_the_next_session() {
        let path = scratch_keymap_setting_path("toggle");
        let mut app = CalcApp::new();
        app.set_keymap_setting_path(Some(path.clone()));
        let mut b = backend();
        app.setup(&mut b);
        assert_eq!(app.view().keymap, Keymap::Excel, "Excel is the default");

        app.run_command_id(menu::KEYMAP_TOGGLE, &mut b);
        assert_eq!(app.view().keymap, Keymap::Vim);

        let mut next = CalcApp::new();
        next.set_keymap(CalcApp::load_keymap_setting(Some(&path)));
        assert_eq!(
            next.keymap,
            Keymap::Vim,
            "a fresh session should start in whatever was last toggled to"
        );

        app.run_command_id(menu::KEYMAP_TOGGLE, &mut b);
        assert_eq!(app.view().keymap, Keymap::Excel);

        let mut last = CalcApp::new();
        last.set_keymap(CalcApp::load_keymap_setting(Some(&path)));
        assert_eq!(
            last.keymap,
            Keymap::Excel,
            "toggling back should persist too, not just the first toggle"
        );

        let _ = std::fs::remove_file(&path);
    }

    /// The same round trip as `keymap_toggle_persists_the_setting_for_
    /// the_next_session`, but driven by `:set keymap=` instead of
    /// `keymap.toggle` — the bug `CmdLine::SetKeymap` used to have by
    /// assigning `self.keymap` directly instead of going through
    /// `CalcApp::switch_keymap` meant this path never persisted at all.
    #[test]
    fn set_keymap_command_persists_the_setting_for_the_next_session() {
        let path = scratch_keymap_setting_path("set-keymap");
        let mut app = CalcApp::new();
        app.set_keymap_setting_path(Some(path.clone()));
        let mut b = backend();
        app.setup(&mut b);

        app.vim_execute_line("set keymap=vim", &mut b);
        assert_eq!(app.keymap, Keymap::Vim);
        let mut next = CalcApp::new();
        next.set_keymap(CalcApp::load_keymap_setting(Some(&path)));
        assert_eq!(next.keymap, Keymap::Vim);

        app.vim_execute_line("set keymap=excel", &mut b);
        assert_eq!(app.keymap, Keymap::Excel);
        let mut last = CalcApp::new();
        last.set_keymap(CalcApp::load_keymap_setting(Some(&path)));
        assert_eq!(last.keymap, Keymap::Excel);

        let _ = std::fs::remove_file(&path);
    }

    /// `:set keymap=excel` switches `CellGrid::edit_keymap` too, not
    /// just `CalcApp::keymap` — the same bug the test above covers for
    /// persistence. With the cell editor's vim keymap cleared, a plain
    /// letter key starts typing into the cell the way Excel's own
    /// keymap always has, instead of moving the cursor the way vim's
    /// `h` would (see `excel_keymap_still_types_letters_into_the_cell`
    /// and the vim-motion test right above it).
    #[test]
    fn set_keymap_excel_also_clears_the_cell_editors_vim_keymap() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "set keymap=excel");
        assert_eq!(app.keymap, Keymap::Excel);
        assert!(
            app.grid.edit_keymap.is_none(),
            ":set keymap=excel must clear the cell editor's vim keymap too"
        );

        vim_keys(&mut app, &mut b, "h");
        assert!(
            app.grid.editing.is_some(),
            "Excel's own keymap starts typing on a plain letter key, \
             where vim's `h` would just move the cursor"
        );
    }

    /// With no `keymap_setting_path` configured (`CalcApp::new`'s own
    /// default), switching still works — it just has nothing to persist
    /// to, the same "store disabled" no-op `keymap::save_keymap_setting`
    /// already covers on its own.
    #[test]
    fn switching_with_no_keymap_setting_path_still_switches() {
        let mut app = CalcApp::new();
        let mut b = backend();
        app.setup(&mut b);

        app.run_command_id(menu::KEYMAP_TOGGLE, &mut b);
        assert_eq!(
            app.view().keymap,
            Keymap::Vim,
            "the switch itself must still happen with no path configured"
        );
    }

    /// A write failure (here, a path that's a directory rather than a
    /// file, so `std::fs::write` always fails) must not stop the switch
    /// or crash the app.
    #[test]
    fn switching_with_an_unwritable_keymap_setting_path_still_switches() {
        let path = scratch_keymap_setting_path("unwritable");
        std::fs::create_dir_all(&path).unwrap();

        let mut app = CalcApp::new();
        app.set_keymap_setting_path(Some(path.clone()));
        let mut b = backend();
        app.setup(&mut b);

        app.run_command_id(menu::KEYMAP_TOGGLE, &mut b);
        assert_eq!(
            app.view().keymap,
            Keymap::Vim,
            "a write failure must not stop the switch"
        );

        let _ = std::fs::remove_dir_all(&path);
    }

    /// A `CalcApp` on the sample workbook with the vim keymap active.
    fn vim_app() -> (CalcApp, TuiBackend) {
        let mut app = CalcApp::with_sample().unwrap();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        (app, b)
    }

    fn vim_keys(app: &mut CalcApp, b: &mut TuiBackend, keys: &str) {
        for c in keys.chars() {
            app.handle(
                UiEvent::KeyPressed {
                    key: Key::Char(c),
                    modifiers: Modifiers::default(),
                    repeat: false,
                },
                b,
            );
        }
    }

    fn vim_ctrl(app: &mut CalcApp, b: &mut TuiBackend, c: char) {
        app.handle(
            UiEvent::KeyPressed {
                key: Key::Char(c),
                modifiers: Modifiers {
                    ctrl: true,
                    ..Modifiers::default()
                },
                repeat: false,
            },
            b,
        );
    }

    /// `hjkl` with counts move the cursor, and a letter vim doesn't map
    /// never opens a cell edit in normal mode.
    #[test]
    fn vim_counts_move_and_letters_never_start_an_edit() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "5j");
        assert_eq!(app.cursor().a1(), "A6");
        vim_keys(&mut app, &mut b, "2lk");
        assert_eq!(app.cursor().a1(), "C5");
        // `z`/`n` are unmapped; `x`/`q`/`v` are commands of their own
        // (see `crate::vim`'s module doc).
        vim_keys(&mut app, &mut b, "zn");
        assert!(
            app.grid.editing.is_none(),
            "normal mode never types into a cell"
        );
        assert_eq!(app.cell_input("C5"), "");
        vim_keys(&mut app, &mut b, "3");
        assert_eq!(app.view().vim_pending, "3", "a half-typed count shows");
        vim_keys(&mut app, &mut b, "h");
        assert_eq!(app.cursor().a1(), "A5");
        assert_eq!(app.view().vim_pending, "");
    }

    /// The Excel keymap is untouched: a plain `j` still starts typing.
    #[test]
    fn excel_keymap_still_types_letters_into_the_cell() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        vim_keys(&mut app, &mut b, "j");
        assert!(app.grid.editing.is_some());
        assert_eq!(app.view().vim_pending, "");
    }

    /// `G` lands on the last used row, `gg` back on row 1; both go on
    /// the jumplist, so `Ctrl-o` and `Ctrl-i` (Tab) walk back and forth.
    #[test]
    fn vim_g_and_gg_and_the_jumplist() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "lG");
        let bottom = app.cursor();
        assert!(
            bottom.row > 7,
            "G goes to the last used row, got {}",
            bottom.a1()
        );
        assert_eq!(bottom.col, 1, "G keeps the column");
        vim_keys(&mut app, &mut b, "gg");
        assert_eq!(app.cursor().a1(), "B1");
        vim_keys(&mut app, &mut b, "4G");
        assert_eq!(app.cursor().a1(), "B4");

        vim_ctrl(&mut app, &mut b, 'o');
        assert_eq!(app.cursor().a1(), "B1");
        vim_ctrl(&mut app, &mut b, 'o');
        assert_eq!(app.cursor(), bottom);
        app.handle(key(NamedKey::Tab, Modifiers::default()), &mut b);
        assert_eq!(app.cursor().a1(), "B1");
        vim_ctrl(&mut app, &mut b, 'i');
        assert_eq!(app.cursor().a1(), "B4");
    }

    /// `ma` sets a mark and `'a` returns to it.
    #[test]
    fn vim_marks_round_trip() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "2j3lma");
        vim_keys(&mut app, &mut b, "gg0");
        assert_eq!(app.cursor().a1(), "A1");
        vim_keys(&mut app, &mut b, "'a");
        assert_eq!(app.cursor().a1(), "D3");
        vim_keys(&mut app, &mut b, "'z");
        assert_eq!(app.view().error.as_deref(), Some("Mark not set: z"));
    }

    /// `:B7` + Enter goes to B7; the half-typed line shows in the status
    /// bar; something that is neither an address nor an ex command
    /// opens the command palette with that text as its query.
    #[test]
    fn vim_command_line_goto() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, ":B7");
        assert_eq!(app.view().vim_pending, ":B7");
        assert_eq!(app.cursor().a1(), "A1");
        app.handle(key(NamedKey::Enter, Modifiers::default()), &mut b);
        assert_eq!(app.cursor().a1(), "B7");
        assert_eq!(app.view().vim_pending, "");
        assert!(app.palette.is_none(), "`:` is vim's command line here");

        vim_keys(&mut app, &mut b, ":3");
        app.handle(key(NamedKey::Enter, Modifiers::default()), &mut b);
        assert_eq!(app.cursor().a1(), "B3");

        vim_keys(&mut app, &mut b, ":nope");
        app.handle(key(NamedKey::Enter, Modifiers::default()), &mut b);
        assert_eq!(app.cursor().a1(), "B3");
        assert_eq!(
            app.palette.as_ref().map(|p| p.query()),
            Some("nope"),
            "unrecognised text goes to the palette as its query"
        );
    }

    /// `gd` on `=SUM(B2:B3)` jumps to B2.
    #[test]
    fn vim_gd_jumps_to_the_first_precedent() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, ":B4");
        app.handle(key(NamedKey::Enter, Modifiers::default()), &mut b);
        vim_keys(&mut app, &mut b, "gd");
        assert_eq!(app.cursor().a1(), "B2");
        vim_ctrl(&mut app, &mut b, 'o');
        assert_eq!(app.cursor().a1(), "B4", "gd goes on the jumplist");
        vim_keys(&mut app, &mut b, "kkgd");
        assert_eq!(app.view().error.as_deref(), Some("No precedents for B2"));
    }

    /// `0`, `^`, `$`, `w`, `b` and `f`/`;` within the sample's first row.
    #[test]
    fn vim_row_motions_over_real_data() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "w");
        assert_eq!(app.cursor().a1(), "B1");
        vim_keys(&mut app, &mut b, "w");
        assert_eq!(app.cursor().a1(), "D1", "C1 is empty");
        vim_keys(&mut app, &mut b, "b0");
        assert_eq!(app.cursor().a1(), "A1");
        vim_keys(&mut app, &mut b, "fd");
        assert_eq!(
            app.cursor().a1(),
            "E1",
            "first cell right of A1 starting with d"
        );
        vim_keys(&mut app, &mut b, ",");
        assert_eq!(app.cursor().a1(), "E1", "nothing left of E1 starts with d");
        vim_keys(&mut app, &mut b, "0ft");
        assert_eq!(app.cursor().a1(), "D1");
        vim_keys(&mut app, &mut b, "j^");
        assert_eq!(app.cursor().a1(), "A2");
        vim_keys(&mut app, &mut b, "6j$");
        assert_eq!(app.cursor().a1(), "B8");
    }

    /// `gt`/`gT` step through sheets, and `{count}gt` picks one by
    /// number; a mark on another sheet switches back to it.
    #[test]
    fn vim_sheet_switching_and_cross_sheet_marks() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "jma");
        app.execute("home.insertSheet", json!({"name": "Data"}))
            .unwrap();
        app.activate_sheet(0).unwrap();
        vim_keys(&mut app, &mut b, "gt");
        assert_eq!(app.active_sheet_index(), 1);
        vim_keys(&mut app, &mut b, "gT");
        assert_eq!(app.active_sheet_index(), 0);
        vim_keys(&mut app, &mut b, "2gt");
        assert_eq!(app.active_sheet_index(), 1);
        vim_keys(&mut app, &mut b, "'a");
        assert_eq!(app.active_sheet_index(), 0);
        assert_eq!(app.cursor().a1(), "A2");
    }

    /// `Ctrl-d` moves half a screen down and scrolls with it; `Ctrl-u`
    /// comes back. `Ctrl-f` under vim is a page, not Find.
    #[test]
    fn vim_ctrl_paging_wins_over_excel_chords() {
        let (mut app, mut b) = vim_app();
        vim_ctrl(&mut app, &mut b, 'd');
        let after_d = app.cursor().row;
        assert!(after_d > 0);
        vim_ctrl(&mut app, &mut b, 'u');
        assert_eq!(app.cursor().row, 0);
        vim_ctrl(&mut app, &mut b, 'f');
        assert!(app.cursor().row > after_d);
        assert!(
            app.find.is_none(),
            "Ctrl-f pages under vim instead of opening Find"
        );
        assert!(app.grid.row_scroll > 0, "paging scrolls the view");
    }

    /// `H`/`L` land on the top and bottom visible rows.
    #[test]
    fn vim_h_and_l_use_the_visible_rows() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "L");
        let bottom = app.cursor().row;
        assert!(bottom > 0);
        assert_eq!(app.grid.row_scroll, 0, "L never scrolls");
        vim_keys(&mut app, &mut b, "H");
        assert_eq!(app.cursor().row, 0);
        vim_keys(&mut app, &mut b, "M");
        assert_eq!(app.cursor().row, bottom / 2);
    }

    /// `x` clears the cursor cell in place — no row/column shift, the
    /// other cells around it keep their own positions.
    #[test]
    fn vim_x_clears_the_cursor_cell_only() {
        let (mut app, mut b) = vim_app();
        assert_eq!(app.cell_input("A1"), "Item");
        vim_keys(&mut app, &mut b, "x");
        assert_eq!(app.cell_input("A1"), "");
        assert_eq!(app.cell_input("B1"), "Cost", "x never shifts a neighbor");
    }

    /// `dd` is a structural delete: the row disappears and every row
    /// below it shifts up, not just the cursor cell's own content.
    #[test]
    fn vim_dd_deletes_the_row_with_shift() {
        let (mut app, mut b) = vim_app();
        // Cursor starts on A1 ("Item"/"Cost"); A2 is "Hosting".
        assert_eq!(app.cell_input("A2"), "Hosting");
        vim_keys(&mut app, &mut b, "jdd");
        assert_eq!(
            app.cell_input("A2"),
            "Domains",
            "the row below should have shifted up into A2"
        );
    }

    /// `dc` is `dd`'s column-wise twin: the column disappears and every
    /// column to its right shifts left.
    #[test]
    fn vim_dc_deletes_the_column_with_shift() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "dc");
        assert_eq!(
            app.cell_input("A1"),
            "Cost",
            "column B should have shifted left into A"
        );
    }

    /// `dc`'s own deleted column lands in a register exactly like
    /// `dd`'s row does, so `p` can paste a column back — the
    /// `Axis::Cols` half of `Self::vim_paste`, not just `Axis::Rows`.
    #[test]
    fn vim_dc_and_p_paste_a_column_back() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "dc");
        assert_eq!(app.cell_input("A1"), "Cost");
        vim_keys(&mut app, &mut b, "p");
        assert_eq!(
            app.cell_input("B1"),
            "Item",
            "p should have pasted the deleted column back, right of the cursor"
        );
        assert_eq!(
            app.cell_input("A1"),
            "Cost",
            "the column p inserted after should keep its own content"
        );
    }

    /// `yy`/`p` round-trip a row's own formula with the engine's own
    /// relative-reference adjustment, the same as Excel-mode Ctrl+C/
    /// Ctrl+V — because the unnamed register mirrors onto the engine's
    /// clipboard (`crate::vim`'s module doc).
    #[test]
    fn vim_yy_and_p_adjust_formula_references() {
        let (mut app, mut b) = vim_app();
        app.set_cell("A10", "=A1").unwrap();
        app.go_to_cell((9, 0), &b); // A10
        vim_keys(&mut app, &mut b, "yyp");
        assert_eq!(
            app.cell_input("A11"),
            "=A2",
            "pasting one row down should shift the formula's reference"
        );
    }

    /// A named register's paste writes its formula back unadjusted —
    /// the documented limitation in `crate::vim`'s module doc, not a
    /// bug.
    #[test]
    fn vim_named_register_paste_does_not_adjust_formulas() {
        let (mut app, mut b) = vim_app();
        app.set_cell("A10", "=A1").unwrap();
        app.go_to_cell((9, 0), &b); // A10
        vim_keys(&mut app, &mut b, "\"ayy");
        vim_keys(&mut app, &mut b, "\"ap");
        assert_eq!(
            app.cell_input("A11"),
            "=A1",
            "a named register's paste keeps the formula exactly as captured"
        );
    }

    /// A register's capture/paste still has to work when the sheet's
    /// used range doesn't start at A1 — `sheet.read` clips a whole-row
    /// request down to the used range (gridcraft's `cmd/inspect.rs`),
    /// so a naive capture lands its data at the wrong column on paste.
    /// Data starting at column B, not A, is exactly the shape the
    /// review that drove this test found broken.
    #[test]
    fn vim_named_register_paste_lands_at_the_used_ranges_own_column() {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        for (cell, input) in [("B2", "b2"), ("C2", "c2"), ("D2", "d2")] {
            app.set_cell(cell, input).unwrap();
        }
        app.go_to_cell((1, 1), &b); // B2
        vim_keys(&mut app, &mut b, "\"ayy");
        app.go_to_cell((5, 0), &b); // A6, well below the data
        vim_keys(&mut app, &mut b, "\"ap");
        assert_eq!(
            app.cell_input("A7"),
            "",
            "the pasted row must not spill into column A, which the \
             capture never actually read"
        );
        assert_eq!(app.cell_input("B7"), "b2");
        assert_eq!(app.cell_input("C7"), "c2");
        assert_eq!(app.cell_input("D7"), "d2");
    }

    /// `3dd` deletes — and so must restore — exactly 3 rows even when
    /// the used range only covers the first of them, which clips
    /// `sheet.read`'s own `values` down to a single captured line. The
    /// restore's own row count has to come from the request `3dd` made,
    /// not from how many of those lines `sheet.read` handed back.
    #[test]
    fn vim_delete_lines_pastes_back_the_full_count_past_the_used_range() {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        app.set_cell("B2", "orig").unwrap();
        app.go_to_cell((1, 1), &b); // B2; only row 2 is in the used range
        vim_keys(&mut app, &mut b, "3dd");
        assert_eq!(app.cell_input("B2"), "", "the 3 rows should be gone");
        // A marker placed only now, after the capture, so it plays no
        // part in what `sheet.read` considered the used range at
        // capture time — it exists purely to measure how many rows `p`
        // actually inserts below the cursor.
        app.set_cell("A20", "marker").unwrap();
        vim_keys(&mut app, &mut b, "p");
        assert_eq!(
            app.cell_input("A23"),
            "marker",
            "p must insert all 3 captured rows, pushing the marker down \
             by 3, not by however many of them had real data"
        );
        assert_eq!(app.cell_input("A20"), "");
    }

    /// `c` clears the cursor cell and opens it for editing; committing
    /// the edit writes the typed text, and `.` replays that same text
    /// onto wherever the cursor is now.
    #[test]
    fn vim_c_opens_an_edit_and_dot_repeats_the_typed_text() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "c");
        assert!(app.grid.editing.is_some());
        assert_eq!(app.cell_input("A1"), "", "c should have cleared A1 first");
        vim_keys(&mut app, &mut b, "Hi");
        app.handle(
            UiEvent::KeyPressed {
                key: Key::Named(NamedKey::Enter),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            &mut b,
        );
        assert_eq!(app.cell_input("A1"), "Hi");
        // Enter also moves the cursor down a row, same as a plain
        // spreadsheet's own Enter (`CellEditMode::Enter`'s own doc) —
        // the cursor is on A2 here, not A1.
        vim_keys(&mut app, &mut b, "l."); // move to B2, repeat the change
        assert_eq!(app.cell_input("B2"), "Hi");
    }

    /// `i`/`I` edit the cursor cell with its content kept and the caret
    /// at the start, `a`/`A` with the caret at the end — nothing is
    /// cleared, and a visual selection leaves the keys alone.
    #[test]
    fn vim_insert_and_append_keep_the_cell_content() {
        for (keys, want) in [
            ("iX", "XItem"),
            ("IX", "XItem"),
            ("aX", "ItemX"),
            ("AX", "ItemX"),
        ] {
            let (mut app, mut b) = vim_app();
            assert_eq!(app.cell_input("A1"), "Item");
            vim_keys(&mut app, &mut b, keys);
            assert!(app.grid.editing.is_some(), "{keys} should open an edit");
            app.handle(
                UiEvent::KeyPressed {
                    key: Key::Named(NamedKey::Enter),
                    modifiers: Modifiers::default(),
                    repeat: false,
                },
                &mut b,
            );
            assert_eq!(app.cell_input("A1"), want, "after {keys}");
        }
    }

    /// `o`/`O` insert a blank row below/above the cursor row and move
    /// the cursor onto it — never opening an edit (`crate::vim`'s
    /// module doc).
    #[test]
    fn vim_o_and_capital_o_insert_rows() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "o");
        assert_eq!(app.cursor().a1(), "A2");
        assert_eq!(app.cell_input("A2"), "");
        assert_eq!(
            app.cell_input("A3"),
            "Hosting",
            "the old A2 should have shifted down"
        );
        assert!(app.grid.editing.is_none(), "o never opens an edit");
        vim_keys(&mut app, &mut b, "O");
        assert_eq!(app.cursor().a1(), "A2");
        assert_eq!(app.cell_input("A3"), "");
    }

    /// `u`/`Ctrl-r` run the engine's own undo/redo.
    #[test]
    fn vim_u_and_ctrl_r_undo_and_redo() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "x");
        assert_eq!(app.cell_input("A1"), "");
        vim_keys(&mut app, &mut b, "u");
        assert_eq!(app.cell_input("A1"), "Item", "u should undo the clear");
        vim_ctrl(&mut app, &mut b, 'r');
        assert_eq!(app.cell_input("A1"), "", "Ctrl-r should redo it");
    }

    /// `Ctrl-a`/`Ctrl-x` bump a numeric cell by a count, and `.`
    /// replays the same bump (substituting a fresh count when given).
    #[test]
    fn vim_ctrl_a_and_ctrl_x_bump_numbers_and_dot_repeats() {
        let (mut app, mut b) = vim_app();
        app.go_to_cell((2, 1), &b); // B3, "9"
        vim_ctrl(&mut app, &mut b, 'a');
        assert_eq!(app.cell_input("B3"), "10");
        vim_keys(&mut app, &mut b, ".");
        assert_eq!(app.cell_input("B3"), "11");
        vim_keys(&mut app, &mut b, "5.");
        assert_eq!(
            app.cell_input("B3"),
            "16",
            "a fresh count before `.` should override the recorded one"
        );
        vim_ctrl(&mut app, &mut b, 'x');
        assert_eq!(app.cell_input("B3"), "15");
    }

    /// `q`/`@` record and replay raw keystrokes — including a `c` edit,
    /// which only `CalcApp::handle`'s own top-level capture sees (not
    /// `VimState::feed` alone, since those keystrokes never reach it).
    #[test]
    fn vim_macro_records_and_replays_a_cell_edit() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "qa"); // start recording into "a
        vim_keys(&mut app, &mut b, "cHi");
        app.handle(
            UiEvent::KeyPressed {
                key: Key::Named(NamedKey::Enter),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            &mut b,
        );
        vim_keys(&mut app, &mut b, "l"); // move right, still recording
        vim_keys(&mut app, &mut b, "q"); // stop
        assert_eq!(app.cell_input("A1"), "Hi");
        // Enter also moves the cursor down a row (same as
        // `vim_c_opens_an_edit_and_dot_repeats_the_typed_text`), so `l`
        // lands on B2, not B1.
        assert_eq!(app.cursor().a1(), "B2");

        vim_keys(&mut app, &mut b, "@a");
        assert_eq!(
            app.cell_input("B2"),
            "Hi",
            "replaying the macro should redo the same cell edit at the new cursor"
        );
        assert_eq!(app.cursor().a1(), "C3");
    }

    /// `v` opens a cell-range visual selection on the cursor cell alone
    /// (reading `VISUAL` even with nothing yet extended), and `jl`
    /// widens it by moving the cursor while the anchor holds.
    #[test]
    fn vim_v_opens_char_visual_and_motions_extend_it() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "v");
        assert!(app.view().selection_is_range, "v opens VISUAL immediately");
        assert_eq!(app.grid.selection_bounds(), (0, 0, 0, 0));
        vim_keys(&mut app, &mut b, "jjl");
        assert_eq!(app.grid.selection_bounds(), (0, 0, 2, 1));
        assert_eq!(app.cursor().a1(), "B3");
        assert_eq!(app.view().selection_label, "A1:B3");
    }

    /// `V` widens a char selection to span every column of the selected
    /// rows; switching to `V` mid-selection re-shapes it in place.
    #[test]
    fn vim_capital_v_selects_whole_rows() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "jlvV");
        let (top, left, bottom, right) = app.grid.selection_bounds();
        assert_eq!((top, bottom), (1, 1), "still just row 2");
        assert_eq!((left, right), (0, app.grid.col_count - 1));
        vim_keys(&mut app, &mut b, "j");
        assert_eq!(app.grid.selection_bounds().2, 2, "j extends the rows");
    }

    /// `Ctrl-v` and `gV` both widen to every row of the selected
    /// columns.
    #[test]
    fn vim_ctrl_v_and_g_v_select_whole_columns() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "l");
        vim_ctrl(&mut app, &mut b, 'v');
        let (top, left, bottom, right) = app.grid.selection_bounds();
        assert_eq!((left, right), (1, 1), "still just column B");
        assert_eq!((top, bottom), (0, app.grid.row_count - 1));

        app.handle(key(NamedKey::Escape, Modifiers::default()), &mut b);
        assert!(!app.view().selection_is_range, "Escape closed it");

        vim_keys(&mut app, &mut b, "gV");
        assert_eq!(
            app.grid.selection_bounds(),
            (0, 1, app.grid.row_count - 1, 1),
            "gV opens the same whole-column shape directly, with no `v` first"
        );
    }

    /// `gV` widens the selection to every row of column A without
    /// moving the real cursor or scrolling the view there — `CellGrid`
    /// only has one `cursor` field, reused as the widened selection's
    /// far corner (`row_count - 1`), so painting it naively would both
    /// jump `app.cursor()` to the sheet's last row and scroll
    /// `row_scroll` all the way down. `j` then moves the real,
    /// unwidened position vim.rs/app.rs track alongside it
    /// (`VimState::logical`'s own doc), even though the rendered
    /// selection — already every row — doesn't visibly change.
    #[test]
    fn vim_g_v_tracks_the_real_cursor_instead_of_the_widened_corner() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "gV");
        assert_eq!(app.cursor().a1(), "A1", "gV never moves the real cursor");
        assert_eq!(app.grid.row_scroll, 0, "gV never scrolls to the far edge");
        assert_eq!(
            app.grid.selection_bounds(),
            (0, 0, app.grid.row_count - 1, 0),
            "the selection itself still spans every row of column A"
        );

        vim_keys(&mut app, &mut b, "j");
        assert_eq!(app.cursor().a1(), "A2", "j moves the real position");
        assert_eq!(app.grid.row_scroll, 0, "j never scrolls either");
        assert_eq!(
            app.grid.selection_bounds(),
            (0, 0, app.grid.row_count - 1, 0),
            "still every row — j doesn't change which columns are selected"
        );

        app.handle(key(NamedKey::Escape, Modifiers::default()), &mut b);
        assert_eq!(
            app.cursor().a1(),
            "A2",
            "closing the selection keeps the real position, not the widened corner"
        );
    }

    /// `V` has the same real-cursor tracking as `gV`/`Ctrl-v`, across
    /// columns instead of rows: widening never scrolls `col_scroll`
    /// to the sheet's last column, and `l` moves the real column `h`/`l`
    /// would otherwise be stuck re-widening back to the edge every
    /// time.
    #[test]
    fn vim_capital_v_tracks_the_real_cursor_instead_of_the_widened_corner() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "V");
        assert_eq!(app.cursor().a1(), "A1", "V never moves the real cursor");
        assert_eq!(app.grid.col_scroll, 0, "V never scrolls to the far edge");

        vim_keys(&mut app, &mut b, "l");
        assert_eq!(app.cursor().a1(), "B1", "l moves the real column");
        assert_eq!(app.grid.col_scroll, 0, "l never scrolls either");
        assert_eq!(
            app.grid.selection_bounds(),
            (0, 0, 0, app.grid.col_count - 1),
            "still every column — l doesn't change which rows are selected"
        );
    }

    /// `o` swaps which corner the cursor sits on without closing the
    /// selection.
    #[test]
    fn vim_o_swaps_corners() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "v");
        vim_keys(&mut app, &mut b, "jjl");
        assert_eq!(app.cursor().a1(), "B3");
        vim_keys(&mut app, &mut b, "o");
        assert_eq!(app.cursor().a1(), "A1", "o swaps to the other corner");
        assert_eq!(
            app.grid.selection_bounds(),
            (0, 0, 2, 1),
            "the selection itself is unchanged"
        );
        assert!(
            app.view().selection_is_range,
            "o never closes the selection"
        );
    }

    /// Escape closes a visual selection, touching no cell.
    #[test]
    fn vim_escape_closes_visual_without_an_operator() {
        let (mut app, mut b) = vim_app();
        app.set_cell("A1", "keep").unwrap();
        vim_keys(&mut app, &mut b, "v");
        vim_keys(&mut app, &mut b, "jl");
        app.handle(key(NamedKey::Escape, Modifiers::default()), &mut b);
        assert!(!app.view().selection_is_range);
        assert_eq!(
            app.grid.selection_bounds(),
            (1, 1, 1, 1),
            "collapsed to the cursor cell"
        );
        assert_eq!(app.cell_input("A1"), "keep");
    }

    /// `y` copies the selection's text without clearing it, and closes
    /// the selection on the cell it started from.
    #[test]
    fn vim_y_yanks_without_clearing() {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        app.set_cell("A1", "one").unwrap();
        app.set_cell("B1", "two").unwrap();

        vim_keys(&mut app, &mut b, "v");
        vim_keys(&mut app, &mut b, "l");
        vim_keys(&mut app, &mut b, "y");

        assert!(!app.view().selection_is_range, "y closes the selection");
        assert_eq!(app.cursor().a1(), "A1");
        assert_eq!(app.cell_input("A1"), "one");
        assert_eq!(app.cell_input("B1"), "two");

        // The engine's own clipboard is armed: pasting elsewhere lands
        // the same two cells.
        app.execute("edit.paste", json!({ "at": "A3" })).unwrap();
        assert_eq!(app.cell_input("A3"), "one");
        assert_eq!(app.cell_input("B3"), "two");
    }

    /// `d` and `x` both clear every cell in the selection and land the
    /// cursor on its top-left corner.
    #[test]
    fn vim_d_and_x_clear_the_selection() {
        for op in ["d", "x"] {
            let mut app = CalcApp::new();
            app.set_keymap(Keymap::Vim);
            let mut b = backend();
            app.setup(&mut b);
            app.set_cell("A1", "one").unwrap();
            app.set_cell("B1", "two").unwrap();

            vim_keys(&mut app, &mut b, "v");
            vim_keys(&mut app, &mut b, "l");
            vim_keys(&mut app, &mut b, op);

            assert_eq!(app.cell_input("A1"), "", "{op} should clear A1");
            assert_eq!(app.cell_input("B1"), "", "{op} should clear B1");
            assert!(!app.view().selection_is_range);
            assert_eq!(app.cursor().a1(), "A1");
        }
    }

    /// `c` clears the selection and opens an edit on its top-left cell.
    #[test]
    fn vim_c_clears_and_starts_editing() {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        app.set_cell("A1", "one").unwrap();

        vim_keys(&mut app, &mut b, "v");
        vim_keys(&mut app, &mut b, "c");

        assert_eq!(app.cell_input("A1"), "");
        assert!(app.grid.editing.is_some(), "c should open an edit");
        assert_eq!(app.mode(), Mode::Edit);
    }

    /// `~` swaps upper/lower case in every selected cell's plain text,
    /// leaving a formula cell's formula untouched.
    #[test]
    fn vim_tilde_toggles_case_and_skips_formulas() {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        app.set_cell("A1", "Hello").unwrap();
        app.set_cell("B1", "=1+1").unwrap();

        vim_keys(&mut app, &mut b, "v");
        vim_keys(&mut app, &mut b, "l");
        vim_keys(&mut app, &mut b, "~");

        assert_eq!(app.cell_input("A1"), "hELLO");
        assert_eq!(app.cell_input("B1"), "=1+1", "a formula is never rewritten");
        assert_eq!(app.cell_text("B1"), "2");
    }

    /// `>` fills the selection right from its left column, Excel's own
    /// Fill Right.
    #[test]
    fn vim_greater_than_fills_right() {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        app.set_cell("A1", "5").unwrap();

        vim_keys(&mut app, &mut b, "v");
        vim_keys(&mut app, &mut b, "ll");
        vim_keys(&mut app, &mut b, ">");

        assert_eq!(app.cell_text("B1"), "5");
        assert_eq!(app.cell_text("C1"), "5");
    }

    /// `:` from a visual selection pre-fills `'<,'>`, shown in the
    /// status bar, and the selection closes once the line executes.
    #[test]
    fn vim_colon_from_visual_prefills_and_closes_on_execute() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "vj");
        assert!(app.view().selection_is_range);
        vim_keys(&mut app, &mut b, ":");
        assert_eq!(app.view().vim_pending, ":'<,'>");
        vim_keys(&mut app, &mut b, "B7");
        app.handle(key(NamedKey::Enter, Modifiers::default()), &mut b);
        assert_eq!(app.cursor().a1(), "B7", "'<,'>B7 still resolves as B7");
        assert!(
            !app.view().selection_is_range,
            "executing closes the selection"
        );
    }

    /// The status bar's selection summary stays live while a visual
    /// selection grows, same as a Shift+arrow range under Excel's
    /// keymap.
    #[test]
    fn vim_visual_selection_keeps_the_live_stats() {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        app.set_cell("A1", "10").unwrap();
        app.set_cell("A2", "20").unwrap();

        vim_keys(&mut app, &mut b, "v");
        assert_eq!(
            app.view().selection_stats,
            "Average: 10   Count: 1   Sum: 10"
        );
        vim_keys(&mut app, &mut b, "j");
        assert_eq!(
            app.view().selection_stats,
            "Average: 15   Count: 2   Sum: 30"
        );
    }

    /// A blank vim-keymap app with `cells` filled in.
    fn vim_blank_app(cells: &[(&str, &str)]) -> (CalcApp, TuiBackend) {
        let mut app = CalcApp::new();
        app.set_keymap(Keymap::Vim);
        let mut b = backend();
        app.setup(&mut b);
        for (cell, input) in cells {
            app.set_cell(cell, input).unwrap();
        }
        (app, b)
    }

    /// `vly` fills the unnamed register with the block of cells, so `P`
    /// puts it back at the cursor and `p` one column right of it,
    /// overwriting rather than inserting.
    #[test]
    fn vim_visual_yank_fills_the_unnamed_register_for_p() {
        let (mut app, mut b) = vim_blank_app(&[("A1", "one"), ("B1", "two")]);
        vim_keys(&mut app, &mut b, "vly");
        app.go_to_cell((3, 0), &b); // A4
        vim_keys(&mut app, &mut b, "P");
        assert_eq!(app.cell_input("A4"), "one");
        assert_eq!(app.cell_input("B4"), "two");
        app.go_to_cell((5, 0), &b); // A6
        vim_keys(&mut app, &mut b, "p");
        assert_eq!(app.cell_input("A6"), "", "p puts right of the cursor");
        assert_eq!(app.cell_input("B6"), "one");
        assert_eq!(app.cell_input("C6"), "two");
        assert_eq!(app.cell_input("A7"), "", "a cell block inserts no rows");
    }

    /// `vld` clears the cells in place and keeps what it cleared in the
    /// unnamed register, so `P` restores it.
    #[test]
    fn vim_visual_delete_then_p_restores_the_cells() {
        let (mut app, mut b) = vim_blank_app(&[("A1", "one"), ("B1", "two"), ("A2", "below")]);
        vim_keys(&mut app, &mut b, "vld");
        assert_eq!(app.cell_input("A1"), "");
        assert_eq!(app.cell_input("B1"), "");
        assert_eq!(
            app.cell_input("A2"),
            "below",
            "a v-delete never shifts rows"
        );
        vim_keys(&mut app, &mut b, "P");
        assert_eq!(app.cell_input("A1"), "one");
        assert_eq!(app.cell_input("B1"), "two");
    }

    /// `"a` before a visual `y` fills that named register, leaving the
    /// unnamed one alone.
    #[test]
    fn vim_visual_yank_into_a_named_register() {
        let (mut app, mut b) = vim_blank_app(&[("A1", "one"), ("A2", "two")]);
        vim_keys(&mut app, &mut b, "vj\"ay");
        assert!(app.vim.register(vim::DEFAULT_REGISTER).is_none());
        app.go_to_cell((0, 2), &b); // C1
        vim_keys(&mut app, &mut b, "\"aP");
        assert_eq!(app.cell_input("C1"), "one");
        assert_eq!(app.cell_input("C2"), "two");
    }

    /// `Vjd` deletes the selected rows structurally, like `2dd`, and `P`
    /// puts them back as rows.
    #[test]
    fn vim_capital_v_delete_removes_rows_and_p_restores_them() {
        let (mut app, mut b) = vim_app();
        // A1 "Item", A2 "Hosting", A3 "Domains"; the next row moves up.
        let a4 = app.cell_input("A4");
        vim_keys(&mut app, &mut b, "jVjd");
        assert_eq!(
            app.cell_input("A2"),
            a4,
            "rows 2-3 are gone, row 4 moved up"
        );
        assert!(!app.view().selection_is_range);
        vim_keys(&mut app, &mut b, "P");
        assert_eq!(app.cell_input("A2"), "Hosting");
        assert_eq!(app.cell_input("A3"), "Domains");
        assert_eq!(app.cell_input("A4"), a4);
    }

    /// `gVy` yanks whole columns, so `p` inserts them as a column right
    /// of the cursor.
    #[test]
    fn vim_g_v_yank_then_p_inserts_a_column() {
        let (mut app, mut b) = vim_blank_app(&[("A1", "a1"), ("A2", "a2"), ("B1", "b1")]);
        vim_keys(&mut app, &mut b, "gVy");
        assert_eq!(app.cursor().a1(), "A1");
        assert_eq!(app.grid.row_scroll, 0);
        vim_keys(&mut app, &mut b, "p");
        assert_eq!(app.cell_input("B1"), "a1");
        assert_eq!(app.cell_input("B2"), "a2");
        assert_eq!(app.cell_input("C1"), "b1", "the old column B shifted right");
    }

    /// `gV~` only rewrites the cells that hold data, not all of the
    /// column's rows.
    #[test]
    fn vim_g_v_tilde_toggles_the_used_part_of_the_column() {
        let (mut app, mut b) = vim_blank_app(&[("A1", "Abc"), ("A3", "dEF"), ("B1", "Keep")]);
        vim_keys(&mut app, &mut b, "gV~");
        assert_eq!(app.cell_input("A1"), "aBC");
        assert_eq!(app.cell_input("A2"), "");
        assert_eq!(app.cell_input("A3"), "Def");
        assert_eq!(app.cell_input("B1"), "Keep");
    }

    /// A jump that collapses the selection (`'a` back to a mark) closes
    /// visual mode with it, so the badge stops reading VISUAL and the
    /// next motion is a plain move.
    #[test]
    fn vim_a_jump_closes_visual_mode() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "ma");
        vim_keys(&mut app, &mut b, "jvl");
        assert!(app.view().selection_is_range);
        vim_keys(&mut app, &mut b, "'a");
        assert_eq!(app.cursor().a1(), "A1");
        assert!(!app.view().selection_is_range, "the jump closed VISUAL");
        vim_keys(&mut app, &mut b, "j");
        assert_eq!(app.grid.selection_bounds(), (1, 0, 1, 0));
    }

    /// Type `:` + `line` + Enter, returning Enter's own reaction.
    fn vim_ex(app: &mut CalcApp, b: &mut TuiBackend, line: &str) -> Reaction {
        vim_keys(app, b, &format!(":{line}"));
        app.handle(
            UiEvent::KeyPressed {
                key: Key::Named(NamedKey::Enter),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            b,
        )
    }

    /// `:q!` exits even with unsaved changes; `:q` goes through the
    /// same unsaved-changes prompt as the Quit menu item.
    #[test]
    fn vim_ex_quit_and_force_quit() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "x"); // make the book dirty
        assert!(app.is_dirty());
        let reaction = vim_ex(&mut app, &mut b, "q");
        assert!(!matches!(reaction, Reaction::Exit), "got {reaction:?}");
        assert!(app.quit_dialog.is_some(), ":q should prompt to save");
        app.quit_dialog = None;
        let reaction = vim_ex(&mut app, &mut b, "q!");
        assert!(matches!(reaction, Reaction::Exit), "got {reaction:?}");
    }

    /// `:w path` saves to `path` (`file.saveAs`) and `:e path` reopens
    /// it (`file.open`).
    #[test]
    fn vim_ex_write_and_edit_round_trip_a_file() {
        let dir = std::env::temp_dir().join(format!("quadracalc-vim-ex-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("book.xlsx");
        let path_str = path.to_str().unwrap().to_string();

        let (mut app, mut b) = vim_app();
        app.set_recent_store_path(None);
        vim_keys(&mut app, &mut b, "x"); // clear A1
        vim_ex(&mut app, &mut b, &format!("w {path_str}"));
        assert!(app.error.is_none(), "{:?}", app.error);
        assert!(path.exists(), ":w path should have written the file");
        assert!(!app.is_dirty());

        let (mut other, mut b2) = vim_app();
        other.set_recent_store_path(None);
        assert_eq!(other.cell_input("A1"), "Item");
        vim_ex(&mut other, &mut b2, &format!("e {path_str}"));
        assert!(other.error.is_none(), "{:?}", other.error);
        assert_eq!(
            other.cell_input("A1"),
            "",
            ":e path should open the saved book, whose A1 was cleared"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `:set keymap=excel` switches the session's keymap (and `:` is
    /// then the Excel keymap's own key again); `:undo`/`:redo` run
    /// `edit.undo`/`edit.redo`; a bad `:set` reports an error.
    #[test]
    fn vim_ex_set_keymap_undo_and_redo() {
        let (mut app, mut b) = vim_app();
        vim_keys(&mut app, &mut b, "x");
        assert_eq!(app.cell_input("A1"), "");
        vim_ex(&mut app, &mut b, "undo");
        assert_eq!(app.cell_input("A1"), "Item");
        vim_ex(&mut app, &mut b, "redo");
        assert_eq!(app.cell_input("A1"), "");

        vim_ex(&mut app, &mut b, "set keymap=emacs");
        assert!(app.error.as_deref().unwrap_or("").contains("emacs"));
        assert_eq!(app.keymap, Keymap::Vim);
        vim_ex(&mut app, &mut b, "set keymap=excel");
        assert_eq!(app.keymap, Keymap::Excel);
    }

    /// Type `/`/`?` + `pattern` + Enter, returning Enter's own reaction.
    fn vim_search(app: &mut CalcApp, b: &mut TuiBackend, prefix: char, pattern: &str) -> Reaction {
        vim_keys(app, b, &format!("{prefix}{pattern}"));
        app.handle(
            UiEvent::KeyPressed {
                key: Key::Named(NamedKey::Enter),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            b,
        )
    }

    /// `/Hosting` jumps to A2 (`with_sample`'s own unique row label) and
    /// tints it; `n` with only one match wraps straight back onto it.
    #[test]
    fn vim_slash_search_jumps_and_highlights_the_match() {
        let (mut app, mut b) = vim_app();
        assert_eq!(app.view().vim_pending, "");
        vim_keys(&mut app, &mut b, "/Host");
        assert_eq!(app.view().vim_pending, "/Host");
        vim_keys(&mut app, &mut b, "ing");
        app.handle(
            UiEvent::KeyPressed {
                key: Key::Named(NamedKey::Enter),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            &mut b,
        );
        assert_eq!(app.cursor().a1(), "A2");
        assert!(app.error.is_none(), "{:?}", app.error);
        assert_eq!(app.view().vim_pending, "");
        assert_eq!(app.search_hits, vec![(1, 0)]);
        vim_keys(&mut app, &mut b, "n");
        assert_eq!(app.cursor().a1(), "A2", "the only match wraps onto itself");
    }

    /// `Tier` lives at both A6 and D1 — in reading order D1 (row 0)
    /// comes before A6 (row 5), so `/Tier` from A1 lands on D1 first,
    /// `n` steps on to A6 and wraps back, `N` reverses.
    #[test]
    fn vim_n_and_shift_n_step_through_multiple_matches() {
        let (mut app, mut b) = vim_app();
        vim_search(&mut app, &mut b, '/', "Tier");
        assert_eq!(app.cursor().a1(), "D1");
        vim_keys(&mut app, &mut b, "n");
        assert_eq!(app.cursor().a1(), "A6");
        vim_keys(&mut app, &mut b, "n");
        assert_eq!(app.cursor().a1(), "D1", "n wraps back round");
        vim_keys(&mut app, &mut b, "N");
        assert_eq!(app.cursor().a1(), "A6", "N reverses n's own direction");
    }

    /// How many cells in `grid`'s own loaded window carry `SEARCH_TINT`
    /// — used instead of a fixed `(row, col)` index since the grid
    /// scrolls/freezes columns around whichever cell the cursor just
    /// jumped to (`CellGrid::loaded_col_start`'s own doc).
    fn tinted_cell_count(grid: &CellGrid) -> usize {
        grid.cells
            .iter()
            .flatten()
            .filter(|c| c.style.bg == Some(SEARCH_TINT))
            .count()
    }

    /// `/Tier` tints D1 and A6 (vim's own `'hlsearch'`), but switching
    /// to a fresh, unrelated sheet with `gt` must not carry that tint
    /// onto cells there — real vim's `'hlsearch'` never crosses buffers
    /// either.
    #[test]
    fn vim_search_highlight_does_not_carry_over_to_another_sheet() {
        let (mut app, mut b) = vim_app();
        vim_search(&mut app, &mut b, '/', "Tier");
        assert_eq!(app.cursor().a1(), "D1");
        let grid = app.view().grid.as_ref().unwrap();
        assert_eq!(
            tinted_cell_count(grid),
            2,
            "both D1 and A6 should be tinted on the sheet the search ran on"
        );

        app.execute("home.insertSheet", json!({"name": "Data"}))
            .unwrap();
        app.refresh(&mut b);
        assert_eq!(
            app.active_sheet_index(),
            1,
            "inserting a sheet activates it"
        );
        let grid = app.view().grid.as_ref().unwrap();
        assert_eq!(
            tinted_cell_count(grid),
            0,
            "a sheet the search never ran on must not inherit another sheet's tint"
        );
    }

    /// B4's displayed value is a number, not "SUM" — only its formula
    /// is, so `/SUM` only finds a hit by also checking
    /// `sheet.read {"formulas": true}`, not just the formatted value
    /// `crate::find`'s own Ctrl+F panel would check alone.
    #[test]
    fn vim_slash_search_finds_a_match_that_only_lives_in_a_formula() {
        let (mut app, mut b) = vim_app();
        vim_search(&mut app, &mut b, '/', "SUM");
        assert_eq!(app.cursor().a1(), "B4");
    }

    /// No match at all reports vim's own `E486` and leaves the cursor
    /// put.
    #[test]
    fn vim_slash_search_with_no_match_reports_an_error_and_does_not_move() {
        let (mut app, mut b) = vim_app();
        vim_search(&mut app, &mut b, '/', "zzz");
        assert_eq!(app.cursor().a1(), "A1");
        assert_eq!(app.error.as_deref(), Some("E486: Pattern not found: zzz"));
    }

    /// `*` on A6 ("Tier") jumps to D1, the sheet's other "Tier" — word-
    /// bounded, so it skips over a cell that merely contains "Tier" as
    /// a substring. `#` from there goes back.
    #[test]
    fn vim_star_and_hash_search_the_cursor_cells_own_text() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "A6");
        assert_eq!(app.cursor().a1(), "A6");
        vim_keys(&mut app, &mut b, "*");
        assert_eq!(app.cursor().a1(), "D1");
        vim_keys(&mut app, &mut b, "#");
        assert_eq!(app.cursor().a1(), "A6");
    }

    /// An empty cell has no "word" for `*`/`#` to search for.
    #[test]
    fn vim_star_on_an_empty_cell_reports_e348() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "Z99");
        vim_keys(&mut app, &mut b, "*");
        assert_eq!(app.error.as_deref(), Some("E348: No string under cursor"));
    }

    /// `:copen` opens a keyboard-navigable results list of the last
    /// search's hits; Enter jumps to the selected one and closes it.
    #[test]
    fn vim_copen_opens_a_results_list_and_enter_jumps_to_the_selection() {
        let (mut app, mut b) = vim_app();
        vim_search(&mut app, &mut b, '/', "Tier");
        vim_ex(&mut app, &mut b, "copen");
        let results = app
            .search_results
            .as_ref()
            .expect(":copen should open the list");
        assert_eq!(results.hits, vec![(0, 3), (5, 0)]);
        assert!(results.labels[0].starts_with("D1"));
        vim_keys(&mut app, &mut b, "j");
        app.handle(
            UiEvent::KeyPressed {
                key: Key::Named(NamedKey::Enter),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            &mut b,
        );
        assert!(app.search_results.is_none(), "Enter should close the list");
        assert_eq!(
            app.cursor().a1(),
            "A6",
            "should have jumped to the row `j` selected"
        );
    }

    /// `:copen` with no previous search reports vim's own "no previous
    /// regular expression" error instead of opening an empty list.
    #[test]
    fn vim_copen_with_no_previous_search_reports_an_error() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "copen");
        assert!(app.search_results.is_none());
        assert_eq!(
            app.error.as_deref(),
            Some("E35: No previous regular expression")
        );
    }

    /// A bare command id runs through `run_command_id` (here
    /// `home.insertRows`, pushing A1's "Item" down a row), and any other
    /// text opens the command palette pre-filtered by it.
    #[test]
    fn vim_ex_command_id_and_omnibar() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "home.insertRows");
        assert!(app.error.is_none(), "{:?}", app.error);
        assert_eq!(app.cell_input("A1"), "");
        assert_eq!(app.cell_input("A2"), "Item");

        vim_ex(&mut app, &mut b, "insert row");
        let palette = app.palette.as_ref().expect(":insert row opens the palette");
        assert_eq!(palette.query(), "insert row");
        assert!(
            palette.filtered().iter().any(|e| e.id == "home.insertRows"),
            "the omnibar's query should match the Insert Row command"
        );
    }

    /// #140: `:map` binds a key to a command id, pressing it runs that
    /// command, and `:unmap` clears the binding so the same key goes
    /// back to doing nothing again.
    #[test]
    fn map_runs_a_command_and_unmap_clears_it() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map n <F4> :quadracalc.ribbonVisible");
        assert!(app.error.is_none(), "{:?}", app.error);
        let before = app.resolved_ribbon_visible(&b);

        app.handle(key(NamedKey::F(4), Modifiers::default()), &mut b);
        assert_ne!(
            app.resolved_ribbon_visible(&b),
            before,
            "the mapped key should have run quadracalc.ribbonVisible"
        );

        vim_ex(&mut app, &mut b, "unmap n <F4>");
        assert!(app.error.is_none(), "{:?}", app.error);
        let after_unmap = app.resolved_ribbon_visible(&b);
        app.handle(key(NamedKey::F(4), Modifiers::default()), &mut b);
        assert_eq!(
            app.resolved_ribbon_visible(&b),
            after_unmap,
            "pressing the unmapped key again should do nothing"
        );
    }

    /// `Self::active_map_mode` never consults `self.keymap` — a mapping
    /// defined while `Keymap::Vim` is active fires exactly the same way
    /// once the session switches to `Keymap::Excel`, matching issue
    /// #140's "works in both the Excel and vim keymaps".
    #[test]
    fn a_mapping_fires_under_either_keymap() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map n <F4> :quadracalc.ribbonVisible");
        assert!(app.error.is_none(), "{:?}", app.error);

        app.set_keymap(Keymap::Excel);
        let before = app.resolved_ribbon_visible(&b);
        app.handle(key(NamedKey::F(4), Modifiers::default()), &mut b);
        assert_ne!(
            app.resolved_ribbon_visible(&b),
            before,
            "the mapping should still fire under Keymap::Excel"
        );
    }

    /// `:map`'s error forms (`MappingTable::map_command`'s own, not
    /// reimplemented here): a bad mode letter is reported, and the
    /// table is left unchanged.
    #[test]
    fn map_reports_a_bad_mode_letter_and_adds_nothing() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map z <F4> :quadracalc.ribbonVisible");
        assert!(app.error.is_some());
        assert!(app.mappings.lines().is_empty());
    }

    /// `:map`/`:unmap` persist to `CalcApp::user_mappings_path`
    /// immediately, the same "editing the table is the save action"
    /// reasoning `crate::user_keymaps`'s own module doc gives — the
    /// same immediacy `CalcApp::switch_keymap` follows for its own
    /// settings file.
    #[test]
    fn map_and_unmap_persist_immediately() {
        let (mut app, mut b) = vim_app();
        let path = std::env::temp_dir().join(format!(
            "quadracalc-map-persist-{}-{}.txt",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        app.set_user_mappings_path(Some(path.clone()));

        vim_ex(&mut app, &mut b, "map n <F4> :quadracalc.ribbonVisible");
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.contains("<F4>"), "{saved:?}");

        vim_ex(&mut app, &mut b, "unmap n <F4>");
        let saved = std::fs::read_to_string(&path).unwrap();
        assert!(saved.is_empty(), "{saved:?}");

        let _ = std::fs::remove_file(&path);
    }

    /// A buffered multi-key chord (`jk`) that never completes replays
    /// every one of its own keys through the normal keymap instead of
    /// being dropped — `Self::route_to_user_mappings`'s own
    /// `Resolution::None` arm once `keys.len() > 1`. `j` alone stays
    /// pending (vim's own down motion doesn't fire yet, since it might
    /// still turn into `jk`); typing an unrelated key after it replays
    /// `j` first, moving the cursor down exactly as if this mapping
    /// didn't exist, before the second key runs.
    #[test]
    fn a_chord_prefix_that_never_completes_replays_through_the_keymap() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map n jk :keymap.toggle");
        assert!(app.error.is_none(), "{:?}", app.error);
        let start = app.cursor();

        app.handle(
            UiEvent::KeyPressed {
                key: Key::Char('j'),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            &mut b,
        );
        assert_eq!(app.cursor(), start, "j alone should still be pending");
        assert_eq!(
            app.keymap,
            Keymap::Vim,
            "keymap.toggle shouldn't have run yet"
        );

        app.handle(
            UiEvent::KeyPressed {
                key: Key::Char('l'),
                modifiers: Modifiers::default(),
                repeat: false,
            },
            &mut b,
        );
        assert_eq!(
            app.cursor(),
            Address::new(start.row + 1, start.col + 1),
            "j then l should have replayed as vim's down and right motions"
        );
        assert_eq!(
            app.keymap,
            Keymap::Vim,
            "jk never completed, so keymap.toggle should never have run"
        );
    }

    /// `Self::active_map_mode` reports `MapMode::Command` while vim's
    /// `:` command line is open (`VimState::cmdline_open`), so a
    /// Normal-mode mapping whose lhs happens to be a prefix of what the
    /// user types there — including the very `:unmap` meant to remove
    /// that mapping — lands as plain text in the command line instead
    /// of firing. Review finding on issue #140: without this, `jk`
    /// typed after a bare `:` would complete the chord below and run
    /// `keymap.toggle` instead of ever reaching the command line.
    #[test]
    fn a_normal_mapping_does_not_fire_inside_the_command_line() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map n jk :keymap.toggle");
        assert!(app.error.is_none(), "{:?}", app.error);

        vim_keys(&mut app, &mut b, ":jk");
        assert_eq!(
            app.vim.pending_display(),
            ":jk",
            "jk should have landed as plain text in the command line"
        );
        assert_eq!(
            app.keymap,
            Keymap::Vim,
            "keymap.toggle must not fire while the command line is open"
        );

        // `:unmap` itself must be typeable despite the `n`-mode `jk`
        // mapping still being registered — the exact scenario the
        // review flagged.
        app.handle(key(NamedKey::Escape, Modifiers::default()), &mut b);
        vim_ex(&mut app, &mut b, "unmap n jk");
        assert!(app.error.is_none(), "{:?}", app.error);
        assert!(app.mappings.lines().is_empty());
    }

    fn press(app: &mut CalcApp, b: &mut TuiBackend, named: NamedKey) {
        app.handle(key(named, Modifiers::default()), b);
    }

    fn ctrl_s() -> UiEvent {
        UiEvent::KeyPressed {
            key: Key::Char('s'),
            modifiers: Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
            repeat: false,
        }
    }

    /// `:Keymaps` opens the table as text; deleting a line and `:w`
    /// saves the edit into the live table, and `:q` then closes.
    #[test]
    fn keymaps_buffer_saves_edits_into_the_table() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map n <F4> :quadracalc.ribbonVisible");
        vim_ex(&mut app, &mut b, "Keymaps");
        let buffer = app
            .keymaps_buffer
            .as_ref()
            .expect(":Keymaps opens the buffer");
        assert!(buffer.is_vim());
        assert!(buffer.text().contains("<F4>"), "{:?}", buffer.text());

        vim_keys(&mut app, &mut b, "dd:w");
        press(&mut app, &mut b, NamedKey::Enter);
        assert!(app.error.is_none(), "{:?}", app.error);
        assert!(
            app.mappings.lines().is_empty(),
            "{:?}",
            app.mappings.lines()
        );
        assert!(app.keymaps_buffer.is_some(), ":w keeps the buffer open");

        vim_keys(&mut app, &mut b, ":q");
        press(&mut app, &mut b, NamedKey::Enter);
        assert!(app.keymaps_buffer.is_none(), ":q after a save closes");

        let before = app.resolved_ribbon_visible(&b);
        press(&mut app, &mut b, NamedKey::F(4));
        assert_eq!(app.resolved_ribbon_visible(&b), before);
    }

    /// A bad line in the buffer leaves the live table untouched and
    /// reports which line failed; `:q` then refuses to drop the unsaved
    /// edit, and `:q!` does.
    #[test]
    fn keymaps_buffer_rejects_a_bad_line_and_guards_unsaved_edits() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map n <F4> :quadracalc.ribbonVisible");
        vim_ex(&mut app, &mut b, "Keymaps");
        vim_keys(&mut app, &mut b, "ozz");
        press(&mut app, &mut b, NamedKey::Escape);
        vim_keys(&mut app, &mut b, ":w");
        press(&mut app, &mut b, NamedKey::Enter);
        let error = app.error.clone().expect("a bad line is reported");
        assert!(error.contains("line 2"), "{error}");
        assert_eq!(app.mappings.lines().len(), 1);

        vim_keys(&mut app, &mut b, ":q");
        press(&mut app, &mut b, NamedKey::Enter);
        assert!(app.keymaps_buffer.is_some(), ":q keeps unsaved edits");
        assert!(app.error.as_deref().is_some_and(|e| e.starts_with("E37")));

        vim_keys(&mut app, &mut b, ":q!");
        press(&mut app, &mut b, NamedKey::Enter);
        assert!(app.keymaps_buffer.is_none());
        assert_eq!(app.mappings.lines().len(), 1);
    }

    /// Under the Excel keymap the buffer uses VS Code-style keys: type a
    /// mapping, Ctrl+S saves it, Escape closes, and the mapping fires.
    #[test]
    fn keymaps_buffer_under_excel_saves_with_ctrl_s() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        app.run_command_id(user_keymaps::KEYMAPS_EDIT, &mut b);
        assert!(!app.keymaps_buffer.as_ref().unwrap().is_vim());
        vim_keys(&mut app, &mut b, "n <F4> :quadracalc.ribbonVisible");
        app.handle(ctrl_s(), &mut b);
        assert!(app.error.is_none(), "{:?}", app.error);
        press(&mut app, &mut b, NamedKey::Escape);
        assert!(app.keymaps_buffer.is_none());
        assert_eq!(app.mappings.lines().len(), 1);

        let before = app.resolved_ribbon_visible(&b);
        press(&mut app, &mut b, NamedKey::F(4));
        assert_ne!(app.resolved_ribbon_visible(&b), before);
    }

    /// The command palette runs `map …`/`unmap …` as ex lines, so the
    /// Excel keymap (with no vim `:` command line) can still define and
    /// remove mappings.
    #[test]
    fn the_palette_runs_map_and_unmap_under_excel() {
        let mut app = CalcApp::with_sample().unwrap();
        let mut b = backend();
        app.setup(&mut b);
        app.open_palette(None, &mut b);
        vim_keys(&mut app, &mut b, "map n <F4> :quadracalc.ribbonVisible");
        press(&mut app, &mut b, NamedKey::Enter);
        assert!(app.palette.is_none());
        assert!(app.error.is_none(), "{:?}", app.error);
        assert_eq!(app.mappings.lines().len(), 1);

        app.open_palette(None, &mut b);
        vim_keys(&mut app, &mut b, ":unmap n <F4>");
        press(&mut app, &mut b, NamedKey::Enter);
        assert!(app.error.is_none(), "{:?}", app.error);
        assert!(app.mappings.lines().is_empty());
    }

    /// A mapping never fires inside the `:Keymaps` buffer, so even a
    /// mapping on a plain letter can't stop the user typing there.
    #[test]
    fn mappings_do_not_fire_inside_the_keymaps_buffer() {
        let (mut app, mut b) = vim_app();
        vim_ex(&mut app, &mut b, "map n d :keymap.toggle");
        vim_ex(&mut app, &mut b, "Keymaps");
        vim_keys(&mut app, &mut b, "dd:w");
        press(&mut app, &mut b, NamedKey::Enter);
        assert_eq!(app.keymap, Keymap::Vim);
        assert!(app.mappings.lines().is_empty());
    }
}

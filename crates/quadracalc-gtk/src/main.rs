//! quadracalc in a GTK4 window.
//!
//! `quadracalc-gtk [--mcp] [--sample] [path]` opens `path` (xlsx/ods/csv/…)
//! through GridCraft's `file.open`; with no path argument it starts on a
//! blank workbook, unless `--sample` asks for the built-in demo sheet
//! instead. `--mcp` additionally starts a `quadraui-mcp` server alongside
//! the window — see `quadracalc_core::agent`'s module doc for the three
//! app commands it registers and the transport it binds.

use std::time::Duration;

/// Reverse-DNS app id shared by the GTK application id and the themed
/// window icon name. GTK resolves `with_icon_name` through the freedesktop
/// icon-theme search path (`gtk4::Window::set_icon_name`), so this only
/// shows up once `assets/icons/hicolor/` is installed under an
/// `XDG_DATA_DIRS` icons directory — see `assets/app-icon/README.md`. A
/// plain unpackaged `cargo run` falls back to GTK's generic window icon.
const APP_ID: &str = "io.github.jdonaghy.quadracalc";

fn run_config() -> quadraui::gtk::RunConfig {
    quadraui::gtk::RunConfig::new(APP_ID, "quadracalc").with_icon_name(APP_ID)
}

fn main() -> std::process::ExitCode {
    let args = match quadracalc_core::agent::parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("quadracalc: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };

    let mut app = match quadracalc_core::CalcApp::from_args(&args) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("quadracalc: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    // Opt into the File backstage's "Recent" MRU list — `CalcApp::new`'s
    // own default leaves it disabled, since the library has no way to
    // tell this real run apart from a unit test or fixture; see
    // `CalcApp::set_recent_store_path`'s own doc.
    app.set_recent_store_path(quadracalc_core::CalcApp::default_recent_store_path());
    // Startup keymap setting: read once here, never by `CalcApp` itself
    // — see `CalcApp::set_keymap`'s own doc for why. Default is
    // `Keymap::Excel`. Also opt into `CalcApp::switch_keymap` persisting
    // every later switch (the View menu item, the command palette and
    // `:set keymap=`) right back to the same path.
    let keymap_setting_path = quadracalc_core::CalcApp::default_keymap_setting_path();
    app.set_keymap(quadracalc_core::CalcApp::load_keymap_setting(
        keymap_setting_path.as_deref(),
    ));
    app.set_keymap_setting_path(keymap_setting_path);
    // User key mappings (`:map`/`:unmap`, issue #140): read once here,
    // then opt into `:map`/`:unmap` persisting every change right back
    // to the same path — see `CalcApp::set_user_mappings_path`'s own
    // doc for why that's a separate call from the load above.
    let user_mappings_path = quadracalc_core::CalcApp::default_user_mappings_path();
    app.set_mappings(quadracalc_core::CalcApp::load_user_mappings(
        user_mappings_path.as_deref(),
    ));
    app.set_user_mappings_path(user_mappings_path);

    if !args.mcp {
        return match quadraui::gtk::run_with(app, run_config()) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("quadracalc: {e}");
                std::process::ExitCode::FAILURE
            }
        };
    }

    // Manual runner loop instead of `quadraui::gtk::run` — only this
    // path needs the `ControlHandle` `GtkRunner::attach_control` hands
    // back, the same pattern the TUI and macOS binaries follow (see
    // `quadracalc`'s own `main.rs`) and `quadraui`'s `tui_mcp_demo`
    // example. GTK's control port is serviced automatically on every
    // GLib main-context iteration, so this loop only needs to keep
    // pumping — it doesn't have to drain anything itself.
    let transport = quadracalc_core::agent::mcp_transport();
    eprintln!("quadraui-mcp listening on {transport:?}");
    let mut runner = quadraui::gtk::GtkRunner::new_with(app, run_config());
    let handle = runner.attach_control();
    quadracalc_core::agent::spawn_mcp_server(handle, transport);

    loop {
        match runner.pump(Duration::from_millis(50)) {
            quadraui::gtk::StepOutcome::Continue => {}
            quadraui::gtk::StepOutcome::Exited => break,
            _ => {}
        }
    }
    if runner.smoke_failed() {
        std::process::ExitCode::FAILURE
    } else {
        std::process::ExitCode::SUCCESS
    }
}

//! quadracalc in a native macOS window.
//!
//! `quadracalc-mac [--mcp] [--sample] [path]` opens `path` (xlsx/ods/csv/…)
//! through GridCraft's `file.open`; with no path argument it starts on a
//! blank workbook, unless `--sample` asks for the built-in demo sheet
//! instead. `--mcp` additionally starts a `quadraui-mcp` server alongside
//! the window — see `quadracalc_core::agent`'s module doc for the three
//! app commands it registers and the transport it binds.

/// Dock/app-switcher icon, rendered from `assets/app-icon/quadracalc.svg`
/// onto Apple's 824/1024 icon grid — see that directory's README. Embedded
/// rather than loaded from disk so the icon shows up even when the binary
/// is run from outside the repo (the common case once this is a packaged
/// `.app`), mirroring `RunConfig::with_app_icon`'s own `ImageSource::Bytes`
/// contract. `cfg`-gated alongside `run_config` (its only reader) so a
/// non-macOS build of this crate — `main` below still has a
/// `#[cfg(not(target_os = "macos"))]` fallback — doesn't warn on an unused
/// constant.
#[cfg(target_os = "macos")]
const APP_ICON_PNG: &[u8] = include_bytes!("../../../assets/app-icon/quadracalc-macos-512.png");

#[cfg(target_os = "macos")]
fn run_config() -> quadraui::macos::RunConfig {
    quadraui::macos::RunConfig::new("quadracalc")
        .with_app_icon(quadraui::ImageSource::Bytes(APP_ICON_PNG.to_vec()))
        // The app paints its own title row (undo/redo/save/palette beside
        // the traffic lights); the native traffic lights stay.
        .with_client_side_titlebar(true)
}

#[cfg(target_os = "macos")]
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
    app.set_client_titlebar(true);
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
        return match quadraui::macos::run_with(app, run_config()) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("quadracalc: {e}");
                std::process::ExitCode::FAILURE
            }
        };
    }

    // Manual runner loop instead of `quadraui::macos::run_with` — only
    // this path needs the `ControlHandle` `MacRunner::attach_control`
    // hands back, the same pattern the TUI binary follows (see
    // `quadracalc`'s own `main.rs`) and `quadraui`'s `tui_mcp_demo`
    // example.
    let transport = quadracalc_core::agent::mcp_transport();
    eprintln!("quadraui-mcp listening on {transport:?}");
    let mut runner = quadraui::macos::MacRunner::new_with(app, run_config());
    let handle = runner.attach_control();
    quadracalc_core::agent::spawn_mcp_server(handle, transport);

    loop {
        match runner.pump(std::time::Duration::from_millis(50)) {
            quadraui::macos::StepOutcome::Continue => {}
            quadraui::macos::StepOutcome::Exited => break,
            _ => {}
        }
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(not(target_os = "macos"))]
fn main() -> std::process::ExitCode {
    eprintln!(
        "quadracalc-mac only runs on macOS; use `quadracalc` (terminal) or the build for your platform."
    );
    std::process::ExitCode::FAILURE
}

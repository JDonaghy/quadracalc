//! quadracalc in a native Windows window.
//!
//! `quadracalc-win [--mcp] [--sample] [path]` opens `path` (xlsx/ods/csv/…)
//! through GridCraft's `file.open`; with no path argument it starts on a
//! blank workbook, unless `--sample` asks for the built-in demo sheet
//! instead. `--mcp` additionally starts a `quadraui-mcp` server alongside
//! the window — see `quadracalc_core::agent`'s module doc for the three
//! app commands it registers and the transport it binds.

/// Titlebar/taskbar icon, rendered from `assets/app-icon/quadracalc.svg` —
/// see `assets/app-icon/README.md` for the regeneration commands. Embedded
/// rather than loaded from disk so the icon shows up even when the binary
/// is run from outside the repo, mirroring `quadracalc-mac`'s
/// `APP_ICON_PNG`. A single flat PNG, not the multi-size `quadracalc.ico`:
/// `win::RunConfig::with_app_icon` decodes via WIC's `decode_hicon`, which
/// only ever calls `GetFrame(0)` and sends that one frame for both
/// `ICON_BIG` and `ICON_SMALL` — `ImageSource` carries no separate
/// small-size variant, so a multi-frame `.ico` would silently render from
/// whichever size happens to be stored first (the 16×16 entry, stretched)
/// rather than the crisp artwork this is meant to show.
#[cfg(target_os = "windows")]
const APP_ICON: &[u8] =
    include_bytes!("../../../assets/icons/hicolor/512x512/apps/io.github.jdonaghy.quadracalc.png");

#[cfg(target_os = "windows")]
fn run_config() -> quadraui::win::RunConfig {
    quadraui::win::RunConfig::new("quadracalc")
        .with_app_icon(quadraui::ImageSource::Bytes(APP_ICON.to_vec()))
}

#[cfg(target_os = "windows")]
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
        return match quadraui::win::run_with(app, run_config()) {
            Ok(()) => std::process::ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("quadracalc: {e}");
                std::process::ExitCode::FAILURE
            }
        };
    }

    // Manual runner loop instead of `quadraui::win::run` — only this
    // path needs the `ControlHandle` `WinRunner::attach_control` hands
    // back, the same pattern the TUI, GTK and macOS binaries follow
    // (see `quadracalc`'s own `main.rs`) and `quadraui`'s `tui_mcp_demo`
    // example.
    let transport = quadracalc_core::agent::mcp_transport();
    eprintln!("quadraui-mcp listening on {transport:?}");
    // SAFETY: this thread is the process's single GUI/message-pump
    // thread — `main` runs on it and steps `runner` from nowhere else.
    let mut runner = match unsafe { quadraui::win::WinRunner::new_with(app, &run_config()) } {
        Ok(runner) => runner,
        Err(e) => {
            eprintln!("quadracalc: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let handle = runner.attach_control();
    quadracalc_core::agent::spawn_mcp_server(handle, transport);

    loop {
        match runner.pump(std::time::Duration::from_millis(50)) {
            Ok(quadraui::win::StepOutcome::Continue) => {}
            Ok(quadraui::win::StepOutcome::Exited) => break,
            Ok(_) => {}
            Err(e) => {
                eprintln!("quadracalc: {e}");
                return std::process::ExitCode::FAILURE;
            }
        }
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(not(target_os = "windows"))]
fn main() -> std::process::ExitCode {
    eprintln!(
        "quadracalc-win only runs on Windows; use `quadracalc` (terminal) or the build for your platform."
    );
    std::process::ExitCode::FAILURE
}

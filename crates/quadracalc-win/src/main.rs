//! quadracalc in a native Windows window.
//!
//! `quadracalc-win [--mcp] [--sample] [path]` opens `path` (xlsx/ods/csv/…)
//! through GridCraft's `file.open`; with no path argument it starts on a
//! blank workbook, unless `--sample` asks for the built-in demo sheet
//! instead. `--mcp` additionally starts a `quadraui-mcp` server alongside
//! the window — see `quadracalc_core::agent`'s module doc for the three
//! app commands it registers and the transport it binds.

/// Titlebar/taskbar icon, rendered from `assets/app-icon/quadracalc.svg` —
/// see that directory's README for the regeneration commands. Embedded
/// rather than loaded from disk so the icon shows up even when the binary
/// is run from outside the repo, mirroring `quadracalc-mac`'s
/// `APP_ICON_PNG`. `win::RunConfig::with_app_icon` decodes via WIC, which
/// sniffs the container format from content, so the multi-size `.ico`
/// bytes work directly — no separate PNG extraction needed.
#[cfg(target_os = "windows")]
const APP_ICON: &[u8] = include_bytes!("../../../assets/app-icon/quadracalc.ico");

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

    let app = match quadracalc_core::CalcApp::from_args(&args) {
        Ok(app) => app,
        Err(e) => {
            eprintln!("quadracalc: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };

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

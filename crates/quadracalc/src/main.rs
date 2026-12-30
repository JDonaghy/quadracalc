//! quadracalc in the terminal: runs locally or over SSH.
//!
//! `quadracalc [--mcp] [--sample] [path]` opens `path` (xlsx/ods/csv/…)
//! through GridCraft's `file.open`; with no path argument it starts on a
//! blank workbook, unless `--sample` asks for the built-in demo sheet
//! instead. `--mcp` additionally starts a `quadraui-mcp` server alongside
//! the TUI — see `quadracalc_core::agent`'s module doc for the three app
//! commands it registers and the transport it binds (`$QUADRACALC_MCP`,
//! or a per-process socket/port with no configuration).

use std::time::Duration;

fn main() -> anyhow::Result<()> {
    let args = match quadracalc_core::agent::parse_args(std::env::args().skip(1)) {
        Ok(args) => args,
        Err(e) => {
            eprintln!("quadracalc: {e}");
            std::process::exit(2);
        }
    };

    let mut app = quadracalc_core::CalcApp::from_args(&args)?;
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
        quadraui::tui::run(app)?;
        return Ok(());
    }

    // Manual runner loop instead of `quadraui::tui::run` — only this
    // path needs the `ControlHandle` `TuiRunner::attach_control` hands
    // back, the same pattern `quadraui`'s own `tui_mcp_demo` example
    // follows.
    let transport = quadracalc_core::agent::mcp_transport();
    eprintln!("quadraui-mcp listening on {transport:?}");
    let mut runner = quadraui::tui::TuiRunner::new(app)?;
    let handle = runner.attach_control();
    quadracalc_core::agent::spawn_mcp_server(handle, transport);

    loop {
        match runner.pump(Duration::from_millis(50))? {
            quadraui::tui::StepOutcome::Continue => {}
            quadraui::tui::StepOutcome::Exited => break,
            _ => {}
        }
    }
    Ok(())
}

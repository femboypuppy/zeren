use zeren_cli::{Engines, Launch};

fn main() -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    if std::env::args().nth(1).as_deref() == Some("--keychain-update-helper") {
        std::process::exit(zeren_engine::agent_accounts::run_keychain_update_helper());
    }
    if std::env::args().nth(1).as_deref() == Some("--builtin-plugins-digest") {
        println!("{}", zeren_engine::builtin_plugins_digest());
        return Ok(());
    }
    if std::env::args().nth(1).as_deref() == Some("mcp-proxy") {
        return zeren_mcp::proxy::run();
    }
    if let Some(result) = zeren_mcp::cli::try_fast_path() {
        return result;
    }
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--agy-permission-hook"))
    {
        zeren_harness::agy::run_permission_hook()?;
        return Ok(());
    }
    match zeren_cli::run(zeren_update::current_version(), Engines::InProcess) {
        Launch::Done(result) => result,
        Launch::Engine(command) => zeren_app::run_engine_command(command),
        #[cfg(target_os = "linux")]
        Launch::Appshot => anyhow::bail!("Appshots are the desktop app's: open Zeren and use its shortcut"),
        Launch::Window { .. } => anyhow::bail!(
            "this `zeren` has no window: open the Zeren app, or run `zeren headless` for the engine alone"
        ),
    }
}

#![cfg_attr(windows, windows_subsystem = "windows")]

use zeren_cli::{Engines, Launch};

fn main() -> anyhow::Result<()> {
    #[cfg(target_os = "macos")]
    if std::env::args().nth(1).as_deref() == Some("--keychain-update-helper") {
        std::process::exit(zeren_engine::agent_accounts::run_keychain_update_helper());
    }
    if let Some(result) = zeren_mcp::cli::try_fast_path() {
        return result;
    }
    match std::env::args().nth(1).as_deref() {
        Some("--agy-permission-hook") => {
            zeren_harness::agy::run_permission_hook()?;
            Ok(())
        }
        Some("--noop-browser") => Ok(()),
        Some("mcp-proxy") => zeren_mcp::proxy::run(),
        Some("--version" | "-V") => {
            println!("zeren-engine {}", zeren_update::current_version());
            Ok(())
        }
        Some("--build-id") => {
            println!("{}", zeren_engine::build_id());
            Ok(())
        }
        Some("--builtin-plugins-digest") => {
            println!("{}", zeren_engine::builtin_plugins_digest());
            Ok(())
        }
        None => zeren_app::background::run(),
        Some(_) => match zeren_cli::run(zeren_update::current_version(), Engines::InProcess) {
            Launch::Done(result) => result,
            Launch::Engine(command) => zeren_app::run_engine_command(command),
            Launch::Window { .. } => {
                anyhow::bail!("zeren-engine has no window: open the Zeren app")
            }
            #[cfg(target_os = "linux")]
            Launch::Appshot => anyhow::bail!("zeren-engine has no window: open the Zeren app"),
        },
    }
}

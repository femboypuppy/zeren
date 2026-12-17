uniffi::setup_scaffolding!("zeren_core");

pub mod caption;
mod client_ffi;
pub mod layout;
pub mod orb;
pub mod terminal;
pub mod visual;
pub mod wallpaper;

#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

//! podbag on macOS: commands run in a Linux VM that podbag starts and stops itself.

#[cfg(not(target_arch = "aarch64"))]
compile_error!("podbag requires Apple Silicon on macOS");

pub mod cli;
mod cpu;
mod disk;
pub mod embedded;
pub mod host;
pub(crate) mod keychain;
pub(crate) mod kind;
pub mod network;
mod resources;
pub mod settings;
pub mod standby;
pub mod vm;
mod vmnet;

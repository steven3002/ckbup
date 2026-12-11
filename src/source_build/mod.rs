mod cargo_build;
mod error;
mod failure_hint;
mod install_meta;
mod prerequisites;
mod switch;
mod toolchain;

pub use cargo_build::{BuildTarget, cargo_command, command_line, run_cargo};
pub use error::{BuildError, CargoFailure};
pub use failure_hint::hints;
pub use install_meta::read as read_install_meta;
pub use prerequisites::{Family, check as check_prerequisites};
pub use switch::{builds_first, force_source_build};
pub use toolchain::{ensure_toolchain, parse_pin, uninstall_hint};

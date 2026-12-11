mod host;
#[cfg(windows)]
mod windows_arch;

pub use host::{Arch, Host, Os, runs_x64_programs};

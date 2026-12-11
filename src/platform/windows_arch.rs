//! The native machine of this Windows, and whether it runs x64 programs.
//!
//! Both answers come from kernel32 functions that older Windows versions
//! lack, so they are looked up when needed instead of imported, and ckbup
//! still starts where they are missing.

use std::ffi::{CStr, c_void};

use super::Arch;

const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
const IMAGE_FILE_MACHINE_ARM64: u16 = 0xAA64;
/// `MACHINE_ATTRIBUTES::UserEnabled`: programs of that machine type run in user mode.
const USER_ENABLED: i32 = 0x1;

type Handle = *mut c_void;
type FarProc = unsafe extern "system" fn() -> isize;
/// `BOOL IsWow64Process2(HANDLE, USHORT *processMachine, USHORT *nativeMachine)`
type IsWow64Process2 = unsafe extern "system" fn(Handle, *mut u16, *mut u16) -> i32;
/// `HRESULT GetMachineTypeAttributes(USHORT machine, MACHINE_ATTRIBUTES *attributes)`
type GetMachineTypeAttributes = unsafe extern "system" fn(u16, *mut i32) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(module_name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, proc_name: *const u8) -> Option<FarProc>;
    fn GetCurrentProcess() -> Handle;
}

/// The architecture of this Windows itself, even when ckbup runs as an x64
/// program under emulation. `None` before Windows 10 version 1709, which
/// lacks `IsWow64Process2`, or for a machine type ckbup doesn't know.
pub fn native_arch() -> Option<Arch> {
    native_machine().and_then(arch_of_machine)
}

/// Whether this Windows runs x64 programs in user mode. `false` before
/// Windows 11, which lacks `GetMachineTypeAttributes`.
pub fn runs_x64_programs() -> bool {
    machine_attributes(IMAGE_FILE_MACHINE_AMD64)
        .is_some_and(|attributes| attributes & USER_ENABLED != 0)
}

fn arch_of_machine(machine: u16) -> Option<Arch> {
    match machine {
        IMAGE_FILE_MACHINE_AMD64 => Some(Arch::X86_64),
        IMAGE_FILE_MACHINE_ARM64 => Some(Arch::Aarch64),
        _ => None,
    }
}

fn native_machine() -> Option<u16> {
    let function = kernel32_function(c"IsWow64Process2")?;
    // SAFETY: kernel32 exports IsWow64Process2 with the signature of `IsWow64Process2`.
    let is_wow64_process2 = unsafe { std::mem::transmute::<FarProc, IsWow64Process2>(function) };
    let mut process = 0u16;
    let mut native = 0u16;
    // SAFETY: the pseudo-handle of the current process is always valid, and
    // both pointers point to live locals.
    let succeeded = unsafe { is_wow64_process2(GetCurrentProcess(), &mut process, &mut native) };
    (succeeded != 0).then_some(native)
}

fn machine_attributes(machine: u16) -> Option<i32> {
    let function = kernel32_function(c"GetMachineTypeAttributes")?;
    // SAFETY: kernel32 exports GetMachineTypeAttributes with the signature of
    // `GetMachineTypeAttributes`.
    let get_attributes =
        unsafe { std::mem::transmute::<FarProc, GetMachineTypeAttributes>(function) };
    let mut attributes = 0i32;
    // SAFETY: the pointer points to a live local.
    let result = unsafe { get_attributes(machine, &mut attributes) };
    (result == 0).then_some(attributes)
}

/// The address of the kernel32 function `name`, if this Windows has it.
fn kernel32_function(name: &CStr) -> Option<FarProc> {
    let module: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
    // SAFETY: `module` is a NUL-terminated UTF-16 string that outlives the call.
    let kernel32 = unsafe { GetModuleHandleW(module.as_ptr()) };
    if kernel32.is_null() {
        return None;
    }
    // SAFETY: `kernel32` is the handle of a module that stays loaded for the
    // life of the process, and `name` is NUL-terminated.
    unsafe { GetProcAddress(kernel32, name.as_ptr().cast()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_the_two_known_machine_types() {
        assert_eq!(arch_of_machine(0x8664), Some(Arch::X86_64));
        assert_eq!(arch_of_machine(0xAA64), Some(Arch::Aarch64));
        assert_eq!(arch_of_machine(0x014c), None);
    }

    #[test]
    fn reads_this_windows() {
        let native = native_machine().expect("IsWow64Process2 exists since Windows 10 1709");
        let hex = |attributes: Option<i32>| {
            attributes.map_or("missing".to_string(), |value| format!("{value:#x}"))
        };
        let amd64 = hex(machine_attributes(IMAGE_FILE_MACHINE_AMD64));
        let arm64 = hex(machine_attributes(IMAGE_FILE_MACHINE_ARM64));
        println!(
            "native machine {native:#06x}; AMD64 attributes {amd64}; ARM64 attributes {arm64}"
        );
        assert!(arch_of_machine(native).is_some(), "{native:#06x}");
        if native == IMAGE_FILE_MACHINE_AMD64 {
            assert!(runs_x64_programs());
        }
    }
}

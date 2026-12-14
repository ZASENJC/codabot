#![allow(non_snake_case, non_upper_case_globals)]

#[cfg(target_os = "android")]
pub mod android;
#[cfg(target_os = "android")]
pub mod androidService;
#[cfg(target_os = "android")]
pub mod androidVault;
pub mod protocol;

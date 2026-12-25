#[cfg(all(target_os = "linux", feature = "completion_io"))]
mod linux;
#[cfg(all(target_os = "linux", feature = "completion_io"))]
pub(crate) use linux::*;

#[allow(non_snake_case)]
#[cfg(all(windows, feature = "completion_io"))]
mod windows;
#[cfg(all(windows, feature = "completion_io"))]
pub(crate) use windows::*;

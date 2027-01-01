//! Native file and folder pickers and questions. Blocking: call them from `spawn_blocking`.

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod desktop;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod mobile;

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub use desktop::{confirm, pick_file, pick_folder, save_file};
#[cfg(any(target_os = "android", target_os = "ios"))]
pub use mobile::{confirm, pick_file, pick_folder, save_file};

/// File type offered in a picker.
#[allow(dead_code, reason = "read only where pickers exist")]
pub struct FileFilter {
    pub name: &'static str,
    pub extensions: &'static [&'static str],
}

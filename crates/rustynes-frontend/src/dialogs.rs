//! The system's own dialogs (v3.8.3): every file chooser and every question the desktop
//! asks through `rfd` comes from here.
//!
//! In a test build there is nobody to answer one. A test that came to a chooser through a
//! fault waited for ever, with a window on the desktop of whoever ran it. So there they are
//! stand-ins that show nothing and answer as a player who cancels.

#[cfg(not(test))]
pub use rfd::FileDialog;
#[cfg(all(not(test), feature = "hd-pack"))]
pub use rfd::MessageDialog;
#[cfg(feature = "hd-pack")]
pub use rfd::{MessageButtons, MessageDialogResult};
#[cfg(test)]
pub use stand_in::FileDialog;
#[cfg(all(test, feature = "hd-pack"))]
pub use stand_in::MessageDialog;

/// What the code that asks uses of `rfd`, and no more. Not every build uses all of it.
#[cfg(test)]
#[allow(
    dead_code,
    clippy::missing_const_for_fn,
    clippy::unused_self,
    clippy::needless_pass_by_value
)]
mod stand_in {
    use std::path::{Path, PathBuf};

    use rfd::{MessageButtons, MessageDialogResult};

    pub struct FileDialog;

    impl FileDialog {
        pub fn new() -> Self {
            Self
        }
        pub fn add_filter(self, _: impl Into<String>, _: &[impl ToString]) -> Self {
            self
        }
        pub fn set_directory(self, _: impl AsRef<Path>) -> Self {
            self
        }
        pub fn set_file_name(self, _: impl Into<String>) -> Self {
            self
        }
        pub fn set_title(self, _: impl Into<String>) -> Self {
            self
        }
        pub fn pick_file(self) -> Option<PathBuf> {
            None
        }
        pub fn pick_files(self) -> Option<Vec<PathBuf>> {
            None
        }
        pub fn pick_folder(self) -> Option<PathBuf> {
            None
        }
        pub fn save_file(self) -> Option<PathBuf> {
            None
        }
    }

    pub struct MessageDialog;

    impl MessageDialog {
        pub fn new() -> Self {
            Self
        }
        pub fn set_title(self, _: impl Into<String>) -> Self {
            self
        }
        pub fn set_description(self, _: impl Into<String>) -> Self {
            self
        }
        pub fn set_buttons(self, _: MessageButtons) -> Self {
            self
        }
        pub fn show(self) -> MessageDialogResult {
            MessageDialogResult::Cancel
        }
    }
}

#[cfg(test)]
mod tests {
    /// Nothing else asks `rfd` itself: that would open a window in a test.
    #[test]
    fn every_dialog_comes_from_here() {
        let mut left = vec![std::path::PathBuf::from(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/src"
        ))];
        let (mut files, mut found) = (0, Vec::new());
        while let Some(at) = left.pop() {
            if at.is_dir() {
                left.extend(std::fs::read_dir(&at).unwrap().map(|e| e.unwrap().path()));
            } else if at.extension().is_some_and(|e| e == "rs") && !at.ends_with("dialogs.rs") {
                files += 1;
                let text = std::fs::read_to_string(&at).unwrap();
                for (n, line) in text.lines().enumerate() {
                    let code = line.split("//").next().unwrap();
                    // The scan in `after_ui.rs` has the bare name in quotes.
                    if code.replace("\"rfd::\"", "").contains("rfd::") {
                        found.push(format!("{}:{}", at.display(), n + 1));
                    }
                }
            }
        }
        assert!(files > 100, "{files}");
        assert!(found.is_empty(), "{found:#?}");
    }
}

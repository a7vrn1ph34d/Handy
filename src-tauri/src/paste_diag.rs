//! Fork: diagnostics for "the pasted text is not what I said".
//!
//! The clipboard paste puts the transcript on the clipboard, sends ⌘V and
//! then puts the previous clipboard back. If the target app reads the
//! clipboard only after that, it pastes the old content. These helpers let the
//! log show which app was pasted into and whether the clipboard changed under
//! the paste, without writing any text to the log: texts appear as a length
//! and a short SHA-256 fingerprint, so a wrong paste can be matched against
//! the transcript or the previous clipboard afterwards.

use sha2::{Digest, Sha256};

/// `"<chars> chars #<first 8 hex of SHA-256>"`, or `"empty"`.
pub fn fingerprint(text: &str) -> String {
    if text.is_empty() {
        return "empty".to_string();
    }
    let digest = Sha256::digest(text.as_bytes());
    let hex: String = digest[..4].iter().map(|b| format!("{b:02x}")).collect();
    format!("{} chars #{hex}", text.chars().count())
}

/// The app in front, as `bundle.id (Name)`.
#[cfg(target_os = "macos")]
pub fn frontmost_app() -> String {
    use objc2_app_kit::NSWorkspace;
    let workspace = NSWorkspace::sharedWorkspace();
    let Some(app) = workspace.frontmostApplication() else {
        return "unknown".to_string();
    };
    let id = app
        .bundleIdentifier()
        .map(|s| s.to_string())
        .unwrap_or_else(|| "?".to_string());
    let name = app
        .localizedName()
        .map(|s| s.to_string())
        .unwrap_or_default();
    format!("{id} ({name})")
}

#[cfg(not(target_os = "macos"))]
pub fn frontmost_app() -> String {
    "unknown".to_string()
}

/// The general pasteboard's change count; it goes up with every write.
#[cfg(target_os = "macos")]
pub fn change_count() -> Option<isize> {
    Some(objc2_app_kit::NSPasteboard::generalPasteboard().changeCount())
}

#[cfg(not(target_os = "macos"))]
pub fn change_count() -> Option<isize> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fingerprint_hides_the_text_but_tells_texts_apart() {
        // SHA-256("abc") starts with ba7816bf.
        assert_eq!(fingerprint("abc"), "3 chars #ba7816bf");
        assert_eq!(fingerprint(""), "empty");
        assert_eq!(fingerprint("大模型").split(' ').next(), Some("3"));
        assert_ne!(fingerprint("大模型"), fingerprint("大方星"));
    }
}

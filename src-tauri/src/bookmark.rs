//! Security-scoped bookmarks: the sandboxed (App Store) build may open only
//! files the user picked in this session, so reopening the last extract on
//! start needs a bookmark saved when it was picked. Outside the sandbox the
//! plain path works and the bookmark is merely unused. On iOS a file picked
//! in Files stays where it is and is opened through its bookmark too.

/// Bookmark for a file the user just picked, hex-encoded for settings.json.
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn create(path: &str) -> Option<String> {
    use objc2_foundation::{NSString, NSURL, NSURLBookmarkCreationOptions};
    let url = NSURL::fileURLWithPath(&NSString::from_str(path));
    // iOS bookmarks of picked files carry their scope without options.
    #[cfg(target_os = "macos")]
    let opts = NSURLBookmarkCreationOptions::WithSecurityScope
        | NSURLBookmarkCreationOptions::SecurityScopeAllowOnlyReadAccess;
    #[cfg(target_os = "ios")]
    let opts = NSURLBookmarkCreationOptions::empty();
    // The picker's scope must be open while the bookmark is made.
    #[cfg(target_os = "ios")]
    unsafe {
        url.startAccessingSecurityScopedResource()
    };
    let data = url.bookmarkDataWithOptions_includingResourceValuesForKeys_relativeToURL_error(opts, None, None).ok()?;
    Some(data.to_vec().iter().map(|b| format!("{b:02x}")).collect())
}

/// Resolves a bookmark and opens the sandbox for its file until the app quits.
/// Returns the file's current path (it follows renames and moves).
#[cfg(any(target_os = "macos", target_os = "ios"))]
pub fn open(hex: &str) -> Option<String> {
    use objc2::runtime::Bool;
    use objc2_foundation::{NSData, NSURL, NSURLBookmarkResolutionOptions};
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect::<Option<_>>()?;
    let data = NSData::with_bytes(&bytes);
    let mut stale = Bool::NO;
    #[cfg(target_os = "macos")]
    let opts = NSURLBookmarkResolutionOptions::WithSecurityScope;
    #[cfg(target_os = "ios")]
    let opts = NSURLBookmarkResolutionOptions::empty();
    let url = unsafe {
        NSURL::URLByResolvingBookmarkData_options_relativeToURL_bookmarkDataIsStale_error(
            &data,
            opts,
            None,
            &mut stale,
        )
    }
    .ok()?;
    unsafe { url.startAccessingSecurityScopedResource() };
    Some(url.path()?.to_string())
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn create(_path: &str) -> Option<String> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub fn open(_hex: &str) -> Option<String> {
    None
}

use std::borrow::Cow;

/// Strip a Windows verbatim path prefix (`\\?\` for drive paths, `\\?\UNC\` for
/// UNC shares) so canonicalized paths can be passed to Git for Windows, which
/// rejects `\\?\` paths.
///
/// Verbatim forms without an equivalent plain Win32 path (such as
/// `\\?\GLOBALROOT\...`, `\\?\Volume{...}\...`, or malformed prefixes) are
/// returned unchanged.
#[cfg(any(windows, test))]
fn strip_windows_verbatim_prefix(path: &str) -> Cow<'_, str> {
    let Some(rest) = path.strip_prefix(r"\\?\") else {
        return Cow::Borrowed(path);
    };
    if let Some(unc) = rest.strip_prefix(r"UNC\") {
        if let Some((server, after_server)) = unc.split_once('\\')
            && !server.is_empty()
            && !after_server.is_empty()
            && !after_server.starts_with('\\')
        {
            return Cow::Owned(format!(r"\\{unc}"));
        }
        return Cow::Borrowed(path);
    }
    let bytes = rest.as_bytes();
    if bytes.len() >= 3 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' && bytes[2] == b'\\' {
        return Cow::Borrowed(rest);
    }
    Cow::Borrowed(path)
}

/// Format a path for a Git command argument. Keep the original canonical
/// path for filesystem checks and never rewrite backslashes on Unix.
pub fn path_argument(path: &str) -> Cow<'_, str> {
    #[cfg(windows)]
    {
        strip_windows_verbatim_prefix(path)
    }
    #[cfg(not(windows))]
    {
        Cow::Borrowed(path)
    }
}

#[cfg(test)]
mod tests;

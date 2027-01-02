//! Native test screenshots, only on a disposable Xvfb display.

// Linux's X11 backend has no render_to_image implementation. Read only
// our own window on the explicitly supplied throwaway display.
#[allow(clippy::unwrap_used)]
pub(crate) fn capture(title: &str, target: std::path::PathBuf) {
    let info = sheprd_client::new_command("xwininfo")
        .args(["-name", title])
        .output()
        .unwrap();
    assert!(info.status.success());
    let line = String::from_utf8(info.stdout).unwrap();
    let id = line
        .split_whitespace()
        .find(|w| w.starts_with("0x"))
        .unwrap();
    let id = u32::from_str_radix(&id[2..], 16).unwrap();
    assert_ne!(id, 0);
    let status = sheprd_client::new_command("ffmpeg")
        .args([
            "-v",
            "error",
            "-nostdin",
            "-f",
            "x11grab",
            "-draw_mouse",
            "0",
            "-window_id",
            &id.to_string(),
            "-i",
            &std::env::var("DISPLAY").unwrap(),
            "-frames:v",
            "1",
            "-y",
        ])
        .arg(target)
        .status()
        .unwrap();
    assert!(status.success());
}

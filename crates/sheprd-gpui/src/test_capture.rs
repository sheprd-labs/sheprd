//! Native test screenshots, only on a disposable Xvfb display.

use anyhow::{Context, ensure};

// Linux's X11 backend has no render_to_image implementation. Read only
// our own window on the explicitly supplied throwaway display.
pub(crate) fn capture(title: &str, target: std::path::PathBuf) -> anyhow::Result<()> {
    let info = sheprd_client::new_command("xwininfo")
        .args(["-name", title])
        .output()
        .context("run xwininfo")?;
    ensure!(info.status.success(), "xwininfo could not find {title}");
    let line = std::str::from_utf8(&info.stdout).context("read xwininfo output")?;
    let id = line
        .split_whitespace()
        .find_map(|word| word.strip_prefix("0x"))
        .context("missing X11 window ID")?;
    let id = u32::from_str_radix(id, 16).context("invalid X11 window ID")?;
    ensure!(id != 0, "refusing to capture the entire display");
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
            &std::env::var("DISPLAY").context("missing Xvfb display")?,
            "-frames:v",
            "1",
            "-y",
        ])
        .arg(target)
        .status()
        .context("run ffmpeg")?;
    ensure!(status.success(), "ffmpeg exited with {status}");
    Ok(())
}

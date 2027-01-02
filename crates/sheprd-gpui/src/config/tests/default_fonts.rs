use super::*;
use crate::config::fonts::{LINUX_FONTS, MACOS_FONTS, PLATFORM_FONTS, WINDOWS_FONTS};
use std::collections::BTreeSet;

fn installed(families: &[&str]) -> BTreeSet<String> {
    families.iter().map(|family| (*family).to_owned()).collect()
}

#[test]
fn installed_defaults_are_kept() {
    let fonts = installed(&["DejaVu Sans Mono", "Adwaita Sans", "Noto Sans Mono"]);
    assert_eq!(LINUX_FONTS.substitute("DejaVu Sans Mono", &fonts), None);
    assert_eq!(LINUX_FONTS.substitute("Adwaita Sans", &fonts), None);
    let fonts = installed(&["Cascadia Mono", "Consolas"]);
    assert_eq!(WINDOWS_FONTS.substitute("Cascadia Mono", &fonts), None);
}

#[cfg(target_os = "linux")]
#[test]
fn linux_prefers_adwaita_for_navigation_and_ui_only() -> anyhow::Result<()> {
    let mut config = Config::parse("")?;
    let fonts = ["Adwaita Sans", "DejaVu Sans", "DejaVu Sans Mono"];
    config.resolve_fonts_with(|| fonts.map(str::to_owned), |_| false);
    assert_eq!(config.sidebar.family, "Adwaita Sans");
    assert_eq!(config.tabs.family, "Adwaita Sans");
    assert_eq!(config.ui.family, "Adwaita Sans");
    assert_eq!(config.terminal.family, "DejaVu Sans Mono");

    let mut custom =
        Config::parse("[sidebar]\nfamily = 'DejaVu Sans Mono'\n[ui]\nfamily = 'DejaVu Sans'")?;
    custom.resolve_fonts_with(|| fonts.map(str::to_owned), |_| false);
    assert_eq!(custom.sidebar.family, "DejaVu Sans Mono");
    assert_eq!(custom.ui.family, "DejaVu Sans");
    assert_eq!(custom.tabs.family, "Adwaita Sans");
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn linux_without_adwaita_keeps_dejavu_defaults() {
    let mut config = Config::default();
    let fonts = ["DejaVu Sans", "DejaVu Sans Mono", "Noto Sans"];
    config.resolve_fonts_with(|| fonts.map(str::to_owned), |_| false);
    assert_eq!(config.sidebar.family, "DejaVu Sans Mono");
    assert_eq!(config.tabs.family, "DejaVu Sans Mono");
    assert_eq!(config.ui.family, "DejaVu Sans");
    assert!(config.missing_fonts.is_empty());
}

#[cfg(target_os = "linux")]
#[test]
fn missing_adwaita_warns_only_for_explicit_families() -> anyhow::Result<()> {
    let fonts = || ["DejaVu Sans", "DejaVu Sans Mono"].map(str::to_owned);
    for section in ["sidebar", "tabs", "terminal", "ui"] {
        let mut config = Config::parse(&format!("[{section}]\nfamily = 'Adwaita Sans'"))?;
        config.resolve_fonts_with(fonts, |_| false);
        assert_eq!(config.missing_fonts, ["Adwaita Sans"], "{section}");
        assert_eq!(config.sidebar.family, "DejaVu Sans Mono");
        assert_eq!(config.tabs.family, "DejaVu Sans Mono");
        assert_eq!(config.terminal.family, "DejaVu Sans Mono");
        assert_eq!(config.ui.family, "DejaVu Sans");
    }

    let mut config = Config::parse("[sidebar]\nsize = 18\n[tabs]\nfallback = []")?;
    config.resolve_fonts_with(fonts, |_| false);
    assert!(config.missing_fonts.is_empty());
    assert_eq!(config.sidebar.size, 18.0);
    assert_eq!(config.tabs.fallbacks.as_deref(), Some([].as_slice()));
    Ok(())
}

#[cfg(target_os = "linux")]
#[test]
fn explicit_adwaita_respects_platform_aliases_and_case() -> anyhow::Result<()> {
    for alias in [false, true] {
        let mut choice = Config::parse(
            "[sidebar]\nfamily = 'Adwaita Sans'\n[terminal]\nfamily = 'Adwaita Sans'",
        )?;
        choice.resolve_fonts_with(
            || {
                [
                    "DejaVu Sans Mono",
                    if alias { "Other" } else { "ADWAITA SANS" },
                ]
                .map(str::to_owned)
            },
            |family| alias && family == "Adwaita Sans",
        );
        assert!(choice.missing_fonts.is_empty());
        assert_eq!(choice.sidebar.family, "Adwaita Sans");
        assert_eq!(choice.terminal.family, "Adwaita Sans");
    }
    Ok(())
}

#[test]
fn missing_linux_defaults_take_the_first_known_alternative() {
    let fonts = installed(&["Ubuntu Mono", "Liberation Mono", "Cantarell", "Noto Sans"]);
    assert_eq!(
        LINUX_FONTS
            .substitute("DejaVu Sans Mono", &fonts)
            .as_deref(),
        Some("Liberation Mono")
    );
    assert_eq!(
        LINUX_FONTS.substitute("Adwaita Sans", &fonts).as_deref(),
        Some("Noto Sans")
    );
}

#[test]
fn omarchy_gets_its_jetbrains_mono_nerd_font() {
    // Omarchy's default font, alongside the Noto fonts Arch also installs.
    let fonts = installed(&[
        "CaskaydiaMono Nerd Font",
        "JetBrainsMono Nerd Font",
        "JetBrainsMono Nerd Font Mono",
        "Noto Sans",
        "Noto Sans Mono",
        "Noto Color Emoji",
    ]);
    assert_eq!(
        LINUX_FONTS
            .substitute("DejaVu Sans Mono", &fonts)
            .as_deref(),
        Some("JetBrainsMono Nerd Font")
    );
    assert_eq!(
        LINUX_FONTS.substitute("Adwaita Sans", &fonts).as_deref(),
        Some("Noto Sans")
    );
}

#[test]
fn missing_linux_monospace_falls_back_to_an_installed_text_mono_family() {
    // No listed family: any text `Mono` face beats a proportional fallback.
    let fonts = installed(&[
        "Symbols Nerd Font Mono",
        "Iosevka Nerd Font Propo",
        "Iosevka Nerd Font Mono",
        "Noto Color Emoji",
    ]);
    assert_eq!(
        LINUX_FONTS
            .substitute("DejaVu Sans Mono", &fonts)
            .as_deref(),
        Some("Iosevka Nerd Font Mono")
    );
    // With no sans family, the UI reads in monospace text, not a missing face.
    assert_eq!(
        LINUX_FONTS.substitute("Adwaita Sans", &fonts).as_deref(),
        Some("Iosevka Nerd Font Mono")
    );
}

#[test]
fn windows_without_cascadia_uses_consolas() {
    // Windows 10 without Windows Terminal has no Cascadia Mono.
    let fonts = installed(&["Segoe UI", "Lucida Console", "Consolas"]);
    assert_eq!(
        WINDOWS_FONTS.substitute("Cascadia Mono", &fonts).as_deref(),
        Some("Consolas")
    );
}

#[test]
fn chosen_aliased_and_unmatched_families_are_left_alone() {
    let fonts = installed(&["Noto Sans Mono", "Consolas"]);
    assert_eq!(LINUX_FONTS.substitute("Iosevka", &fonts), None);
    assert_eq!(
        LINUX_FONTS.substitute("DejaVu Sans Mono", &installed(&["Zapfino"])),
        None
    );
    // GPUI resolves `.SystemUIFont` itself; it is never listed as installed.
    assert_eq!(WINDOWS_FONTS.substitute(".SystemUIFont", &fonts), None);
    // macOS always ships its defaults, so resolution never checks them.
    assert!(!MACOS_FONTS.is_replaceable("Menlo"));
    assert_eq!(MACOS_FONTS.substitute("Menlo", &fonts), None);
}

#[test]
fn resolution_replaces_missing_platform_defaults_only() -> anyhow::Result<()> {
    let mut config = Config::parse("[terminal]\nfamily = 'Iosevka'")?;
    let default = Config::default();
    config.resolve_fonts_with(
        || ["Noto Sans Mono", "Noto Sans", "Consolas"].map(str::to_owned),
        |_| false,
    );
    let monospace = if cfg!(target_os = "linux") {
        "Noto Sans Mono"
    } else if cfg!(windows) {
        "Consolas"
    } else {
        "Menlo"
    };
    let sans = if cfg!(target_os = "linux") {
        "Noto Sans"
    } else {
        PLATFORM_FONTS.sans
    };
    assert_eq!(config.sidebar.family, monospace);
    assert_eq!(config.tabs.family, monospace);
    assert_eq!(config.terminal.family, "Iosevka");
    assert_eq!(config.ui.family, sans);
    // Defaults themselves are untouched; only the loaded copy is resolved.
    assert_eq!(default.terminal.family, PLATFORM_FONTS.monospace);
    Ok(())
}

//! Colors and fonts taken from the running COSMIC desktop, so the switcher
//! follows the user's accent color and light/dark mode.

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use egui::Color32;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub accent: Color32,
    /// Panel fill, drawn over the compositor's background blur.
    pub panel: Color32,
    pub panel_border: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub card_border: Color32,
    pub field: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    /// Text drawn on top of the accent color (number badges).
    pub on_accent: Color32,
}

const FALLBACK_ACCENT: Color32 = Color32::from_rgb(0x63, 0xc5, 0xea);

impl Palette {
    pub fn load() -> Self {
        Self::load_from(cosmic_config_dir().as_deref())
    }

    /// Reads the palette from a COSMIC config directory; `None`, or files that
    /// are missing or unreadable, give the dark palette with the fallback accent.
    pub fn load_from(dir: Option<&Path>) -> Self {
        let is_dark = dir
            .and_then(|dir| fs::read_to_string(dir.join("com.system76.CosmicTheme.Mode/v1/is_dark")).ok())
            .is_none_or(|s| s.trim() != "false");

        let theme = if is_dark {
            "com.system76.CosmicTheme.Dark"
        } else {
            "com.system76.CosmicTheme.Light"
        };
        let accent = dir
            .and_then(|dir| fs::read_to_string(dir.join(theme).join("v1/accent")).ok())
            .and_then(|ron| parse_base_color(&ron))
            .unwrap_or(FALLBACK_ACCENT);

        if is_dark {
            Self {
                accent,
                panel: Color32::from_rgba_unmultiplied(0x20, 0x22, 0x26, 0xc8),
                panel_border: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0x1c),
                card: Color32::from_rgba_unmultiplied(0x2c, 0x2e, 0x33, 0xf0),
                card_hover: Color32::from_rgba_unmultiplied(0x38, 0x3b, 0x41, 0xf4),
                card_border: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0x14),
                field: Color32::from_rgba_unmultiplied(0x14, 0x15, 0x18, 0xb0),
                text: Color32::from_rgb(0xee, 0xee, 0xee),
                text_dim: Color32::from_rgb(0x9a, 0x9c, 0xa2),
                on_accent: Color32::from_rgb(0x10, 0x12, 0x16),
            }
        } else {
            Self {
                accent,
                panel: Color32::from_rgba_unmultiplied(0xf4, 0xf4, 0xf6, 0xc8),
                panel_border: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x1c),
                card: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xe0),
                card_hover: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xf8),
                card_border: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x14),
                field: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xd0),
                text: Color32::from_rgb(0x1c, 0x1c, 0x1e),
                text_dim: Color32::from_rgb(0x60, 0x62, 0x68),
                on_accent: Color32::from_rgb(0x10, 0x12, 0x16),
            }
        }
    }
}

pub fn cosmic_config_dir() -> Option<PathBuf> {
    crate::paths::config_home().map(|dir| dir.join("cosmic"))
}

/// Whether a file-system event under COSMIC's config directory changes what
/// the palette reads: the light/dark switch or an accent color.
pub fn is_theme_change(kind: &notify::EventKind, paths: &[PathBuf]) -> bool {
    !matches!(kind, notify::EventKind::Access(_))
        && paths.iter().any(|path| {
            let in_theme_dir = path
                .parent()
                .and_then(Path::parent)
                .and_then(Path::file_name)
                .is_some_and(|name| name.to_string_lossy().starts_with("com.system76.CosmicTheme."));
            in_theme_dir
                && path
                    .file_name()
                    .is_some_and(|name| name == "accent" || name == "is_dark")
        })
}

/// Reads `base: (red: .., green: .., blue: ..)` from a COSMIC accent RON file.
fn parse_base_color(ron: &str) -> Option<Color32> {
    let base = &ron[ron.find("base:")?..];
    let base = &base[..base.find(')')?];
    let channel = |name: &str| -> Option<u8> {
        let rest = &base[base.find(name)? + name.len()..];
        let rest = rest.trim_start_matches([':', ' ']);
        let end = rest.find([',', '\n', ')']).unwrap_or(rest.len());
        let value: f32 = rest[..end].trim().parse().ok()?;
        Some((value.clamp(0.0, 1.0) * 255.0).round() as u8)
    };
    Some(Color32::from_rgb(channel("red")?, channel("green")?, channel("blue")?))
}

/// Installs the desktop's sans-serif font (via fontconfig) as egui's
/// proportional font, keeping egui's bundled fonts as fallbacks.
pub fn install_system_font(ctx: &egui::Context) {
    let font_file = |pattern: &str| -> Option<Vec<u8>> {
        let output = Command::new("fc-match")
            .args(["-f", "%{file}", pattern])
            .output()
            .ok()?;
        let path = String::from_utf8(output.stdout).ok()?;
        fs::read(path.trim()).ok()
    };

    let mut fonts = egui::FontDefinitions::default();
    for (name, pattern) in [("system-sans", "sans-serif"), ("system-sans-bold", "sans-serif:bold")] {
        let Some(bytes) = font_file(pattern) else {
            continue;
        };
        fonts
            .font_data
            .insert(name.to_owned(), std::sync::Arc::new(egui::FontData::from_owned(bytes)));
    }

    if fonts.font_data.contains_key("system-sans") {
        fonts
            .families
            .entry(egui::FontFamily::Proportional)
            .or_default()
            .insert(0, "system-sans".to_owned());
    }
    if fonts.font_data.contains_key("system-sans-bold") {
        fonts.families.insert(
            egui::FontFamily::Name("bold".into()),
            vec!["system-sans-bold".to_owned(), "system-sans".to_owned()],
        );
    } else {
        let proportional = fonts.families[&egui::FontFamily::Proportional].clone();
        fonts
            .families
            .insert(egui::FontFamily::Name("bold".into()), proportional);
    }
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("faro-theme-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_theme(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    const RED: &str = "(base: (red: 1.0, green: 0.0, blue: 0.0, alpha: 1.0))";
    const BLUE: &str = "(base: (red: 0.0, green: 0.0, blue: 1.0, alpha: 1.0))";

    #[test]
    fn palette_follows_the_active_mode_and_its_accent() {
        let dir = scratch_dir("mode");
        write_theme(&dir, "com.system76.CosmicTheme.Dark/v1/accent", RED);
        write_theme(&dir, "com.system76.CosmicTheme.Light/v1/accent", BLUE);
        write_theme(&dir, "com.system76.CosmicTheme.Mode/v1/is_dark", "true");
        let dark = Palette::load_from(Some(&dir));
        assert_eq!(dark.accent, Color32::from_rgb(255, 0, 0));

        write_theme(&dir, "com.system76.CosmicTheme.Mode/v1/is_dark", "false");
        let light = Palette::load_from(Some(&dir));
        assert_eq!(light.accent, Color32::from_rgb(0, 0, 255));
        assert_ne!(light.panel, dark.panel);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn palette_without_theme_files_uses_the_fallback_accent() {
        let dir = scratch_dir("empty");
        assert_eq!(Palette::load_from(Some(&dir)).accent, FALLBACK_ACCENT);
        assert_eq!(Palette::load_from(None).accent, FALLBACK_ACCENT);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn only_accent_and_mode_files_in_theme_dirs_are_theme_changes() {
        use notify::{
            EventKind,
            event::{AccessKind, ModifyKind},
        };
        let modify = EventKind::Modify(ModifyKind::Any);
        let changed = |kind: &EventKind, path: &str| is_theme_change(kind, &[PathBuf::from(path)]);
        assert!(changed(&modify, "/c/cosmic/com.system76.CosmicTheme.Dark/v1/accent"));
        assert!(changed(&modify, "/c/cosmic/com.system76.CosmicTheme.Mode/v1/is_dark"));
        assert!(!changed(&modify, "/c/cosmic/com.system76.CosmicTheme.Dark/v1/success"));
        assert!(!changed(&modify, "/c/cosmic/com.system76.Other/v1/accent"));
        assert!(!changed(
            &EventKind::Access(AccessKind::Any),
            "/c/cosmic/com.system76.CosmicTheme.Dark/v1/accent"
        ));
    }

    #[test]
    fn parses_accent_base_not_hover() {
        let ron = "(\n    base: (\n        red: 0.6313726,\n        green: 0.7529412,\n        blue: 0.92156863,\n        alpha: 1.0,\n    ),\n    hover: (\n        red: 0.1,\n        green: 0.1,\n        blue: 0.1,\n        alpha: 1.0,\n    ),\n)";
        assert_eq!(parse_base_color(ron), Some(Color32::from_rgb(161, 192, 235)));
    }

    #[test]
    fn rejects_file_without_base() {
        assert_eq!(parse_base_color("(hover: (red: 1.0, green: 1.0, blue: 1.0))"), None);
    }
}

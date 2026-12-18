//! Colors and fonts taken from the running COSMIC desktop, so the switcher
//! follows the user's accent color and light/dark mode.

use std::{fs, path::PathBuf, process::Command};

use egui::Color32;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub is_dark: bool,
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
        let is_dark = cosmic_config_dir()
            .and_then(|dir| fs::read_to_string(dir.join("com.system76.CosmicTheme.Mode/v1/is_dark")).ok())
            .map_or(true, |s| s.trim() != "false");

        let theme = if is_dark {
            "com.system76.CosmicTheme.Dark"
        } else {
            "com.system76.CosmicTheme.Light"
        };
        let accent = cosmic_config_dir()
            .and_then(|dir| fs::read_to_string(dir.join(theme).join("v1/accent")).ok())
            .and_then(|ron| parse_base_color(&ron))
            .unwrap_or(FALLBACK_ACCENT);

        if is_dark {
            Self {
                is_dark,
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
                is_dark,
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

fn cosmic_config_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .map(|dir| dir.join("cosmic"))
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

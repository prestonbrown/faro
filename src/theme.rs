//! Colors, corner radii and the interface font taken from the running COSMIC
//! desktop: its light/dark mode, accent, container colors, high contrast
//! setting and `CosmicTk` interface font.

mod ron;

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
    /// The theme's corner radius for windows and for cards, used when the
    /// config sets none.
    pub window_radius: f32,
    pub item_radius: f32,
}

const FALLBACK_ACCENT: Color32 = Color32::from_rgb(0x63, 0xc5, 0xea);
const FALLBACK_WINDOW_RADIUS: f32 = 14.0;
const FALLBACK_ITEM_RADIUS: f32 = 10.0;

/// The theme files a palette reads, by file name.
const THEME_FILES: [&str; 6] = [
    "accent",
    "background",
    "primary",
    "corner_radii",
    "is_high_contrast",
    "is_dark",
];

impl Palette {
    pub fn load() -> Self {
        Self::load_from(cosmic_config_dir().as_deref(), &crate::icon_helper::data_dirs())
    }

    /// Reads the palette from a COSMIC config directory, with the theme COSMIC
    /// installs under `data_dirs` for what the user never set. Whatever is
    /// missing or unreadable keeps Faro's own dark or light value.
    pub fn load_from(dir: Option<&Path>, data_dirs: &[PathBuf]) -> Self {
        let is_dark = dir
            .and_then(|dir| fs::read_to_string(dir.join("com.system76.CosmicTheme.Mode/v1/is_dark")).ok())
            .is_none_or(|s| s.trim() != "false");

        let theme = if is_dark {
            "com.system76.CosmicTheme.Dark"
        } else {
            "com.system76.CosmicTheme.Light"
        };
        let file = |name: &str| load_theme_file(dir, data_dirs, theme, name);

        let mut palette = if is_dark {
            Self::builtin_dark()
        } else {
            Self::builtin_light()
        };
        if let Some(ron) = file("accent") {
            if let Some(accent) = ron::color_at(&ron, &["base"]) {
                palette.accent = opaque(accent);
            }
            if let Some(on) = ron::color_at(&ron, &["on"]) {
                palette.on_accent = opaque(on);
            }
        }
        let high_contrast = file("is_high_contrast").is_some_and(|text| text.trim() == "true");
        // High contrast surfaces are opaque; otherwise the compositor's blur shows through.
        let alpha = |translucent: u8| if high_contrast { 0xff } else { translucent };
        if let Some(ron) = file("background") {
            palette.apply_background(&ron, alpha(0xc8), alpha(0xb0));
        }
        if let Some(ron) = file("primary") {
            palette.apply_primary(&ron, alpha(0xf0), alpha(0xf4));
        }
        if let Some(ron) = file("corner_radii") {
            let radius = |name: &str| ron::first_number(ron::field(&ron, &[name])?);
            palette.window_radius = radius("radius_m").unwrap_or(palette.window_radius);
            palette.item_radius = radius("radius_s").unwrap_or(palette.item_radius);
        }
        if high_contrast {
            palette.make_high_contrast();
        }
        palette
    }

    fn builtin_dark() -> Self {
        Self {
            accent: FALLBACK_ACCENT,
            panel: Color32::from_rgba_unmultiplied(0x20, 0x22, 0x26, 0xc8),
            panel_border: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0x1c),
            card: Color32::from_rgba_unmultiplied(0x2c, 0x2e, 0x33, 0xf0),
            card_hover: Color32::from_rgba_unmultiplied(0x38, 0x3b, 0x41, 0xf4),
            card_border: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0x14),
            field: Color32::from_rgba_unmultiplied(0x14, 0x15, 0x18, 0xb0),
            text: Color32::from_rgb(0xee, 0xee, 0xee),
            text_dim: Color32::from_rgb(0x9a, 0x9c, 0xa2),
            on_accent: Color32::from_rgb(0x10, 0x12, 0x16),
            window_radius: FALLBACK_WINDOW_RADIUS,
            item_radius: FALLBACK_ITEM_RADIUS,
        }
    }

    fn builtin_light() -> Self {
        Self {
            accent: FALLBACK_ACCENT,
            panel: Color32::from_rgba_unmultiplied(0xf4, 0xf4, 0xf6, 0xc8),
            panel_border: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x1c),
            card: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xe0),
            card_hover: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xf8),
            card_border: Color32::from_rgba_unmultiplied(0x00, 0x00, 0x00, 0x14),
            field: Color32::from_rgba_unmultiplied(0xff, 0xff, 0xff, 0xd0),
            text: Color32::from_rgb(0x1c, 0x1c, 0x1e),
            text_dim: Color32::from_rgb(0x60, 0x62, 0x68),
            on_accent: Color32::from_rgb(0x10, 0x12, 0x16),
            window_radius: FALLBACK_WINDOW_RADIUS,
            item_radius: FALLBACK_ITEM_RADIUS,
        }
    }

    /// The window: the panel fill keeps the translucency that lets the
    /// compositor's blur show through; text and its dimmed form come from
    /// the container's on-color.
    fn apply_background(&mut self, ron: &str, panel_alpha: u8, field_alpha: u8) {
        let base = ron::color_at(ron, &["base"]).map(opaque);
        let on = ron::color_at(ron, &["on"]).map(opaque);
        if let Some(base) = base {
            self.panel = with_alpha(base, panel_alpha);
            self.field = with_alpha(base, field_alpha);
        }
        if let Some(on) = on {
            self.text = on;
            self.panel_border = with_alpha(on, 0x1c);
            self.text_dim = base.map_or(self.text_dim, |base| mix(on, base, 0.4));
        }
    }

    /// The cards. A theme whose hover color sits too close to its card color
    /// would make the selected card vanish, so that case derives the
    /// selection from the text color instead.
    fn apply_primary(&mut self, ron: &str, card_alpha: u8, hover_alpha: u8) {
        let Some(base) = ron::color_at(ron, &["base"]).map(opaque) else {
            return;
        };
        self.card = with_alpha(base, card_alpha);
        let on = ron::color_at(ron, &["on"]).map(opaque);
        if let Some(on) = on {
            self.card_border = with_alpha(on, 0x14);
        }
        let hover = ron::color_at(ron, &["component", "base"]).map(opaque);
        let hover = hover.filter(|hover| distance(*hover, base) >= MIN_SELECTION_STEP);
        self.card_hover = with_alpha(
            hover.unwrap_or_else(|| mix(base, on.unwrap_or(self.text), 0.14)),
            hover_alpha,
        );
    }

    /// High contrast: solid borders and no dimmed text.
    fn make_high_contrast(&mut self) {
        self.panel_border = with_alpha(self.text, 0xff);
        self.card_border = with_alpha(self.text, 0xb0);
        self.text_dim = self.text;
    }
}

/// Smallest channel-sum difference between a card and its selected form.
const MIN_SELECTION_STEP: u32 = 45;

fn opaque(color: Color32) -> Color32 {
    Color32::from_rgb(color.r(), color.g(), color.b())
}

/// `color`'s red, green and blue with a new alpha. Reads the unmultiplied
/// channels, since `Color32` stores them multiplied by alpha.
fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    let [r, g, b, _] = color.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

/// `from` moved `amount` of the way to `to`, in sRGB.
fn mix(from: Color32, to: Color32, amount: f32) -> Color32 {
    let channel = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * amount).round() as u8;
    Color32::from_rgb(
        channel(from.r(), to.r()),
        channel(from.g(), to.g()),
        channel(from.b(), to.b()),
    )
}

/// Sum of the per-channel differences.
fn distance(a: Color32, b: Color32) -> u32 {
    u32::from(a.r().abs_diff(b.r())) + u32::from(a.g().abs_diff(b.g())) + u32::from(a.b().abs_diff(b.b()))
}

/// A theme file's text in the order COSMIC itself looks it up: the user's
/// current format, the user's older one, then the installed default.
fn load_theme_file(dir: Option<&Path>, data_dirs: &[PathBuf], theme: &str, name: &str) -> Option<String> {
    let user = dir
        .into_iter()
        .flat_map(|dir| ["v2", "v1"].map(|version| dir.join(theme).join(version)));
    let installed = data_dirs.iter().map(|dir| dir.join("cosmic").join(theme).join("v2"));
    user.chain(installed)
        .find_map(|dir| fs::read_to_string(dir.join(name)).ok())
}

pub fn cosmic_config_dir() -> Option<PathBuf> {
    crate::paths::config_home().map(|dir| dir.join("cosmic"))
}

/// The interface font family the user picked in COSMIC Settings, if any.
pub fn interface_font() -> Option<String> {
    interface_font_from(cosmic_config_dir().as_deref()?)
}

fn interface_font_from(dir: &Path) -> Option<String> {
    let ron = fs::read_to_string(dir.join("com.system76.CosmicTk/v1/interface_font")).ok()?;
    ron::string_at(&ron, &["family"])
        .filter(|family| !family.is_empty())
        .map(str::to_owned)
}

/// Whether a file-system event under COSMIC's config directory changes what
/// the palette or the font reads.
pub fn is_theme_change(kind: &notify::EventKind, paths: &[PathBuf]) -> bool {
    !matches!(kind, notify::EventKind::Access(_))
        && paths.iter().any(|path| {
            let dir_name = |levels: usize| {
                path.ancestors()
                    .nth(levels)
                    .and_then(Path::file_name)
                    .map(|name| name.to_string_lossy().into_owned())
            };
            let file = path
                .file_name()
                .is_some_and(|name| THEME_FILES.iter().any(|f| name == *f));
            let theme_file = dir_name(2).is_some_and(|name| name.starts_with("com.system76.CosmicTheme.")) && file;
            let font_file = dir_name(2).is_some_and(|name| name == "com.system76.CosmicTk")
                && path.file_name().is_some_and(|name| name == "interface_font");
            theme_file || font_file
        })
}

/// Installs the interface font (via fontconfig) as egui's proportional font,
/// keeping egui's bundled fonts as fallbacks. Without a `family`, or when it
/// is not installed, fontconfig's sans-serif is used.
pub fn install_system_font(ctx: &egui::Context, family: Option<&str>) {
    let family = family.map_or_else(|| "sans-serif".to_owned(), fontconfig_escape);
    let font_file = |pattern: &str| -> Option<Vec<u8>> {
        let output = Command::new("fc-match")
            .args(["-f", "%{file}", pattern])
            .output()
            .ok()?;
        let path = String::from_utf8(output.stdout).ok()?;
        fs::read(path.trim()).ok()
    };

    let mut fonts = egui::FontDefinitions::default();
    for (name, pattern) in [
        ("system-sans", family.clone()),
        ("system-sans-bold", format!("{family}:bold")),
    ] {
        let Some(bytes) = font_file(&pattern) else {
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

/// A family name as a fontconfig pattern, with its separators escaped.
fn fontconfig_escape(family: &str) -> String {
    let mut out = String::with_capacity(family.len());
    for c in family.chars() {
        if matches!(c, '\\' | '-' | ':' | ',' | '=') {
            out.push('\\');
        }
        out.push(c);
    }
    out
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
        let dark = Palette::load_from(Some(&dir), &[]);
        assert_eq!(dark.accent, Color32::from_rgb(255, 0, 0));

        write_theme(&dir, "com.system76.CosmicTheme.Mode/v1/is_dark", "false");
        let light = Palette::load_from(Some(&dir), &[]);
        assert_eq!(light.accent, Color32::from_rgb(0, 0, 255));
        assert_ne!(light.panel, dark.panel);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn palette_without_theme_files_uses_the_fallback_accent() {
        let dir = scratch_dir("empty");
        assert_eq!(Palette::load_from(Some(&dir), &[]).accent, FALLBACK_ACCENT);
        assert_eq!(Palette::load_from(None, &[]).accent, FALLBACK_ACCENT);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_accent_comes_from_the_current_format_then_the_old_one_then_the_installed_theme() {
        let dir = scratch_dir("versions");
        let (user, data) = (dir.join("config"), dir.join("share"));
        let accent = || Palette::load_from(Some(&user), std::slice::from_ref(&data)).accent;

        write_theme(
            &data,
            "cosmic/com.system76.CosmicTheme.Dark/v2/accent",
            r##"(base: "#63D0DFFF", hover: "#000000FF")"##,
        );
        assert_eq!(accent(), Color32::from_rgb(0x63, 0xd0, 0xdf));

        write_theme(&user, "com.system76.CosmicTheme.Dark/v1/accent", RED);
        assert_eq!(accent(), Color32::from_rgb(255, 0, 0));

        write_theme(
            &user,
            "com.system76.CosmicTheme.Dark/v2/accent",
            "(\n    base: \"#FFAD00FF\",\n    hover: \"#E09E14FF\",\n)",
        );
        assert_eq!(accent(), Color32::from_rgb(255, 173, 0));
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
        assert!(changed(&modify, "/c/cosmic/com.system76.CosmicTheme.Dark/v2/accent"));
        assert!(changed(&modify, "/c/cosmic/com.system76.CosmicTheme.Mode/v1/is_dark"));
        assert!(!changed(&modify, "/c/cosmic/com.system76.CosmicTheme.Dark/v1/success"));
        assert!(!changed(&modify, "/c/cosmic/com.system76.Other/v1/accent"));
        assert!(!changed(
            &EventKind::Access(AccessKind::Any),
            "/c/cosmic/com.system76.CosmicTheme.Dark/v1/accent"
        ));
    }

    // Hand-written container files in COSMIC's v2 format.
    const WARM_BACKGROUND: &str = "(base: \"#301810FF\", component: (base: \"#402010FF\", on: \"#FFFFFFFF\"), divider: \"#000000FF\", on: \"#FFE0C0FF\")";
    const WARM_PRIMARY: &str = "(base: \"#502818FF\", component: (base: \"#703820FF\", hover: \"#804020FF\", on: \"#FFFFFFFF\"), divider: \"#000000FF\", on: \"#FFD0A0FF\")";
    const WARM_ACCENT: &str = "(base: \"#FF8000FF\", on: \"#201000FF\")";

    fn warm_theme(dir: &Path) {
        for (name, text) in [
            ("background", WARM_BACKGROUND),
            ("primary", WARM_PRIMARY),
            ("accent", WARM_ACCENT),
        ] {
            write_theme(dir, &format!("com.system76.CosmicTheme.Dark/v2/{name}"), text);
        }
    }

    #[test]
    fn container_colors_map_onto_the_palette() {
        let dir = scratch_dir("containers");
        warm_theme(&dir);
        let palette = Palette::load_from(Some(&dir), &[]);
        assert_eq!(palette.panel, Color32::from_rgba_unmultiplied(0x30, 0x18, 0x10, 0xc8));
        assert_eq!(palette.field, Color32::from_rgba_unmultiplied(0x30, 0x18, 0x10, 0xb0));
        assert_eq!(palette.card, Color32::from_rgba_unmultiplied(0x50, 0x28, 0x18, 0xf0));
        assert_eq!(
            palette.card_hover,
            Color32::from_rgba_unmultiplied(0x70, 0x38, 0x20, 0xf4)
        );
        assert_eq!(palette.text, Color32::from_rgb(0xff, 0xe0, 0xc0));
        assert_eq!(
            palette.panel_border,
            Color32::from_rgba_unmultiplied(0xff, 0xe0, 0xc0, 0x1c)
        );
        assert_eq!(
            palette.card_border,
            Color32::from_rgba_unmultiplied(0xff, 0xd0, 0xa0, 0x14)
        );
        assert_eq!(palette.accent, Color32::from_rgb(0xff, 0x80, 0x00));
        assert_eq!(palette.on_accent, Color32::from_rgb(0x20, 0x10, 0x00));
        // 40% of the way from the text color to the panel color.
        assert_eq!(palette.text_dim, Color32::from_rgb(0xac, 0x90, 0x7a));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_selection_color_too_close_to_the_card_is_derived_from_the_text() {
        let dir = scratch_dir("selection");
        warm_theme(&dir);
        write_theme(
            &dir,
            "com.system76.CosmicTheme.Dark/v2/primary",
            "(base: \"#000000FF\", component: (base: \"#050505FF\"), on: \"#FFFFFFFF\")",
        );
        let palette = Palette::load_from(Some(&dir), &[]);
        // 14% of the way from black to the white on-color.
        assert_eq!(palette.card_hover, Color32::from_rgba_unmultiplied(36, 36, 36, 0xf4));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_container_files_keep_faros_own_colors() {
        let dir = scratch_dir("partial");
        write_theme(&dir, "com.system76.CosmicTheme.Dark/v2/background", WARM_BACKGROUND);
        let palette = Palette::load_from(Some(&dir), &[]);
        let builtin = Palette::builtin_dark();
        assert_eq!(palette.card, builtin.card);
        assert_eq!(palette.card_hover, builtin.card_hover);
        assert_eq!(palette.on_accent, builtin.on_accent);
        assert_eq!(palette.panel, Color32::from_rgba_unmultiplied(0x30, 0x18, 0x10, 0xc8));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn container_colors_follow_the_light_theme_when_light_is_active() {
        let dir = scratch_dir("lightcolors");
        write_theme(&dir, "com.system76.CosmicTheme.Mode/v1/is_dark", "false");
        write_theme(&dir, "com.system76.CosmicTheme.Dark/v2/background", WARM_BACKGROUND);
        write_theme(
            &dir,
            "com.system76.CosmicTheme.Light/v2/background",
            "(base: \"#D7D7D7FF\", on: \"#090909FF\")",
        );
        let palette = Palette::load_from(Some(&dir), &[]);
        assert_eq!(palette.panel, Color32::from_rgba_unmultiplied(0xd7, 0xd7, 0xd7, 0xc8));
        assert_eq!(palette.text, Color32::from_rgb(9, 9, 9));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corner_radii_come_from_the_theme_with_faros_own_as_fallback() {
        let dir = scratch_dir("radii");
        assert_eq!(Palette::load_from(Some(&dir), &[]).window_radius, 14.0);
        assert_eq!(Palette::load_from(Some(&dir), &[]).item_radius, 10.0);
        let radii = |m: f32, s: f32| {
            format!("(radius_0: (0.0, 0.0, 0.0, 0.0), radius_s: ({s}, {s}, {s}, {s}), radius_m: ({m}, {m}, {m}, {m}))")
        };
        write_theme(&dir, "com.system76.CosmicTheme.Dark/v2/corner_radii", &radii(2.0, 1.0));
        let square = Palette::load_from(Some(&dir), &[]);
        assert_eq!((square.window_radius, square.item_radius), (2.0, 1.0));
        write_theme(&dir, "com.system76.CosmicTheme.Dark/v2/corner_radii", &radii(16.0, 8.0));
        let round = Palette::load_from(Some(&dir), &[]);
        assert_eq!((round.window_radius, round.item_radius), (16.0, 8.0));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn high_contrast_makes_surfaces_opaque_and_text_undimmed() {
        let dir = scratch_dir("contrast");
        warm_theme(&dir);
        let normal = Palette::load_from(Some(&dir), &[]);
        assert!(normal.panel.a() < 0xff && normal.text_dim != normal.text);
        write_theme(&dir, "com.system76.CosmicTheme.Dark/v2/is_high_contrast", "true");
        let high = Palette::load_from(Some(&dir), &[]);
        assert_eq!(high.panel, Color32::from_rgb(0x30, 0x18, 0x10));
        assert_eq!(high.card, Color32::from_rgb(0x50, 0x28, 0x18));
        assert_eq!(high.card_hover, Color32::from_rgb(0x70, 0x38, 0x20));
        assert_eq!(high.field, Color32::from_rgb(0x30, 0x18, 0x10));
        assert_eq!(high.text_dim, high.text);
        assert_eq!(high.panel_border, Color32::from_rgb(0xff, 0xe0, 0xc0));
        assert_eq!(
            high.card_border,
            Color32::from_rgba_unmultiplied(0xff, 0xe0, 0xc0, 0xb0)
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_interface_font_is_the_family_in_the_toolkit_file() {
        let dir = scratch_dir("font");
        assert_eq!(interface_font_from(&dir), None);
        write_theme(
            &dir,
            "com.system76.CosmicTk/v1/interface_font",
            "(\n    family: \"Noto Sans\",\n    weight: Normal,\n    stretch: Normal,\n    style: Normal,\n)",
        );
        assert_eq!(interface_font_from(&dir).as_deref(), Some("Noto Sans"));
        write_theme(&dir, "com.system76.CosmicTk/v1/interface_font", "(family: \"\")");
        assert_eq!(interface_font_from(&dir), None);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn fontconfig_patterns_escape_their_separators() {
        assert_eq!(fontconfig_escape("Open Sans"), "Open Sans");
        assert_eq!(fontconfig_escape("A-B:C,D"), "A\\-B\\:C\\,D");
    }

    #[test]
    fn container_radius_font_and_contrast_files_are_theme_changes() {
        use notify::{EventKind, event::ModifyKind};
        let modify = EventKind::Modify(ModifyKind::Any);
        let changed = |path: &str| is_theme_change(&modify, &[PathBuf::from(path)]);
        for name in ["background", "primary", "corner_radii", "is_high_contrast"] {
            assert!(
                changed(&format!("/c/cosmic/com.system76.CosmicTheme.Light/v2/{name}")),
                "{name}"
            );
        }
        assert!(changed("/c/cosmic/com.system76.CosmicTk/v1/interface_font"));
        assert!(!changed("/c/cosmic/com.system76.CosmicTk/v1/monospace_font"));
        assert!(!changed("/c/cosmic/com.system76.CosmicTheme.Dark/v2/secondary"));
    }
}

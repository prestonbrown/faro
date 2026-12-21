//! The config as the file holds it, with its defaults.

use super::*;

/// Colors come from the COSMIC theme (accent, light/dark); these are sizes.
#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(default)]
pub struct WindowConfig {
    pub padding: u32,
    pub border_radius: f32,
    pub gap: [u32; 2],
    /// If 1-100, the maximum width as a percentage of the monitor's width.
    /// If > 100, an absolute maximum in px.
    pub max_width: u32,
    /// Blur what is behind the switcher (needs compositor support).
    pub blur: bool,
    /// Milliseconds an Alt+Tab waits before the switcher appears; a quicker
    /// tap switches without showing it. 0 shows it at once.
    pub show_delay: u32,
}

/// The switcher's maximum width, read from `window.max_width`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaxWidth {
    /// 0 to 100: a percentage of the monitor's width.
    Percent(u32),
    /// Above 100: an absolute width in pixels.
    Pixels(u32),
}

impl MaxWidth {
    /// The width in pixels, or `None` while a percentage has no monitor width to apply to.
    pub fn resolve(self, monitor_width: u32) -> Option<u32> {
        match self {
            MaxWidth::Pixels(px) => Some(px),
            MaxWidth::Percent(percent) => Some(monitor_width * percent / 100).filter(|&px| px > 0),
        }
    }
}

impl WindowConfig {
    pub fn max_width(&self) -> MaxWidth {
        if self.max_width <= 100 {
            MaxWidth::Percent(self.max_width)
        } else {
            MaxWidth::Pixels(self.max_width)
        }
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            padding: 18,
            border_radius: 14.0,
            gap: [14, 14],
            max_width: 50,
            blur: true,
            show_delay: 150,
        }
    }
}

#[derive(Debug, Serialize, Deserialize, Clone, Copy, PartialEq)]
#[serde(default)]
pub struct ItemConfig {
    pub padding: u32,
    pub border_radius: f32,
    pub border_width: u32,
    pub icon_size: u32,
    pub thumbnail_height: u32,
}

impl Default for ItemConfig {
    fn default() -> Self {
        Self {
            padding: 8,
            border_radius: 10.0,
            border_width: 2,
            icon_size: 20,
            thumbnail_height: 130,
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize, Clone, Copy, PartialEq)]
pub enum RenderBackend {
    #[default]
    Default,
    Vulkan,
    Gl,
    Software,
}

impl RenderBackend {
    /// The backend that actually draws. `Default` is the GPU for the animated layouts (fan and
    /// carousel), which the software renderer cannot draw at 60 Hz on large screens, and the
    /// software renderer for the others, which keeps the daemon small.
    pub fn effective(self, style: Style) -> Self {
        match (self, style) {
            (Self::Default, Style::Fan | Style::Carousel) => Self::Vulkan,
            (Self::Default, _) => Self::Software,
            (other, _) => other,
        }
    }
}

impl From<RenderBackend> for Backends {
    fn from(val: RenderBackend) -> Self {
        match val {
            RenderBackend::Gl => Backends::GL,
            RenderBackend::Vulkan => Backends::VULKAN,
            _ => Backends::default(),
        }
    }
}

/// ```text
/// +----------------------------------------------------+
/// | Window                                             |
/// |   +--------------------+  +--------------------+   |
/// |   |Item                |  |Item                |   |
/// |   |+------------------+|  |+------------------+|   |
/// |   ||Preview           ||  ||Preview           ||   |
/// |   ||                  ||  ||                  ||   |
/// |   ||                  ||  ||                  ||   |
/// |   |+------------------+|  |+------------------+|   |
/// |   +--------------------+  +--------------------+   |
/// +----------------------------------------------------+
/// ```
#[derive(Default, Debug, Serialize, Deserialize, Clone, PartialEq)]
#[serde(default)]
pub struct Config {
    /// `Default` draws fan and carousel on the GPU and the other layouts in
    /// software, which keeps the daemon small. `Vulkan` and `Gl` always draw on
    /// the GPU and fall back to `Software` when none is usable.
    pub render_backend: RenderBackend,
    /// grid, icons, strip, list, carousel or fan
    pub style: Style,
    pub window: WindowConfig,
    pub item: ItemConfig,
    /// App ids shown in the "Pinned" section of the grid, icons and list
    /// layouts, in this order.
    pub pinned: Vec<String>,
}

#[cfg(test)]
mod tests {
    #[test]
    fn default_backend_uses_the_gpu_only_for_animated_layouts() {
        use super::RenderBackend::*;
        for style in [Style::Grid, Style::Icons, Style::Strip, Style::List] {
            assert_eq!(Default.effective(style), Software);
        }
        for style in [Style::Fan, Style::Carousel] {
            assert_eq!(Default.effective(style), Vulkan);
        }
        for style in Style::ALL {
            assert_eq!(Software.effective(style), Software);
            assert_eq!(Vulkan.effective(style), Vulkan);
            assert_eq!(Gl.effective(style), Gl);
        }
    }

    use super::*;

    #[test]
    fn max_width_is_a_percentage_up_to_100_and_pixels_above() {
        let width = |max_width| {
            WindowConfig {
                max_width,
                ..WindowConfig::default()
            }
            .max_width()
        };
        assert_eq!(width(0), MaxWidth::Percent(0));
        assert_eq!(width(100), MaxWidth::Percent(100));
        assert_eq!(width(101), MaxWidth::Pixels(101));
        assert_eq!(width(1920), MaxWidth::Pixels(1920));
    }

    #[test]
    fn max_width_resolves_against_the_monitor() {
        assert_eq!(MaxWidth::Percent(50).resolve(2000), Some(1000));
        assert_eq!(MaxWidth::Percent(50).resolve(0), None);
        assert_eq!(MaxWidth::Percent(0).resolve(2000), None);
        assert_eq!(MaxWidth::Pixels(700).resolve(0), Some(700));
    }
}

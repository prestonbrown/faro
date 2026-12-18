use std::{
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context;
use image::{DynamicImage, ImageReader};
use ini::Ini;
use lazy_static::lazy_static;
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

pub struct IconHelper;

/// An installed application's `.desktop` file, as far as Faro reads it.
pub struct DesktopEntry {
    path: PathBuf,
    stem: String,
    name: Option<String>,
    wm_class: Option<String>,
    exec_stem: Option<String>,
    icon: Option<String>,
}

lazy_static! {
    /// `$XDG_DATA_HOME` then `$XDG_DATA_DIRS`, which covers flatpak and snap exports.
    static ref DATA_DIRS: Vec<PathBuf> = {
        let home = env::var("HOME").ok().map(PathBuf::from);
        let mut dirs: Vec<PathBuf> = Vec::new();
        match env::var_os("XDG_DATA_HOME") {
            Some(dir) => dirs.push(PathBuf::from(dir)),
            None => dirs.extend(home.as_ref().map(|h| h.join(".local/share"))),
        }
        let system = env::var("XDG_DATA_DIRS")
            .unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
        dirs.extend(system.split(':').filter(|d| !d.is_empty()).map(PathBuf::from));
        dirs
    };

    static ref ICON_BASE_DIRS: Vec<PathBuf> = {
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Ok(home) = env::var("HOME") {
            dirs.push(Path::new(&home).join(".icons"));
        }
        dirs.extend(DATA_DIRS.iter().map(|dir| dir.join("icons")));
        dirs
    };

    static ref DESKTOP_ENTRIES: Vec<DesktopEntry> = IconHelper::load_desktop_entries();
}

impl DesktopEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The localized-free `Name=` value.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Whether this entry belongs to windows reporting `app_id`: file name,
    /// `StartupWMClass`, last reverse-DNS part of the file name, then the
    /// `Exec` program, in that order of preference.
    fn rules() -> [&'static dyn Fn(&DesktopEntry, &str) -> bool; 4] {
        fn same(candidate: &str, app_id: &str) -> bool {
            candidate.eq_ignore_ascii_case(app_id)
        }
        [
            &|e, id| same(&e.stem, id),
            &|e, id| e.wm_class.as_deref().is_some_and(|c| same(c, id)),
            &|e, id| e.stem.rsplit('.').next().is_some_and(|c| same(c, id)),
            &|e, id| e.exec_stem.as_deref().is_some_and(|c| same(c, id)),
        ]
    }
}

/// The first entry matching `app_id` by the best rule that matches any entry.
fn find_entry<'a>(entries: &'a [DesktopEntry], app_id: &str) -> Option<&'a DesktopEntry> {
    DesktopEntry::rules()
        .iter()
        .find_map(|rule| entries.iter().find(|entry| rule(entry, app_id)))
}

impl IconHelper {
    /// The desktop entry that launches the app whose windows report `app_id`.
    pub fn desktop_entry_for_app_id(app_id: &str) -> Option<&'static DesktopEntry> {
        find_entry(&DESKTOP_ENTRIES, app_id)
    }

    /// Themes searched in order; COSMIC's own first, hicolor as the spec's fallback.
    const THEMES: [&str; 4] = ["Cosmic", "Pop", "Adwaita", "hicolor"];
    const SIZES: [&str; 9] = [
        "scalable", "256x256", "512x512", "192x192", "128x128", "96x96", "64x64", "48x48", "32x32",
    ];
    const RENDER_SIZE: u32 = 128;

    fn load_desktop_entries() -> Vec<DesktopEntry> {
        let mut entries = Vec::new();
        for dir in DATA_DIRS.iter() {
            let Ok(dir_iter) = fs::read_dir(dir.join("applications")) else {
                continue;
            };
            for path in dir_iter.flatten().map(|entry| entry.path()) {
                if path.extension() != Some(OsStr::new("desktop")) {
                    continue;
                }
                let (Some(stem), Ok(ini)) = (
                    path.file_stem().and_then(OsStr::to_str),
                    Ini::load_from_file(&path),
                ) else {
                    continue;
                };
                let Some(section) = ini.section(Some("Desktop Entry")) else {
                    continue;
                };
                entries.push(DesktopEntry {
                    path: path.clone(),
                    name: section.get("Name").map(str::to_owned),
                    stem: stem.to_owned(),
                    wm_class: section.get("StartupWMClass").map(str::to_owned),
                    exec_stem: section.get("Exec").and_then(Self::exec_stem),
                    icon: section.get("Icon").map(|icon| icon.trim().to_owned()),
                });
            }
        }
        entries
    }

    fn exec_stem(exec: &str) -> Option<String> {
        let token = exec.split_whitespace().next()?.trim_matches('"');
        Path::new(token)
            .file_stem()
            .and_then(OsStr::to_str)
            .map(str::to_owned)
    }

    /// The icon name or path a window's app id maps to, via its desktop entry.
    fn icon_name_for_app_id(app_id: &str) -> Option<String> {
        Self::desktop_entry_for_app_id(app_id)?.icon.clone()
    }

    fn find_themed_icon(name: &str) -> Option<PathBuf> {
        for base in ICON_BASE_DIRS.iter() {
            for theme in Self::THEMES {
                for size in Self::SIZES {
                    for ext in ["svg", "png"] {
                        let path = base.join(theme).join(size).join("apps").join(format!("{name}.{ext}"));
                        if path.is_file() {
                            return Some(path);
                        }
                    }
                }
            }
        }
        DATA_DIRS.iter().find_map(|dir| {
            ["png", "svg", "xpm"]
                .iter()
                .map(|ext| dir.join("pixmaps").join(format!("{name}.{ext}")))
                .find(|path| path.is_file())
        })
    }

    fn resolve_icon_path(icon_value: &str) -> Option<PathBuf> {
        let icon_path = Path::new(icon_value);
        if icon_path.is_absolute() {
            return icon_path.is_file().then(|| icon_path.to_path_buf());
        }
        Self::find_themed_icon(icon_value)
    }

    fn read_image(path: &Path) -> anyhow::Result<DynamicImage> {
        if path.extension() != Some(OsStr::new("svg")) {
            return Ok(ImageReader::open(path)?.decode()?);
        }
        let tree = resvg::usvg::Tree::from_data(&fs::read(path)?, &Default::default())?;
        let size = Self::RENDER_SIZE;
        let mut pixmap = resvg::tiny_skia::Pixmap::new(size, size).context("pixmap")?;
        let scale = size as f32 / tree.size().width().max(tree.size().height());
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        // tiny-skia stores premultiplied alpha; image wants straight alpha.
        let rgba = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        let buffer = image::RgbaImage::from_raw(size, size, rgba).context("svg buffer")?;
        Ok(DynamicImage::ImageRgba8(buffer))
    }

    fn get_icon_for_app_id(app_id: &str) -> Option<DynamicImage> {
        let candidates = Self::icon_name_for_app_id(app_id)
            .into_iter()
            .chain([app_id.to_owned(), app_id.to_lowercase()]);
        candidates
            .filter_map(|name| Self::resolve_icon_path(&name))
            .find_map(|path| Self::read_image(&path).ok())
    }
}

pub struct IconWorker {
    sender: UnboundedSender<(String, DynamicImage)>,
    receiver: UnboundedReceiver<(String, DynamicImage)>,
}

impl IconWorker {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        Self { sender, receiver }
    }

    pub fn get_icon(&mut self, app_id: impl Into<String>) {
        let app_id = app_id.into();
        let sender = self.sender.clone();
        tokio::spawn(async move {
            if let Some(icon) = IconHelper::get_icon_for_app_id(&app_id) {
                let _ = sender.send((app_id, icon));
            }
        });
    }

    pub async fn recv(&mut self) -> Option<(String, DynamicImage)> {
        self.receiver.recv().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(stem: &str, wm_class: Option<&str>, exec: Option<&str>) -> DesktopEntry {
        DesktopEntry {
            path: PathBuf::from(format!("/apps/{stem}.desktop")),
            stem: stem.to_owned(),
            name: None,
            wm_class: wm_class.map(str::to_owned),
            exec_stem: exec.map(str::to_owned),
            icon: None,
        }
    }

    fn found(entries: &[DesktopEntry], app_id: &str) -> Option<String> {
        find_entry(entries, app_id).map(|e| e.stem.clone())
    }

    #[test]
    fn desktop_entries_match_by_stem_class_last_part_then_exec() {
        let entries = [
            entry("via-exec", None, Some("Calc")),
            entry("org.gnome.Calc", None, None),
            entry("other", Some("Calc"), None),
        ];
        // The file stem beats the class, the class beats the last part, the
        // last part beats the Exec program, whatever the file order.
        assert_eq!(found(&entries, "org.gnome.calc"), Some("org.gnome.Calc".into()));
        assert_eq!(found(&entries, "CALC"), Some("other".into()));
        assert_eq!(found(&entries[..2], "calc"), Some("org.gnome.Calc".into()));
        assert_eq!(found(&entries[..1], "calc"), Some("via-exec".into()));
        assert_eq!(found(&entries, "nothing"), None);
    }
}

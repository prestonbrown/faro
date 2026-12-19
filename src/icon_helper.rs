use std::{
    collections::{HashMap, HashSet},
    env,
    ffi::OsStr,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant, SystemTime},
};

use crate::{
    image_resizer::{BLOCKING_JOBS, run_blocking},
    launch::parse_exec,
};
use anyhow::Context;
use image::{DynamicImage, ImageReader};
use ini::Ini;
use lazy_static::lazy_static;
use tokio::sync::{
    Semaphore,
    mpsc::{self, UnboundedReceiver, UnboundedSender},
};

pub struct IconHelper;

/// An installed application's `.desktop` file, as far as Faro reads it.
#[derive(Clone)]
pub struct DesktopEntry {
    path: PathBuf,
    stem: String,
    name: Option<String>,
    wm_class: Option<String>,
    exec_stem: Option<String>,
    icon: Option<String>,
    /// `NoDisplay=true`: not meant for application menus.
    no_display: bool,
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

    /// The installed entries and when they were read.
    static ref DESKTOP_ENTRIES: Mutex<(Instant, Arc<Vec<DesktopEntry>>)> =
        Mutex::new((Instant::now(), Arc::new(IconHelper::load_desktop_entries())));
}

/// The XDG data directories, most specific first.
pub fn data_dirs() -> Vec<PathBuf> {
    DATA_DIRS.clone()
}

/// One test of whether a desktop entry belongs to an app id.
type MatchRule = &'static dyn Fn(&DesktopEntry, &str) -> bool;

impl DesktopEntry {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The file name without `.desktop`, which is also an app id that
    /// matches this entry.
    pub fn app_id(&self) -> &str {
        &self.stem
    }

    /// Whether application menus and pickers list this entry.
    pub fn is_listed(&self) -> bool {
        !self.no_display
    }

    /// The unlocalized `Name=` value.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// The `Name=` value, else `fallback`.
    pub fn name_or<'a>(&'a self, fallback: &'a str) -> &'a str {
        self.name().unwrap_or(fallback)
    }

    /// Whether this entry belongs to windows reporting `app_id`: file name,
    /// `StartupWMClass`, last reverse-DNS part of the file name, then the
    /// `Exec` program, in that order of preference.
    fn rules() -> [MatchRule; 4] {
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

/// The entries that can be used, from `found` in data-directory order with
/// whether each is usable (an application, not `Hidden`). An entry shadows
/// later ones with the same file name, so a user's `Hidden=true` copy removes
/// the system entry too.
fn usable_entries(found: Vec<(DesktopEntry, bool)>) -> Vec<DesktopEntry> {
    let mut seen = std::collections::HashSet::new();
    found
        .into_iter()
        .filter(|(entry, _)| seen.insert(entry.stem.clone()))
        .filter_map(|(entry, usable)| usable.then_some(entry))
        .collect()
}

/// Icon names to try for `app_id`, best first: the desktop entry's `Icon=`, the app id,
/// then the app id in lowercase.
fn icon_candidate_names(entry_icon: Option<&str>, app_id: &str) -> Vec<String> {
    entry_icon
        .into_iter()
        .chain([app_id, &app_id.to_lowercase()])
        .map(str::to_owned)
        .collect()
}

/// The first entry matching `app_id` by the best rule that matches any entry.
fn find_entry<'a>(entries: &'a [DesktopEntry], app_id: &str) -> Option<&'a DesktopEntry> {
    DesktopEntry::rules()
        .iter()
        .find_map(|rule| entries.iter().find(|entry| rule(entry, app_id)))
}

impl IconHelper {
    /// Shortest time between rereads of the installed entries.
    const RELOAD_AFTER: Duration = Duration::from_secs(30);

    /// The desktop entry that launches the app whose windows report `app_id`.
    /// On a miss the installed entries are read again (at most every
    /// `RELOAD_AFTER`), so apps installed since the daemon started are found.
    pub fn desktop_entry_for_app_id(app_id: &str) -> Option<DesktopEntry> {
        let entries = DESKTOP_ENTRIES.lock().unwrap().1.clone();
        if let Some(entry) = find_entry(&entries, app_id) {
            return Some(entry.clone());
        }
        let mut cache = DESKTOP_ENTRIES.lock().unwrap();
        if cache.0.elapsed() < Self::RELOAD_AFTER {
            return None;
        }
        *cache = (Instant::now(), Arc::new(Self::load_desktop_entries()));
        find_entry(&cache.1, app_id).cloned()
    }

    /// Every installed application, as of the last read.
    pub fn installed_entries() -> Arc<Vec<DesktopEntry>> {
        DESKTOP_ENTRIES.lock().unwrap().1.clone()
    }

    /// What to show for the app whose windows report `app_id`: its desktop
    /// entry's name, else the app id.
    pub fn app_name(app_id: &str) -> String {
        match Self::desktop_entry_for_app_id(app_id) {
            Some(entry) => entry.name_or(app_id).to_owned(),
            None => app_id.to_owned(),
        }
    }

    /// The icon file for the app whose windows report `app_id`, if one is installed.
    pub fn icon_path_for_app_id(app_id: &str) -> Option<PathBuf> {
        Self::icon_paths(app_id).next()
    }

    /// The icon files that exist for `app_id`, best first.
    fn icon_paths(app_id: &str) -> impl Iterator<Item = PathBuf> {
        let entry_icon = Self::icon_name_for_app_id(app_id);
        icon_candidate_names(entry_icon.as_deref(), app_id)
            .into_iter()
            .filter_map(|name| Self::resolve_icon_path(&name))
    }

    /// Themes searched in order; COSMIC's own first, hicolor as the spec's fallback.
    const THEMES: [&str; 4] = ["Cosmic", "Pop", "Adwaita", "hicolor"];
    const SIZES: [&str; 9] = [
        "scalable", "256x256", "512x512", "192x192", "128x128", "96x96", "64x64", "48x48", "32x32",
    ];
    const RENDER_SIZE: u32 = 128;

    fn load_desktop_entries() -> Vec<DesktopEntry> {
        let mut found = Vec::new();
        for dir in DATA_DIRS.iter() {
            let Ok(dir_iter) = fs::read_dir(dir.join("applications")) else {
                continue;
            };
            for path in dir_iter.flatten().map(|entry| entry.path()) {
                if path.extension() != Some(OsStr::new("desktop")) {
                    continue;
                }
                found.extend(Self::read_entry(&path));
            }
        }
        usable_entries(found)
    }

    /// Reads one `.desktop` file; the flag says whether it is usable (an
    /// application that is not `Hidden`).
    fn read_entry(path: &Path) -> Option<(DesktopEntry, bool)> {
        let stem = path.file_stem().and_then(OsStr::to_str)?;
        let ini = Ini::load_from_file(path).ok()?;
        let section = ini.section(Some("Desktop Entry"))?;
        let usable = section.get("Hidden").is_none_or(|v| v.trim() != "true")
            && section.get("Type").is_none_or(|v| v.trim() == "Application");
        let entry = DesktopEntry {
            path: path.to_path_buf(),
            name: section.get("Name").map(str::to_owned),
            stem: stem.to_owned(),
            wm_class: section.get("StartupWMClass").map(str::to_owned),
            exec_stem: section.get("Exec").and_then(Self::exec_stem),
            icon: section.get("Icon").map(|icon| icon.trim().to_owned()),
            no_display: section.get("NoDisplay").is_some_and(|v| v.trim() == "true"),
        };
        Some((entry, usable))
    }

    /// The file name, without extension, of the program an `Exec=` line runs.
    fn exec_stem(exec: &str) -> Option<String> {
        let program = parse_exec(exec).into_iter().next()?;
        Path::new(&program)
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
            // The resizer takes only RGBA; an opaque icon decodes to RGB.
            return Ok(ImageReader::open(path)?.decode()?.into_rgba8().into());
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

    /// The icon for `app_id`, unless its file is still the one `known` names.
    fn get_icon_for_app_id(app_id: &str, known: Option<&IconFile>) -> Option<(IconFile, DynamicImage)> {
        Self::first_new_icon(Self::icon_paths(app_id), known)
    }

    /// The first readable icon in `paths`; none if that one is `known`.
    fn first_new_icon(
        paths: impl Iterator<Item = PathBuf>,
        known: Option<&IconFile>,
    ) -> Option<(IconFile, DynamicImage)> {
        for path in paths {
            let Some(file) = IconFile::of(&path) else {
                continue;
            };
            if Some(&file) == known {
                return None;
            }
            if let Ok(image) = Self::read_image(&path) {
                return Some((file, image));
            }
        }
        None
    }
}

/// Identifies the contents of an icon file without reading it. Flatpak gives
/// every file the same modification time, but its real path names the build.
#[derive(Clone, PartialEq, Debug)]
struct IconFile {
    real_path: PathBuf,
    modified: SystemTime,
    len: u64,
}

impl IconFile {
    fn of(path: &Path) -> Option<Self> {
        let real_path = fs::canonicalize(path).ok()?;
        let meta = fs::metadata(&real_path).ok()?;
        Some(Self {
            modified: meta.modified().ok()?,
            len: meta.len(),
            real_path,
        })
    }
}

/// A finished lookup: the app id and its icon, if there is a new one.
type IconAnswer = (String, Option<(IconFile, DynamicImage)>);

pub struct IconWorker {
    sender: UnboundedSender<IconAnswer>,
    receiver: UnboundedReceiver<IconAnswer>,
    slots: Arc<Semaphore>,
    /// App ids whose lookup has been requested and not yet answered.
    in_flight: HashSet<String>,
    /// The file each icon handed out came from.
    loaded: HashMap<String, IconFile>,
}

impl Default for IconWorker {
    fn default() -> Self {
        Self::new()
    }
}

impl IconWorker {
    pub fn new() -> Self {
        let (sender, receiver) = mpsc::unbounded_channel();
        Self {
            sender,
            receiver,
            slots: Arc::new(Semaphore::new(BLOCKING_JOBS)),
            in_flight: HashSet::new(),
            loaded: HashMap::new(),
        }
    }

    /// Looks up again the icons handed out so far. `recv` returns the ones
    /// whose file changed, as when an app is updated.
    pub fn refresh(&mut self) {
        let app_ids: Vec<_> = self.loaded.keys().cloned().collect();
        for app_id in app_ids {
            self.get_icon(app_id);
        }
    }

    /// Looks the icon up on the blocking pool, once per app id at a time.
    pub fn get_icon(&mut self, app_id: impl Into<String>) {
        let app_id = app_id.into();
        if !self.in_flight.insert(app_id.clone()) {
            return;
        }
        let sender = self.sender.clone();
        let slots = self.slots.clone();
        let known = self.loaded.get(&app_id).cloned();
        tokio::spawn(async move {
            let lookup = app_id.clone();
            let icon = run_blocking(slots, move || IconHelper::get_icon_for_app_id(&lookup, known.as_ref()))
                .await
                .flatten();
            let _ = sender.send((app_id, icon));
        });
    }

    /// The next new icon; apps without one are skipped.
    pub async fn recv(&mut self) -> Option<(String, DynamicImage)> {
        loop {
            let (app_id, icon) = self.receiver.recv().await?;
            self.in_flight.remove(&app_id);
            if let Some((file, icon)) = icon {
                self.loaded.insert(app_id.clone(), file);
                return Some((app_id, icon));
            }
        }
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
            no_display: false,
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

    #[test]
    fn the_program_of_an_exec_line_may_be_a_quoted_path_with_spaces() {
        assert_eq!(
            IconHelper::exec_stem("\"/opt/My App/my-app\" --flag %U"),
            Some("my-app".into())
        );
        assert_eq!(IconHelper::exec_stem("env FOO=1 app"), Some("env".into()));
        assert_eq!(IconHelper::exec_stem("/usr/bin/calc.sh"), Some("calc".into()));
        assert_eq!(IconHelper::exec_stem(""), None);
    }

    #[test]
    fn icons_are_tried_from_the_entry_then_the_app_id_then_its_lowercase() {
        assert_eq!(
            icon_candidate_names(Some("calc-icon"), "Org.Calc"),
            ["calc-icon", "Org.Calc", "org.calc"]
        );
        assert_eq!(icon_candidate_names(None, "Calc"), ["Calc", "calc"]);
    }

    #[test]
    fn a_name_falls_back_to_what_the_caller_gives() {
        let mut named = entry("org.gnome.Calc", None, None);
        assert_eq!(named.name_or("fallback"), "fallback");
        named.name = Some("Calculator".into());
        assert_eq!(named.name_or("fallback"), "Calculator");
    }

    #[test]
    fn a_hidden_user_entry_removes_the_system_entry_of_the_same_name() {
        let found = vec![
            (entry("org.gnome.Calc", None, None), false),
            (entry("org.gnome.Calc", None, None), true),
            (entry("helper", None, None), false),
            (entry("files", None, None), true),
        ];
        let stems: Vec<_> = usable_entries(found).into_iter().map(|e| e.stem).collect();
        assert_eq!(stems, ["files"]);
    }

    #[test]
    fn a_no_display_entry_is_usable_for_matching_but_not_listed() {
        let dir = std::env::temp_dir().join(format!("faro-entries-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, extra: &str| {
            let path = dir.join(name);
            fs::write(
                &path,
                format!("[Desktop Entry]\nType=Application\nName=App\nExec=app\n{extra}"),
            )
            .unwrap();
            path
        };
        let shown = IconHelper::read_entry(&write("shown.desktop", "")).unwrap();
        let hidden_from_menus = IconHelper::read_entry(&write("helper.desktop", "NoDisplay=true\n")).unwrap();
        let removed = IconHelper::read_entry(&write("gone.desktop", "Hidden=true\n")).unwrap();
        let _ = fs::remove_dir_all(&dir);

        assert!(shown.0.is_listed() && shown.1);
        assert!(!hidden_from_menus.0.is_listed());
        assert!(hidden_from_menus.1, "still matches windows");
        assert!(!removed.1);
    }

    #[test]
    fn an_icon_is_read_again_only_when_its_file_changes() {
        let dir = std::env::temp_dir().join(format!("faro-icons-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("app.png");
        let write = |width| image::RgbaImage::new(width, 1).save(&path).unwrap();
        let look = |known: Option<&IconFile>| {
            IconHelper::first_new_icon([dir.join("missing.png"), path.clone()].into_iter(), known)
        };

        image::RgbImage::new(2, 1).save(&path).unwrap();
        let (_, opaque) = look(None).expect("an icon without transparency is read");
        assert!(opaque.as_rgba8().is_some(), "every icon comes out as RGBA");

        write(3);
        let (first, image) = look(None).expect("the first lookup reads the icon");
        assert_eq!(image.width(), 3);
        assert!(look(Some(&first)).is_none(), "the same file is not read again");

        write(900);
        let (second, image) = look(Some(&first)).expect("a replaced file is read again");
        assert_eq!(image.width(), 900);
        assert_ne!(first, second);
        let _ = fs::remove_dir_all(&dir);
    }
}

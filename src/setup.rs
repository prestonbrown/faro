//! First-run setup: binds Alt+Tab in the user's COSMIC shortcuts and makes sure
//! the daemon starts at login. Runs once per user; `faro unbind` reverses it.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::paths;

const NEXT_ACTION: &str = "WindowSwitcher";
const PREVIOUS_ACTION: &str = "WindowSwitcherPrevious";
const SYSTEM_AUTOSTART: &str = "/etc/xdg/autostart/faro.desktop";

/// Shell commands for the two switcher actions. COSMIC runs them with
/// `/bin/sh -c`; when Faro isn't running or is uninstalled, the built-in
/// switcher opens instead.
pub fn binding_commands(exe: &Path) -> (String, String) {
    let exe = shell_quote(&exe.to_string_lossy());
    (
        format!("{exe} show --next || cosmic-launcher alt-tab"),
        format!("{exe} show --previous || cosmic-launcher shift-alt-tab"),
    )
}

fn shell_quote(s: &str) -> String {
    if s.chars().all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', r"'\''"))
    }
}

fn ron_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', r"\\").replace('"', "\\\""))
}

/// How an existing binding for one action relates to Faro.
#[derive(Debug, PartialEq)]
enum Existing {
    Absent,
    Faro,
    /// Bound to something else the user chose; left alone.
    Other,
}

/// Finds `Action: "value",` on its own line; returns the line index and value.
fn find_action<'a>(lines: &[&'a str], action: &str) -> Option<(usize, &'a str)> {
    lines.iter().enumerate().find_map(|(i, line)| {
        let (key, rest) = line.trim().split_once(':')?;
        (key.trim() == action).then(|| (i, rest.trim().trim_end_matches(',').trim()))
    })
}

fn classify(value: Option<&str>) -> Existing {
    match value {
        None => Existing::Absent,
        Some(v) if v.contains("faro") => Existing::Faro,
        Some(v) if v.trim_matches('"').starts_with("cosmic-launcher ") => Existing::Absent,
        Some(_) => Existing::Other,
    }
}

/// Outcome of editing the shortcuts file.
#[derive(Debug, PartialEq)]
pub enum BindResult {
    /// New file contents to write.
    Write(String),
    AlreadyBound,
    /// The user bound Alt+Tab to another program; Faro doesn't take it over.
    TakenByOther,
}

/// Returns the shortcuts file with both switcher actions pointing at Faro,
/// keeping every other entry as written.
pub fn bind(existing: Option<&str>, next: &str, previous: &str) -> BindResult {
    let text = existing.unwrap_or("").trim();
    let text = if text.is_empty() { "{\n}" } else { text };
    let lines: Vec<&str> = text.lines().collect();

    let wanted = [(NEXT_ACTION, next), (PREVIOUS_ACTION, previous)];
    let found: Vec<_> = wanted.iter().map(|(a, _)| find_action(&lines, a)).collect();
    let states: Vec<_> = found.iter().map(|f| classify(f.map(|(_, v)| v))).collect();

    if states.contains(&Existing::Other) {
        return BindResult::TakenByOther;
    }
    let current_values: Vec<_> = found.iter().map(|f| f.map(|(_, v)| v)).collect();
    if wanted
        .iter()
        .zip(&current_values)
        .all(|((_, cmd), v)| *v == Some(ron_string(cmd).as_str()))
    {
        return BindResult::AlreadyBound;
    }

    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    let mut missing = Vec::new();
    for ((action, cmd), f) in wanted.iter().zip(&found) {
        let entry = format!("    {action}: {},", ron_string(cmd));
        match f {
            Some((i, _)) => out[*i] = entry,
            None => missing.push(entry),
        }
    }
    if !missing.is_empty() {
        let Some(close) = out.iter().rposition(|l| l.trim() == "}") else {
            return BindResult::Write(fresh_file(next, previous));
        };
        // The entry before the insertion point needs a trailing comma.
        if let Some(prev) = out[..close].iter_mut().rev().find(|l| !l.trim().is_empty()) {
            let t = prev.trim_end();
            if !t.ends_with(',') && !t.ends_with('{') {
                *prev = format!("{t},");
            }
        }
        for (k, entry) in missing.into_iter().enumerate() {
            out.insert(close + k, entry);
        }
    }
    BindResult::Write(out.join("\n") + "\n")
}

fn fresh_file(next: &str, previous: &str) -> String {
    format!(
        "{{\n    {NEXT_ACTION}: {},\n    {PREVIOUS_ACTION}: {},\n}}\n",
        ron_string(next),
        ron_string(previous)
    )
}

/// Whether the shortcuts file points both switcher actions at Faro.
pub fn is_bound(text: &str) -> bool {
    let lines: Vec<&str> = text.lines().collect();
    [NEXT_ACTION, PREVIOUS_ACTION]
        .iter()
        .all(|action| classify(find_action(&lines, action).map(|(_, v)| v)) == Existing::Faro)
}

/// Whether the current user's shortcuts file has Alt+Tab bound to Faro.
pub fn is_bound_for_user() -> bool {
    shortcuts_path()
        .and_then(|path| fs::read_to_string(path).ok())
        .is_some_and(|text| is_bound(&text))
}

/// Removes Faro's two entries, so COSMIC's own switcher is used again.
/// Returns `None` when there is nothing of Faro's to remove.
pub fn unbind(existing: &str) -> Option<String> {
    let mut removed = false;
    let kept: Vec<&str> = existing
        .lines()
        .filter(|line| {
            let ours = [NEXT_ACTION, PREVIOUS_ACTION]
                .iter()
                .any(|a| find_action(&[line], a).is_some_and(|(_, v)| classify(Some(v)) == Existing::Faro));
            removed |= ours;
            !ours
        })
        .collect();
    removed.then(|| kept.join("\n") + "\n")
}

fn shortcuts_path() -> Option<PathBuf> {
    Some(paths::config_home()?.join("cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions"))
}

fn user_autostart_path() -> Option<PathBuf> {
    Some(paths::config_home()?.join("autostart/faro.desktop"))
}

fn marker_path() -> Option<PathBuf> {
    Some(paths::state_home()?.join("faro/setup-done"))
}

fn is_cosmic() -> bool {
    std::env::var("XDG_CURRENT_DESKTOP").is_ok_and(|d| d.split(':').any(|p| p.eq_ignore_ascii_case("cosmic")))
}

/// Writes `contents` to `path`, keeping one backup of what was there.
fn write_with_backup(path: &Path, contents: &str) -> anyhow::Result<()> {
    if path.exists() {
        fs::copy(path, path.with_extension("faro-backup"))?;
    }
    crate::fs_util::replace_atomically(path, contents.as_bytes())?;
    Ok(())
}

/// What `install` did that the caller may want to tell the user.
#[derive(Debug, PartialEq)]
pub struct InstallReport {
    /// Alt+Tab is bound to another program, which Faro leaves alone.
    pub alt_tab_taken_by_other: bool,
}

/// Where setup writes; each is `None` when the user's home is unknown.
struct SetupPaths {
    shortcuts: Option<PathBuf>,
    autostart: Option<PathBuf>,
    /// The package's autostart entry; when it exists, the user's own is not needed.
    system_autostart: PathBuf,
    marker: Option<PathBuf>,
}

impl SetupPaths {
    fn for_user() -> Self {
        Self {
            shortcuts: shortcuts_path(),
            autostart: user_autostart_path(),
            system_autostart: PathBuf::from(SYSTEM_AUTOSTART),
            marker: marker_path(),
        }
    }
}

/// Binds Alt+Tab and sets up autostart for this user, pointing both at the
/// running `faro` binary.
pub fn install() -> anyhow::Result<InstallReport> {
    install_with(&std::env::current_exe()?)
}

/// Like `install`, for programs other than `faro` (the settings window) that
/// must bind the `faro` binary at `exe`.
pub fn install_with(exe: &Path) -> anyhow::Result<InstallReport> {
    install_at(exe, &SetupPaths::for_user())
}

fn install_at(exe: &Path, paths: &SetupPaths) -> anyhow::Result<InstallReport> {
    let (next, previous) = binding_commands(exe);
    let path = paths
        .shortcuts
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("no home directory"))?;
    let existing = fs::read_to_string(path).ok();
    let mut report = InstallReport {
        alt_tab_taken_by_other: false,
    };
    match bind(existing.as_deref(), &next, &previous) {
        BindResult::Write(contents) => {
            write_with_backup(path, &contents)?;
            tracing::info!("bound Alt+Tab to Faro in {}", path.display());
        }
        BindResult::AlreadyBound => {}
        BindResult::TakenByOther => {
            report.alt_tab_taken_by_other = true;
            tracing::warn!("Alt+Tab is bound to another program in {}; left as is", path.display())
        }
    }

    // The user's entry hides a package's, so one that Faro wrote for another binary, or to
    // turn autostart off, is dropped when the package has an entry and rewritten when not.
    if let Some(autostart) = &paths.autostart {
        let wanted = autostart_entry(exe);
        let current = fs::read_to_string(autostart).ok();
        let stale = current.as_deref().is_some_and(|s| s != wanted && is_our_autostart(s));
        if paths.system_autostart.exists() {
            if stale {
                fs::remove_file(autostart)?;
            }
        } else if stale || !autostart.exists() {
            write_with_backup(autostart, &wanted)?;
        }
    }

    if let Some(marker) = &paths.marker {
        if let Some(dir) = marker.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(marker, env!("CARGO_PKG_VERSION"))?;
    }
    Ok(report)
}

fn autostart_entry(exe: &Path) -> String {
    format!(
        "[Desktop Entry]\nType=Application\nName=Faro\nComment=Window switcher\nExec={} daemon\nNoDisplay=true\n",
        shell_quote(&exe.to_string_lossy())
    )
}

/// Whether Faro wrote this autostart entry: `install` starts the daemon,
/// `uninstall` hides the package's entry. Anything else is the user's own.
fn is_our_autostart(text: &str) -> bool {
    let exe = text
        .lines()
        .find_map(|line| line.strip_prefix("Exec=")?.strip_suffix(" daemon"));
    match exe {
        Some(exe) => text == autostart_entry(Path::new(exe.trim_matches('\''))),
        None => text.contains("Name=Faro") && text.contains("Hidden=true"),
    }
}

/// Restores COSMIC's switcher and stops the daemon from starting at login.
pub fn uninstall() -> anyhow::Result<()> {
    if let Some(path) = shortcuts_path()
        && let Ok(existing) = fs::read_to_string(&path)
        && let Some(contents) = unbind(&existing)
    {
        write_with_backup(&path, &contents)?;
        println!("Alt+Tab opens COSMIC's switcher again.");
    }
    if let Some(autostart) = user_autostart_path() {
        if Path::new(SYSTEM_AUTOSTART).exists() {
            // Hides the package's entry for this user (XDG autostart spec).
            write_with_backup(
                &autostart,
                "[Desktop Entry]\nType=Application\nName=Faro\nHidden=true\n",
            )?;
        } else if autostart.exists() {
            fs::remove_file(&autostart)?;
        }
        println!("Faro will no longer start at login.");
    }
    // The marker stays, so the daemon won't bind Alt+Tab again on its own.
    if let Some(marker) = marker_path() {
        if let Some(dir) = marker.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(marker, env!("CARGO_PKG_VERSION"))?;
    }
    Ok(())
}

/// Called when the daemon starts: sets things up the first time only.
pub fn first_run() {
    if !is_cosmic() {
        return;
    }
    let Some(marker) = marker_path() else { return };
    if marker.exists() {
        return;
    }
    if let Err(err) = install() {
        tracing::warn!("first-run setup failed: {err:#}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NEXT: &str = "/usr/bin/faro show --next || cosmic-launcher alt-tab";
    const PREV: &str = "/usr/bin/faro show --previous || cosmic-launcher shift-alt-tab";

    fn written(r: BindResult) -> String {
        match r {
            BindResult::Write(s) => s,
            other => panic!("expected a write, got {other:?}"),
        }
    }

    #[test]
    fn a_file_written_by_bind_is_bound_and_unbind_output_is_not() {
        let bound = written(bind(Some("{\n    Terminal: \"ghostty\",\n}\n"), NEXT, PREV));
        assert!(is_bound(&bound));
        assert!(!is_bound(&unbind(&bound).unwrap()));
    }

    #[test]
    fn bound_needs_both_actions_pointing_at_faro() {
        let only_next = "{\n    WindowSwitcher: \"/usr/bin/faro show --next || cosmic-launcher alt-tab\",\n}\n";
        let other = "{\n    WindowSwitcher: \"rofi\",\n    WindowSwitcherPrevious: \"rofi\",\n}\n";
        let cosmic = "{\n    WindowSwitcher: \"cosmic-launcher alt-tab\",\n    WindowSwitcherPrevious: \"cosmic-launcher shift-alt-tab\",\n}\n";
        assert!(!is_bound(only_next));
        assert!(!is_bound(other));
        assert!(!is_bound(cosmic));
        assert!(!is_bound(""));
    }

    fn temp_paths(name: &str) -> (PathBuf, SetupPaths) {
        let dir = std::env::temp_dir().join(format!("faro-setup-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let paths = SetupPaths {
            shortcuts: Some(dir.join("system_actions")),
            autostart: Some(dir.join("autostart/faro.desktop")),
            system_autostart: dir.join("no-system-autostart"),
            marker: Some(dir.join("state/setup-done")),
        };
        (dir, paths)
    }

    #[test]
    fn installing_binds_the_given_binary_for_alt_tab_and_autostart() {
        let (dir, paths) = temp_paths("binary");

        let report = install_at(Path::new("/opt/faro/faro"), &paths).unwrap();

        let shortcuts = fs::read_to_string(paths.shortcuts.as_ref().unwrap()).unwrap();
        let autostart = fs::read_to_string(paths.autostart.as_ref().unwrap()).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(!report.alt_tab_taken_by_other);
        assert!(shortcuts.contains("\"/opt/faro/faro show --next"), "{shortcuts}");
        assert!(shortcuts.contains("/opt/faro/faro show --previous"), "{shortcuts}");
        assert!(!shortcuts.contains("faro-settings"));
        assert!(autostart.contains("Exec=/opt/faro/faro daemon\n"), "{autostart}");
    }

    /// The user's autostart entry after `install_at("/usr/bin/faro")` ran over `before`.
    fn autostart_after(name: &str, before: &str, packaged: bool) -> Option<String> {
        let (dir, paths) = temp_paths(name);
        let autostart = paths.autostart.as_ref().unwrap();
        fs::create_dir_all(autostart.parent().unwrap()).unwrap();
        fs::write(autostart, before).unwrap();
        if packaged {
            fs::write(&paths.system_autostart, "").unwrap();
        }
        install_at(Path::new("/usr/bin/faro"), &paths).unwrap();
        let after = fs::read_to_string(autostart).ok();
        let _ = fs::remove_dir_all(&dir);
        after
    }

    const HAND_INSTALL: &str = "[Desktop Entry]\nType=Application\nName=Faro\nComment=Window switcher\nExec=/home/u/.local/bin/faro daemon\nNoDisplay=true\n";
    const TURNED_OFF: &str = "[Desktop Entry]\nType=Application\nName=Faro\nHidden=true\n";

    #[test]
    fn the_packages_autostart_replaces_an_entry_faro_wrote_earlier() {
        assert_eq!(autostart_after("pkg-hand", HAND_INSTALL, true), None);
        assert_eq!(autostart_after("pkg-off", TURNED_OFF, true), None);
    }

    #[test]
    fn without_a_package_an_entry_faro_wrote_earlier_starts_the_new_binary() {
        for (name, before) in [("own-hand", HAND_INSTALL), ("own-off", TURNED_OFF)] {
            let after = autostart_after(name, before, false).unwrap();
            assert!(after.contains("Exec=/usr/bin/faro daemon\n"), "{after}");
            assert!(!after.contains("Hidden"), "{after}");
        }
    }

    #[test]
    fn an_autostart_entry_the_user_edited_is_kept() {
        let edited = HAND_INSTALL.replace("Exec=", "Exec=env RUST_LOG=debug ");
        let renamed = HAND_INSTALL.replace("Comment=Window switcher", "Comment=mine");
        for (i, text) in [edited, renamed].iter().enumerate() {
            for packaged in [true, false] {
                let name = format!("edited-{i}-{packaged}");
                assert_eq!(autostart_after(&name, text, packaged).as_ref(), Some(text));
            }
        }
    }

    #[test]
    fn installing_over_another_programs_binding_reports_it_and_keeps_the_binding() {
        let (dir, paths) = temp_paths("taken");
        let other = "{\n    WindowSwitcher: \"rofi\",\n}\n";
        fs::create_dir_all(&dir).unwrap();
        fs::write(paths.shortcuts.as_ref().unwrap(), other).unwrap();

        let report = install_at(Path::new("/opt/faro/faro"), &paths).unwrap();

        let after = fs::read_to_string(paths.shortcuts.as_ref().unwrap()).unwrap();
        let _ = fs::remove_dir_all(&dir);
        assert!(report.alt_tab_taken_by_other);
        assert_eq!(after, other);
    }

    #[test]
    fn creates_the_file_when_missing() {
        let out = written(bind(None, NEXT, PREV));
        assert_eq!(
            out,
            "{\n    WindowSwitcher: \"/usr/bin/faro show --next || cosmic-launcher alt-tab\",\n    WindowSwitcherPrevious: \"/usr/bin/faro show --previous || cosmic-launcher shift-alt-tab\",\n}\n"
        );
    }

    #[test]
    fn keeps_other_entries_and_adds_a_missing_comma() {
        let existing = "{\n    Terminal: \"ghostty\"\n}\n";
        let out = written(bind(Some(existing), NEXT, PREV));
        assert!(
            out.starts_with("{\n    Terminal: \"ghostty\",\n    WindowSwitcher: "),
            "{out}"
        );
        assert!(out.trim_end().ends_with('}'));
    }

    #[test]
    fn replaces_an_older_faro_binding_and_is_then_stable() {
        let existing = "{\n    WindowSwitcher: \"/old/faro show --next\",\n    WindowSwitcherPrevious: \"/old/faro show --previous\",\n}\n";
        let out = written(bind(Some(existing), NEXT, PREV));
        assert!(!out.contains("/old/"));
        assert_eq!(out.matches("WindowSwitcher:").count(), 1);
        assert_eq!(bind(Some(&out), NEXT, PREV), BindResult::AlreadyBound);
    }

    #[test]
    fn takes_over_the_stock_launcher_binding() {
        let existing = "{\n    WindowSwitcher: \"cosmic-launcher alt-tab\",\n}\n";
        let out = written(bind(Some(existing), NEXT, PREV));
        assert!(!out.contains("\"cosmic-launcher alt-tab\""));
        assert!(out.contains("WindowSwitcherPrevious:"));
    }

    #[test]
    fn leaves_a_binding_to_another_program_alone() {
        let existing = "{\n    WindowSwitcher: \"rofi -show window\",\n}\n";
        assert_eq!(bind(Some(existing), NEXT, PREV), BindResult::TakenByOther);
    }

    #[test]
    fn unbind_removes_only_faro_entries() {
        let bound = written(bind(Some("{\n    Terminal: \"ghostty\",\n}\n"), NEXT, PREV));
        let out = unbind(&bound).unwrap();
        assert_eq!(out, "{\n    Terminal: \"ghostty\",\n}\n");
        assert_eq!(unbind(&out), None);
    }

    #[test]
    fn writing_through_a_symlink_keeps_the_link_the_mode_and_a_backup() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = std::env::temp_dir().join(format!("faro-setup-link-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let real = dir.join("dotfiles-actions");
        let link = dir.join("system_actions");
        fs::write(&real, "old\n").unwrap();
        fs::set_permissions(&real, fs::Permissions::from_mode(0o600)).unwrap();
        symlink(&real, &link).unwrap();

        write_with_backup(&link, "new\n").unwrap();

        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&real).unwrap(), "new\n");
        assert_eq!(fs::metadata(&real).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(
            fs::read_to_string(dir.join("system_actions.faro-backup")).unwrap(),
            "old\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quotes_paths_with_spaces_for_the_shell() {
        let (next, _) = binding_commands(Path::new("/home/a b/faro"));
        assert_eq!(next, "'/home/a b/faro' show --next || cosmic-launcher alt-tab");
    }
}

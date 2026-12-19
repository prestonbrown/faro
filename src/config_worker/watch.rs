//! Watching the config file and COSMIC's theme for changes.

use super::*;

pub enum ConfigEvent {
    Updated,
    /// COSMIC's accent color or light/dark mode changed.
    ThemeChanged,
}

pub struct ConfigHandle {
    config: Config,
    path: Option<PathBuf>,
    event_rx: UnboundedReceiver<ConfigEvent>,
}

impl Default for ConfigHandle {
    fn default() -> Self {
        Self::new()
    }
}

impl ConfigHandle {
    pub fn new() -> Self {
        let (event_tx, event_rx) = mpsc::unbounded_channel();

        let Some(config_path) = config_file_path() else {
            tracing::warn!("Config file location could not be determined (requires XDG_CONFIG_HOME or HOME)");
            return ConfigHandle {
                config: Config::default(),
                path: None,
                event_rx,
            };
        };

        let config = load_config_or_default(&config_path);
        let path = Some(config_path.clone());

        tokio::spawn(async move {
            use notify::Event;

            let Some(config_dir) = config_path.parent().map(Path::to_path_buf) else {
                return;
            };
            // Watch the directory so a file created later is noticed too.
            if let Err(err) = fs::create_dir_all(&config_dir) {
                tracing::warn!("Failed to create config directory: {}", err);
                return;
            }

            let (tx, rx) = std::sync::mpsc::channel();

            let mut watcher = match notify::recommended_watcher(tx) {
                Ok(watcher) => watcher,
                Err(err) => {
                    tracing::warn!("Failed to watch config file! {}", err);
                    return;
                }
            };

            if let Err(err) = watcher.watch(&config_dir, notify::RecursiveMode::NonRecursive) {
                tracing::warn!("Failed to watch config directory: {}", err);
                return;
            };
            // A symlinked config file is edited where it points, so that
            // directory is watched too.
            let target = fs::canonicalize(&config_path).ok().filter(|t| *t != config_path);
            if let Some(target_dir) = target.as_deref().and_then(Path::parent)
                && let Err(err) = watcher.watch(target_dir, notify::RecursiveMode::NonRecursive)
            {
                tracing::warn!("Failed to watch {}: {}", target_dir.display(), err);
            }
            // COSMIC's theme files live under the desktop's config directory.
            if let Some(cosmic_dir) = crate::theme::cosmic_config_dir()
                && cosmic_dir.is_dir()
                && let Err(err) = watcher.watch(&cosmic_dir, notify::RecursiveMode::Recursive)
            {
                tracing::warn!("Failed to watch {}: {}", cosmic_dir.display(), err);
            }
            let names: Vec<_> = [Some(config_path.as_path()), target.as_deref()]
                .into_iter()
                .flatten()
                .filter_map(Path::file_name)
                .map(|name| name.to_os_string())
                .collect();

            let (async_tx, mut async_rx) = tokio::sync::mpsc::unbounded_channel();
            std::thread::spawn(move || {
                while let Ok(val) = rx.recv() {
                    if async_tx.send(val).is_err() {
                        break;
                    }
                }
            });

            // Keep the watcher alive for as long as events are consumed.
            let _watcher = watcher;
            loop {
                tokio::select! {
                    Some(event) = async_rx.recv() => {
                        let Ok(Event { kind, paths, .. }) = event else { continue };
                        let change = if is_config_change(&kind, &paths, &names) {
                            ConfigEvent::Updated
                        } else if crate::theme::is_theme_change(&kind, &paths) {
                            ConfigEvent::ThemeChanged
                        } else {
                            continue;
                        };
                        if event_tx.send(change).is_err() {
                            break;
                        }
                    }
                    _ = event_tx.closed() => break
                }
            }
        });

        Self { config, event_rx, path }
    }

    pub fn get_config(&self) -> &Config {
        &self.config
    }

    pub async fn recv(&mut self) -> Option<ConfigEvent> {
        while let Some(event) = self.event_rx.recv().await {
            match event {
                ConfigEvent::ThemeChanged => return Some(event),
                ConfigEvent::Updated => {
                    if let Some(path) = &self.path {
                        match load_config(path) {
                            Ok(new_config) => {
                                self.config = new_config;
                                return Some(event);
                            }
                            Err(err) => tracing::warn!("Failed to parse updated config: {}", err),
                        }
                    }
                }
            }
        }
        None
    }

    /// Saves a new default style, as chosen from the switcher's toolbar.
    pub fn set_style(&mut self, style: Style) {
        self.config.style = style;
        let Some(path) = &self.path else { return };
        if let Err(err) = save_style(path, style) {
            tracing::warn!("Failed to save style: {}", err);
        }
    }

    pub fn requires_monitor_width(&self) -> bool {
        matches!(self.config.window.max_width(), MaxWidth::Percent(_))
    }
}

/// Whether a file-system event touches the config file: anything but a plain
/// read, on a path whose file name is one of the watched `names`.
fn is_config_change(kind: &notify::EventKind, paths: &[std::path::PathBuf], names: &[std::ffi::OsString]) -> bool {
    !matches!(kind, notify::EventKind::Access(_))
        && paths
            .iter()
            .any(|p| p.file_name().is_some_and(|n| names.iter().any(|m| m == n)))
}

#[cfg(test)]
mod tests {
    use notify::{
        EventKind,
        event::{AccessKind, CreateKind, ModifyKind, RemoveKind},
    };
    use std::{ffi::OsString, path::PathBuf};

    fn names() -> Vec<OsString> {
        vec![OsString::from("faro.toml")]
    }

    #[test]
    fn writes_creates_and_removals_of_the_config_file_count_as_changes() {
        let paths = [PathBuf::from("/cfg/faro/faro.toml")];
        for kind in [
            EventKind::Modify(ModifyKind::Any),
            EventKind::Create(CreateKind::File),
            EventKind::Remove(RemoveKind::File),
        ] {
            assert!(super::is_config_change(&kind, &paths, &names()), "{kind:?}");
        }
    }

    #[test]
    fn reading_the_config_file_is_not_a_change() {
        let paths = [PathBuf::from("/cfg/faro/faro.toml")];
        assert!(!super::is_config_change(
            &EventKind::Access(AccessKind::Any),
            &paths,
            &names()
        ));
    }

    #[test]
    fn events_on_other_files_in_the_directory_are_not_changes() {
        let paths = [PathBuf::from("/cfg/faro/other.toml"), PathBuf::from("/cfg/faro")];
        assert!(!super::is_config_change(
            &EventKind::Modify(ModifyKind::Any),
            &paths,
            &names()
        ));
    }

    #[test]
    fn one_matching_path_among_several_is_enough() {
        let paths = [
            PathBuf::from("/cfg/faro/faro.toml.tmp"),
            PathBuf::from("/other/faro.toml"),
        ];
        assert!(super::is_config_change(
            &EventKind::Modify(ModifyKind::Any),
            &paths,
            &names()
        ));
    }
}

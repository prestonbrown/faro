//! Where the current user's configuration and state live, per the XDG base directory spec.

use std::path::PathBuf;

/// An XDG base directory: the variable if it holds an absolute path, else
/// `$HOME/<fallback>` (the spec says to ignore empty or relative values).
fn xdg_dir(var: Option<std::ffi::OsString>, home: Option<std::ffi::OsString>, fallback: &str) -> Option<PathBuf> {
    var.map(PathBuf::from).filter(|p| p.is_absolute()).or_else(|| {
        home.map(PathBuf::from)
            .filter(|h| h.is_absolute())
            .map(|h| h.join(fallback))
    })
}

pub fn config_home() -> Option<PathBuf> {
    xdg_dir(std::env::var_os("XDG_CONFIG_HOME"), std::env::var_os("HOME"), ".config")
}

pub fn state_home() -> Option<PathBuf> {
    xdg_dir(
        std::env::var_os("XDG_STATE_HOME"),
        std::env::var_os("HOME"),
        ".local/state",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_or_relative_xdg_values_fall_back_to_home() {
        let home = Some("/home/u".into());
        assert_eq!(
            xdg_dir(Some("".into()), home.clone(), ".config"),
            Some("/home/u/.config".into())
        );
        assert_eq!(
            xdg_dir(Some("rel".into()), home.clone(), ".config"),
            Some("/home/u/.config".into())
        );
        assert_eq!(xdg_dir(Some("/x".into()), home, ".config"), Some("/x".into()));
        assert_eq!(xdg_dir(None, Some("".into()), ".config"), None);
    }
}

<img src="packaging/io.github.prestonbrown.Faro.svg" alt="" width="96" align="right">

# Faro

Faro is an Alt+Tab window switcher for the COSMIC desktop. It shows a preview of each open window, on every
workspace.

![The fan layout](docs/screenshots/fan.png)

The [manual](docs/MANUAL.md) covers each layout, the settings, the keys and troubleshooting.

## What it does

- Six layouts: grid, icons, strip, list, carousel and fan
- Search by typing part of a window title or app ID
- Pinned apps and recently closed windows in the grid, icons and list layouts
- Follows the COSMIC theme's colors, font, corner radii and high contrast setting
- A settings window and a text config file

## Install

Releases are on the [releases page](https://github.com/prestonbrown/faro/releases).

### Debian, Ubuntu, Pop!_OS

```sh
sudo apt install ./faro_*_amd64.deb
```

Faro starts for users who are logged in to COSMIC, and at each login after that. On its first run for a user
it binds Alt+Tab and Shift+Alt+Tab in that user's COSMIC shortcuts.

If you installed Faro by hand before, run `/usr/bin/faro bind` once, then delete the old files.

### Other distributions

Extract `faro-x86_64-linux.tar.gz`, copy `faro` and `faro-settings` to a directory on your `PATH` such as
`~/.local/bin`, and run `faro` once. On its first run Faro binds Alt+Tab and adds itself to
`~/.config/autostart`.

### From source

Needs Rust and the Wayland and xkbcommon headers (`libwayland-dev` and `libxkbcommon-dev` on Debian and
Ubuntu).

```sh
cargo install --locked --git https://github.com/prestonbrown/faro faro faro-settings
faro
```

This installs the two programs without the launcher entry, icon or man pages.

### Removing

Run `faro unbind` to give Alt+Tab back to COSMIC, then remove the package or the files. If you skip this,
Alt+Tab falls back to COSMIC's switcher once Faro is gone.

## Start

Hold Alt, press Tab to move, and let go to switch. Type to search, press Escape to close. The buttons in the
top right corner change the layout, and the gear opens the settings.

## Data and network

| Path | Holds |
|---|---|
| `~/.config/faro/faro.toml` | Settings |
| `~/.local/state/faro/setup-done` | A note that first-run setup is done |
| `~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions` | The Alt+Tab binding, with a backup beside it |
| `~/.config/autostart/faro.desktop` | Start at login, or turning off the package's entry |

Window previews and the recently closed list are kept in memory and never written to disk. Faro makes no
network connections. The links in About open in your browser.

## Requirements

- COSMIC. Faro uses COSMIC's Wayland protocols (`ext-foreign-toplevel-list`, `zcosmic-toplevel-info`,
  `zcosmic-toplevel-management`, `ext-image-copy-capture`) and `wlr-layer-shell`.
- `libxkbcommon` and `libwayland-client`
- Optional: a Vulkan or OpenGL driver, for the `Vulkan` and `Gl` render backends
- Optional: `notify-send` (package `libnotify-bin`), to say why an app could not start

## Known limits

- COSMIC only.
- Release builds are for x86-64.
- The window order and the recently closed list start empty each time Faro starts.
- A recently closed window reopens its app, not its contents.
- The interface is in English only.

## Building

```sh
cargo test --workspace  # unit tests
cargo run -- daemon     # run a build; stop the installed daemon first
packaging/package.sh    # build the tarball and .deb into dist/
```

Releases: bump `version` under `[workspace.package]` in `Cargo.toml`, commit, and push a `v<version>` tag. The
release workflow tests, builds both packages and attaches them to a GitHub release.

## License and credits

LGPL-3.0-only, see [LICENSE](LICENSE). Faro began as a port of
[alttabway](https://github.com/radiantly/alttabway) by radiantly, a switcher for Hyprland and Sway under the
same license.

`vendor/egui_software_backend` is the [egui_software_backend](https://github.com/DGriffin91/egui_software_backend)
0.0.3 crate by DGriffin91, under MIT OR Apache-2.0, changed for speed: it draws
frames in bands straight into the buffer, skips covered pixels and samples textures in fixed point. Both license files are in that folder.

[THIRD-PARTY-LICENSES.md](THIRD-PARTY-LICENSES.md) lists the licenses of the libraries and fonts built into Faro.
Regenerate it with `scripts/gen-third-party.py > THIRD-PARTY-LICENSES.md`.

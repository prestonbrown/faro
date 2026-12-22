<img src="packaging/io.github.prestonbrown.Faro.svg" alt="" width="96" align="right">

# Faro

Faro is an Alt+Tab window switcher for the COSMIC desktop. It shows a live preview of each open window, on every workspace, and has six layouts.

![Fan layout](docs/screenshots/fan.png)

## Layouts

Pick a layout with the buttons in the top right corner of the switcher. The gear after them opens the [settings window](#settings). Faro remembers your choice. You can also set it in the config file, or pass `--style` for a single opening.

| Style | Shows |
|---|---|
| `grid` | Thumbnails in rows, with a number badge and a close button on each |
| `icons` | App icons with two-line titles |
| `strip` | A single row of icons, with the selected window's title below |
| `list` | One row per window: icon, title, time since last use |
| `carousel` | Thumbnails in a 3D row, with the selected window facing front and drawn larger. Switching swings the row past the new window and lets it settle. |
| `fan` | Thumbnails fanned out like playing cards. The selected app's other windows are outlined, and the caption shows when the window was last used. |

**grid**

![Grid layout](docs/screenshots/grid.png)

**icons**

![Icons layout](docs/screenshots/icons.png)

**strip**

![Strip layout](docs/screenshots/strip.png)

**list**

![List layout](docs/screenshots/list.png)

**carousel**

![Carousel layout](docs/screenshots/carousel.png)

**fan**

![Fan layout](docs/screenshots/fan.png)

## Install

Releases are on the [releases page](https://github.com/prestonbrown/faro/releases).

### Debian, Ubuntu, Pop!_OS

```sh
sudo apt install ./faro_*_amd64.deb
```

That's all. Faro starts for everyone logged in to COSMIC, and at every login after that. The first time it runs for a user, it binds Alt+Tab and Shift+Alt+Tab in that user's COSMIC shortcuts.

If you had installed Faro by hand before, run `/usr/bin/faro bind` once. It points Alt+Tab and the login entry at the packaged version, and you can then delete the old files.

### Other distributions

Extract `faro-x86_64-linux.tar.gz`, copy `faro` and `faro-settings` to a directory such as `~/.local/bin`, and run `faro daemon` once. On its first run Faro binds Alt+Tab and adds itself to `~/.config/autostart`.

### From source

Needs Rust and the Wayland and xkbcommon headers (`libwayland-dev` and `libxkbcommon-dev` on Debian and Ubuntu).

```sh
cargo install --locked --git https://github.com/prestonbrown/faro faro faro-settings
faro daemon &
```

## How the Alt+Tab binding works

Faro adds these two lines to `~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions`, keeping any other entries in the file:

```ron
WindowSwitcher: "/usr/bin/faro show --next || cosmic-launcher alt-tab",
WindowSwitcherPrevious: "/usr/bin/faro show --previous || cosmic-launcher shift-alt-tab",
```

- If Faro isn't running, or has been uninstalled, Alt+Tab opens COSMIC's own switcher.
- If Alt+Tab is already bound to another program, Faro leaves it alone.
- Faro binds it only once. If you remove the lines later, Faro won't add them back.
- The previous file is saved as `system_actions.faro-backup`.

`faro unbind` removes the lines and stops Faro from starting at login. `faro bind` adds them back.

## Keys

| Key | Action |
|---|---|
| Tab, Shift+Tab | Move between open windows |
| Arrow keys | Move the selection, including into the Pinned and Recently closed sections |
| Alt+` | Next window of the same app; Alt+Shift+` goes back |
| 1–9 | Select a window by its number |
| Typing | Filter by window title, app ID or app name |
| Enter, or releasing Alt | Open the selection: switch to the window, or start the app |
| Escape | Close the switcher |

The grid, icons and list layouts can show two more sections besides the open windows. "Pinned" comes first and lists the apps in the `pinned` config option, with a bar under apps that have an open window. "Recently closed" comes last and lists the five most recently closed windows since Faro started, dimmed and with the time they closed. Choosing a pinned app switches to its most recent window, or starts the app if it has none. Choosing a closed window starts its app. Tab and Shift+Tab stay on open windows; use the arrow keys or the mouse to reach the other two sections. Typing also searches them, after the open windows, and highlights the matching text.

Apps that run in a terminal open in `$TERMINAL`, or else the first installed of `cosmic-term`, `x-terminal-emulator`, `alacritty`, `foot`, `kitty`, `konsole`, `gnome-terminal` and `xterm`. When an app can't start, Faro shows a notification saying why.

You can also click a window to switch to it. In the grid layout, the × on a thumbnail closes that window.

`faro show --stay-open` keeps the switcher open without Alt held down. Use it to open the switcher from a panel button or a script.

## Commands

| Command | Does |
|---|---|
| `faro daemon` | Runs Faro. Started at login; binds Alt+Tab on its first run |
| `faro show` | Opens the switcher. Needs the daemon running |
| `faro hide` | Closes the switcher without switching |
| `faro`, `faro settings` | Opens the settings window, starting the daemon if it isn't running |
| `faro bind` | Binds Alt+Tab and starts Faro at login |
| `faro unbind` | Gives Alt+Tab back to COSMIC and stops starting at login |

Options for `faro show`:

- `--next`, `--previous`: if the switcher is already open, move the selection.
- `--style <style>`: use this layout for one opening.
- `--modifiers-held <keys>`: keys that must stay held to keep it open. Comma-separated from `ctrl`, `alt`, `shift`, `super`; default `alt`.
- `--stay-open`: stay open after the keys are released. Pick with Enter or a click, close with Escape.

## Settings

Open Faro from the app launcher to change its settings. The gear in the switcher's toolbar and `faro` in a terminal open the same window.

- Changes apply immediately; there is no Apply button.
- Changing the render backend restarts Faro, which clears Recently closed.
- It covers the layout, maximum width, show delay, blur, pinned apps, sizes, the Alt+Tab binding and the render backend.
- "Reset to defaults" removes the keys Faro owns and keeps the rest of the file.
- "Show switcher" opens the switcher so you can see a change.

## Configuration

The config file is `~/.config/faro/faro.toml`. These are the defaults:

```toml
style = "grid"              # grid, icons, strip, list, carousel, fan
render_backend = "Default"  # Default (same as Software), Software, Vulkan, Gl
pinned = []                 # app IDs shown in the Pinned section, e.g. ["org.gnome.Calculator"]

[window]
padding = 18
# border_radius = 14       # unset: the COSMIC theme's window corner radius
gap = [14, 14]
max_width = 50              # 1-100 is a percentage of the screen width; above 100 is pixels
blur = true                 # blur the desktop behind the switcher
show_delay = 150            # ms before the switcher appears; a quicker Alt+Tab switches without showing it

[item]
padding = 8
# border_radius = 10       # unset: the COSMIC theme's card corner radius
border_width = 2
icon_size = 20
thumbnail_height = 130
```

Colors, the interface font, corner radii and high contrast come from your COSMIC theme. A `border_radius` you set here wins over the theme. `Default` and `Software` draw on the CPU, which keeps the daemon near 30 MB with two windows open and near 100 MB with twelve on a 5K screen. With twelve windows the fan and carousel take 6 ms per frame at the median and 9 ms at the 95th percentile on a 5120x2160 screen at 125% and on 3440x1440, using up to four threads while the switcher is open. Those figures are for a 32-thread machine without heavy load. With every core busy (30 busy-loop processes) they rise to 15-24 ms at the median and 23-33 ms at the 95th percentile; see `docs/memory.md`. `Vulkan` and `Gl` draw on the GPU, which adds about 120 MB to the daemon, and fall back to software rendering if no GPU is available. Theme changes (colors, font, radii, light or dark) apply to a running switcher without a restart.

## Requirements

- COSMIC. Faro gets windows and previews through COSMIC's Wayland protocols (`ext-foreign-toplevel-list`, `zcosmic-toplevel-info`, `zcosmic-toplevel-management`, `ext-image-copy-capture`) and draws with `wlr-layer-shell`.
- `libxkbcommon` and `libwayland-client`.
- Optional: a Vulkan or OpenGL driver, only for `render_backend = "Vulkan"` or `"Gl"`.
- Optional: `notify-send` (package `libnotify-bin`), for the notification when an app can't start.

Faro doesn't support other desktops yet.

## Troubleshooting

- If Alt+Tab does nothing, check that the daemon is running (`pgrep -a faro`) and that the shortcut can find the `faro` binary.
- If the switcher is blank or doesn't appear, set `render_backend = "Software"`.
- For logs, run `RUST_LOG=faro=debug faro daemon`.

## Development

```sh
cargo test --workspace  # unit tests, as CI runs them
cargo run -- daemon   # run a build in place of the installed daemon (stop that one first)
packaging/package.sh  # build dist/faro-x86_64-linux.tar.gz and dist/faro_<version>_amd64.deb
```

Releases: bump `version` under `[workspace.package]` in `Cargo.toml`, commit, and push a `v<version>` tag. The release workflow runs the tests, builds both packages and attaches them to a GitHub release.

## Third-party code

`vendor/egui_software_backend` is the [egui_software_backend](https://github.com/DGriffin91/egui_software_backend) 0.0.3 crate by DGriffin91, licensed MIT OR Apache-2.0; both license files are kept in that folder. It carries local changes:

- Textured triangles and scaled rects sample in 16.16 fixed point with packed 8-bit lerps, and use an SSE2 four-texel blend inside the texture.
- Textures are sampled at exact pixel centers, and texture coordinates come from exact edge weights.
- Opaque pixels skip the destination read.
- Rasterizing splits by primitive and tile row on a rayon thread pool.
- The winit backend, examples and tests of the original are removed, and the code is formatted with Faro's rustfmt settings.

## Credits

Faro began as a port of [alttabway](https://github.com/radiantly/alttabway) by radiantly, a switcher for Hyprland and Sway. It is licensed under the LGPL-3.0, like alttabway. See [LICENSE](LICENSE).

# Faro

Faro is an Alt+Tab window switcher for the COSMIC desktop. It shows a live preview of each open window, on every workspace, and has six layouts.

![Fan layout](docs/screenshots/fan.png)

## Layouts

Pick a layout with the buttons in the top right corner of the switcher. Faro remembers your choice. You can also set it in the config file, or pass `--style` for a single opening.

| Style | Shows |
|---|---|
| `grid` | Thumbnails in rows, with a number badge and a close button on each |
| `icons` | App icons with two-line titles |
| `strip` | A single row of icons, with the selected window's title below |
| `list` | One row per window: icon, title, time since last use |
| `carousel` | Thumbnails in a 3D row, with the selected window facing front |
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

## Install

Releases are on the [releases page](https://github.com/prestonbrown/faro/releases).

Debian, Ubuntu, Pop!_OS:

```sh
sudo apt install ./faro_0.5.0_amd64.deb
```

Other distributions: extract `faro-x86_64-linux.tar.gz` and copy `faro` to a directory on your `PATH`, such as `~/.local/bin`.

From source (needs Rust and the Wayland and xkbcommon headers; on Debian and Ubuntu, `libwayland-dev` and `libxkbcommon-dev`):

```sh
cargo install --locked --git https://github.com/prestonbrown/faro
```

## Setup

Faro has two parts: `faro daemon` runs in the background and keeps the previews current, and `faro show` opens the switcher.

1. Start the daemon at login. Create `~/.config/autostart/faro.desktop`:

   ```ini
   [Desktop Entry]
   Type=Application
   Name=Faro
   Exec=faro daemon
   NoDisplay=true
   ```

   To start it now without logging out, run `faro daemon &`.

2. Bind Alt+Tab. In `~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions`, set:

   ```ron
   {
       WindowSwitcher: "faro show --next",
       WindowSwitcherPrevious: "faro show --previous",
   }
   ```

   If the file already has entries, add these two lines inside the braces. If COSMIC can't find `faro`, use the full path, such as `/usr/bin/faro`.

To go back to COSMIC's built-in switcher, remove those two lines.

## Keys

| Key | Action |
|---|---|
| Tab, Shift+Tab, arrow keys | Move the selection |
| 1–9 | Select a window by its number |
| Typing | Filter by window title or app ID |
| Enter, or releasing Alt | Switch to the selected window |
| Escape | Close the switcher |

You can also click a window to switch to it. In the grid layout, the × on a thumbnail closes that window.

`faro show --pinned` keeps the switcher open without Alt held down. Use it to open the switcher from a panel button or a script.

## Configuration

The config file is `~/.config/faro/faro.toml`. These are the defaults:

```toml
style = "grid"              # grid, icons, strip, list, carousel, fan
render_backend = "Default"  # Default, Vulkan, Gl, Software

[window]
padding = 18
border_radius = 14
gap = [14, 14]
max_width = 50              # 1-100 is a percentage of the screen width; above 100 is pixels
blur = true                 # blur the desktop behind the switcher

[item]
padding = 8
border_radius = 10
border_width = 2
icon_size = 20
thumbnail_height = 130
```

Colors and fonts come from your COSMIC theme. `Default` renders on the GPU and switches to software rendering if no GPU is available.

## Requirements

- COSMIC. Faro gets windows and previews through COSMIC's Wayland protocols (`ext-foreign-toplevel-list`, `zcosmic-toplevel-info`, `zcosmic-toplevel-management`, `ext-image-copy-capture`) and draws with `wlr-layer-shell`.
- `libxkbcommon` and `libwayland-client`.
- Optional: a Vulkan or OpenGL driver.

Faro doesn't support other desktops yet.

## Troubleshooting

- If Alt+Tab does nothing, check that the daemon is running (`pgrep -a faro`) and that the shortcut can find the `faro` binary.
- If the switcher is blank or doesn't appear, set `render_backend = "Software"`.
- For logs, run `RUST_LOG=faro=debug faro daemon`.

## Credits

Faro began as a port of [alttabway](https://github.com/radiantly/alttabway) by radiantly, a switcher for Hyprland and Sway. It is licensed under the LGPL-3.0, like alttabway. See [LICENSE](LICENSE).

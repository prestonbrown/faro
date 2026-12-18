# Faro

A window switcher for the [COSMIC](https://system76.com/cosmic) desktop that deals your windows to you like cards. Hold Alt, flick through live previews, and let go on the one you want.

Named for the faro shuffle, the perfect riffle that interleaves a deck card by card.

## Features

- **Live previews** of every window, on every workspace
- **Six layouts.** Switch between them with the buttons in the switcher's top right corner, or set one in the config file:

  | style | what it shows |
  |---|---|
  | `grid` | live thumbnails in rows, with number badges and a close button |
  | `icons` | large icons with two-line titles |
  | `strip` | one row of icons, with the selected window's title underneath |
  | `list` | icon, title, and when each window was last used |
  | `carousel` | 3D cover flow with the selected window facing you |
  | `fan` | windows dealt like a hand of cards; the selected app's other windows are outlined, and each card says how long ago you used it |

- **Search as you type** to filter windows by title or app
- **Matches your desktop:** COSMIC accent color, light or dark theme, system font, background blur
- **Sharp at any scale,** including fractional scales like 125%
- **GPU rendering** (Vulkan or GL), falling back to software rendering when no GPU is usable
- **Smooth motion:** the selection slides, the carousel and fan turn, and the switcher fades in

## Install

### Debian, Ubuntu, Pop!_OS

Download the `.deb` from the [latest release](https://github.com/prestonbrown/faro/releases/latest), then:

```sh
sudo apt install ./faro_*_amd64.deb
```

### Any distribution

Download `faro-x86_64-linux.tar.gz` from the [latest release](https://github.com/prestonbrown/faro/releases/latest) and put `faro` somewhere on your `PATH`, such as `~/.local/bin`.

### From source

```sh
sudo apt install libwayland-dev libxkbcommon-dev   # Debian/Ubuntu names
cargo install --locked --git https://github.com/prestonbrown/faro
```

## Set up on COSMIC

1. **Start Faro at login.** Create `~/.config/autostart/faro.desktop`:

   ```ini
   [Desktop Entry]
   Type=Application
   Name=Faro
   Exec=faro daemon
   NoDisplay=true
   ```

   Then start it once for this session: `faro daemon &`

2. **Point Alt+Tab at Faro.** Add these two lines to `~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions`. Create the file if it doesn't exist; it is a list in braces:

   ```ron
   {
       WindowSwitcher: "faro show --next",
       WindowSwitcherPrevious: "faro show --previous",
   }
   ```

   If `faro` isn't on the session's `PATH`, use its full path (for example `/usr/bin/faro` or `/home/you/.local/bin/faro`).

To go back to the built-in switcher, delete the two lines.

## Use

| key | action |
|---|---|
| Tab / Shift+Tab, arrows | move the selection |
| 1–9 | jump to a window |
| type | filter by title or app |
| Enter, or release Alt | switch to the selected window |
| Escape | close without switching |

Clicking a window switches to it, and the × on a grid card closes that window.

`faro show --pinned` opens the switcher without needing Alt held, which is handy for a launcher button. `faro show --style fan` opens it in a given layout just once.

## Configuration

Faro reads `~/.config/faro/faro.toml`:

```toml
# grid, icons, strip, list, carousel or fan
style = "grid"

# Default uses the GPU and falls back to Software; Vulkan, Gl or Software force one
render_backend = "Default"

[window]
padding = 18
border_radius = 14
gap = [14, 14]
max_width = 50        # 1-100: percent of the screen width; above 100: pixels
blur = true           # blur what's behind the switcher

[item]
padding = 8
border_radius = 10
border_width = 2
icon_size = 20
thumbnail_height = 130
```

Colors come from your COSMIC theme.

## Requirements

- COSMIC (Epoch 1 or later). Faro uses COSMIC's window list and window-capture protocols (`ext-foreign-toplevel-list`, `zcosmic-toplevel-info`/`-management`, `ext-image-copy-capture`) and `wlr-layer-shell`.
- `libxkbcommon` and `libwayland-client`. A Vulkan or GL driver is optional.

Other Wayland desktops are not supported yet.

## Troubleshooting

- **Nothing shows on Alt+Tab.** Check that `faro daemon` is running (`pgrep -a faro`) and that the shortcut uses a path the session can find.
- **The switcher doesn't appear, or draws blank.** Set `render_backend = "Software"` in the config file.
- **See what it's doing:** `RUST_LOG=faro=debug faro daemon`.

## Credits and license

Faro started as a port of [alttabway](https://github.com/radiantly/alttabway) by radiantly, a switcher for Hyprland and Sway, and keeps its LGPL-3.0 license. See [LICENSE](LICENSE).

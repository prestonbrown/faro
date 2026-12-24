# Faro manual

Faro is an Alt+Tab window switcher for the COSMIC desktop. For installing and building, see the
[README](../README.md).

## Contents

- [First run](#first-run)
- [Switching windows](#switching-windows)
- [Searching](#searching)
- [Layouts](#layouts)
- [Pinned apps and recently closed windows](#pinned-apps-and-recently-closed-windows)
- [Settings](#settings)
- [Appearance and theme](#appearance-and-theme)
- [The Alt+Tab binding](#the-alttab-binding)
- [Config file](#config-file)
- [Keyboard reference](#keyboard-reference)
- [Command line](#command-line)
- [Troubleshooting](#troubleshooting)

## First run

Faro has two parts. A background process draws the switcher and starts when you log in. A settings window
changes how it looks and behaves.

Installing the .deb starts Faro for users who are logged in to COSMIC. After any other install, open **Faro**
from the app launcher, or run `faro` in a terminal, once. Either starts the background process.

The first time it runs for you, Faro binds Alt+Tab and Shift+Alt+Tab to itself. See
[The Alt+Tab binding](#the-alttab-binding) for what it changes and how to undo it.

## Switching windows

Hold Alt and press Tab. The switcher lists the open windows from all workspaces, the most recently used
first, with the previous window already selected. Press Tab again to move on, Shift+Tab to move back, and let
go of Alt to switch. Press Escape to close the switcher and stay where you are.

A quick tap of Alt+Tab switches to the previous window without showing the switcher.

![The switcher in the grid layout](screenshots/grid.png)

With nothing to list, the grid and icons layouts say **No open windows**. The other layouts are empty.

With Alt held you can also:

- move with the arrow keys
- press Alt+\` to step through the windows of the selected app, or Alt+Shift+\` to step back
- press 1 to 9 to switch to the window with that number
- click a window to switch to it

In the grid layout, the selected window has an × that closes it.

The order of windows is what Faro has seen since it started. Right after login, windows you have not used yet
are not ordered by use.

### Keeping it open

`faro show --stay-open` opens a switcher that stays until you press Enter, click a window or press Escape.
Use it from a panel button, a custom shortcut or a script.

## Searching

With the switcher open, type part of a window title or app ID, such as `firefox`. Pinned apps are also found
by name. The list is filtered as you type and the matching text is highlighted. Words that start with what you
typed come first. Backspace deletes a letter. Enter, or letting go of Alt, opens the selected entry. If
nothing matches, letting go of Alt closes the switcher.

![Searching in the grid layout](screenshots/search.png)

The grid, icons and list layouts have a search box. The other layouts show the search text under the windows.

Once you have typed something, the number keys are part of the search.

## Layouts

Choose a layout with the six buttons in the top right corner of the switcher. Faro saves the choice. The gear
after them opens the settings window.

### Grid

Thumbnails in rows, each with its number, icon and title. This is the default.

### Icons

Large app icons with the window title underneath, up to six in a row.

![Icons layout](screenshots/icons.png)

### Strip

Icons only, with the selected window's title below. A row holds up to 12.

![Strip layout](screenshots/strip.png)

### List

One window per row, with its icon, title, the time since you last used it and its number. The list is at
most about 800 pixels wide and scrolls with the selection.

![List layout](screenshots/list.png)

### Carousel

Thumbnails in a 3D row, with the selected window in front. A row of icons underneath has one for each
window.

![Carousel layout](screenshots/carousel.png)

### Fan

Thumbnails fanned out like playing cards, over the same row of icons. Other windows of the selected app are
outlined, and a line under the title says when you last used the window.

![Fan layout](screenshots/fan.png)

## Pinned apps and recently closed windows

The grid, icons and list layouts have two extra sections.

**Pinned**, above the open windows, holds apps you choose in the settings window. A bar under the icon means
the app has an open window. Choosing a pinned app switches to its most recently used window, or starts the app
if it has none.

**Recently closed**, below the open windows, lists the last five windows closed since Faro started. Choosing
one starts its app again. It does not restore the window's contents.

Tab and Shift+Tab stay on the open windows. Use the arrow keys or the mouse to reach these two sections.
Searching looks in them too and lists their matches after the open windows.

Apps that run in a terminal open in the terminal named by `$TERMINAL`, or else the first of `cosmic-term`,
`x-terminal-emulator`, `alacritty`, `foot`, `kitty`, `konsole`, `gnome-terminal` and `xterm` that is
installed. If an app cannot start, a notification says why.

## Settings

Open **Faro** from the app launcher, click the gear in the switcher, or run `faro`. Every change is saved and
applied at once. **Show switcher** at the top opens the switcher so you can see the result; close it with
Escape.

![The settings window](screenshots/settings.png)

### Alt+Tab

**Use Faro for Alt+Tab** shows whether COSMIC's two switcher shortcuts point at Faro. Turning it on also starts
Faro at login. Turning it off gives the shortcuts back to COSMIC and stops starting Faro at login.

### Switcher

| Setting | Default | What it does |
|---|---|---|
| Layout | Grid | The layout the switcher opens in |
| Max width | 50% of screen | How wide the switcher may get, as a share of the screen or in pixels. Each layout has a minimum width, 600 pixels or less. The list is at most about 800 pixels wide |
| Blur behind switcher | On | Blurs the desktop behind the switcher |
| Show delay (ms) | 150 | How long Alt+Tab must be held before the switcher appears. 0 shows it at once |

### Pinned apps

**Add app** opens a searchable list of installed apps; click one to pin it. **Back** or Escape leaves. The arrows
change the order of pinned apps and the bin removes one.

![Adding a pinned app](screenshots/add-app.png)

### Appearance

Sizes are in pixels.

| Setting | Default | Applies to |
|---|---|---|
| Window padding | 18 | All layouts |
| Window corner radius | From the theme | All layouts |
| Horizontal gap, Vertical gap | 14 | Grid and icons |
| Card padding | 8 | Grid |
| Card corner radius | From the theme | Grid |
| Border width | 2 | Grid, the outline of the selected card |
| Icon size | 20 | Grid |
| Thumbnail height | 130 | Grid |

![Appearance, Alt+Tab and Advanced settings](screenshots/settings-more.png)

### Advanced

**Graphics** chooses what draws the switcher. **Automatic** and **Processor** use the CPU and need the
least memory. **Graphics card** uses Vulkan and needs more than 100 MB of extra memory; if no graphics driver
works, Faro draws on the CPU. To draw with OpenGL, set `render_backend = "Gl"` in the config file. Faro
restarts to apply a change, which empties Recently closed and forgets the order of windows.

**Reset** puts every setting back to its default, including the pinned apps. It removes Faro's settings from the
config file, with any comments you wrote among them. **Undo** in the message that follows puts the file back as
it was.

### About

**About Faro…**, at the end of the page, shows the version, license and project links. Press Escape to close
it.

![About Faro](screenshots/about.png)

## Appearance and theme

Faro takes these from your COSMIC theme:

- light or dark mode, the accent color and the window and card colors
- the interface font
- corner radii
- high contrast, which adds solid borders and removes dimmed text

A change in COSMIC Settings applies to the running switcher.

A corner radius you set in Faro takes the place of the theme's. To follow the theme again, delete the
`border_radius` line from the config file, or use **Reset**.

## The Alt+Tab binding

Faro writes two lines to `~/.config/cosmic/com.system76.CosmicSettings.Shortcuts/v1/system_actions` and keeps
the other entries:

```ron
WindowSwitcher: "/usr/bin/faro show --next || cosmic-launcher alt-tab",
WindowSwitcherPrevious: "/usr/bin/faro show --previous || cosmic-launcher shift-alt-tab",
```

The path is wherever your `faro` program is.

- If Faro is not running or has been removed, Alt+Tab opens COSMIC's own switcher.
- If Alt+Tab is bound to another program, Faro leaves it alone.
- Faro binds the keys on its first run only. If you remove the lines, it does not add them back.
- The file as it was before the last change is saved beside it as `system_actions.faro-backup`.

`faro unbind` removes the lines and stops Faro from starting at login. `faro bind` puts both back. The settings
window's **Use Faro for Alt+Tab** does the same. Neither stops a Faro that is already running.

To use another shortcut, add a custom shortcut in COSMIC Settings that runs `faro show`. Set
`--modifiers-held` to the keys in your shortcut, for example `faro show --next --modifiers-held super`.

## Config file

The settings are in `~/.config/faro/faro.toml`. You can edit it by hand; Faro reads it again when it is saved.
A key you leave out takes its default. The settings window keeps your comments and any keys it does not know.

```toml
style = "grid"              # grid, icons, strip, list, carousel, fan
render_backend = "Default"  # Default, Software, Vulkan, Gl
pinned = []                 # app IDs, for example ["com.system76.CosmicTerm"]

[window]
padding = 18
# border_radius = 14        # left out: the theme's window corner radius
gap = [14, 14]              # horizontal, vertical
max_width = 50              # 1-100: percent of the screen width; above 100: pixels
blur = true
show_delay = 150            # milliseconds

[item]
padding = 8
# border_radius = 10        # left out: the theme's card corner radius
border_width = 2
icon_size = 20
thumbnail_height = 130
```

If the file cannot be read, for example because of a typo, a running Faro keeps the settings it had. A Faro
that is starting uses the defaults. The settings window shows the error and changes nothing until the file is
fixed.

## Keyboard reference

In the switcher:

| Key | Action |
|---|---|
| Tab | Next window |
| Shift+Tab | Previous window |
| Left, Right | Previous or next entry, including pinned and closed |
| Up, Down | Entry above or below |
| Alt+` | Next window of the same app |
| Alt+Shift+` | Previous window of the same app |
| 1 to 9 | Switch to that window, while the search is empty |
| Letters and digits | Search |
| Backspace | Delete from the search |
| Enter, or release Alt | Open the selection |
| Escape | Close |

In the settings window, Escape closes the About panel.

## Command line

| Command | Does |
|---|---|
| `faro` | Opens the settings window, starting Faro if needed |
| `faro settings` | The same |
| `faro daemon` | Runs the switcher in the foreground |
| `faro show` | Opens the switcher |
| `faro hide` | Closes the switcher without switching |
| `faro bind` | Binds Alt+Tab and starts Faro at login |
| `faro unbind` | Gives Alt+Tab back to COSMIC and stops starting at login |

Options for `faro show`:

| Option | Does |
|---|---|
| `--next`, `--previous` | Moves the selection if the switcher is already open |
| `--style <style>` | Uses this layout for one opening |
| `--modifiers-held <keys>` | Keys that keep it open while held: `ctrl`, `alt`, `shift`, `super`, separated by commas. Default `alt` |
| `--stay-open` | Stays open with no key held |

`man faro` has the same, with the files Faro uses.

## Troubleshooting

To see what Faro is doing, stop the running copy and start it in a terminal:

```sh
pkill -x faro
RUST_LOG=faro=debug faro daemon
```

**Alt+Tab opens COSMIC's switcher.** Faro is not running, or the shortcut does not point at it. Run `faro`,
then check **Use Faro for Alt+Tab** in the settings window.

**``faro show: could not reach the daemon (is `faro daemon` running?)``** Start it with `faro`. `faro hide` says
the same.

**`Another instance is already running.`** Faro is already running; there is nothing to start.

**`compositor lacks …`** Faro needs COSMIC. It does not run on other desktops.

**Alt+Tab is bound to another program.** Faro leaves such a binding alone. Remove it in COSMIC Settings, then
run `faro bind`.

**The switcher is blank or does not appear.** Set **Graphics** to **Processor**.

**`Not using …/faro.toml`** in the settings window. The message gives the line at fault. Fix it in a text
editor. **Reset** also works when only a value is wrong.

**`Could not start <app>`** notification:

- `No installed app matches …`: no installed app belongs to that window.
- `It needs a terminal, and none was found.`: set `$TERMINAL` or install one of the terminals above.
- `Could not run …`: the program in the app's desktop file is missing.

Notifications need `notify-send` (package `libnotify-bin`).

**An old version keeps running.** A `faro` in `~/.local/bin` is used before `/usr/bin/faro`.
After installing the .deb over a manual install, run `/usr/bin/faro bind` and delete the old files.

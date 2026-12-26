# Faro changelog

## 0.9.3 (2026-12-26)

- Keeps running when its log cannot be written.
- Reset to defaults can be undone, also after the settings window was closed right away.
- Removing a pinned app in Settings can be undone.
- Add app opens at the top with the cursor in the search field, Escape goes back, and it says when nothing matches.
- Alt+Tab is the first setting. Render backend is now Graphics, with three choices.
- About says "Source code" instead of "Repository".

## 0.9.2 (2026-12-24)

- After an update on Pop!_OS, Faro no longer runs at the installer's low priority until the next login, which made it slow to open and jerky on a busy machine.
- The switcher appears right after its show delay: it shows the stored previews first and takes fresh ones once
  nothing moves.
- Faro draws ahead of other programs while it is open. On Pop!_OS the package asks for that through the system's
  scheduler service; elsewhere it depends on the system's limits. Apps started from Faro run at an ordinary priority.
- On a busy machine the carousel and fan move more slowly instead of jumping, and overlapping cards no longer trade
  places from one frame to the next.
- No more flicker from drawing a frame while the previous one is still being shown, or from previews that change
  while cards move.
- Smoother carousel and fan animations on a busy machine: a frame takes less than half the processor time.
- Faro's log says so when it was started at a lowered priority.
- The package now includes the licenses of the libraries and fonts built into it.

## 0.9.1 (2026-12-22)

- About Faro, at the end of the settings page, shows the version, license and project links.
- The list layout follows the Max width setting.
- With nothing to list, the grid and icons layouts say "No open windows".
- `faro hide` reports an error when Faro is not running.
- New user manual, man pages for `faro` and `faro-settings`, and a software center listing.

## 0.9.0 (2026-12-22)

- Follows the COSMIC theme's colors, interface font, corner radii and high contrast setting. A corner radius set in Faro still wins.
- The switcher is drawn by the processor in every layout by default, which uses less memory. The graphics card can still be chosen in the settings.

## 0.7.3 (2026-12-19)

- An app's new icon shows the next time you open the switcher, without restarting Faro.
- Icons saved without transparency now show instead of a letter.

## 0.7.2 (2026-12-19)

- Installing the package starts Faro with your session's own environment.
- `faro bind` replaces a login entry left by an earlier install.

## 0.7.1 (2026-12-19)

- A change of COSMIC accent color or light and dark mode recolors the switcher at once.
- A change of render backend applies without logging out.
- New app icon.
- Fixed a crash when the switcher was hidden while it was still opening.

## 0.7.0 (2026-12-18)

- A settings window, opened from the gear in the switcher or with `faro settings`.
- `show_delay`: a quick Alt+Tab switches without showing the switcher.
- The carousel draws the selected card larger.
- An app icon.

## 0.6.1 (2026-12-18)

- The switcher is only as big as it needs to be, and a search shrinks it to the matches.
- Search highlights the matching text.
- Pinned apps with an open window have a bar under the icon.
- Apps that run in a terminal open in one.
- When an app cannot start, a notification says why.

## 0.6.0 (2026-12-18)

- Pinned apps in the grid, icons and list layouts.
- The last five closed windows are listed in the same layouts, and choosing one starts its app again.
- Alt+\` moves to the next window of the same app, and Alt+Shift+\` goes back.
- Search ranks matches at the start of a word first.
- Releasing Alt opens whatever is selected.
- The config file is no longer filled with defaults, and keeps its comments.
- `faro show --pinned` is now `faro show --stay-open`. The old name still works.
- Fixed quoted program paths in `.desktop` files, the selection moving when a window closes, and cards drawn off the screen.

## 0.5.1 (2026-12-18)

- The `.deb` starts Faro at login and binds Alt+Tab the first time it runs.
- `faro bind` and `faro unbind`.

## 0.5.0 (2026-12-18)

- First release.

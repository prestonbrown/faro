# Faro

Alt+Tab window switcher for the COSMIC desktop, in Rust. A long-running daemon draws the
switcher (egui on wgpu, or a software renderer) from COSMIC's Wayland protocols. A separate
libcosmic app, `faro-settings`, edits the config. The README covers user-facing behavior
and the config keys. Keep it in step when behavior changes.

## Layout

- `src/main.rs`: the CLI. `faro daemon` runs the switcher. `faro show` asks the daemon to show
  it (the Alt+Tab binding runs this). Plain `faro` opens the settings window and starts the
  daemon if needed.
- `src/daemon.rs`: the daemon loop. Config changes apply live, except `render_backend`:
  the renderer holds the switcher's textures, so the daemon re-executes itself (same
  PID) the next time the switcher is hidden.
- `src/gui_state.rs`: switcher state and layout math for the six layouts. Most unit tests
  live here.
- `src/gui.rs`, `src/draw.rs`, `src/renderer.rs`, `src/theme.rs`: drawing.
- `src/wayland_client*.rs`: toplevel list, previews, focus and activation tokens.
- `src/config_worker.rs`: reads `$XDG_CONFIG_HOME/faro/faro.toml` and is the one writer
  for it. Writes edit only Faro's keys in place (comments and unknown keys survive) and
  replace the file atomically.
- `src/launch.rs`: starting programs. Every launch goes through `spawn_detached`.
- `src/setup.rs`: the Alt+Tab binding in COSMIC's shortcuts, and autostart.
- `src/ipc.rs`: the CLI-to-daemon socket under `$XDG_RUNTIME_DIR/faro/`.
- `faro-settings/`: the settings window. `model.rs` holds its testable logic, and
  `main.rs` holds the view.
- `tools/`: `vdesk.sh` and `race.sh`, live testing in a hidden session.
- `packaging/`: `package.sh` builds the `.deb` and tarball into `dist/`. It also holds the
  desktop entry, the autostart entry, the icon, and postinst/postrm.

## Build, test, run

- CI gates, in order: `cargo fmt --all -- --check` (width 120, `rustfmt.toml`),
  `cargo clippy --locked --workspace --all-targets -- -D warnings`, and
  `cargo test --locked --workspace`. CI runs the Rust in `rust-toolchain.toml`, pinned to
  this machine's system Rust so both see the same lints. Bump them together.
- Never run a test daemon, `faro show` or a screenshot tool on the user's desktop unless
  they agree to it for that test: the switcher takes the keyboard. Run live checks in the
  hidden session: `tools/vdesk.sh <command>` starts a private cosmic-comp inside headless
  sway, with its own runtime dir and config. Inside it, `WAYLAND_DISPLAY=wayland-1 grim
  out.png` takes the screenshot, and `tools/race.sh <faro> <log> <cycles> [png]` stresses
  show/hide. If it can't cover a check, leave the check undone and say so.
- Leave the user's own `faro daemon` running; their Alt+Tab depends on it. Stop only
  processes you started, by PID.
- A visible change (layout, animation, settings window) gets a screenshot or recording of
  the running build. Unit tests can't show it.

## Release

Bump `version` under `[workspace.package]` in `Cargo.toml` and run
`cargo update --workspace` so `Cargo.lock` follows. Commit that alone as `Faro <version>`,
then push an annotated `v<version>` tag. The Release workflow tests, builds both packages
and publishes the GitHub release. Run `packaging/package.sh` locally first to inspect the
`.deb`. Installing the `.deb` needs sudo, and a `faro` in `~/.local/bin` shadows
`/usr/bin/faro`.

## Conventions

- Commit subjects describe the behavior that changed, several joined with `;` when one
  commit carries several.
- Feature branches live in `.worktrees/<name>` (git-ignored) and land on `main` by
  fast-forward.

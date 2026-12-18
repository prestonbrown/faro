# Faro

Alt+Tab window switcher for the COSMIC desktop, in Rust. A long-running daemon draws the
switcher (egui on wgpu, or a software renderer) from COSMIC's Wayland protocols. A separate
libcosmic app, `faro-settings`, edits the config. The README covers user-facing behavior
and the config keys. Keep it in step when behavior changes.

## Layout

- `src/main.rs`: the CLI. `faro daemon` runs the switcher. `faro show` asks the daemon to show
  it (the Alt+Tab binding runs this). Plain `faro` opens the settings window and starts the
  daemon if needed.
- `src/daemon.rs`: the daemon loop. It picks the renderer once at startup, so a
  `render_backend` change needs a restart. Every other config change applies live.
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
- `packaging/`: `package.sh` builds the `.deb` and tarball into `dist/`. It also holds the
  desktop entry, the autostart entry, the icon, and postinst/postrm.

## Build, test, run

- `cargo test --locked --workspace` is the gate CI runs. `cargo fmt` and clippy aren't
  gated, and the tree isn't clean under either one, so don't reformat files you aren't
  otherwise changing.
- Running a dev build means replacing the live daemon on this desktop. Stop the running
  `faro daemon` first, then `cargo run -- daemon`. Restart the installed one when done.
  The user's session depends on Alt+Tab working.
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

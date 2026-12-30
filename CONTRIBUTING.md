# How mac larp is built

mac larp is not open source: see [LICENSE](LICENSE). Bug reports are welcome as issues; pull requests aren't taken. These notes are for whoever maintains it.

## Layout

One loop in `src/main.rs` owns every window and draws them. Whatever may take long runs on threads of its own and reports back through `worker::Event`.

| Files | What they are for |
|---|---|
| `main.rs`, `clock.rs`, `worker.rs` | The loop, the timing of frames, background work |
| `config.rs`, `settings.rs`, `settings/` | The settings, their defaults and their window |
| `dock.rs`, `peek.rs`, `stage.rs` | The dock, the previews of an app's windows, the animation of windows into it |
| `bar.rs`, `tray.rs`, `menu.rs` | The menu bar, the tray icons, menus |
| `own.rs` | The menus people make for themselves |
| `control.rs`, `system.rs`, `links.rs`, `nearby.rs`, `power.rs` | Control Center, and what it switches |
| `sure.rs` | The question before shutting down or restarting |
| `shot/` | Screenshots: choosing, the toolbar, the preview, the window for drawing |
| `going.rs` | Ordinary windows that are being closed |
| `search.rs`, `start.rs`, `index.rs` | The search, the list of apps in Start, the names of files |
| `keys.rs`, `switch.rs` | The Windows key and Alt + Tab |
| `notes.rs`, `popups.rs`, `banners.rs`, `toast.rs` | Notifications |
| `screens.rs` | Other monitors |
| `gpu.rs`, `skin.rs`, `float.rs`, `live.rs` | Drawing, materials, floating panes, the live picture behind the glass |
| `fill.rs`, `tile.rs`, `zoom.rs`, `asks.rs` | Maximizing with room at the sides, tiling |
| `level.rs`, `bright.rs` | The volume and brightness popup, brightness of every monitor |
| `beat.rs`, `fade.rs`, `accent.rs` | Sound bars, fading, the accent color |
| `login.rs`, `admin.rs`, `update.rs` | Starting with Windows, administrator rights, updates |
| `guard.rs` | Keeping the parts of Windows away that ours replace |
| `icons.rs`, `clear.rs`, `mac.rs`, `glyph.rs` | Icons |
| `win.rs` | Calls into Windows |
| `installer/` | The installer and the uninstaller |

## Rules

- Animations go by the time that has passed, never by a number of frames. Displays have any refresh rate, and it can change.
- Glass shows the live screen, not a still picture.
- Whatever is changed in Windows is put back on quitting. A second process (`--watchdog`) does it after a crash.
- A setting gets an entry in `settings.rs`, in its search, and in the full test. The full test fails if one is missing.

## Tests

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets
cargo test
tools/full-test.sh OUT
```

The last one needs Git Bash and a graphics card. It runs the whole app beside the screen, tries every setting, trigger and display size, and writes pictures and results to the folder `OUT`. It changes nothing on the PC and never presses keys or moves the mouse. Name parts of it to run only those, for example `tools/full-test.sh OUT panel_looks times_and_triggers`.

## Releases

1. Change `version` in `Cargo.toml`.
2. Run the tests above.
3. Run `tools\build-installer.ps1`. It writes the installer and its checksum to `dist`.
4. Tag the commit `v` and the version, and attach the installer to a release.

# Handoff

State of Kaze as of 2026-12-13, for whoever picks it up next. User-facing documentation is in
[README.md](README.md); this file is about working on the code.

## Where things stand

Installed on the user's PC as pacman package `kaze-aio` r67 (`0.1.0.r67.g26524fd`). Everything
below works and has been tested on the real hardware by the user:

- **Daemon `kazed`**: fan and pump curves from sensors (coolant, CPU Tctl, GPU via NVML),
  profiles silent / balance / performance and boost, resume and USB-loss recovery, failsafe,
  boot-time system service.
- **Screens**: AIO pump LCD (480×480, round) and 6 TL LCD fans, with image rotation and an overlay.
  Fan startup images are written to flash only when their hash changes, with the user's consent.
- **Lighting**: TL fans, pump ring and radiator fans (`[[rgb]]`). RAM goes through OpenRGB
  (`kaze-openrgb.service`); the MSI board and its JRGB strip are deliberately left alone.
- **Desktop app `kaze-app`** (Slint), English and PT-PT: Overview, Curves, Screens (Images /
  Overlay / Text / Gauge tabs, ⋯ palette), Lights.
- **CLI `kaze`** and Plasma tray widget.

### The pump screen overlay (most recent work)

The overlay is configured per screen in `hud = { … }`; all keys are in the README table. The
recent additions were:

| What | Where |
|---|---|
| Label and number colours (`label_color`, `value_color`) | `hud.rs` `build`, drawn as separate runs in `render.rs` |
| Ring levels green / orange / red (`ring_mode`, `levels`, `level_colors`, `alert_values`) | `hud.rs` `level`, `default_levels`; `render.rs` `draw_ring` tints and notches the track |
| Clock size (`clock_size`); clock uses the number colour and the chosen glow | `render.rs` `draw_overlay` |
| Lines never cover the clock (they shrink to fit) | `render.rs` `draw_overlay`, lines branch |
| ⋯ palette: `NEON_PALETTE`, `vivid_colors` (dominant vivid hues of an image), `normalize_color` | `hud.rs`; UI in `app.slint` `SwatchLine` |

The user's own pump setup lives in `/etc/kaze/config.toml` (gauge on coolant, big clock, yellow
labels, ice numbers, laser-red glow, Noto Sans). Keep "PUMP" as the pump label (the user said so).

## Build, install, check

```sh
cargo test -q --workspace                      # 29 core tests + a few in the binaries
cargo clippy -q --workspace --all-targets      # 3 known warnings, all older than this work
git commit …                                   # the package builds from HEAD, so commit first
cd packaging/arch && makepkg -f --nodeps       # --nodeps: cargo comes from rustup
```

The user installs with `sudo pacman -U ~/Projects/cv/pc-desktop/kaze/packaging/arch/<pkg>`. The
package's `post_upgrade` already restarts kazed. Do not add a second restart, because it
interrupts device init. Claude has no sudo: hand the user that one command.

`makepkg` bumps `pkgver` in `packaging/arch/PKGBUILD`; commit that change along with the next
commit.

### Seeing what you changed

- **Overlay rendering without devices**:
  `cargo run -q --release -p kaze-core --example hudshot -- <image> <outdir>` renders the samples
  defined in `examples/hudshot.rs` (`BASE` is the user's pump setup). Mask them round to judge
  them as the screen shows them.
- **Colours found in images**:
  `cargo run -q --release -p kaze-core --example vivid -- /var/lib/kaze/images/*`.
- **App screenshots** (KDE Wayland):
  ```sh
  (/usr/bin/kaze-app overlay &); sleep 13; spectacle -b -n -a -o shot.png; pkill -x kaze-app
  ```
  The first argument picks the page or tab: `curves`, `screens`, `overlay`, `text`, `gauge`,
  `lights`. Give it about 13 s to connect before the shot. For Portuguese, write `pt` to
  `~/.config/kaze/app-lang` first and remove the file afterwards; the system locale is English.
  There is no input automation (no ydotool), so popups and clicks cannot be screenshotted; ask
  the user to test them.

## Architecture notes

- **Only `kaze-core` touches upstream** (`sgtaziz/lian-li-linux` crates, pinned `rev`). Bump it
  deliberately; known upstream issue: TL controller curve mode stuck at 100% (#184).
- **kazed runs as user `kaze` with `ProtectHome=yes`**: fonts must come from `/usr/share/fonts`
  (resolved with `fc-match`), images from `/var/lib/kaze/images`.
- **AIO LCD frames** go through upstream's video path (`send_jpeg`), which does not write flash,
  so redrawing often is safe. **Fan LCDs** only show streamed frames (0x46) on firmware
  V1.01.06, so kazed streams them about once per second.
- **Overlay change detection**: `hud::Overlay` derives `PartialEq`; kazed redraws a screen only
  when it changes (the clock changes once a minute, ring fill is quantised to 1%).
- **App ↔ daemon**: JSON lines over the socket (`kaze_core::ipc`). Screens are saved with
  `Request::SetScreen`. kazed validates, rewrites only those lines of `config.toml` (`hud` as an
  inline table) and keeps `config.toml.bak`.
- **The app preview uses the daemon's renderer** (`render::draw_overlay`) on a worker thread.
  The same thread extracts the image's vivid colours for the palette.

## Conventions

- **i18n**: every `@tr("…")` in `app.slint` and every `tr(…)`/`trf(…)` in `kaze-app/src` needs
  an entry in `crates/kaze-app/ui/translations/pt_PT/LC_MESSAGES/kaze-app.po`. To find missing
  ones, compare those strings with the `msgid`s in the .po file. Translations are European
  Portuguese ("ecrã", "guardar", "tu" forms).
- **Slint gotchas**: a `Path` needs `fit: fill`; widths computed from `parent.width` inside a
  layout cause binding loops (use stretch); element ids must be unique.
- **Rust raw strings** that contain `"#` need `r##"…"##`.
- **Commits** use the repo-local identity (`kadinho`) and end with the Co-Authored-By line.
- **The user** reads and writes European Portuguese in chat; code, commits and docs are English.
- **Do not**: write SMBus/I2C yourself (use OpenRGB), touch the MSI JRGB strip, write device
  flash without consent, or fetch Unsplash images automatically.

## Open items

- **Full themes** for the screens (user-deferred roadmap item). A theme would be a named set of
  everything the Text and Gauge tabs set (font, label, number and glow colours, level colours,
  ring mode), saved and applied in one go.
- **Big centre clock** (offered, not asked for yet): a layout where the time takes the big
  number's place and the main value moves to the lines.
- **Upstream bumps** of the lian-li-linux crates.
- **App in small windows**: the Screens page assumes a fairly tall window.
- **Git remote**: none is configured yet, so nothing has been pushed.

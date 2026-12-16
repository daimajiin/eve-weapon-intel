# EVE Weapon Intel

A compact desktop monitor for EVE Online combat Gamelogs. See which pilots
are attacking you, their ships, weapons and hostile modules without reading
a full event history.

This is an unofficial, independent tool. It reads a local log file and does not
inject into the game, control the client or send log data anywhere.

## Downloads

Open **Releases** in this GitHub repository and download the archive for your
platform. Extract it before running the application.

| Platform | Architecture | Package | Start |
| --- | --- | --- | --- |
| Windows | x86-64 | `*-windows-x86_64.zip` | `eve-weapon-intel.exe` |
| macOS | Apple Silicon (ARM64) only | `*-macos-arm64.zip` | `EVE Weapon Intel.app` |
| Linux | x86-64 | `*-linux-x86_64.tar.gz` | `./eve-weapon-intel` |

The Windows executable is not Authenticode-signed. The macOS application is
ad-hoc signed, not Developer ID signed or notarized. The operating system may
therefore warn about the downloaded application. Review the release source and
checksums before deciding whether to allow it. Intel Macs are not supported
by the release workflow.

Linux binaries are built on Ubuntu 22.04 (glibc 2.35). A working graphical
session with X11 or Wayland, a GL driver, and a desktop file chooser/portal
are required. Compatibility with every Linux distribution and window manager
has not been verified. On Wayland, the compositor may restrict always-on-top
and absolute window positioning.

Every release also includes a CLI parser and a `SHA256SUMS.txt` file for checking
the integrity of the downloaded archives. A checksum is not a code signature.

## Application icon (0.6.1)

The original twin-barrel turret illustration is included in Windows executable
resources, the macOS app bundle, and the native application window. On Linux
the release also includes a freedesktop menu entry and matching PNG icon.
After extracting the Linux archive, you can optionally run:

```sh
./install-desktop.sh
```

This installs the GUI and its launcher/icon for the current desktop user
without sudo. Alternatively, run the executable directly as before. On
Wayland the desktop entry is needed for compositors that resolve window icons
through the application ID. To remove the launcher, delete the installed
binary, desktop entry and icon from the user directories.

The original illustration in `assets/icon.png` is AI-generated artwork for
this project, not a copied CCP/EVE Online game icon. To regenerate the
platform files after editing it, install Pillow once and run
`python3 scripts/update-icons.py`. The output assets are checked in, so
ordinary builds do not need Python or Pillow for icon creation.

## Usage

1. Start EVE Online and enable combat logging.
2. Launch EVE Weapon Intel, click **Open log** and choose the active Gamelog.
3. Keep the compact window visible during combat.

The application begins monitoring at the end of the chosen file. It ignores
older entries and polls for new complete lines every 300 ms. Choose the active
file again when starting a new game session with a different Gamelog.

- Ship name first, pilot name second (when the ship is known).
- Exact logged weapon and hostile module names. Broader weapon families are
  available by hovering over the item, and are not repeated on a separate row.
- Active attackers appear brighter and higher; order stays stable within an
  activity tier. Old attackers disappear after the configured inactivity time.
- Always-on-top mode, semi-transparency and a 180 × 140 logical-point minimum window size.
- Settings are stored locally in the OS-specific user config directory and saved
  only after changes: toggles immediately, inactivity and transparency sliders after 350 ms,
  position and size after 650 ms. Pending changes are saved on normal close.

## Adjustable transparency (0.6.4)

The percentage slider immediately to the right of **Semi-transparent** sets
background transparency from 0% (opaque) to 90% (most transparent). Text,
controls and card outlines remain readable and are not faded. The checkbox
switches transparency on or off; its slider is disabled while the mode is off,
but the chosen percentage is retained. The toolbar wraps the checkbox and
slider together when the overlay is narrowed.

The percentage is saved with the other settings, 350 ms after the last change,
and on normal close if a change is still pending. Older settings files use
28% by default (the original panel alpha of 184). Transparent cards share the
panel background to avoid applying opacity twice. Native per-pixel transparency
still depends on the platform and compositor.

## Compact attacker cards (0.6.3)

Each card has a single heading: ship, pilot and the elapsed time since the last
hostile event. For example:

```text
Nightmare — Alpha · 12s
⊕ Mega Pulse Laser II
```

The previous activity badges and duplicate category labels are removed. Hover
over an item to see its broader family. Notes about genuine uncertainty (such
as ammunition not identifying the launcher model) remain visible. Card padding
and vertical gaps are reduced; activity-dependent colors, stable ordering and
inactivity removal are unchanged.

## Compact window (0.6.2)

Resize the window using its edges. The minimum inner size is now 180 × 140
logical points (the operating system may enforce a larger decorated window).
At smaller widths and heights, the content font, controls, card margins and
spacing automatically scale down to 60% of their normal dimensions, with a
readability floor for text. At normal sizes the original design returns.

Below the previous 340-point width, controls use short labels and wrap to
additional lines as needed. Pilot and weapon names wrap rather than being
truncated. The elapsed time follows the pilot name and wraps only when
necessary. The threat list remains scrollable.

Scaling changes visual styling only, not the native viewport zoom or DPI.
Window position and size are saved after changes as before; on compositors
that do not expose an absolute window position, the drawable size is still
saved. Native window decorations are managed by the operating system.

## Language and log-format compatibility (0.6.0)

The application does not need to know the client's selected language and it
does not modify EVE settings. It detects each line independently; different
languages and formatting styles can be mixed in one file.

- The parser uses the log's timestamp/category, rich-text fields, observed
  incoming/outgoing combat colors and field separators. Explicit directional
  wording takes precedence over a contradictory color.
- Plain-text adapters cover English with additional best-effort Russian,
  German, French, Spanish, Japanese, Korean and Chinese terminology. Unknown
  rich-text prose can still be parsed when the structural fields establish
  its meaning. These additional language templates are synthetic examples,
  not verified captures from each localized client.
- UTF-8 (with or without BOM), UTF-16 LE/BE and split lines in a live tail are
  supported. The application reads only the initial header for metadata and
  encoding, then starts at EOF; prior combat is not replayed.
- If the SDE catalog is available, localized type names are matched to their
  English names for weapon/module family identification, and known ship names
  help recognize reversed pilot/ship order. The original log text is retained
  for display.
- System CJK fallback fonts are used when available. On Linux, installing
  `fonts-noto-cjk` (Ubuntu/Debian) can help if CJK names appear as boxes.

### Updating the official game-data catalog

GitHub Actions attempts to generate a common catalog from CCP's [Static Data
Export](https://developers.eveonline.com/docs/services/static-data/) in the
prepare job, then embeds it into all three platform builds. The application
makes no runtime network requests. If the SDE refresh fails, the workflow
warns and uses the checked-in catalog and built-in terminology instead.

For a local source build, optionally generate the catalog before compiling:

```sh
python3 scripts/update-type-catalog.py --download
```

Or use the `types.jsonl` and `groups.jsonl` tables from an official SDE export:

```sh
python3 scripts/update-type-catalog.py --types types.jsonl --groups groups.jsonl
```

The source archive includes an empty catalog so offline compilation is
possible without a large download. The built-in terminology remains available
even when the full data catalog is absent. A generated catalog can be committed
to pin that snapshot.

**Limits:** no text-only parser can recover a ship, module, weapon name,
numeric damage amount or direction that the client did not write. If the
record has no weapon or module information, the card explicitly says so.
Missile ammunition does not identify a Rapid Heavy versus standard Heavy
launcher, or projectile ammunition an autocannon versus artillery. Unknown
energy direction is not presented as hostile fire. A warp attempt is shown
only when the target is identifiable as the local character. The legacy
simple damage notification (actor - weapon - hit quality) is interpreted
as incoming, as in the original sample, unless a known outgoing color is
present. Ambiguous new formats can still require an additional adapter.

If a format is not recognized, use the CLI to inspect its bounded
`unparsed_samples` report. Share anonymized examples only; keep the original
formatting and colors. Do not share entire player configuration files.

## Build from source

Install the [stable Rust toolchain](https://rustup.rs/). On Windows, install
the MSVC C++ build tools and Windows SDK if not already present. On macOS,
install Xcode Command Line Tools (`xcode-select --install`).

On Ubuntu/Debian, install the GUI build dependencies:

```sh
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libx11-dev libx11-xcb-dev \
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev libxrandr-dev \
  libxi-dev libxcursor-dev libxinerama-dev libgl1-mesa-dev libegl1-mesa-dev \
  libdbus-1-dev libgtk-3-dev
```

From the repository root:

```sh
cargo generate-lockfile  # only if Cargo.lock is not present
cargo test --locked --all-targets
cargo run --locked --release
```

The GUI is the default binary. The optional CLI parses a complete log to JSON
rather than monitoring only new entries:

```sh
cargo run --locked --release --bin eve-log-parser-cli -- "/path/to/gamelog.txt" --output parsed.json
```

## GitHub Actions

The workflow at `.github/workflows/build.yml` runs on branch pushes, pull
requests, version tags, and manual dispatch from **Actions → Build and release**.

1. Resolve a common dependency lockfile and read the version from `Cargo.toml`.
2. Run tests and compile optimized binaries in parallel on three native runners:
   Windows x64, macOS ARM64, and Linux x64.
3. Package the GUI and CLI for each target, then upload the packages as Actions
   artifacts (14-day retention).
4. On a pushed version tag such as `v0.6.4`, publish a GitHub Release only after
   all platform builds succeed. The tag must match the Cargo package version.
   Release assets include the three independent archives and SHA-256 checksums.

No custom GitHub secrets are required. The release job uses the built-in
`GITHUB_TOKEN` with repository contents write permission; it has no write
permission during builds or pull requests. The repository must allow GitHub
Actions and release creation.

This source snapshot does not contain a generated `Cargo.lock`.
Run `cargo generate-lockfile` locally and commit the resulting file before
publishing if possible. Without it, the workflow resolves dependencies once and
exports the lockfile as a **dependency-lock** artifact for all three builds.
Download and commit that artifact to pin subsequent builds.

See [PUBLISHING.md](PUBLISHING.md) for initial publication and versioning commands.

## Project structure

```text
.github/workflows/build.yml  CI and tag-triggered release
packaging/macos/Info.plist   macOS app bundle template
scripts/                    Platform packaging scripts
src/main.rs                 Desktop entry point
src/app.rs                  Live log monitoring and egui interface
src/lib.rs                  Combat log parser and parser tests
src/locale.rs               Localized phrase and terminology adapters
src/encoding.rs             UTF-8 and UTF-16 decoding
src/type_catalog.rs         Offline names and hull lookup
data/type_catalog.json      Generated or empty fallback catalog
src/bin/                    Optional CLI
tests/fixtures/             Anonymized log samples
```

## Contributing

Run the tests before submitting changes. For parser issues, provide a minimal,
anonymized snippet that preserves the log formatting. Do not upload whole
personal Gamelogs, character configuration files or local settings.

## License

MIT; see [LICENSE](LICENSE). EVE Online, its game content and trademarks
belong to their respective owners. This utility is not affiliated with CCP Games.

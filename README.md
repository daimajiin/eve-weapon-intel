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
3. With **Auto overlay** enabled (the default), after seven seconds of edit inactivity, the window becomes a borderless
   overlay. Press **Ctrl+Shift+0** (default, configurable) to reopen settings. If global shortcut
   registration is unavailable, double-click the interactive fallback overlay.

The application begins monitoring at the end of the chosen file. It ignores
older entries and polls for new complete lines every 300 ms. In the default
profile, manually choose the active file when a new game session begins.
Character profiles can automatically find and switch logs (see below).

- Ship name first, pilot name second (when the ship is known).
- Exact logged weapon and hostile module names. Broader weapon families are
  available by hovering over the item, and are not repeated on a separate row.
- Active attackers appear brighter and higher; order stays stable within an
  activity tier. The optional **Sort by damage** checkbox changes the order to
  descending damage percentages, keeping activity order when damage is equal.
  Old attackers disappear after the configured inactivity time.
- Always-on-top mode, semi-transparency and a 180 × 140 logical-point minimum window size.
- Settings are stored locally in the OS-specific user config directory and saved
  only after changes: toggles immediately, inactivity, damage-reset and transparency sliders after 350 ms,
  position and size after 650 ms. Pending changes are saved on normal close.

## Character profiles and automatic Gamelog discovery (0.6.12)

Start the utility without arguments for the default profile. Select a Gamelog
manually using **Open log**: its parent directory is saved in
`settings.json` together with the other default preferences. For automatic
discovery, launch the utility with the character's nickname as one quoted
command-line argument (or use `--character "Character Name"`). Since 0.6.17,
manual folder configuration is optional when using a named profile.

Windows (PowerShell):

```powershell
Start-Process -FilePath ".\eve-weapon-intel.exe" -ArgumentList '"Alpha Pilot"'
Start-Process -FilePath ".\eve-weapon-intel.exe" -ArgumentList '"Beta Pilot"'
```

macOS (run from the extracted release directory):

```sh
open -n "./EVE Weapon Intel.app" --args "Alpha Pilot"
open -n "./EVE Weapon Intel.app" --args "Beta Pilot"
```

Linux:

```sh
./eve-weapon-intel "Alpha Pilot" &
./eve-weapon-intel "Beta Pilot" &
```

From source, use `cargo run --release -- "Alpha Pilot"`.
The main window title is `EVEWM` without arguments, or
`EVEWM - Alpha Pilot` when launched with the character name.
Each character gets an independent file in `profiles/character-<name>.json`
inside the existing OS-specific configuration directory. The name is
case-normalized and unsafe filename bytes are percent-encoded. On first
launch, the file is initialized from the saved default settings, including
the log directory, sorting, dimensions, position and transparency. Changing
one character's preferences does not change the default or other profiles.
An existing character profile with no configured folder can inherit a folder
subsequently set in the default profile. Launch one instance per distinct
character; launching the same profile twice shares its settings file.

In a named profile, the **Open log** dialog sets the search directory even if
the selected file belongs to another character. The program opens only a
Gamelog whose localized **Listener** header matches the profile, ignoring case.
The filename may contain a character ID rather than the nickname.

- A background search runs immediately and then at most once every 15 seconds
  (manual selection initiates a fresh search). Candidates are sorted by
  modification time, with a filename tie-breaker. When a file is already
  monitored, only newer candidates are inspected; unchanged headers are cached.
- A new matching log switches that instance automatically and clears its
  previous encounter. A pre-existing session opens at EOF. For a new session
  whose header confirms it started after application launch, the initial
  records are read too, so combat in the search interval is not discarded.
  If the start time is unknown or the file was already monitored, open at EOF.
- Other characters' logs are never selected for the named profile. An empty
  directory or missing matching file is retried at the same interval.
- Instances using the same global shortcut share its registration. One
  instance registers it and relays the event to the others over local
  loopback UDP. Instances with different shortcuts use separate groups.
  The default combo retains port 47382; custom combos use a dedicated port
  in the 48000–48927 range. No log or character data is sent. If the owner
  exits, another instance can take over. When the shared shortcut is
  unavailable, overlays fall back to normal mouse input and double-click
  to reopen.

## Default Gamelog directories (0.6.17)

When the profile has no configured log directory (including no inherited
directory), automatic character discovery checks these standard locations:

- Windows: the system's Documents folder, including redirected folders
  such as OneDrive, and `%USERPROFILE%\Documents\EVE\logs\Gamelogs`.
  Both candidates use the `EVE\logs\Gamelogs` suffix.
- macOS: `~/Documents/EVE/logs/Gamelogs` and the system-resolved Documents
  folder with the same suffix.
- Linux: the resolved Documents folder and `~/Documents/EVE/logs/Gamelogs`,
  plus standard Steam/Proton (app ID 8500, including Flatpak) and Wine
  prefixes (`WINEPREFIX` or `~/.wine`).

The scanner checks the candidate folders together and selects the newest
matching Gamelog by modification time. Missing candidate folders are skipped
and symlink aliases of existing directories are deduplicated. New files are
checked every 15 seconds, including if EVE creates a folder after startup.
A manually configured folder always takes precedence; auto-discovery does
not overwrite that setting. For custom Steam libraries, Wine user directories
or other locations, select a log manually. Without a character argument,
the file picker opens in the first existing default Gamelog folder, but the
app does not automatically select a possibly unrelated character's log.

## Outgoing combat mini-window (0.6.16; updated in 0.6.20)

Enable the **Outgoing** checkbox in the main settings to open a second
independent native window. It shows exactly two rows, with no labels or
history panel:

- The last seven logged outgoing turret hit qualities. The seven rarity
  colors are Miss = gray, Grazes = white, Glances off = green, Hits = blue,
  Penetrates = purple, Smashes = orange, Wrecking = gold. Empty slots are
  hollow gray rings, distinct from a filled gray miss.
  A 20-second gap without a recognized outgoing turret notification clears
  the whole row. A weapon group notification counts as one result.
- Up to five outgoing energy-neutralizer amounts in GJ.
  Each result is shown separately, not summed. Empty slots display dashes.
  After 30 seconds without an outgoing neutralization, all numbers clear.
  Actual zero-GJ records display 0. Incoming energy effects, nosferatu and
  ambiguous-direction records do not enter this row.

Both rows display newest results on the right by default. Check
**Newest on left** (or **New left** in compact settings) to reverse both rows.
The setting applies immediately, retains the existing values and is saved
with the selected character's other preferences.

Use **Hit colors** (0.6.20) in the main settings to choose one of six palettes:
**Rarity** (the original colors, also the default), **Red**, **Green**,
**Blue**, **Amber** or **Grayscale**. Each alternative has seven distinct
shades, from darkest for Miss to brightest for Wrecking. The preview
always shows the quality scale from left to right, regardless of the live
row's chronological direction. Changing the palette recolors existing
indicators without clearing the results or changing their idle timeout.
Unused slots remain hollow rings; neutralizer amounts keep their own color.
The selected palette is saved immediately in the active profile; older
configurations without this option retain Rarity.

The existing parser feeds both windows from a single Gamelog. The turret
filter uses SDE inventory groups (energy, projectile, hybrid and precursor
weapons) and the existing localized/name fallback; missiles, drones and
unidentified weapons are excluded. As before, a log that omits weapon,
quality or direction may not provide enough information to classify every
notification. New-log switches reset both rows. Idle timers are independent
and run even when the mini-window is unchecked or hidden.

The mini-window inherits the main background transparency, always-on-top
setting, global shortcut, automatic overlay timeout and focus filter.
Its own size and position are saved per character profile. The minimum
client size is 96 × 24 logical points (subject to decorated native window
limits); dots and number text scale to fit. In settings mode the title bar
and resize handles are available on both windows. Movement or resize of
either window restarts the shared seven-second timer. If Auto overlay is
off, both windows remain interactive. The countdown is kept in the main
window to avoid obscuring the compact indicators.

When focus-only filtering hides the root overlay, the secondary viewport
on macOS and Linux is removed and recreated at its saved geometry when
focus returns, with no focus request. On Windows both viewports stay mapped
and are cloaked with DWM. The main window keeps polling in the background.
Closing only the mini-window unchecks Outgoing; closing the main window
exits the application. Existing profiles default to the new window being
disabled.

## Windows viewport fixes (0.6.21)

- Enable native per-pixel DWM composition for the Outgoing OpenGL viewport
  (work around the lost transparency reported in egui issues #3632 and
  #8423). The app uses the same background alpha for both windows; the dots
  and text are not faded as a whole.
- Focus only uses DWM cloaking rather than destroying/recreating the
  secondary native window. DWM transitions are disabled for both HWNDs.
  If cloaking is unavailable, the hidden viewport is painted empty and
  transparent while logging a diagnostic. The global shortcut still
  reopens settings.
- Both Windows HWNDs use WS_EX_TOOLWINDOW without WS_EX_APPWINDOW, so
  neither is intended to appear in Alt+Tab or on the taskbar.
- Preserve the client origin in physical desktop pixels at the moment
  a title bar is added or removed. Repair the new outer rectangle using
  the actual new frame insets, including mixed-DPI displays.
  Independent positions are saved in the optional
  `windows_client_position` settings fields. Existing profiles migrate
  from their old logical outer position without deleting other settings.
- With no saved usable position, center the actual outer window in the
  active monitor's work area (foreground window, then cursor fallback),
  including negative monitor coordinates. A disconnected monitor's
  obsolete position is recovered the same way. The child uses the active
  monitor when first enabled.

The Win32 code is target-gated: egui/eframe, macOS native alpha behavior and
Linux behavior remain unchanged. No global Windows animation setting is
modified. To smoke-test a Windows build, use two displays with different
DPI scales (if available), and verify:

1. Main and outgoing background alpha at 0%, 50%, 100%, and after disabling
   the transparency checkbox; dots/text remain visible.
2. With focus-only and auto overlay enabled, switch between the matching
   EVE client and another app repeatedly; no closing/opening animation,
   no focus theft, and hotkey still opens settings.
3. Move and resize both windows, repeatedly enter/exit overlay, then restart;
   indicator content stays in the same position.
4. Neither window appears in Alt+Tab or the taskbar; hotkey and double-click
   fallback (when global registration is unavailable) still work.
5. Start with a new profile on a secondary display, then with an old saved
   position on a disconnected monitor; the root window appears on screen.

## Complete focus-only hiding (0.6.15)

Outside the associated character's focused game window, the focus filter
temporarily renders a fully transparent, empty viewport even when the
saved transparency is less than 100% or semi-transparency is disabled.
On macOS, the native AppKit window's alpha is also set to zero and its
shadow disabled while hidden, to remove the residual outline a compositor
can show around a previously translucent window. When the character
regains focus or settings reopen, native opacity and the previous shadow
are restored and the saved background percentage is rendered normally.
This temporary override never changes the profile. The window stays mapped
rather than minimizing, and the existing repaint, log and hotkey polling
continue. Windows and Linux retain per-pixel transparent rendering.

## Optional automatic overlay and scroll-free settings (0.6.14)

The **Auto overlay** checkbox controls whether the application switches
to the borderless, click-through overlay after seven seconds of editing
inactivity. It is enabled by default, including when migrating older
settings. Uncheck it to keep the normal decorated window and all settings
visible indefinitely, with no countdown. The saved setting is independent
for each character profile. Checking it again starts a fresh seven-second
countdown; activity continues to reset that countdown as before.

All settings are laid out directly in wrapping rows without a scrollbar.
When a compact window cannot fit the controls (including the shortcut
editor or a platform warning), its minimum height is temporarily increased
to fit them. Automatic expansion does not overwrite the preferred overlay
height; switching back to overlay mode restores that height and the normal
180 × 140 minimum. Actual user-driven resize and movement are saved as
before. A native window manager may impose its own size limits. Only the
attacker list remains scrollable.

## Configurable hotkey and character-focus visibility (0.6.13)

Open settings with the existing shortcut (default **Ctrl+Shift+0**).
Click the **Hotkey** button, enter a combination such as `Ctrl+Alt+F5`,
or choose **Record** and press the keys, then click **Apply**.
The binding is saved in the current profile, and new profiles inherit
the default profile's binding. Supported main keys include letters,
digits, F1–F12, arrows, Space and navigation keys. Ordinary keys require
a modifier; function keys may be used alone. Choose combinations that
do not interfere with game commands or other applications.

If a new global registration cannot be confirmed and the old one was
working, the previous saved binding is restored. A shared registration
may take up to three seconds to confirm. If no global shortcut is
available, the focused local shortcut or double-click fallback remains
available. Editing a binding does not affect other profiles.

Enable **Only active EVE** (compact label **Focus only**) to make the
combat overlay visually disappear whenever the active native window is
not the corresponding character's EVE game window. Character identity
comes from the launch nickname, or the selected Gamelog's Listener header
in the default profile. The comparison uses the full character name in
titles such as `EVE - Alpha Pilot`, ignoring case; similar nicknames never
match solely by substring. Focus is checked approximately every 150 ms.

Monitoring, damage percentages, log switching and the global shortcut
continue while the overlay is hidden. Settings mode is always visible.
The window remains transparent and click-through outside the game rather
than being minimized, so focus checks and hotkeys continue to run.

Platform notes:
- Windows and Linux X11 use the operating system's foreground-window
  information. Native Wayland is not supported by this focus/hotkey
  implementation.
- macOS requires Screen Recording permission for reading other
  applications' window titles. Click **Allow window titles** in settings
  or enable it in System Settings → Privacy & Security → Screen & System
  Audio Recording (the name differs on older macOS). Restart the utility
  if macOS requires it. This application does not capture screen pixels.
- If permission is missing, a character cannot be identified, the
  platform is unsupported, or the recovery hotkey is unavailable, the
  focus filter is paused and the overlay remains recoverable. The settings
  panel explains the condition. An inconclusive foreground lookup on a
  supported, recoverable setup hides the combat content until a match
  returns.

The current native game-window title is not persisted or sent anywhere.


## Encounter damage share (0.6.11)

Each attacker card displays its share of total **logged incoming HP damage**
for the current encounter, aligned to the card's right edge. The
**Damage reset** slider (10–300 seconds, default 60) is available in edit
mode and saved with the other settings. Existing settings migrate the previous
damage-window value to this new inactivity timeout.

- Every positive numeric incoming hit adds to the encounter totals and
  restarts the global damage inactivity timer. Misses, outgoing fire,
  capacitor effects and events without numerical damage do not restart it.
- Earlier damage remains part of the encounter regardless of its age.
  Percentages do not drift between incoming hits. A continuous encounter
  may last longer than five minutes.
- After the configured number of seconds with no incoming damage from any
  attacker, all damage totals and percentages reset to zero simultaneously.
  The next hit starts a new encounter. Shortening the timeout can trigger
  an immediate reset; increasing it does not restore cleared totals.

Reset timing uses UTC combat log timestamps and is checked whenever the log
is polled, including when there are no new lines. Delayed read batches are
processed in chronological order across attackers so a gap within a batch
also ends the encounter. The system clock must be reasonably synchronized
with EVE UTC time.

Hiding an inactive card does not remove its damage from the encounter.
Different known hulls of the same pilot are counted separately; pilot-only
records use the available identity from the log and current contact. Visible
rounded percentages do not always sum to 100%. Selecting another log clears
the encounter. Only accumulated totals for each source are kept in memory,
not individual hit history. No extra combat data is written to disk.

## Neutralizer count estimates (0.6.9)

Incoming energy-neutralization lines now show the estimated number of identical
modules per pilot and current ship, for example:

```text
Nightmare — ExampleAlpha · 2s
◈ ≈2× Heavy Abyssal Energy Neutralizer
```

The counter uses the timestamps in the Gamelog, not the time when a batch is
read. Actual activations of the same model inside a short rolling window are
counted, including events with identical timestamps. The peak estimate remains
visible during the current attacker contact, so later cycles do not inflate
or continually change the number. The window is deliberately conservative:

| Neutralizer size | Typical base cycle | Observation window |
| --- | ---: | ---: |
| Small | 6 s | 5 s |
| Medium | 12 s | 10 s |
| Heavy | 24 s | 20 s |

Cycle reference: https://wiki.eveuniversity.org/Capacitor_warfare. Exact cycle
length can vary with heat, bonuses and modified modules, so the count is an
estimate of the observed peak, not a confirmed fit or real-time active count.
Widely staggered activations may be undercounted. No estimate is given for an
unknown-size neutralizer, nosferatu, outgoing or ambiguous-direction energy
effect. Counts reset when a different hull is observed, an attacker expires,
or a new log is selected. Localized names use the existing SDE catalog and
recognized size terminology. No additional event history is displayed or saved.

## Click-through overlay (0.6.6)

In overlay mode, native mouse hit testing is disabled when the global shortcut
is successfully registered or available through the running shortcut owner. Clicks and mouse-wheel input go to the window
behind the overlay, regardless of the chosen background transparency. Press
the configured hotkey (default **Ctrl+Shift+0**) to restore normal mouse input, the title bar and settings.
When Auto overlay is enabled, click-through is reenabled after the seven-second edit inactivity timer.

If global registration fails (for example on native Wayland or because the
shortcut is taken), the overlay stays mouse-interactive so it can always be
reopened using a double-click or the focused shortcut. When click-through is
active, double-clicks and scrolling are received by the underlying app, not
EVE Weapon Intel. The app remains available in the OS application switcher.
Actual hit-testing support depends on the native window manager.

## Overlay mode (0.6.5)

- On startup the normal decorated window opens in edit mode, so a log can be
  selected. With Auto overlay enabled, after seven seconds without editing
  activity, the title bar and toolbar disappear. Only the combat monitor remains, always on top where the
  window manager allows it. The overlay passes mouse input through when a
  global shortcut is registered (see above).
- Press the configured hotkey (default **Ctrl+Shift+0**) to restore the normal title bar, controls, movement
  and resizing. The visible counter in the center of the application window
  shows 7, 6, 5, ..., 1. Changing a setting, moving/resizing, choosing a log,
  or actively manipulating a control restarts the full seven seconds. New
  combat entries and ordinary mouse hover do not restart it.
- The global shortcut is registered on Windows, macOS and Linux X11. Native
  Wayland does not support this backend's global shortcut or absolute window
  positioning. If the shortcut is unavailable or conflicts with another app,
  focus the overlay and use the same shortcut, or double-click it. Use the
  zero key in the top number row, not the numeric keypad.
- The saved Always on top checkbox controls edit mode; overlay mode requests
  always-on-top regardless. The existing settings (size, position, transparency,
  etc.) retain their debounced persistence. Switch modes without reopening or
  replaying the log. To close the app, enter edit mode and use its close button.
  The native compositor may constrain positioning, focus and window levels.

## Adjustable transparency (0.6.4)

The percentage slider immediately to the right of **Semi-transparent** sets
background transparency from 0% (opaque) to 100% (fully transparent, since
0.6.7). Text,
controls and card outlines remain readable and are not faded. The checkbox
switches transparency on or off; its slider is disabled while the mode is off,
but the chosen percentage is retained. The toolbar wraps the checkbox and
slider together when the overlay is narrowed. At 100%, the click-through
overlay paints no background. On Windows only, the interactive edit/fallback
window uses one alpha unit (1/255) to retain native hit testing.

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

Resize the window using its edges. The base minimum inner size is 180 × 140
logical points. Edit mode temporarily reserves enough height for the
scroll-free settings (the operating system may enforce a larger decorated window).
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
  libxcb1-dev libxcb-render0-dev libxcb-shape0-dev libxcb-xfixes0-dev libxcb-randr0-dev \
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
4. On a pushed version tag such as `v0.6.21`, publish a GitHub Release only after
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
src/type_catalog.rs         Offline names, hull and turret lookup
src/overlay.rs              Seven-second edit inactivity clock
src/hotkey.rs               Configurable global shortcut and per-combo local relay
src/focus.rs                Native foreground-window title filtering
src/native_visibility.rs    Temporary macOS window opacity and shadow override
src/outgoing.rs             Recent outgoing turret quality and neutralizer records
src/outgoing_window.rs      Secondary compact overlay and persistent geometry
src/profiles.rs             Default and per-character settings
src/log_discovery.rs        Background character-specific log discovery
src/neutralizer.rs          Timestamp-based neutralizer count estimates
src/damage.rs               Encounter damage totals and inactivity reset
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

# EVE Weapon Intel (EVEWM)

A lightweight EVE Online overlay showing attacking ships, pilots, weapons, hostile modules and damage share. Optional outgoing indicators show your turret hits and neutralizations. Reads local Gamelogs only; no game injection, automation or combat-data uploads.

## Installation

Download and extract your platform's archive from **Releases**:

| Platform | Application |
| --- | --- |
| Windows x64 | `eve-weapon-intel.exe` |
| macOS (Apple Silicon only) | `EVE Weapon Intel.app` |
| Linux x64 | `./eve-weapon-intel` |

Windows builds are unsigned; macOS builds are ad-hoc signed and not notarized.

## Quick start

1. Enable combat logging in EVE Online.
2. Click **Open log** and select the active Gamelog. Only new entries are monitored.
3. Move and resize the windows and adjust the settings.
4. **Auto overlay** hides the title bar and settings after 7 seconds of inactivity and enables click-through.
5. Press **Ctrl+Shift+0** (top-row zero) to edit again. Moving, resizing or changing settings restarts the countdown.

Sizes, positions and preferences are saved automatically. To exit, reopen settings and close the main window.

## Settings

| Option | Description |
| --- | --- |
| **Open log** / Open | Select a combat log manually, or set the search folder for a named character profile. |
| **Hide (min)** / Hide | Remove attackers after 1–15 minutes of inactivity. Default: 5 minutes. |
| **Damage reset** / Reset dmg | Reset damage shares after 10–300 seconds without incoming damage. Default: 60 seconds. |
| **Sort by damage** / Sort % | Sort attackers by descending damage share instead of recent activity. |
| **Hide NPC** | Hide recognized NPC attackers and exclude their damage from percentages and the damage reset timer. |
| **Always on top** / On top | Keep the settings window above other windows. Overlay mode is always on top. |
| **Semi-transparent** / Transparent | Enable adjustable background transparency. The slider ranges from 0% (opaque) to 100% (fully transparent background). Text and indicators remain visible. |
| **Auto overlay** | Automatically enter the overlay after 7 seconds without editing. Disable to keep ordinary interactive windows. |
| **Outgoing** | Open a second, independently movable and resizable window for your own combat results. |
| **Newest on left** / New left | Show new outgoing results on the left instead of the right. |
| **Only active EVE** / Focus only | Show overlays only while the matching character's EVE window is focused. Log monitoring continues while hidden. |
| **Hotkey** / Key | Change the shortcut using **Record**, or enter a combination and click **Apply**. |
| **Hit colors** | Choose Rarity, Red, Green, Blue, Amber or Grayscale for outgoing turret hit quality. |

On macOS, use **Allow window titles** if **Focus only** requires Screen Recording permission (window titles only). Wayland may limit global shortcuts, focus detection and positioning. If the global shortcut is unavailable, double-click the overlay to edit.

## Combat indicators

### Incoming combat

The overlay is blank when there are no active attackers.

- **Heading:** ship, pilot and time since the last hostile event. Recent attackers are brighter, with stable ordering within activity tiers.
- **Weapons/modules:** logged names; missing information is marked in gray. Hover in edit mode for details.
- **Damage %:** share of incoming HP damage in the current encounter; unchanged between hits until the damage reset. Expired cards may still contribute to totals.
- **Neutralizers:** `≈2×` indicates an estimated count of identical modules, using 5 s (small), 10 s (medium), or 20 s (heavy) observation windows.

### Outgoing combat

- **7 circles:** latest turret hits. Rarity palette: gray (Miss) → white (Grazes) → green (Glances off) → blue (Hits) → purple (Penetrates) → orange (Smashes) → gold (Wrecking). Clears after 20 s without turret fire.
- **5 numbers:** capacitor neutralized by your neutralizers (GJ). Clears after 30 s of inactivity.

The mini-window inherits transparency, overlay and focus settings.

## Multiple characters

Run from the extracted release directory using the character's nickname. Repeat for each character:

**Windows (PowerShell)**
```powershell
Start-Process -FilePath ".\eve-weapon-intel.exe" -ArgumentList '"Char Alpha"'
```

**macOS**
```sh
open -n "./EVE Weapon Intel.app" --args "Char Alpha"
```

**Linux**
```sh
./eve-weapon-intel "Char Alpha" &
```

Each character gets independent settings copied from the default profile. Named profiles find the newest matching log automatically and check for new files every 15 seconds. **Open log** sets a custom search folder.

Default search locations:

- Windows: `%USERPROFILE%\Documents\EVE\logs\Gamelogs` (including redirected Documents folders).
- macOS: `~/Documents/EVE/logs/Gamelogs`.
- Linux: the Documents Gamelogs folder and common Steam/Proton and Wine locations.

Without a nickname, select the log manually for each game session.

## Limitations

Common localized log formats are supported. Only logged information can be identified; missile ammunition alone cannot distinguish standard and Rapid Heavy launchers. Unknown NPC names remain visible.

Unofficial EVE Online utility. [MIT license](LICENSE).

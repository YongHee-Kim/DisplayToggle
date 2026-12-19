# DisplayToggle

![Toggling between the built-in screen and a second screen, with the overlay confirming each switch](assets/demo.gif)

*The default mode: PC Screen ⇄ Second Screen. To toggle with Extend or Duplicate instead,
run with `--mode 2` or `--mode 3`; see [toggle modes](#toggle-modes).*

A small, dependency-free Windows utility that flips between **PC Screen only** (built-in
laptop panel) and a second display mode with a single keypress. The second mode is
**Second Screen only**, **Extend** or **Duplicate**, depending on the [toggle mode](#toggle-modes).
It then **verifies** that the switch really happened.

When it runs, it:

1. Checks which monitors Windows is actually driving right now.
2. Asks Windows (`DisplaySwitch.exe`) to switch to the other mode.
3. Shows a large on-screen overlay that tracks the *real* display state. It shows the mode
   and the names of the monitors that are actually active.
4. Re-sends the switch if a monitor is asleep, slow or resets (at about 3 s and 6.5 s).
   After 10 s it gives up and reports the failure.

## The overlay

| Stage      | Top line (color)                          | Middle               | Bottom                         |
|------------|-------------------------------------------|----------------------|--------------------------------|
| Switching  | `SWITCHING TO SECOND SCREEN…` (yellow)    | `Now: PC Screen`     | Active monitor names           |
| Succeeded  | `✔ SWITCHED` (green = PC, blue = Second)  | `Second Screen`      | e.g. `DELL U2720Q`             |
| Failed     | `✖ FAILED TO SWITCH TO …` (red)           | `Still: PC Screen`   | Active monitor names           |

The middle line names the mode that is really active: `PC Screen`, `Second Screen`,
`Extend`, `Duplicate` or `No Display`. Accent colors: green = PC Screen,
blue = Second Screen, violet = Extend, orange = Duplicate.

- **Sound:** a falling chime (Sol→Do) for PC Screen, a rising one (Do→Sol) for Second
  Screen, an arpeggio (Do→Mi→Sol) for Extend, an octave (Do→Do') for Duplicate, and a
  low double buzz on failure. Sounds play only once the result is known.
- **Dismiss:** click any mouse button. The overlay fades out and the program exits.
  The overlay ignores the mouse, so clicks also reach whatever is underneath it.
- Monitor names are the ones each monitor reports about itself. A monitor that reports no
  name shows as *Built-in Display* / *External Display*.

## Build

Requires Rust (edition 2024, i.e. Rust 1.85+) on Windows.

```powershell
cargo build --release
```

The executable is `target\release\display-toggle.exe`. It is a single small file with no
runtime dependencies. Copy it anywhere you like, for example `C:\Tools\display-toggle.exe`.

### Icon

The app icon is drawn in `assets/icon.svg`. `build.rs` embeds `assets/icon.ico` in the
exe using `rc.exe` from the Windows SDK. Shortcuts pick it up automatically; if no SDK
is found, the build only prints a warning. After editing the SVG, regenerate the icon
(needs Pillow and Microsoft Edge):

```powershell
python assets/build_icon.py
```

## Usage

```powershell
display-toggle.exe                       # toggle using mode 1 (or DISPLAY_TOGGLE_MODE)
display-toggle.exe --mode 2              # toggle PC Screen <-> Extend
display-toggle.exe --preview             # just show the overlay for the current state
display-toggle.exe --preview pc          # preview a mode's look without switching:
                                         #   pc | second | extend | duplicate
```

### Toggle modes

| Mode | Toggles between              | `--mode` values           |
|------|------------------------------|---------------------------|
| 1    | PC Screen ⇄ Second Screen    | `1`, `second`, `external` (default) |
| 2    | PC Screen ⇄ Extend           | `2`, `extend`             |
| 3    | PC Screen ⇄ Duplicate        | `3`, `duplicate`, `clone` |

If the current mode is PC Screen, the toggle switches to the mode's partner. From
**any other state** it switches back to PC Screen. For example, in mode 2 a Duplicate
setup toggles to PC Screen.

The toggle mode is chosen in this order:

1. The `--mode <n>` (or `--mode=<n>`) command-line argument.
2. The `DISPLAY_TOGGLE_MODE` environment variable, e.g. set it once for your user:
   ```powershell
   setx DISPLAY_TOGGLE_MODE 2
   ```
   New processes see the new value; already-running ones, including Explorer's
   shortcut hotkeys, may need you to sign out and back in.
3. Otherwise mode 1.

You can bind a different hotkey to each mode by making one shortcut per mode with a
different `--mode` argument (see below).

It is a windowless (GUI-subsystem) app, so no console window flashes when it runs.

The last confirmed mode is saved in `%TEMP%\display_mode.txt`. The app uses it only if it
cannot read the current state from Windows.

## Assigning a keyboard shortcut

### Option A: Windows shortcut hotkey (no extra software)

1. Right-click `display-toggle.exe` and choose **Show more options → Send to → Desktop
   (create shortcut)**.
   Alternatively, put the shortcut in the Start Menu folder: press `Win+R`, type
   `shell:programs` and press Enter, then place the shortcut in the folder that opens.
2. Right-click the new shortcut and choose **Properties**.
3. Optionally add a toggle mode at the end of **Target**, after the closing quote, e.g.
   `"C:\Tools\display-toggle.exe" --mode 2`.
4. Click the **Shortcut key** box and press the combination you want, e.g. `Ctrl+Alt+D`.
   Windows always prefixes it with `Ctrl+Alt` (or `Ctrl+Shift`).
5. Click **OK**.

> The hotkey only works while the shortcut stays on the **Desktop** or in the **Start Menu**.
> Shortcuts in other folders ignore the hotkey. If nothing happens, sign out and back in once.
> Windows can take a second or two to react to these hotkeys.

### Option B: AutoHotkey (faster, any key combination)

Install [AutoHotkey v2](https://www.autohotkey.com/) and create `DisplayToggle.ahk`:

```ahk
#Requires AutoHotkey v2.0
#+d::Run '"C:\Tools\display-toggle.exe" --mode 1'   ; Win+Shift+D: PC <-> Second Screen
#+e::Run '"C:\Tools\display-toggle.exe" --mode 2'   ; Win+Shift+E: PC <-> Extend
#+c::Run '"C:\Tools\display-toggle.exe" --mode 3'   ; Win+Shift+C: PC <-> Duplicate
```

To start the script at login, put it (or a shortcut to it) in the Startup folder
(`Win+R`, then `shell:startup`).

### Option C: PowerToys Keyboard Manager

In **PowerToys → Keyboard Manager → Remap a shortcut**, add a shortcut with the action
**Run Program**, point it at `display-toggle.exe` and put `--mode 2` (for example) in
**Args**.

## Troubleshooting

- **"FAILED TO SWITCH" while the monitor is waking up:** press the hotkey again once the
  monitor shows a picture. The next toggle starts from the actual state, not the
  intended one.
- **The toggle goes to PC Screen when you expected Extend or Duplicate:** that is by design.
  From any state other than PC Screen, the toggle returns to PC Screen. Press it again to
  reach the mode's partner.
- **Extend / Duplicate always fails:** both need an external monitor to be connected
  and awake.
- **Nothing happens at all:** run the exe directly to rule out the hotkey. Also check that
  `DisplaySwitch.exe` exists in `C:\Windows\System32`.

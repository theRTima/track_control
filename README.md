> **Branch `windows`** — the same app for Windows: contacts come from Raw Input
> as Windows Precision Touchpad reports, display brightness through WMI, volume
> through the system's own media keys, and a low-level mouse hook swallows wheel
> messages while a swipe runs. The interface is a notification-area icon whose
> menu holds the four edges, the edge zone and Quit; `--no-tray` runs the daemon
> alone. The code type-checks for `x86_64-pc-windows-msvc`; it has not been run
> on Windows hardware yet.

<p align="center">
  <img src="Resources/AppIcon.png" width="200" alt="Track Control">
</p>

<h1 align="center">Track Control</h1>

<p align="center">
  <a href="README.ru.md">Русская версия</a>
</p>

<p align="center">
  Volume, display brightness and keyboard backlight, from the four edges of your trackpad.
</p>

Two-finger swipes along the edges of the MacBook trackpad control system
settings — the open-source take on apps like Slidr. Each of the four edges
can be mapped to a different setting, and the mapping is configurable from the
app's settings window.

<p align="center">
  <img src="Resources/settings-window.png" width="520" alt="Track Control settings window">
</p>

Default mapping:

| Edge   | Setting             |
| ------ | ------------------- |
| Left   | Volume              |
| Right  | Display brightness  |
| Top    | Keyboard brightness |
| Bottom | Nothing             |

Swiping towards the "increase" end of the edge (upwards for the left and right
edges, rightwards for the top and bottom edges) raises the value, swiping back
lowers it. A swipe that covers a third of the edge changes the value by about a
third.

**Edge zone** in the settings window controls how close to an edge two fingers
have to start, as a share of the trackpad (2% to 30%, 12% by default). While a
swipe is running the app drops the scroll events that would otherwise scroll the
window underneath.

**Show icon in the menu bar** hides the status item. Opening the app again brings
up its settings window, which is where the checkbox lives.

The app is written in Rust. The 0.2.x Swift version is kept on the `swift`
branch.

## Build

Requires a Rust toolchain with the MSVC target (`rustup default stable-msvc`) and
a C++ build toolchain for the linker — the same one Visual Studio installs.

```powershell
cargo build --release
.\target\release\trackcontrol.exe --probe   # what the platform layer sees
.\target\release\trackcontrol.exe           # run the daemon
```

## Running it

```powershell
cargo run -- --probe          # touchpad, WMI brightness and five seconds of frames
cargo run -- --settings       # the settings file and its path
```

To start it with the session, put a shortcut to `trackcontrol.exe` in
`%APPDATA%\Microsoft\Windows\Start Menu\Programs\Startup`.

The settings file is the same text format the other builds use, at
`%APPDATA%\TrackControl\settings.conf`:

```ini
edge_zone=0.12
action.left=volume
action.right=displayBrightness
action.top=keyboardBrightness
action.bottom=none
```

Save it and the daemon reloads on its next idle tick, no restart needed.

## Permissions

Volume and display brightness work immediately. Two things need **Accessibility**
access:

- blocking the scroll that would otherwise reach the app you are working in;
- pressing the media keys, which is how volume and keyboard brightness move:
  without the permission the volume is written directly instead, so it still
  changes but the system HUD does not follow the swipe.

Nothing is asked for at launch. The system prompt appears only when you choose
Volume or Keyboard brightness for an edge — the two settings that press keys —
or when you click the button in the app's settings window, which opens the right
pane of System Settings. Display brightness and the gestures themselves need no
permission at all.

Without the permission the app still runs, the scroll simply goes through as
well and keyboard brightness does nothing. A grant made while the app is running
takes effect as soon as you come back to the app.

## How it works

The workspace is three crates:

- `crates/core` — the platform-independent part: the `Recognizer` state machine,
  the `ActionRunner` that turns swipes into steps, and the settings model.
- `crates/platform-windows` — the system calls: HID digitizer reports through Raw
  Input, display brightness through WMI (`WmiMonitorBrightness`), volume through
  `SendInput` with `VK_VOLUME_UP`/`DOWN`, and a `WH_MOUSE_LL` hook that swallows
  `WM_MOUSEWHEEL` while a swipe runs.
- `crates/app` — the binary: the daemon loop and the command-line modes.

The contact decoder assumes the report layout the Windows Precision Touchpad
specification describes: a contact count byte, then five bytes per contact with
the tip switch, the contact id and two 14-bit positions. A touchpad that reports
something else shows up in `--probe`, which prints the frames it decoded.

## Checks

```sh
cargo test --workspace                                      # 12 recognizer cases
cargo check --workspace --target x86_64-pc-windows-msvc     # type-check for Windows
cargo run --release -p trackcontrol-core --example frame_cost    # cost of one frame
deslop-please --allow .deslop-please.allow                  # architecture lints
```

Known gaps: the keyboard backlight has no Windows API, so that edge does nothing
here, and display brightness needs WMI, which some virtual machines do not have.


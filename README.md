> **Branch `linux`** — the same app for Linux: contacts come from `evdev`, the
> touchpad is grabbed while a swipe runs so the compositor sees no scroll,
> brightness goes through `/sys/class/backlight` and `/sys/class/leds`, volume
> through `wpctl`, `pactl` or `amixer`. The interface is a StatusNotifierItem in
> the desktop's tray, with the four edges, the edge zone and Quit in its menu;
> `--no-tray` runs the daemon alone. The code type-checks for
> `x86_64-unknown-linux-gnu`; it has not been run on a Linux machine yet.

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

Two-finger swipes along the edges of the trackpad control system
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

Requires a Rust toolchain (1.75 or newer) and the kernel headers that come with
`libc` — nothing else. `evdev` devices usually belong to the `input` group, so
your user has to be in it to read the touchpad:

```sh
sudo usermod -aG input "$USER"     # log out and back in afterwards
cargo build --release
./target/release/trackcontrol --probe   # what the platform layer sees
./target/release/trackcontrol           # run the daemon
```

## Running it

```sh
cargo run                     # gesture loop, settings from ~/.config/trackcontrol/settings.conf
cargo run -- --probe          # devices, brightness and five seconds of contact frames
cargo run -- --settings       # the settings file and its path
```

A unit for systemd user sessions:

```ini
# ~/.config/systemd/user/trackcontrol.service
[Unit]
Description=Track Control

[Service]
ExecStart=%h/.cargo/bin/trackcontrol
Restart=on-failure

[Install]
WantedBy=default.target
```

```sh
systemctl --user enable --now trackcontrol
```

The settings file is the same text format the macOS build uses:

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
- `crates/platform-linux` — the system calls: contracts from `evdev`
  (`ABS_MT_SLOT`, `ABS_MT_POSITION_X`/`Y`, `SYN_REPORT`), display brightness from
  `/sys/class/backlight`, keyboard backlight from `/sys/class/leds/*kbd_backlight`,
  volume through `wpctl`, then `pactl`, then `amixer`.
- `crates/app` — the binary: the daemon loop and the command-line modes.

While a swipe runs the touchpad is grabbed with `EVIOCGRAB`, so the compositor
receives no scroll until the fingers leave the edge; the grab is released on
`Ended`, on `Cancelled` and by the half-second watchdog if the frames stop.

## Checks

```sh
cargo test --workspace                                     # 12 recognizer cases
cargo check --workspace --target x86_64-unknown-linux-gnu   # type-check for Linux
cargo run --release -p trackcontrol-core --example frame_cost   # cost of one frame
deslop-please --allow .deslop-please.allow                 # architecture lints
```

`--probe` prints the touchpad it found, its axis ranges, the display brightness
and the contact frames for five seconds.

Set `TRACKCONTROL_DEBUG=1` in the environment for per-frame logging on stderr.

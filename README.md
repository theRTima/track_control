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

<<<<<<< HEAD
Two-finger swipes along the edges of the trackpad control system
settings — the open-source take on apps like Slidr. Each of the four edges
can be mapped to a different setting, and the mapping is configurable from the
app's settings window.
=======
Two-finger swipes along the edges of the MacBook trackpad control system settings.
It's the open-source take on apps like Slidr. You map each of the four edges to a
different setting in the app's settings window.
>>>>>>> main

<p align="center">
  <img src="Resources/settings-window.png" width="520" alt="Track Control settings window">
</p>

Swiping towards the increase end of the edge (upwards for the left and right
edges, rightwards for the top and bottom edges) raises the value; swiping back
lowers it. A swipe that covers a third of the edge changes the value by about a
third.

**Edge zone** in the settings window controls how close to an edge two fingers
have to start, as a share of the trackpad (2% to 30%, 12% by default). While a
swipe is running the app drops the scroll events that would otherwise scroll the
window underneath.

**Show icon in the menu bar** hides the status item. Opening the app again brings
up its settings window, which is where the checkbox lives.

The app is written in Rust; the 0.2.x Swift version lives on the `swift` branch.

## Build

<<<<<<< HEAD
Requires a Rust toolchain (1.75 or newer) and the kernel headers that come with
`libc` — nothing else. `evdev` devices usually belong to the `input` group, so
your user has to be in it to read the touchpad:
=======
Requires macOS 14 or newer, the Xcode Command Line Tools for the linker
(`xcode-select --install`) and a Rust toolchain (1.75 or newer, via rustup). A
full Xcode install is optional.
>>>>>>> main

```sh
sudo usermod -aG input "$USER"     # log out and back in afterwards
cargo build --release
./target/release/trackcontrol --probe   # what the platform layer sees
./target/release/trackcontrol           # run the daemon
```

<<<<<<< HEAD
=======
The script builds one bundle per architecture, strips it and signs it with the
local signing identity when one is available, so the Accessibility grant
survives rebuilds. `TRACKCONTROL_ARCHS=arm64` builds a single slice.

For disk images to hand out:

```sh
./scripts/make-dmg.sh     # -> build/TrackControl-<version>-arm64.dmg
                          #    build/TrackControl-<version>-x86_64.dmg
```

One image per architecture, so the download matches the Mac. Each holds a
single-slice copy of the app. The script refuses to finish if the bundle inside
the image has the wrong slice, the wrong version or a signature that doesn't
verify.

The version comes from `[workspace.package] version` in `Cargo.toml`. The images
contain ad-hoc signed copies of the app, because the local development
certificate is only trusted on the machine that made it.

>>>>>>> main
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

The app asks for **Accessibility** the first time it runs, before the menu bar
item appears. A small window explains why, opens the right pane of System
Settings and closes itself once the switch is on. Quit closes the app, and it
runs only with the permission.

It's needed for:

- blocking the scroll that would otherwise reach the app you are working in;
- pressing the media keys, which is how volume and keyboard brightness move:
  with the permission the system HUD follows the swipe; without it the app
  writes the volume directly, so the value still changes but the HUD stays put.

Once granted, the window stays away, and the settings window shows no permission
controls. Display brightness and the gestures work with no extra permission.

## How it works

The workspace is three crates:

- `crates/core` — the platform-independent part: the `Recognizer` state machine,
  the `ActionRunner` that turns swipes into steps, and the settings model.
- `crates/platform-linux` — the system calls: contracts from `evdev`
  (`ABS_MT_SLOT`, `ABS_MT_POSITION_X`/`Y`, `SYN_REPORT`), display brightness from
  `/sys/class/backlight`, keyboard backlight from `/sys/class/leds/*kbd_backlight`,
  volume through `wpctl`, then `pactl`, then `amixer`.
- `crates/app` — the binary: the daemon loop and the command-line modes.

<<<<<<< HEAD
While a swipe runs the touchpad is grabbed with `EVIOCGRAB`, so the compositor
receives no scroll until the fingers leave the edge; the grab is released on
`Ended`, on `Cancelled` and by the half-second watchdog if the frames stop.
=======
While a swipe runs, an event tap drops scrolling, momentum included, so the
window underneath stays put. When macOS disables the tap for being slow, it turns
itself back on. If a stream's end never arrives, the tap stops waiting and
scrolling resumes.
>>>>>>> main

Every trackpad the framework reports is listened to — the built-in one and any
Magic Trackpad, over Bluetooth or plugged in. The device list is read again every
two seconds, so one that was asleep, or paired after the app started, joins
without a relaunch. A swipe belongs to the device that put the fingers down, so
two trackpads cannot steer one gesture; a device that goes quiet mid-swipe loses
it after a second. `--probe` lists what was found and whether it is built-in or
external.

Contact frames travel as a fixed `Frame` value of ten contacts, with no
allocation. `Recognizer::process_into` writes into one buffer for the whole run,
so a moving finger costs about 8 ns per frame and allocates nothing. The loop
sleeps on the channel and only looks at the settings when the window has saved
something.

## Checks

```sh
cargo test --workspace                                     # 12 recognizer cases
cargo check --workspace --target x86_64-unknown-linux-gnu   # type-check for Linux
cargo run --release -p trackcontrol-core --example frame_cost   # cost of one frame
deslop-please --allow .deslop-please.allow                 # architecture lints
```

<<<<<<< HEAD
`--probe` prints the touchpad it found, its axis ranges, the display brightness
and the contact frames for five seconds.
=======
`--probe` prints what the platform sees: Accessibility, display brightness, the
trackpad device count, the media-key path and the contact frames for five
seconds. `--ui-check` reports the status item and the controls of the settings
window, which is how the interface gets checked with no screen attached.
>>>>>>> main

Set `TRACKCONTROL_DEBUG=1` in the environment for per-frame logging on stderr.

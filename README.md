<p align="center">
  <img src="Resources/AppIcon.png" width="200" alt="Track Control">
</p>

<h1 align="center">Track Control</h1>

<p align="center">
  <a href="README.ru.md">Русская версия</a>
</p>

> **Branch `external-trackpad`** — the built-in trackpad and any Magic Trackpad
> (Bluetooth or plugged in) are listened to together. The device list is looked at
> again every two seconds, so a trackpad that was asleep or paired later starts
> working without a relaunch; one device owns a swipe at a time, so two trackpads
> cannot drive one gesture. `--probe` now prints every trackpad it found and
> whether it is built-in or external.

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

Requires macOS 14 or newer, the Xcode Command Line Tools for the linker
(`xcode-select --install`) and a Rust toolchain (1.75 or newer, via rustup). A
full Xcode install is not needed.

```sh
./scripts/build-app.sh          # arm64 and x86_64 into build/<arch>/TrackControl.app
open build/arm64/TrackControl.app

# to keep it as your everyday app:
ditto build/arm64/TrackControl.app /Applications/TrackControl.app
```

The script builds one bundle per architecture, strips it and signs it with the
local signing identity when one is available, so the Accessibility grant
survives rebuilds. `TRACKCONTROL_ARCHS=arm64` builds a single slice.

For disk images to hand out:

```sh
./scripts/make-dmg.sh     # -> build/TrackControl-<version>-arm64.dmg
                          #    build/TrackControl-<version>-x86_64.dmg
```

One image per architecture, so the download matches the Mac. Each holds a
single-slice copy of the app, and the script refuses to finish if the bundle
inside the image has the wrong slice, the wrong version or a signature that does
not verify.

The version comes from `[workspace.package] version` in `Cargo.toml`. The images
contain ad-hoc signed copies of the app, because the local development
certificate is only trusted on the machine that made it.

## Running it

```sh
cargo run                          # menu bar item and settings window
cargo run -- --headless            # gestures only, no interface
cargo run -- --probe               # what the platform layer can see, five seconds
cargo run -- --ui-check            # build the interface, print its controls, exit
cargo run -- --settings            # print the settings file
```

## Permissions

The app asks for **Accessibility** the first time it runs, before the menu bar
item appears: a small window explains why, opens the right pane of System
Settings and closes itself as soon as the switch is on. Quit leaves the app
closed — nothing runs without the permission.

It is needed for:

- blocking the scroll that would otherwise reach the app you are working in;
- pressing the media keys, which is how volume and keyboard brightness move:
  without the permission the volume is written directly instead, so it still
  changes but the system HUD does not follow the swipe.

Once granted, the window never appears again; the settings window has no
permission controls. Display brightness and the gestures themselves need no
permission at all.

## How it works

The workspace is three crates:

- `crates/core` — the platform-independent part: the `Recognizer` state machine,
  the `ActionRunner` that turns swipes into steps, the settings model and
  `SettingsHandle`, which lets the frame loop see a change without taking a lock
  for every frame.
- `crates/platform-macos` — the system calls: trackpad contacts from the private
  `MultitouchSupport.framework` (loaded at runtime with `dlopen`), display
  brightness from `DisplayServices`, volume from the CoreAudio fallback, media
  keys through `CGEvent`, the scroll tap, the AppKit menu bar item and settings
  window, and the `com.rtima.trackcontrol` preferences.
- `crates/app` — the binary: the command-line modes and the gesture loop.

While a swipe runs an event tap drops scrolling — the whole scroll stream that
started inside the gesture, including the momentum that arrives after the fingers
leave the edge — so the window underneath stays put. It re-enables itself when
macOS disables the tap for being slow, and gives up on a stream whose end never
arrives, so scrolling can never stay blocked.

Contact frames travel as a fixed `Frame` value — ten contacts, no allocation —
and `Recognizer::process_into` writes into one buffer for the whole run, so a
moving finger costs about 8 ns per frame and allocates nothing. The loop sleeps
on the channel and only looks at the settings when the window has saved
something.

## Checks

```sh
cargo test --workspace                                         # 12 recognizer cases
cargo run --release -p trackcontrol-core --example frame_cost  # cost of one frame
deslop-please --allow .deslop-please.allow                     # architecture lints
```

`--probe` prints what the platform sees: Accessibility, display brightness, the
trackpad device count, the media-key path and the contact frames for five
seconds. `--ui-check` reports the status item and the controls of the settings
window, which is how the interface is checked without a screen.

Set `TRACKCONTROL_DEBUG=1` in the environment for per-frame logging on stderr.

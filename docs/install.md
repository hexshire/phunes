# Install

Phunes is built from source on your own machine, so it needs no code signing or notarization: macOS runs
what you compiled yourself. This repository, `https://github.com/hexshire/phunes`, is its only official
source: there are no official binaries, packages, mirrors or websites. For the phone, see
[Android](android.md).

## 1. Prerequisites

- **macOS**: `xcode-select --install` (compiler and linker), then Rust:
  `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh` (open a new terminal afterwards).
- **Debian / Ubuntu**: `sudo apt update && sudo apt install build-essential curl git pkg-config libasound2-dev`
  (the last two are for audio, ALSA), then Rust as above.
- **Windows** (untested): [Git for Windows](https://git-scm.com), the Microsoft C++ Build Tools ("Desktop
  development with C++") and [rustup](https://rustup.rs).

## 2. Get the code

```bash
git clone https://github.com/hexshire/phunes && cd phunes
```

The first `cargo` inside the repo installs the Rust version pinned in `rust-toolchain.toml` (1.91.0).

## 3. Build and install

- **macOS and Linux**: run [`app/instalar.sh`](../app/instalar.sh). It builds the release app and installs it:
  - macOS: `/Applications/Phunes.app` (replacing an older `Phunes.app`; nothing else is touched), with its
    icon, ad-hoc signed, and registered so `.phunes` files open with it.
  - Linux: `~/.local/bin/phunes`, a menu entry (`phunes.desktop`), its icon and the `.phunes` file type
    under `~/.local/share` (or `$XDG_DATA_HOME`).
- **Windows**: `cargo build --release -p phunes-app`, then run `target\release\phunes.exe`. To open
  `.phunes` files with it, pick that `.exe` in "Open with".

## Updating

`git pull`, then the same step again. Phunes never updates itself and does not announce new versions:
check this repository for them, and take them only from here, never from a link in a message.

## Building and running by hand

`app/instalar.sh` is a wrapper around the same build:

```bash
cargo build --release -p phunes-app
target/release/phunes                       # or: target/release/phunes --dir <folder> [<invite.phunes>]
```

- **Store**: in its own folder, `~/Library/Application Support/phunes` (macOS), `$XDG_DATA_HOME/phunes` or
  `~/.local/share/phunes` (Linux), `%APPDATA%\phunes` (Windows); `--dir` or `PHUNES_DIR` change it. The
  files are only for their owner (0600, in a 0700 folder). One app per folder at a time.
- **Opening a `.phunes` file**: Linux and Windows pass it as an argument, `phunes <file>`; macOS sends it to
  the running app. Either way the app opens **join** with it once the store is unlocked.
- **Notifications** follow **settings** (`notifications`, `message text in notifications`,
  `notification sound`) and come for rooms you are not looking at. On macOS, `Phunes.app` sends them under
  its own name; the bare binary has no app identity, so they go out on behalf of Terminal and follow
  Terminal's notification settings.
- **Microphone**: the first `voice` makes macOS ask for it, for `Phunes.app` when installed, or for the
  terminal you start the bare binary from. If that permission is off, the app says "microphone denied"
  (System Settings → Privacy & Security → Microphone).

## Linux runtime

The binary links to libc and ALSA's `libasound.so.2`; OpenGL, X11 or Wayland and xkbcommon are loaded when
it starts. A desktop has them; on a bare system:

```bash
sudo apt install libasound2 libgl1 libegl1 libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2
```

The file dialogs use the desktop's portal (`xdg-desktop-portal`, already there in GNOME and KDE);
notifications go to the desktop's notification service over D-Bus.

## Where it has run

Built and run on macOS (Apple Silicon). Debian 12 (arm64, in a container) compiled an earlier version
before it had audio and notifications; since then it has not been built or run on Linux, and the Linux
install and runtime packages above are untested. Windows is untested.

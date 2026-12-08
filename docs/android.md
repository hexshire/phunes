# Android (prototype)

The same app, packaged as an APK that you build from this repository and sign with your own key. There is
no store listing and no official APK: install one you built yourself, or one from someone you trust (check
its SHA-256 with them).

## Requirements

On the computer that builds it:

- Rust as in [Install](install.md), plus `cargo install cargo-ndk` and the Android targets:
  `rustup target add aarch64-linux-android x86_64-linux-android`.
- A JDK, 17 or newer, and [Gradle](https://gradle.org/install) 9 (macOS: `brew install openjdk@17 gradle`).
- The Android SDK with a platform, build tools and the NDK. With Android Studio, from its SDK Manager; or
  with only the [command-line tools](https://developer.android.com/studio#command-line-tools-only)
  (macOS: `brew install --cask android-commandlinetools`):

  ```bash
  sdkmanager --sdk_root="$HOME/Library/Android/sdk" "platform-tools" "platforms;android-36" "build-tools;36.0.0" "ndk;28.2.13676358"
  ```

  The script looks for the SDK in `ANDROID_HOME`, else `~/Library/Android/sdk` (macOS) or `~/Android/Sdk`
  (Linux), and uses the newest NDK in it (or `ANDROID_NDK_HOME`).
- A phone with [USB debugging](https://developer.android.com/studio/debug/dev-options) on, connected, or
  an emulator (`sdkmanager "emulator" "system-images;android-36;google_apis;arm64-v8a"`, then
  `avdmanager create avd -n phunes -k "system-images;android-36;google_apis;arm64-v8a"` and
  `emulator -avd phunes`; on an Intel or AMD computer, the `x86_64` image). Android 8.0 (API 26) or newer.

## Build and install

Run [`app/android/instalar.sh`](../app/android/instalar.sh). It builds the Rust app (release) with
cargo-ndk for the connected device's ABI (arm64-v8a, or x86_64 on a PC emulator), packages the APK with
Gradle, signs it (see below) and installs it with `adb install -r`.

| Option | What it does |
| ------ | ------------ |
| `--solo-apk` | only builds it, into `app/android/build/outputs/apk/release/phunes-<version>.apk` |
| `--crear-clave` | makes your own signing key first (see [Signing](#signing)) |
| `PHUNES_ABIS="arm64-v8a x86_64"` | builds for both |
| `ANDROID_SERIAL=<serial>` | picks the device when several are connected |

## Signing

Without a key of your own, the APK is signed with this computer's debug key (`~/.android/debug.keystore`,
created if missing): fine for your own phone.

To give the APK to other people, make your own key first, once:

```bash
app/android/instalar.sh --crear-clave --solo-apk
```

It asks for a password and keeps the key in `~/.config/phunes-android/firma.p12` (or `PHUNES_CLAVE`); from
then on every build signs with it and asks for its password (or takes `PHUNES_CLAVE_CONTRASENA`).

> [!WARNING]
> **Back up the key file and its password.** Whoever installed Phunes from you can only update it with an
> APK signed by the same key.

The key is RSA 4096 with nothing personal in it (its certificate says only `CN=Phunes`), and the APK
carries the v3 signature, which lets a key be rotated later (Android 9 or newer).

## Sharing the APK

With `--solo-apk` the script prints the APK's SHA-256 and its signing certificate's. Send the APK, and the
file's SHA-256 over another channel, so the other person can check it. To install it they allow their file
or messaging app to install unknown apps; Play Protect may warn that it does not know the developer. It runs
on arm64 phones with Android 8.0 or newer.

## Updating

`git pull` and the script again, on the same computer. An update must be signed with the same key: with
another key (another computer, or switching from the debug key to your own) Android refuses it, and
uninstalling deletes the store, so export a backup first (**settings → backup**).

## What changes on a phone

- Below 600 points of width (a phone held upright) the room list and the room take the whole screen one at
  a time, with **←** and the back gesture to return.
- **Tap a message** for what you can do with it: **↩ reply**, **✓ mark read** (on the desktop these two
  show when the mouse is over it) and **copy**. Back, or another tap, lets it go. Dragging over messages
  scrolls.
- Buttons, lists and text fields are taller, for a finger.
- Text fields open the phone's keyboard, in incognito mode: it does not learn what you write. A password
  field gets one without suggestions or clipboard; the invite field in **join**, one you can paste into.
  Enter sends.
- The **system** theme follows the phone's dark mode, and the status and navigation bars take the app's
  colors. A nudge also makes the phone vibrate.
- **copy** buttons use the system clipboard (marked sensitive); paste from the keyboard's clipboard.
- The store is in the app's private folder (`files/phunes`); Android's own cloud backup is off for it. The
  voice-note microphone permission is asked the first time you record. `adb logcat -s phunes` shows the
  app's log.

## Limits

- **No push notifications.** There is no server: the phone reads the chain only while Phunes is open (or in
  the background, until Android stops it). Nothing tells you about a message while it is closed, and
  **settings** has no notification options on Android yet (only the nudge sound).
- **No file picker yet**: no **img** button, and no buttons that open or save a file (invite, backup,
  theme, saving an image). Use **copy invite** and paste, and the backup's **copy**.
- **Not done yet**: system notifications, opening `.phunes` files and links from other apps, sharing to
  Phunes, and checking every window on a small screen.

## Where it has run

The Android 16 emulator (arm64, on a Mac), not a real phone yet. Checked there: the password, creating
rooms, the keyboard (typing, corrections, deleting, Enter and send, the password keyboard, pasting an
invite), copy and paste, tapping a message to reply and copy, back, dark mode, turning the phone sideways,
and sending and receiving text and a voice note with `phunes-mcp` on the computer, on a local `anvil`
chain. On Base Sepolia it created a room and read the chain over HTTPS; sending there was not tried (it
needs test gas).

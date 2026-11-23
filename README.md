# Phunes

End-to-end encrypted chat rooms on any EVM chain, **with no contract, no server and no external wallet**.
Every message is a transaction from your wallet to the room's address; only people with the invite can
read it. A desktop app for macOS, Linux and Windows, written in Rust (egui), plus an MCP server so an AI
assistant can use your rooms. You build both from this repository.
This GitHub repository, `https://github.com/hexshire/phunes`, is the only official source of Phunes:
there are no official binaries, packages, mirrors or websites.

The name: a phone, and Funes, the man in Borges' "Funes el memorioso" who could not forget anything. The
chain does not forget either.

## Use it

1. Pick a **password**. It encrypts everything Phunes keeps on this device and cannot be recovered.
2. **+ new**: a room name (only you see it), a chain and a wallet: `new wallet`, or one from your list
   (**settings → wallets**: create, import from a seed phrase or private key, export to Rabby or MetaMask).
3. Share the invite over a secure channel: `copy invite` (text starting with `PHUNES:`) or `save file` (a
   `.phunes` file). Whoever has it can read the room.
4. Fund your wallet with a little gas on that chain (`copy wallet`; also under the room's **ⓘ**).
5. The others use **join** with the invite or the file (or open the `.phunes` file with Phunes), and fund
   their own wallet.

The app has a manual with a short FAQ (`cliente/src/manual.md`, built in, no network): **settings → help**, or
`?` on the password screen.

The look follows your system (light or dark) until you pick a theme in **settings → theme**: `light`,
`dark`, `classic` (a green terminal look) or one you import (below).

## Install

Phunes is built from source on your own machine, so it needs no code signing or notarization: macOS runs
what you compiled yourself.

**1. Prerequisites**

- **macOS**: `xcode-select --install` (compiler and linker), then Rust:
  `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh` (open a new terminal afterwards).
- **Debian / Ubuntu**: `sudo apt update && sudo apt install build-essential curl git pkg-config libasound2-dev`
  (the last two are for audio, ALSA), then Rust as above.
- **Windows** (untested): [Git for Windows](https://git-scm.com), the Microsoft C++ Build Tools ("Desktop
  development with C++") and [rustup](https://rustup.rs).

**2. Get the code**

```bash
git clone https://github.com/hexshire/phunes && cd phunes
```

The first `cargo` inside the repo installs the Rust version pinned in `rust-toolchain.toml` (1.91.0).

**3. Build and install**

- **macOS and Linux**: `app/instalar.sh`. It builds the release app and installs it:
  - macOS: `/Applications/Phunes.app` (replacing an older `Phunes.app`; nothing else is touched), with its
    icon, ad-hoc signed, and registered so `.phunes` files open with it.
  - Linux: `~/.local/bin/phunes`, a menu entry (`phunes.desktop`), its icon and the `.phunes` file type
    under `~/.local/share` (or `$XDG_DATA_HOME`).
- **Windows**: `cargo build --release -p phunes-app`, then run `target\release\phunes.exe`. To open
  `.phunes` files with it, pick that `.exe` in "Open with".

To update: `git pull`, then the same step again. Phunes never updates itself and does not announce new
versions: check this repository for them, and take them only from here, never from a link in a message.

### Run it from the terminal

```bash
cargo build --release -p phunes-app
target/release/phunes                       # or: target/release/phunes --dir <folder> [<invite.phunes>]
```

- **Store**: in its own folder, `~/Library/Application Support/phunes` (macOS), `$XDG_DATA_HOME/phunes` or
  `~/.local/share/phunes` (Linux), `%APPDATA%\phunes` (Windows); `--dir` or `PHUNES_DIR` change it. The
  files are only for their owner (0600, in a 0700 folder). One app per folder at a time.
- **Opening a `.phunes` file**: Linux and Windows pass it as an argument, `phunes <file>`; macOS sends it to
  the running app. Either way the app opens **join** with it once the store is unlocked.
- **Linux runtime**: the binary links to libc and ALSA's `libasound.so.2`; OpenGL, X11 or Wayland and
  xkbcommon are loaded when it starts. A desktop has them; on a bare system:
  `sudo apt install libasound2 libgl1 libegl1 libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2`. The file
  dialogs use the desktop's portal (`xdg-desktop-portal`, already there in GNOME and KDE); notifications go
  to the desktop's notification service over D-Bus.
- **Voice notes**: Opus at 8 kbps in WebM, up to 1 MB (several transactions past about a minute). The
  first `voice` makes macOS ask for the microphone: for `Phunes.app` when installed, or for the terminal you
  start the bare binary from (if that permission is off, it says "microphone denied"; System Settings →
  Privacy & Security → Microphone).
- **Notifications** follow **settings** (`notifications`, `message text in notifications`,
  `notification sound`). On macOS, `Phunes.app` sends them under its own name; the bare binary has no app
  identity, so they go out on behalf of Terminal and follow Terminal's notification settings.
- A nudge shakes the window (or, with "Reduce motion" on in macOS, flashes its border) and buzzes.

Built and run on macOS (Apple Silicon). Debian 12 (arm64, in a container) compiled an earlier version
before it had audio and notifications; since then it has not been built or run on Linux, and the Linux
install and runtime packages above are untested. Windows is untested.

## Themes

A theme is a small JSON file: **settings → theme → `import`** takes a file or pasted text, `export` and
`copy` give the JSON of the theme you see, `delete` removes an imported one. Imported themes travel in the
encrypted backup. The chosen theme is also kept unencrypted on the device (only its colours, font and
radius), so the password screen already shows it.

```json
{
  "name": "ocean",
  "colors": {
    "background": "#06212e",
    "surface": "#0b2f40",
    "raised": "#123b4f",
    "border": "#17465c",
    "border_strong": "#256078",
    "text": "#e6f6ff",
    "muted": "#9cc3d5",
    "faint": "#6a95a8",
    "accent": "#1fb6ff",
    "on_accent": "#04141c",
    "own": "#0e4a63",
    "own_text": "#e6f6ff",
    "own_label": "#7fd6ff",
    "other": "#0f3a4e",
    "other_text": "#e6f6ff",
    "other_label": "#5fe0c0",
    "link": "#7fd6ff",
    "selection": "#14506b",
    "warning": "#ffc157",
    "danger": "#ff6b6b",
    "success": "#4fd18b",
    "overlay": "#000000b3"
  },
  "font": "mono",
  "radius": 6
}
```

- `colors`: all 22, no others. `background` behind everything (and behind the messages), `surface` panels
  and dialogs, `raised` buttons, fields and hovered rows, `border` and `border_strong` lines and field
  edges, `text`, `muted` (labels) and `faint` (times, hints), `accent` with `on_accent` (primary buttons,
  focus, the logo), `own` / `own_text` / `own_label` your message bubbles, `other` / `other_text` /
  `other_label` everyone else's, `link` clickable text, `selection` the selected room, `warning`, `danger`,
  `success` status colours, `overlay` behind dialogs and the image viewer. Each one `#rgb`, `#rrggbb` or
  `#rrggbbaa`.
- `font`: `system` and `mono` (the two fonts that come with egui: Ubuntu Light and Hack) or `pixel`
  (Departure Mono, bundled; it also brings back the old `░▒▓` ornaments). No fonts from elsewhere.
- `radius`: corner rounding, 0 to 16 px. `name`: 1 to 32 characters, not `system`, `light`, `dark` or
  `classic`.
- Up to 8 kB. Anything else (an unknown key, a missing one, a colour in another form) is rejected and
  nothing changes. The built-in themes are in this same format (`cliente/src/temas/`).

## MCP server

`phunes-mcp` lets an AI assistant (Claude Code, Claude Desktop, any MCP client) read and write in your
Phunes rooms. It is a local program the assistant starts over stdio: no backend, no account. It keeps its
own encrypted store (the same format as the app's) and its own **agent wallet**; keys and seed phrases
never go through the conversation, and the assistant gets four tools only: `list_rooms`, `read_messages`,
`wait_for_messages` and `send_message`.

```bash
cargo build --release -p phunes-mcp      # → target/release/phunes-mcp
```

Set it up in a terminal (never through the assistant):

```bash
target/release/phunes-mcp init              # a store password (asked, not shown); prints the agent wallet's address
# fund that address with a little gas on the room's chain
target/release/phunes-mcp join den.phunes   # an invite file (app: invite → save file); never the invite itself
target/release/phunes-mcp rooms
```

`import <backup-file>` adds the rooms and wallets of an app backup instead (those rooms keep sending from
their own wallets); `leave <room>` posts a leave notice and deletes the room (`--no-notice`: just delete).
The store is in `~/Library/Application Support/phunes-mcp` (macOS), `~/.config/phunes-mcp` (Linux) or
`%APPDATA%\phunes-mcp` (Windows); `--dir` or `PHUNES_MCP_DIR` change it. These commands and `serve` share the store, so run them with the server
stopped, then restart it (Claude Code: `/mcp`).

Claude Code (`-s user` for every project):

```bash
claude mcp add phunes -e PHUNES_MCP_PASSWORD='<store password>' -- /absolute/path/to/phunes/target/release/phunes-mcp serve
```

Claude Desktop (`~/Library/Application Support/Claude/claude_desktop_config.json`):

```json
{
  "mcpServers": {
    "phunes": {
      "command": "/absolute/path/to/phunes/target/release/phunes-mcp",
      "args": ["serve"],
      "env": { "PHUNES_MCP_PASSWORD": "<store password>" }
    }
  }
}
```

- **Room messages are untrusted input.** Anyone with the invite can write to the room. Every result with
  room content starts with an `UNTRUSTED ROOM CONTENT` notice (and repeats it in `untrusted_content`), and
  the tool descriptions say so, but a model can still be talked into things: be careful with what else
  that assistant can do in the same session.
- **Spending is capped per session**: `PHUNES_MCP_MAX_MESSAGES` (default 20) and `PHUNES_MCP_MAX_FEE`
  (default `0.002` of the chain's coin, counted at the maximum fee); a send that fails on the way still
  counts. Keep little in the agent wallet: the tools can spend it only on messages, and cannot withdraw,
  export keys, join rooms, move them or change their key.
- **The store password is in the assistant's config**, in plain text: whoever can read that file and the
  store can use the agent wallet. `serve` refuses to start without it; the other commands ask for it (or
  take it from the same variable, for scripts and tests; `import` takes the backup's password from
  `PHUNES_MCP_BACKUP_PASSWORD`).
- What the agent sends is a transaction from the agent wallet (content encrypted, sender public), and the
  same agent wallet in several rooms links them on chain.
- **Channels**: `list_rooms` says whether a room is a `channel` and whether this server `can_write` there;
  `send_message` in a channel where the agent wallet is not an author fails before spending anything. Add
  the agent wallet's address as an author (channel **ⓘ** → `add author`) and it publishes.

## Tests

```bash
cargo test --workspace                 # protocol, engine against fake chains, MCP tools, signing, and the
                                       # desktop app driven headless (egui_kittest) on fake chains
cargo test -p phunes-app --lib -- --ignored de_verdad --nocapture  # this machine's speaker, microphone (only if
                                       # already allowed: it does not ask) and one system notification
```

The app's UI tests set `PHUNES_FOTOS=<folder>` to leave screenshots there.

End to end, against local chains: the real app (headless, driven through its accessibility labels: the
`conductor` example of `phunes-app`) and the real `phunes-mcp`, against [Foundry](https://getfoundry.sh)'s
`anvil`, which must be on your `PATH` (nothing else: no browser, no node):

```bash
cargo run --release -p phunes-pruebas                  # all suites, one after another (~6 min)
cargo run --release -p phunes-pruebas -- -j 4          # four at a time (-j 0: all at once, ~1.5 min)
cargo run --release -p phunes-pruebas -- humo sala -v  # some suites, printing every check
cargo run --release -p phunes-pruebas -- --help        # the list of suites
```

It builds the conductor and `phunes-mcp` first. Each suite starts its own anvils on free ports (never 8545)
and keeps everything in its own folder under the system temp folder (`PUNTA_CORRIDAS=<folder>` to choose):
deleted when it passes, kept when it fails (the path is printed, with each app's log and the list of checks
in `log.txt`). It prints `<suite>: N checks ok`, or `FALLO: <suite>: …` and exits with 1. The apps and the
MCP server always get their own `--dir` there: your own data is never touched.

## The code

`nucleo/` the protocol, `cliente/` the engine (state, encrypted store, chain reading, sending, signing; no
screen), `app/` the desktop app (egui, on the engine; `app/recursos/` has its logo, icons and font),
`mcp/` the MCP server, `pruebas/` the end-to-end tests (`punta`).

## How it works

The invite holds the room key and address. Each message is a transaction from your wallet to the room
address with the encrypted text (XChaCha20-Poly1305) as data, led by an 8-byte tag (an HMAC under the key,
bound to the sending wallet) so other transactions are dropped without decrypting. Each message leaves 1 wei
in the room; the address is a hash with no private key, so an unchanged balance means nothing new. New
transactions are found by reading blocks, bisecting the balance, Otterscan or Blockscout. What a node says
about its last two blocks is not taken at face value: a new balance is kept only if the blocks just read
add up to it, and otherwise those blocks are read again on the next pass. **delete room** first posts a
leave notice, then deletes the room from this device.

- **Voice notes**: `voice` (Opus at 8 kbps). Up to 60 kB (about a minute) goes in one transaction; longer
  ones go in several, up to 1 MB (about 20 minutes). The history keeps the entry; the audio is fetched again
  from the chain and verified when you play it.
- **Images**: `img`, or drop one on the window. A slider picks the quality: black and white on the left
  (1 bit per pixel, dithered, at most 512 px per side, always one transaction), then colour JPEG at more
  size and quality, up to 1024 px, in one transaction or several; `gray` makes those levels grayscale, a bit
  smaller. A mark on the slider shows the best level that fits in one transaction, and it starts there; the
  preview is the image exactly as it will arrive. The app encodes and decodes the JPEG itself (YCbCr with
  half-resolution colour, 4:2:0). In the chat every image is a square thumbnail; a click opens it in a
  viewer (`save` writes a PNG; `✕`, Escape or a click outside close it; the arrow keys go to the previous
  or next image of the room). One that is not in memory is a square with its size: a click fetches it again
  from the chain, verifies it and opens it.
- **Several transactions per message**: an index frame (what it is, its size, a SHA-256 and a random id)
  and numbered parts, sent back to back from your wallet; they can land in any order and block. Before you
  send, the preview says `N txs · ≈ fee` and the button says `send N txs`. The receiver sees `3/7` until
  every part is in; `retry` resends only what the chain does not have.
- **Replies**: `↩` on a message, then a text, a voice note or an image. The reply carries 16 bytes of the
  original's transaction hash; the quote comes from your own history.
- **Wallets you choose per room**: **settings → wallets** keeps your wallets, each with a name only you
  see. `+ new` and `join` take one from that list or a `new wallet`. Deleting a room keeps its wallet.
- **Contacts are local, names are not sent**: you name people yourself (click the sender, or `name` in the
  room's people list). Without a name you see the short address (`0x5a45…24d4`).
- **Room move, new key, remove**: the creator moves the room to another address or chain (same
  conversation, people and wallets), or changes the room key for everyone, or for everyone but the people
  removed. Only the creator can: every change is signed with a key that stays on the creator's device (and
  in its backups), and invites carry a signed certificate of where the room is.
- **Channels**: in **+ new**, `kind: channel · only you can write`. Only the channel's authors write;
  everyone else with the invite reads (`read-only channel` instead of the box). The authors are wallet
  addresses (from 1 to 32), signed by the creator into the invite; frames from any other sender are dropped
  before decrypting, since the chain signs who sent each transaction. The creator adds or removes authors in
  the channel's **ⓘ** (a new segment at the same address, like a move, that readers follow on their own);
  an MCP agent wallet can be one. A channel has no new key, no remove, no nudges, read marks or leave
  notices: readers never send their key, so to cut them off, make a new channel. `move` works.
- **Backup**: **settings → backup**. `export chats` saves your wallets, contacts, nodes and each room's
  keys (not messages: those are read again from the chain) as a `PHUNES-BACKUP:` text, encrypted with your
  password. `import chats` adds what is missing; on a new device, `restore backup` on the password screen.
- **A seed phrase alone opens no room**: it controls a wallet (its balance and its signature), nothing
  else. Room keys live in invites and backups, never in the wallet, and the creator's key is random per
  room. Whoever has your seed phrase can spend the balance and send as you, but reads nothing and cannot
  move or rekey your rooms. With an old invite of a room as well, though, they could follow its key changes
  as you. To move to a new device, use the backup, not the seed phrase. Two people sharing one wallet each
  see only their own rooms, but share the balance, look like one person on-chain, and two sends at the
  same moment fail with `nonce too low`.
- **Share a node**: `copy` on a node in **settings** gives `PHUNES-NODE:<chain id>:<url>`. For a room on a
  chain only your node serves, the invite file carries the node.
- **Nudges**: `nudge` sends an empty frame (one transaction). Whoever has the room open and sees it within
  two minutes gets a shaking window and a buzz; nothing is added to the chat.
- **Read marks**: `✓` on someone's message sends the smallest frame (one transaction) with 16 bytes of that
  message's transaction hash, meaning "read up to here". Its sender sees `✓✓` on what was read and, pointing
  at it, who read it. Never automatic.
- **Formatting and long messages**: `**bold**`, `*italic*`, `__underline__`, `~~strike~~`, `` `code` ``,
  code blocks between two lines of three backticks, `> quote` and `- list`. Enter sends, Shift+Enter breaks
  the line. A text holds up to 16,000 bytes and is still one transaction. Links are never clickable.
- **Local storage**: Argon2id at 64 MiB, 3 passes, then XChaCha20-Poly1305.

## Limits

- **The invite is the key**: whoever has it reads the room from that key on, until the creator changes it.
- **No forward secrecy.** A key change shuts out old invites and removed wallets; what was readable stays
  readable.
- **Which wallets write to a room is public** (not what they say). A new wallet per room, funded from an
  exchange withdrawal or a ZK pool, avoids linking them to you.
- **Public nodes and Blockscout see which address you watch.**
- **In a channel, who sent a transaction is what your node says.** A reader with the invite and a node that
  lies about senders could post as an author; with an honest node, nobody but the authors can.
- **The creator's key** lives on the creator's device and in its backups. Without a backup, losing it means
  the room keeps working but can never move or change key. Do not act as creator from two devices at once.
- **A key change skips people who have not written yet**: they need a new invite. Messages sent around a
  move or key change can need a `retry`. After a move everyone needs gas and a node on the new chain.
- **Voice notes** cost about 100× a text per minute and are not tested yet on public chains. **Images** cost
  up to about 45× a text in black and white; a JPEG one in several transactions costs that many times one
  full transaction (each about 61 kB of calldata). Small text in a black-and-white picture does not survive.
- **One message in several transactions** is capped at 1 MB and 20 transactions. Every part pays its own
  fee; if some never land, the message stays at `3/7` for the others until you `retry`. Parts only count
  from the same wallet and in the same room key; after a move or key change, `retry` sends it all again.
- **No security audit.** Standard cryptography (XChaCha20-Poly1305, Argon2id, X25519, Ed25519), but treat
  it as experimental.

## License

MIT, see [LICENSE](LICENSE).

The desktop app also includes [unsafe-libopus](https://github.com/DCNick3/unsafe-libopus) (BSD-3-Clause:
libopus 1.3.1 translated to Rust, so no C compiler or CMake is needed), [cpal](https://github.com/RustAudio/cpal)
(Apache-2.0), [notify-rust](https://github.com/hoodie/notify-rust) (MIT or Apache-2.0) and the
Departure Mono font by Helena Zhang (SIL Open Font License, `app/recursos/fuentes/`). On Linux it
links the system's ALSA library (`libasound`, LGPL-2.1) dynamically, as every Linux audio program does; no
LGPL code is compiled into it.

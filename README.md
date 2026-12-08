<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/logo-dark.svg">
    <img src="docs/img/logo-light.svg" alt="The Phunes logo: a desk telephone whose dial is an eye" width="112">
  </picture>
</p>

<h1 align="center">Phunes</h1>

<h3 align="center">No Cold Messages.</h3>

<p align="center">
  Only people you let in can write to you.<br>
  End-to-end encrypted chat where every message is a blockchain transaction.<br>
  No servers. No accounts. No contract. Nothing hosted.
</p>

Phunes is a chat app whose rooms live on an EVM chain. Each message is a transaction from your wallet to
the room's address, encrypted on your machine before it leaves; only people with the invite can read it.
There is no server to trust or to take down, no sign-up, no smart contract and no external wallet: the app
signs its own transactions and reads the chain itself, through any node. It is a native desktop app for
macOS, Linux and Windows, written in Rust, plus an MCP server so an AI agent can take part in your rooms,
and an [Android prototype](#android-prototype) of the same app. You build them from this repository.

> [!IMPORTANT]
> This repository, `https://github.com/hexshire/phunes`, is the only official source of Phunes. There are
> no official binaries, packages, mirrors or websites. Phunes is non-profit.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/chat-dark.png">
    <img src="docs/img/chat-light.png" alt="A Phunes room: Markdown, an image, a voice note and a reply, with a channel and a second room in the sidebar" width="900">
  </picture>
</p>

<p align="center">
  <a href="#features">Features</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#how-it-works">How it works</a> ·
  <a href="#security-model-and-limits">Security</a> ·
  <a href="#mcp-server-for-ai-agents">AI agents</a> ·
  <a href="#faq">FAQ</a>
</p>

## Features

- **No cold messages**: nobody can write to you unless you let them in. A room needs its invite, a channel
  only takes its authors, and a 1:1 chat needs both people to add each other. There is no directory, phone
  number or username to find you by, and anything else sent to a room's address is dropped unread. (Anyone
  can still send coins to your wallet's address: that is the chain, not a message.)
- **Rooms, channels and 1:1 chats** on any EVM chain: Base, Optimism, Arbitrum One, Gnosis, Polygon, Ethereum
  and the Base Sepolia and Sepolia test chains are built in; add any other with its chain id and a node.
- **1:1 chats** need no invite: you start one with the other person's wallet address, and only those two
  wallets can read or write it. Their key is post-quantum: secp256k1 ECDH plus FrodoKEM-976.
- **End-to-end encrypted** with XChaCha20-Poly1305. Nodes and the chain see only ciphertext, padded so
  lengths leak little.
- **Text with Markdown**: bold, italic, underline, strike, code, code blocks, quotes and lists, up to 16,000
  bytes in one transaction. Long texts travel compressed, so they cost a third to a half less gas. Links are
  never clickable.
- **Images** from a 1-bit dithered picture in one transaction up to a 1024 px colour JPEG in several, with a
  preview of exactly what will arrive.
- **Voice notes** in Opus, about a minute per transaction, up to about 20 minutes.
- **Replies, read marks and nudges**; a read mark or a nudge is one small transaction.
- **Creator controls**: move a room to another address or chain, change its key, remove someone. Every
  change is signed by the creator, and the apps follow it on their own.
- **Your wallets, per room**: create or import them in the app, export them to Rabby or MetaMask. Names
  you give people stay on your device.
- **Encrypted backup** of your keys (not your messages: those come back from the chain).
- **Themes**: follows your system's light or dark look, ships a green-terminal `classic`, imports your own
  as JSON.
- **An MCP server** so Claude Code, Claude Desktop or any MCP client can read and post, with spending caps.

<table>
  <tr>
    <td width="50%">
      <picture>
        <source media="(prefers-color-scheme: dark)" srcset="docs/img/chat-light.png">
        <img src="docs/img/chat-dark.png" alt="The same room in the other look">
      </picture>
      <p align="center">Light and dark follow your system</p>
    </td>
    <td width="50%">
      <img src="docs/img/theme-classic.png" alt="The classic theme: green on black, pixel font">
      <p align="center">The <code>classic</code> theme</p>
    </td>
  </tr>
  <tr>
    <td width="50%">
      <img src="docs/img/channel-reader.png" alt="A channel as a reader sees it: posts and a read-only line instead of the message box">
      <p align="center">A channel, as a reader sees it</p>
    </td>
    <td width="50%">
      <img src="docs/img/room-window.png" alt="The room window: chain, room address, wallet, balance, people and their local names">
      <p align="center">The room window (ⓘ)</p>
    </td>
  </tr>
</table>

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

- **macOS and Linux**: run [`app/instalar.sh`](app/instalar.sh). It builds the release app and installs it:
  - macOS: `/Applications/Phunes.app` (replacing an older `Phunes.app`; nothing else is touched), with its
    icon, ad-hoc signed, and registered so `.phunes` files open with it.
  - Linux: `~/.local/bin/phunes`, a menu entry (`phunes.desktop`), its icon and the `.phunes` file type
    under `~/.local/share` (or `$XDG_DATA_HOME`).
- **Windows**: `cargo build --release -p phunes-app`, then run `target\release\phunes.exe`. To open
  `.phunes` files with it, pick that `.exe` in "Open with".

**Updating**: `git pull`, then the same step again. Phunes never updates itself and does not announce new
versions: check this repository for them, and take them only from here, never from a link in a message.

## Quick start

1. Pick a **password** (8 characters or more). It encrypts everything Phunes keeps on this device and
   cannot be recovered.
2. **+ new**: a room name (only you see it), its kind (`room`, `channel` or `1:1`, each with a line on what
   it is), a chain (**Base** or **Ethereum**, or **more** for the other built-in chains, your own nodes or
   `custom…`: a chain id and its node) and a wallet: `new wallet`, or one from your list (**settings →
   wallets**: create, import from a seed phrase or private key, export to Rabby or MetaMask).
3. Share the invite over a channel you trust: `copy invite` (text starting with `PHUNES:`) or `save file` (a
   `.phunes` file). **Whoever has it can read the room.**
4. Fund your wallet with a little gas on that chain (`copy wallet`; also under the room's **ⓘ**).
5. The others use **join** with the invite or the file (or open the `.phunes` file with Phunes), and fund
   their own wallet. If Phunes has no node for the room's chain, it asks for one.

The app has a built-in manual with a short FAQ ([`cliente/src/manual.md`](cliente/src/manual.md), no
network needed): **settings → help**, or `?` on the password screen.

## Rooms, channels and 1:1 chats

|                          | Room                                        | Channel                                            | 1:1 chat |
| ------------------------ | ------------------------------------------- | -------------------------------------------------- | -------- |
| How you get in           | the invite                                  | the invite                                         | no invite: the other wallet's address |
| Who writes               | everyone with the invite                    | its authors only: 1 to 32 wallets, signed into the invite by the creator | the two wallets |
| Who reads                | everyone with the invite                    | everyone with the invite                           | the two wallets |
| Replies                  | yes                                         | between authors                                    | yes |
| Nudges, read marks, leave notices | yes                                | no                                                 | yes |
| `move`                   | creator                                     | creator (readers follow on their own)              | nobody |
| `new key`, `remove`      | creator                                     | no: readers never send their key, so to cut them off, make a new channel | nobody |
| Change who writes        | -                                           | creator: `add author` / `remove` in the channel's **ⓘ** | nobody |

Readers of a channel see `read-only channel` instead of the message box. Frames in a channel from any
sender who is not an author are dropped before decrypting. An MCP agent wallet can be an author.

### 1:1 chats

**+ new**, kind `1:1`, and the other person's wallet address in `their
address`; they do the same with yours (`copy my address`), on the same chain. Each side builds the same chat
on its own, and nothing secret is ever sent:

- **Where**: an address that follows from the chain and the two wallet addresses (a hash with no private
  key). Whoever knows both addresses can find it and see that those two wallets write to it, as with any
  room both write to, but not what they say.
- **Who**: a channel with exactly those two authors. Frames from any other wallet are dropped before
  decrypting.
- **The key** is a hybrid: HKDF of two secrets together, the secp256k1 ECDH of the two wallets and a
  [FrodoKEM-976](https://frodokem.org) shared secret. To read the chat someone has to break both.
  FrodoKEM is a post-quantum scheme on plain (unstructured) lattices; it is not a NIST standard (NIST
  passed on it for its size), and the German BSI and the French ANSSI recommend it. It is there so that
  recording today what is on the chain is not enough to read it the day secp256k1 falls; the ECDH is
  there so that a flaw in FrodoKEM leaves the chat no worse than without it.
- **Setting it up takes two transactions, in the clear**, about 16 kB each (once per chat). One of the two
  presses `say hi · 1 tx`: a byte and their FrodoKEM public key. The other presses `answer · 1 tx`: a byte
  and what they encapsulated for that key. The first hello on the chain is the one that counts (if both say
  hi, the later one answers), and the chat starts at the block of the answer. Each side also takes the
  other wallet's secp256k1 public key from the signature of its transaction. Until then the chat waits
  (`Waiting for …`), reading its address from block 1 (one query while nothing has arrived).
- **The FrodoKEM side never comes from the wallet**: each device draws a random seed per chat, kept in its
  encrypted store and in its backups. A wallet's private key follows from its public key once secp256k1
  is broken, and so would anything derived from it. So a seed phrase alone does not open a 1:1 chat, and
  another device needs the backup: without it, it sees that the chat was set up elsewhere and cannot open
  it.
- **Nobody can change it**: its control key is a hash, not anyone's key, so no move, new key or author
  change is ever valid. There is no invite to export. A backup carries the other address, the chain, the
  block it reads from, your FrodoKEM seed and, once set up, the other wallet's public key and the FrodoKEM
  secret.
- **Limits**: one 1:1 chat per pair of wallets per chain. The same wallet in several rooms or chats links
  them on chain, as always. Who sent each transaction still rests on its ECDSA signature: someone who
  could forge those live could get between two people setting up a new chat, but not read one already set
  up.

## How it works

A room is an address on a chain plus a 32-byte secret, and the invite carries both. To post, your app
encrypts the message under the room key and sends an ordinary transaction from your wallet to the room's
address: the encrypted frame is the calldata, and the value is 1 wei. The room address is a hash with no
private key, so nobody can spend what it holds, and its balance only grows: an unchanged balance means
nothing new.

```mermaid
sequenceDiagram
    participant You as Your Phunes
    participant Node as Any node
    participant Chain as EVM chain
    participant Bea as Bea's Phunes
    You->>You: Encrypt with the room key, add the detector, pad
    You->>You: Sign a transaction to the room address (1 wei, frame as calldata)
    You->>Node: eth_sendRawTransaction
    Node->>Chain: Included in a block
    Bea->>Node: Did the room address's balance or nonce change?
    Node-->>Bea: Yes, it has a new balance
    Bea->>Node: Fetch the new transactions
    Bea->>Bea: Check the signature, match the detector, decrypt, show
```

### Frames

Every frame, whatever it carries, has the same shape:

```mermaid
flowchart LR
    D["detector<br/>8 bytes"] --- N["nonce<br/>24 bytes"] --- C["ciphertext<br/>padded plaintext"] --- T["Poly1305 tag<br/>16 bytes"]
```

- The **detector** is an HMAC-SHA256 under a key derived from the room secret, over the sending wallet and
  the nonce. Readers drop transactions that are not for them without trying to decrypt anything.
- The **ciphertext** is XChaCha20-Poly1305. Its associated data binds the room, the segment, the chain, the
  destination address and the sending wallet, so a frame cannot be replayed elsewhere or claimed by
  another sender.
- The plaintext is **padded** to a multiple of 64 bytes up to 2 KiB, and with Padmé above that (at most
  3.4 % extra). The smallest frame is 112 bytes; the largest is 61,488 bytes, about 61 kB of calldata.
- A text is **compressed** (raw DEFLATE) before encrypting when that makes its frame smaller, which is
  when it saves at least one padding step: short texts go as they always did, and long ones take a third
  to a half less calldata (a 1 kB text about 28 % less gas, a full 16 kB one about 59 %).
- **Who wrote it** comes from the transaction's signature, which Phunes checks itself: it rebuilds the
  signed transaction from what the node returns, its Keccak-256 must equal the transaction hash, and the
  signer recovered from the signature must be the sender. A node can hide transactions, but it cannot make
  a message look like it came from someone else.
- Names never travel: the name field in every frame is empty. You name people yourself (click the sender,
  or `name` in the room's people list); without a name you see the short address (`0x5a45…24d4`).

<details>
<summary><b>Inside the plaintext, and the frame types</b></summary>

```text
type (1) || [X25519 public key (32)] || [reply (16)] || name length (1) = 0 || length (3) || body || zeros
```

The type byte holds the frame class, plus `0x80` when it carries the sender's X25519 key for this room
(derived from the wallet key and the room id) and `0x40` when it is a reply. A reply carries the first 16
bytes of the original's transaction hash; the quote comes from each reader's own history (or says
`↩ earlier message`).

| Class | Frame         | Notes |
| ----- | ------------- | ----- |
| 1     | text          | Markdown, up to 16,000 bytes |
| 2     | leave         | posted by **delete room** before it deletes the room from this device |
| 3     | voice note    | Opus at 8 kbps in WebM, up to 60,000 bytes in one frame |
| 4     | move          | control frame, signed by the creator |
| 5     | new key       | control frame: a random secret wrapped to each wallet that stays (up to 200) |
| 6     | image         | 1 bit per pixel, DEFLATE, at most 512 px per side, always one frame |
| 7     | nudge         | no body; never stored |
| 8, 9  | index, part   | one message in up to 20 transactions, up to 1 MB |
| 10    | read mark     | the first 16 bytes of a message's transaction hash: "read up to here" |
| 11    | authors       | control frame: a channel's new list of authors |
| 12    | text, compressed | raw DEFLATE of a text, at most 16,000 bytes once inflated |

A 1:1 chat's hello and answer are not frames: a byte (1 or 2) and a FrodoKEM-976 public key (15,632 bytes)
or ciphertext (15,792 bytes), in the clear.

The full format, including the index and part layout, is documented at the top of
[`nucleo/src/sala5.rs`](nucleo/src/sala5.rs).

</details>

### Segments: moving a room and changing its key

A room is a list of **segments**. Each one is a number, a place (chain and address), a starting block and
a secret, and carries a **certificate** signed with the creator's Ed25519 key. That key is random per room
and lives only on the creator's device and in its backups, so **only the creator** can change the room:

- **move**: the room goes on at another address or on another chain, with the same people and history.
  The new secret is derived one-way from the old one, so everyone follows without being sent anything.
- **new key**: a fresh random secret, wrapped (X25519) to the key each member's frames carried. Old
  invites stop working from then on.
- **remove**: a new key for everyone but the people removed.
- **channel authors**: a new segment at the same address with the new list, derived one-way like a move.

Control frames go to a separate control address with no private key, derived from the room, the chain and
the segment number. Invites carry the signed certificate of where the room is, and pasting a newer invite
of a room you already have updates it. Each change asks for a second tap (`sure?`).

### Reading the chain safely

New transactions are found by reading blocks directly, bisecting the room address's balance and nonce by
block, through Otterscan (`ots_searchTransactionsAfter`) or a Blockscout index, or by sweeping 20 blocks at
a time, which works on any node. What a node says about its last two blocks is not taken at face value: a
new balance is kept only if the blocks just read add up to it, wei by wei, and otherwise those blocks are
read again on the next pass. A quiet room costs one query per address each time the chain head moves. The
rules are in [`cliente/src/cadena.rs`](cliente/src/cadena.rs).

### One message in several transactions

Voice notes past 60 kB and colour or grayscale JPEG images go as an **index** frame (what it is, its size,
a SHA-256 and a random id) plus numbered **parts**, sent back to back from your wallet; they can land in
any order and block. Before you send, the preview says `N txs · ≈ fee` and the button says `send N txs`.
The receiver sees `3/7` until every part is in, and the result must match its length and hash. `retry`
resends only what the chain does not have. Parts only count from the same wallet and in the same room key;
after a move or key change, `retry` sends it all again.

<details>
<summary><b>More: voice, images, read marks, nudges, nodes, backup, local storage</b></summary>

- **Voice notes**: `voice` (Opus at 8 kbps). Up to 60 kB (about a minute) goes in one transaction; longer
  ones go in several, up to 1 MB (about 20 minutes). The history keeps the entry; the audio is fetched again
  from the chain and verified when you play it. The first `voice` makes macOS ask for the microphone: for
  `Phunes.app` when installed, or for the terminal you start the bare binary from (if that permission is
  off, it says "microphone denied"; System Settings → Privacy & Security → Microphone).
- **Images**: `img`, or drop one on the window. A slider picks the quality: black and white on the left
  (1 bit per pixel, dithered, at most 512 px per side, always one transaction), then colour JPEG at more
  size and quality, up to 1024 px, in one transaction or several; `gray` makes those levels grayscale, a bit
  smaller. A mark on the slider shows the best level that fits in one transaction, and it starts there; the
  preview is the image exactly as it will arrive. The app encodes and decodes the JPEG itself (YCbCr with
  half-resolution colour, 4:2:0), with Huffman tables built for each image: about 10 % smaller than with
  the standard's example tables, so more quality fits in each transaction. In the chat every image is a square thumbnail; a click opens it in a
  viewer (`save` writes a PNG; `✕`, Escape or a click outside close it; the arrow keys go to the previous
  or next image of the room). One that is not in memory is a square with its size: a click fetches it again
  from the chain, verifies it and opens it.
- **Replies**: `↩` on a message, then a text, a voice note or an image.
- **Read marks**: `✓` on someone's message sends the smallest frame (one transaction) with 16 bytes of that
  message's transaction hash, meaning "read up to here". Its sender sees `✓✓` on what was read and,
  pointing at it, who read it. Never automatic.
- **Nudges**: `nudge` sends an empty frame (one transaction). Whoever has the room open and sees it within
  two minutes gets a shaking window (or, with "Reduce motion" on in macOS, a flashing border) and a buzz;
  nothing is added to the chat.
- **Formatting**: `**bold**`, `*italic*` or `_italic_`, `__underline__`, `~~strike~~`, `` `code` ``,
  code blocks between two lines of three backticks, `> quote` and `- list`. Enter sends, Shift+Enter breaks
  the line; Ctrl+B, Ctrl+I and Ctrl+U (Cmd on a Mac) wrap the selection.
- **Wallets you choose per room**: **settings → wallets** keeps your wallets, each with a name only you
  see. `+ new` and `join` take one from that list or a `new wallet`. Deleting a room keeps its wallet;
  `withdraw all` in the room's **ⓘ** sends its coins to an address first.
- **Share a node**: `copy` on a node in **settings** gives `PHUNES-NODE:<chain id>:<url>`. For a room on a
  chain only your node serves, the invite file carries the node.
- **Backup**: **settings → backup**. `export chats` saves your wallets, contacts, nodes, imported themes,
  each room's keys and the creator keys of the rooms you created (not messages: those are read again from
  the chain) as a `PHUNES-BACKUP:` text, encrypted with your password. `import chats` adds what is missing;
  on a new device, `restore backup` on the password screen.
- **Rescan**: if messages seem to be missing, `rescan from block` in the room's **ⓘ** reads the room again
  from there. The `#` number on a message is its block.
- **Local storage**: Argon2id at 64 MiB, 3 passes, then XChaCha20-Poly1305.

</details>

## Security model and limits

**What is hidden**: what people say, room names and the names you give people. Messages are encrypted on
your device; nodes and the chain only see ciphertext. **What is public**: which wallets send to a room's
address, when, how many transactions and roughly how big.

- **The invite is the key.** Whoever has it reads the room from that key on, until the creator changes it.
- **No forward secrecy.** A key change shuts out old invites and removed wallets; what was readable stays
  readable.
- **A 1:1 chat's address follows from its two wallet addresses.** Whoever knows both can find it and see
  that those two wallets write to it (not what they say).
- **Only 1:1 chats are post-quantum.** Their key needs both secp256k1 and FrodoKEM-976 broken. A room or a
  channel is as safe as the way its invite travelled, and a `new key` is wrapped with X25519, which a
  quantum computer would open. Signatures (ECDSA, Ed25519) are not post-quantum anywhere.
- **Which wallets write to a room is public** (not what they say). The same wallet in several rooms links
  them. A new wallet per room keeps your rooms from being linked to each other.
- **Public nodes and Blockscout see which address you watch**, your IP address and the transactions you
  send. They cannot read messages, and since every sender is recovered from the transaction's own
  signature, a lying node cannot forge who wrote one. It can still hide, delay or reorder messages and
  misreport times, balances and fees.
- **A seed phrase alone opens no room.** It controls a wallet (its balance and its signature), nothing
  else. Room keys live in invites and backups, never in the wallet, and the creator's key is random per
  room. Whoever has your seed phrase can spend the balance and send as you, but reads nothing and cannot
  move or rekey your rooms. With an old invite of a room as well, though, they could follow its key changes
  as you. To move to a new device, use the backup, not the seed phrase.
- **Sharing one wallet** between two people: each sees only their own rooms, but they share the balance,
  look like one person on-chain, and two sends at the same moment fail with `nonce too low`.
- **The creator's key** lives on the creator's device and in its backups. Without a backup, losing it means
  the room keeps working but can never move or change key. Do not act as creator from two devices at once.
- **A key change skips people who have not written yet**: they need a new invite. Messages sent around a
  move or key change can need a `retry`. After a move everyone needs gas and a node on the new chain.
- **Nothing can be deleted.** A message stays on the chain, encrypted, for good; **delete room** only removes
  the room from your device.
- **Long texts are compressed before encrypting**, so a frame's size also says, within the same padding
  steps, how much a text repeats itself. What it says stays hidden.
- **No security audit.** Public, well-studied cryptography (XChaCha20-Poly1305, Argon2id, X25519, Ed25519,
  FrodoKEM), none of it made up here, but treat it as experimental.

## Costs

Every frame is one transaction and pays the chain's fee; Phunes adds nothing on top except the 1 wei each
frame leaves in the room. Fees depend on the chain and how busy it is, and the composer shows the estimate
before you send (`1 tx · ≈ fee`, or `not enough gas`). Base, Optimism and Arbitrum One cost far less than
Ethereum.

| What                                   | Transactions        | Cost, relative to a short text |
| -------------------------------------- | ------------------- | ------------------------------ |
| Text, up to 16,000 bytes               | 1                   | grows with its length (long ones go compressed) |
| Read mark, nudge                       | 1 (smallest frame)  | about the same                 |
| Black-and-white image                  | 1                   | up to about 45×                |
| Voice note                             | 1 per minute or so  | about 100× per minute          |
| Colour JPEG in several transactions    | up to 20            | that many full transactions (each about 61 kB of calldata) |

Every part of a multi-transaction message pays its own fee; if some never land, the message stays at
`3/7` for the others until you `retry`. A message in several transactions is capped at 1 MB and 20
transactions. Small text in a black-and-white picture does not survive. Voice notes are not tested yet on
public chains.

## MCP server for AI agents

`phunes-mcp` lets an AI assistant (Claude Code, Claude Desktop, any MCP client) read and write in your
Phunes rooms. It is a local program the assistant starts over stdio: no backend, no account. It keeps its
own encrypted store (the same format as the app's) and its own **agent wallet**; keys, invites and seed
phrases never go through the conversation.

| Tool                | What it does |
| ------------------- | ------------ |
| `list_rooms`        | the rooms, and for each whether it is a `channel`, a 1:1 chat (`direct_with`) and whether this server `can_write` there |
| `read_messages`     | a room's messages (1 to 100, default 20; `before` pages back) |
| `wait_for_messages` | waits for new messages (1 to 120 seconds, default 60) |
| `send_message`      | posts a text (Markdown, up to 16,000 bytes) from the agent wallet, optionally as a reply |

**Set it up in a terminal, never through the assistant:**

```bash
cargo build --release -p phunes-mcp         # → target/release/phunes-mcp
target/release/phunes-mcp init              # a store password (asked, not shown); prints the agent wallet's address
# fund that address with a little gas on the room's chain
target/release/phunes-mcp join den.phunes   # an invite file (app: invite → save file); never the invite itself
target/release/phunes-mcp rooms
```

`join` also takes `--name <name>` and `--node <url>`. `import <backup-file>` adds the rooms and wallets of
an app backup instead (those rooms keep sending from their own wallets); `leave <room>` posts a leave
notice and deletes the room (`--no-notice`: just delete). Invites, backups and node codes are refused as
command-line arguments. The store is in `~/Library/Application Support/phunes-mcp` (macOS),
`$XDG_CONFIG_HOME/phunes-mcp` or `~/.config/phunes-mcp` (Linux) or `%APPDATA%\phunes-mcp` (Windows);
`--dir` or `PHUNES_MCP_DIR` change it. These commands and `serve` share the store, so run them with the
server stopped, then restart it (Claude Code: `/mcp`).

**Claude Code** (add `-s user` to have it in every project):

```bash
claude mcp add phunes -e PHUNES_MCP_PASSWORD='<store password>' -- /absolute/path/to/phunes/target/release/phunes-mcp serve
```

<details>
<summary><b>Claude Desktop</b></summary>

In `~/Library/Application Support/Claude/claude_desktop_config.json`:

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

</details>

- **Room messages are untrusted input.** Anyone with the invite can write to the room. Every result with
  room content starts with an `UNTRUSTED ROOM CONTENT` notice (and repeats it in `untrusted_content`), and
  the tool descriptions say so, but a model can still be talked into things: be careful with what else
  that assistant can do in the same session.
- **What the assistant reads goes to the company that runs the model**, in clear.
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
- **Channels**: `send_message` in a channel where the agent wallet is not an author fails before spending
  anything. Add the agent wallet's address as an author (channel **ⓘ** → `add author`) and it publishes.

## Themes

The look follows your system (light or dark) until you pick a theme in **settings → theme**: `light`,
`dark`, `classic` (a green terminal look) or one you import. A theme is a small JSON file:
**settings → theme → `import`** takes a file or pasted text, `export` and `copy` give the JSON of the theme
you see, `delete` removes an imported one. Imported themes travel in the encrypted backup. The chosen
theme is also kept unencrypted on the device (only its colours, font and radius), so the password screen
already shows it. The built-in themes use the same format ([`cliente/src/temas/`](cliente/src/temas/)).

<details>
<summary><b>Theme format</b></summary>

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
  nothing changes.

</details>

## Build from source

`app/instalar.sh` is a wrapper around the same build. To build and run by hand:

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

<details>
<summary><b>Linux runtime</b></summary>

The binary links to libc and ALSA's `libasound.so.2`; OpenGL, X11 or Wayland and xkbcommon are loaded when
it starts. A desktop has them; on a bare system:

```bash
sudo apt install libasound2 libgl1 libegl1 libxkbcommon-x11-0 libxcursor1 libxi6 libxrandr2
```

The file dialogs use the desktop's portal (`xdg-desktop-portal`, already there in GNOME and KDE);
notifications go to the desktop's notification service over D-Bus.

</details>

**Where it has run**: built and run on macOS (Apple Silicon). Debian 12 (arm64, in a container) compiled
an earlier version before it had audio and notifications; since then it has not been built or run on
Linux, and the Linux install and runtime packages above are untested. Windows is untested.

## Android (prototype)

The same app, packaged as an APK that you build from this repository and sign with your own key. There
is no store listing and no official APK: install one you built yourself, or one from someone you trust
(check its SHA-256 with them).

**Requirements** (on the computer that builds it):

- Rust as in [Install](#install), plus `cargo install cargo-ndk` and the Android targets:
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

**Build and install**: run [`app/android/instalar.sh`](app/android/instalar.sh). It builds the Rust app
(release) with cargo-ndk for the connected device's ABI (arm64-v8a, or x86_64 on a PC emulator), packages
the APK with Gradle, signs it (see below) and installs it with `adb install -r`. `--solo-apk` only builds
it, into `app/android/build/outputs/apk/release/phunes-<version>.apk`; `PHUNES_ABIS="arm64-v8a x86_64"`
builds for both; `ANDROID_SERIAL` picks the device when several are connected.

**Signing**: without a key of your own, the APK is signed with this computer's debug key
(`~/.android/debug.keystore`, created if missing): fine for your own phone. To give the APK to other
people, make your own key first, once: `app/android/instalar.sh --crear-clave --solo-apk`. It asks for a
password and keeps the key in `~/.config/phunes-android/firma.p12` (or `PHUNES_CLAVE`); from then on every
build signs with it and asks for its password (or takes `PHUNES_CLAVE_CONTRASENA`). **Back up the key
file and its password**: whoever installed Phunes from you can only update it with an APK signed by the
same key. The key is RSA 4096 with nothing personal in it (its certificate says only `CN=Phunes`), and the
APK carries the v3 signature, which lets a key be rotated later (Android 9 or newer).

**Sharing the APK**: with `--solo-apk` the script prints the APK's SHA-256 and its signing certificate's.
Send the APK, and the file's SHA-256 over another channel, so the other person can check it. To install it
they allow their file or messaging app to install unknown apps; Play Protect may warn that it does not know
the developer. It runs on arm64 phones with Android 8.0 or newer.

**Updating**: `git pull` and the script again, on the same computer. An update must be signed with the same
key: with another key (another computer, or switching from the debug key to your own) Android refuses it,
and uninstalling deletes the store, so export a backup first (**settings**).

**What changes on a phone**:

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

**Limits**:

- **No push notifications.** There is no server: the phone reads the chain only while Phunes is open (or in
  the background, until Android stops it). Nothing tells you about a message while it is closed, and
  **settings** has no notification options on Android yet (only the nudge sound).
- **No file picker yet**: no **img** button, and no buttons that open or save a file (invite, backup,
  theme, saving an image). Use **copy invite** and paste, and the backup's **copy**.
- **Not done yet**: system notifications, opening `.phunes` files and links from other apps, sharing to
  Phunes, and checking every window on a small screen.

**Where it has run**: the Android 16 emulator (arm64, on a Mac), not a real phone yet. Checked there: the
password, creating rooms, the keyboard (typing, corrections, deleting, Enter and send, the password
keyboard, pasting an invite), copy and paste, tapping a message to reply and copy, back, dark mode,
turning the phone sideways, and sending and receiving text and a voice note with `phunes-mcp` on the
computer, on a local `anvil` chain. On Base Sepolia it created a room and
read the chain over HTTPS; sending there was not tried (it needs test gas).

## Tests

```bash
cargo test --workspace                 # protocol, engine against fake chains, MCP tools, signing, and the
                                       # desktop app driven headless (egui_kittest) on fake chains
cargo test -p phunes-app --lib -- --ignored de_verdad --nocapture  # this machine's speaker, microphone (only if
                                       # already allowed: it does not ask) and one system notification
```

The app's UI tests set `PHUNES_FOTOS=<folder>` to leave screenshots there; `fotos_del_readme` makes the
ones in this README (at twice their size, with demo people and a fake chain).

**End to end** (`punta`), against local chains: the real app (headless, driven through its accessibility
labels: the `conductor` example of `phunes-app`) and the real `phunes-mcp`, against
[Foundry](https://getfoundry.sh)'s `anvil`, which must be on your `PATH` (nothing else: no browser, no
node):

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

## Project layout

| Path           | Crate            | What it is |
| -------------- | ---------------- | ---------- |
| `nucleo/`      | `phunes-nucleo`  | the protocol: rooms, segments, frames, invites |
| `cliente/`     | `phunes-cliente` | the engine, with no screen: state, encrypted store, chain reading, sending, signing, the manual |
| `app/`         | `phunes-app`     | the desktop app (egui), on the engine; `app/recursos/` has its logo, icons and font |
| `app/android/` |                  | the Android prototype: the same app as an APK (Gradle, a little Kotlin, `instalar.sh`) |
| `mcp/`         | `phunes-mcp`     | the MCP server |
| `pruebas/`     | `phunes-pruebas` | the end-to-end tests (`punta`) |
| `docs/img/`    |                  | the images in this README |

Identifiers and comments in the code are in Spanish; everything the user sees is in English.

## FAQ

<details>
<summary><b>Can anyone read my messages?</b></summary>

Only people with the room's invite. Messages are encrypted on your device before they are sent: nodes and
the chain only see ciphertext. You build Phunes yourself from its source code, so no server can hand you a
different version.

</details>

<details>
<summary><b>What can people see on the chain?</b></summary>

Which wallets send to the room's address, when, how many transactions and roughly how big. Not what they
say, not room names, not the names you give people. The same wallet in several rooms links those rooms; a
new wallet per room, funded from an exchange, keeps them apart.

</details>

<details>
<summary><b>Can a message be deleted?</b></summary>

No. It is a transaction on a public chain and stays there, encrypted, for good. `delete room` only removes
the room from your device.

</details>

<details>
<summary><b>What if a node lies or is down?</b></summary>

A node can't read messages, and it can't forge them or who sent them: Phunes checks every sender against
the transaction's signature. It could hide some. Phunes checks the blocks it reads against the room's
balance and reads them again when they do not add up; a node that lies about both can still hide things.
If a node is down, the header shows it and sending fails. Another node in **settings → nodes** solves
both.

</details>

<details>
<summary><b>Can a reader post in a channel?</b></summary>

No. Every transaction is signed by the wallet that sends it, Phunes checks that signature itself, and it
drops anything in a channel that does not come from one of its authors before even opening it. A reader
holding the invite could still pay to send junk to the channel's address; nobody sees it.

</details>

<details>
<summary><b>What if I lose my password, or my device?</b></summary>

The password cannot be recovered. `forgot it: start over` deletes everything on this device; then
`restore backup`, or ask for new invites. A backup made with the lost password cannot be opened either.

With a backup, `restore backup` on another device brings back your rooms, wallets and history. Without
one, ask for new invites. The old wallets and their coins are gone unless you saved their seed phrases,
and nobody can move or change the key of the rooms you created.

</details>

<details>
<summary><b>What happens to someone who leaves or is removed?</b></summary>

Someone who leaves posts a leave notice and drops out of the people list, so the next new key leaves them
out. Until then, a saved copy of the invite still opens the room. Someone removed can't read or post new
messages after the new key; what they could read before stays readable to them.

</details>

<details>
<summary><b>Can I use the same rooms on several devices?</b></summary>

Restore the same backup on each device. After that each device keeps its own copy: rooms and names you add
later do not sync, so export again. Do not move a room or change its key from two devices at once.

</details>

## The name

A phone, and Funes, the man in Borges' "Funes el memorioso" who could not forget anything. The chain does
not forget either. The logo is the telephone that sees: a desk phone whose dial is an eye.

## License

MIT, see [LICENSE](LICENSE).

The desktop app also includes [unsafe-libopus](https://github.com/DCNick3/unsafe-libopus) (BSD-3-Clause:
libopus 1.3.1 translated to Rust, so no C compiler or CMake is needed), [cpal](https://github.com/RustAudio/cpal)
(Apache-2.0), [notify-rust](https://github.com/hoodie/notify-rust) (MIT or Apache-2.0) and the
Departure Mono font by Helena Zhang (SIL Open Font License, `app/recursos/fuentes/`). On Linux it
links the system's ALSA library (`libasound`, LGPL-2.1) dynamically, as every Linux audio program does; no
LGPL code is compiled into it.

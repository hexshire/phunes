# Using Phunes

Everything here is also in the app's own manual (**settings → help**), with no network needed.

- [Getting started](#getting-started)
- [Rooms, channels and 1:1 chats](#rooms-channels-and-11-chats)
- [Messages](#messages)
- [People and names](#people-and-names)
- [What the creator can do](#what-the-creator-can-do)
- [Wallets](#wallets)
- [Chains and nodes](#chains-and-nodes)
- [Backup and several devices](#backup-and-several-devices)
- [Leaving, deleting and rescanning](#leaving-deleting-and-rescanning)
- [Notifications](#notifications)

## Getting started

1. Pick a **password** (8 characters or more). It encrypts everything Phunes keeps on this device and
   cannot be recovered: if you forget it, `forgot it: start over` deletes everything on this device.
2. **+ new**: a room name (only you see it), its kind (`room`, `channel` or `1:1`), a chain (**Base** or
   **Ethereum**, or **more** for the other built-in chains, your own nodes or `custom…`) and a wallet
   (`new wallet`, or one you already have). Then `create`.
3. Share the invite over a channel you trust: `copy invite` (text starting with `PHUNES:`) or `save file` (a
   `.phunes` file). **Whoever has it can read the room.** The room's header has `invite` to see it again.
4. Fund your wallet with a little gas on that chain: `copy wallet` in the invite dialog, or `copy` in the
   room's **ⓘ**, and send a small amount to it from an exchange or another wallet.
5. The others press **join** and paste the invite (or `choose file`, or drop the `.phunes` file on the
   dialog, or open it with Phunes), name the room, pick a wallet and fund it. If Phunes has no node for the
   room's chain, it asks for one.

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

Anything sent to a room's address that is not a frame of that room is dropped unread: nobody can write to
you unless you let them in.

### Channels

<img src="img/channel-reader.png" alt="A channel as a reader sees it: posts and a read-only line instead of the message box" width="450" align="right">

A channel is a room where only its authors write; everyone else with the invite only reads. Readers see
`read-only channel` instead of the message box. Frames in a channel from any sender who is not an author
are dropped before decrypting.

The creator is the first author. In **ⓘ**, under `authors`, the creator types a wallet address in
`add author` and presses `add`, or presses `remove` next to an author (two taps). Each change is a
transaction, like a move. An assistant's agent wallet can be an author too (see [AI agents](mcp.md)).

A channel has no `new key` and no `remove` for readers: readers never sent their key, so a new one would
reach none of them. To cut readers off, make a new channel. `move` works: readers follow.

<br clear="right">

### 1:1 chats

A 1:1 chat is between your wallet and one other address, and only those two wallets can read or write it.
It has no invite: you need the other person's wallet address, and they need yours.

1. **+ new**, kind `1:1`, and their address in `their address`. Pick the chain and your wallet. The name
   is optional: empty uses their name or their address.
2. The other person does the same with your wallet's address, on the same chain (`copy my address` in the
   chat).
3. Until it is set up, the message box says `Waiting for …`. One of you presses `say hi · 1 tx`, then the
   other presses `answer · 1 tx`, in any order of opening. Each is a larger transaction (about 16 kB), once
   per chat.
4. Then it is a chat like any other, with replies, read marks and nudges, and the line
   `… is here · only you two can read this chat`.

Nobody can move a 1:1 chat, change its key or add anyone. There is one 1:1 chat per pair of wallets per
chain: a second one with the same person needs another wallet on one side.

Part of its key is drawn at random on this device, not taken from the wallet: to have the chat on another
device, restore a backup there. A seed phrase alone does not open it. How the key is built is in
[How it works](how-it-works.md#11-chats).

## Messages

### Text and formatting

Enter sends; Shift+Enter starts a new line. A text holds up to 16,000 bytes (the counter shows how many you
used) and always goes in one transaction; long ones go compressed, so they cost less.

| You type | You get |
| -------- | ------- |
| `**bold**` | **bold** |
| `*italic*` or `_italic_` | *italic* |
| `__underline__` | underline |
| `~~strike~~` | ~~strike~~ |
| `` `code` `` | `code` |
| a line of three backticks before and after | a code block |
| `> ` at the start of a line | a quote |
| `- ` at the start of a line | a list item |
| `\*` | a literal `*` |

Ctrl+B, Ctrl+I and Ctrl+U (Cmd on a Mac) put those marks around the selected text. Links in messages are
never clickable: copy them.

### Replies

Point at a message and press `↩`, then send a text, an image or a voice note: it goes out with a quote of
the original. Click the quote to jump to the original; `✕` or Escape cancels. A reply only points to the
original (16 bytes of its transaction hash): the quote comes from each reader's own history, and if they do
not have the original, it says `↩ earlier message`.

### Read marks

Point at someone's message and press `✓`. It tells the room you read up to there: that message and
everything before it. Its sender sees `✓✓`, and pointing at it, who read it. It is never automatic: it is
one small transaction, and nothing is added to the chat.

### Nudges

`nudge` sends a transaction with no message. Anyone with the room open who gets it within two minutes sees
who nudged them; the window shakes (or, with "Reduce motion" on in macOS, its border flashes) and buzzes
(with `notification sound` on). Nothing is added to the chat.

### Images

Press `img`, or drop an image on the window. A preview opens with a quality slider:

- On the left, **black and white**: 1 bit per pixel, dithered, at most 512 px per side, always one
  transaction.
- Then **colour JPEG** at more size and quality, up to 1024 px, in one transaction or several. `gray` makes
  those levels grayscale, a bit smaller.
- The `1 tx` mark shows the best level that still fits in one transaction, and the slider starts there.
- The preview is exactly what will arrive.

In the chat every image is a square thumbnail. Click it to open the viewer: `save` writes a PNG, the arrow
keys go to the previous or next image of the room, and `✕`, Escape or a click outside closes it. An image
that is no longer in memory is a square with its size: click it to fetch it again from the chain, verify it
and open it. Small text in a black-and-white picture does not survive.

### Voice notes

Press `voice` to record and `stop` to end; a countdown shows the time left. Listen with `►`, then `discard`
or `send`. About a minute fits in one transaction (Opus at 8 kbps); longer notes go in several, up to about
20 minutes. The history keeps the entry, and the audio is fetched again from the chain and verified when
you play it.

The first `voice` makes macOS ask for the microphone. If that permission is off, the app says "microphone
denied" (System Settings → Privacy & Security → Microphone).

### What it costs, and message marks

Before you send, the composer shows what will go out: `1 tx · ≈ 0.0006 ETH` is one transaction and its
estimated fee in the chain's coin; big images and long voice notes say `N txs · ≈ fee` and the button says
`send N txs`. `not enough gas` means the wallet's balance does not cover it. More in [Costs](costs.md).

| Mark | Means |
| ---- | ----- |
| `…` | sending |
| `○` | sent, waiting for a block |
| `✓` | in a block |
| `✓✓` | someone marked it as read; point at it to see who |
| `✗` | failed, with the reason and `retry` |
| `3/7` | a message in several transactions, still arriving |

`retry` resends only the parts the chain does not have. After Phunes restarts, a failed image or voice note
must be picked or recorded again. On a wide screen, the `#` number on a message is its block: click it to
copy it.

## People and names

Names never travel. The room's **ⓘ** lists the people who have written in it; click someone's address on
one of their messages, or `name` in that list, and call them what you like. Nobody else sees those names.
Without a name you see a short address, like `0x5a45…24d4`.

<p align="center">
  <img src="img/room-window.png" alt="The room window: chain, room address, wallet, balance, people and their local names" width="600">
</p>

## What the creator can do

Only the person who created a room can change it. In **ⓘ**, the creator has:

- `new key`: a new room key for everyone. Old invites stop working from then on.
- `remove`, next to a person: a new key for everyone but them.
- `move`: the room goes on at another address or on another chain, with the same people and history.
- In a channel, `add author` and `remove` for its authors.

Each needs a second tap that asks `sure?`. Everyone follows on their own: nothing has to be sent to them.

- **A new key only reaches people who have written in the room.** Whoever never wrote, or is marked
  `a new key leaves them out` in **ⓘ**, is left out and needs a new invite. They see
  `Key changed. Ask for a new invite.` and `paste invite`. Pasting a newer invite of a room you already have
  updates it.
- **After a move** everyone needs gas and a node on the new chain (the header offers `add node` when there
  is none). A message sent right around a change may need a `retry`.
- **That power is a key** kept on the creator's device and in its backups. If it is lost, the room keeps
  working but can never move or change its key again. Do not act as creator from two devices at once.

## Wallets

**settings → wallets** lists your wallets, each with a name only you see:

- `new` makes one; `import` takes a seed phrase or a private key.
- On each wallet: `copy` its address, `seed` to see its seed phrase (to import it into Rabby or MetaMask),
  `withdraw`, and `delete` for a wallet that is in no room.

`+ new` and `join` take one from that list or a `new wallet`. The same wallet in two rooms links them on
the chain: a new wallet per room, funded from an exchange, keeps them apart. Wallets are kept on this
device: do not import one that holds your savings. Two people sharing one wallet each see only their own
rooms, but share the balance, look like one person on-chain, and two sends at the same moment fail with
`nonce too low`.

## Chains and nodes

Phunes reads and sends through a node of each chain. Built in: Base, Optimism, Arbitrum One, Gnosis,
Polygon, Ethereum, and the test chains Base Sepolia and Sepolia. `Anvil (local)` is for developers.

- **Another chain or your own node**: **settings → nodes**, the chain id and the node's address
  (`https://…`), `add`. Your node replaces the built-in one for that chain.
- **Share a node**: `copy` on a node gives `PHUNES-NODE:<chain id>:<url>`; others paste it in the same
  place. For a room on a chain only your node serves, the invite file carries the node, and the invite
  dialog shows `copy node`.
- **The header** shows how it is going: a green dot with the latest block when all is well, `connecting`,
  `syncing` or `locked` in amber, an error in red.

A public node sees which room you watch, your IP address and the transactions you send (those are public
anyway). It cannot read messages or forge them. See [Security](security.md).

## Backup and several devices

**settings → backup → `export chats`** saves a file, and `copy` gives the same as text (`PHUNES-BACKUP:`).
It has keys, not messages: your wallets, names, nodes, imported themes, every room's key, the creator key of
the rooms you created, and what each 1:1 chat needs. It is encrypted with your password. The history comes
back from the chain.

- **On a new device**: `restore backup` on the password screen. It asks for the backup's password, which
  becomes your password there.
- **On a device already set up**: `import chats` adds what is missing.
- **Several devices**: restore the same backup on each. After that each device keeps its own copy: rooms and
  names you add later do not sync, so export again. Do not move a room or change its key from two devices at
  once.

A backup only has what existed when you made it: export a new one after you create or join rooms. Use the
backup, not a seed phrase, to move to a new device: a seed phrase opens no room.

## Leaving, deleting and rescanning

- **`delete room`** in **ⓘ** first posts a leave notice (the others see `bea left`), then deletes the room
  from this device. Your wallet stays in your list, with its coins. If the notice cannot go out,
  `delete anyway` deletes without it. Nothing is deleted from the chain.
- **`withdraw all`**: to get a room wallet's coins back first, type an address in `withdraw to`; a little
  stays for the fee.
- **`rescan from block`**: if messages seem to be missing, type a block in **ⓘ** and press `rescan`, and
  Phunes reads the room again from there (empty means from the start). The `#` number on a message gives
  you a block to start from.

## Notifications

**settings** has `notifications`, `message text in notifications` and `notification sound`. They come for
rooms you are not looking at. On macOS, `Phunes.app` sends them under its own name; the bare binary has no
app identity, so they go out on behalf of Terminal. On Android there are none yet (see
[Android](android.md#limits)).

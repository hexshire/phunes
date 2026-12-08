# Phunes manual

## What Phunes is

Phunes is a chat whose messages are transactions. Each message goes from your wallet to the room's address on an EVM chain, encrypted with the room's key. There is no server and no account.

Anyone can see on the chain that your wallet sent something to the room, when, and roughly how big it was. Only people with the invite can read what it says. Room names and the names you give people are never sent.

Phunes is a desktop app for macOS, Linux and Windows, built from its source code.

## Getting started

### The password

The first time, you pick a password of 8 characters or more. It encrypts everything Phunes keeps on this device. It cannot be recovered: if you forget it, `forgot it: start over` deletes everything on this device.

### Wallets and gas

Every message is a transaction, so the wallet you use in a room needs a little of the chain's coin to pay fees (ETH on Base, Optimism, Arbitrum One and Ethereum). When you create or join a room you choose its wallet: `new wallet`, or one you already have.

To fund a wallet, copy its address (`copy wallet` in the invite dialog, or `copy` in the room's `ⓘ`) and send a small amount to it from an exchange or another wallet.

### Create a room

- Press `+ new`.
- Type a room name (only you see it) and pick its kind: `room`, `channel` (only you write) or `1:1` (see 1:1 chats).
- Pick a chain: `Base`, `Ethereum`, or `more` for the others (`custom…` takes a chain id and its node). Then a wallet.
- Press `create`. The invite dialog opens.

### Invite people

The invite is the room's key: whoever has it can read the room. Send it over a channel you trust. The invite dialog (also `invite` in the room's header) gives it in several forms:

- `copy invite`: the text, starting with `PHUNES:`.
- `save file`: a `.phunes` file.

### Join a room

Press `join` and paste the invite (or `choose file` for a `.phunes` file, or drop it on the dialog). Opening a `.phunes` file with Phunes also opens `join` with it. Type a room name, pick a wallet and press `join`. Then fund that wallet. If Phunes has no node for the room's chain, it asks you for one.

## Chatting

### Text and formatting

Enter sends; Shift+Enter starts a new line. A text holds up to 16,000 bytes (the counter shows how many you used) and always goes in one transaction. You can format it:

- `**bold**`, `*italic*` or `_italic_`, `__underline__`, `~~strike~~`.
- One backtick on each side for code; a line of three backticks before and after for a code block.
- `> ` at the start of a line for a quote, `- ` for a list item.
- Ctrl+B, Ctrl+I and Ctrl+U (Cmd on a Mac) put those marks around the selected text.
- A backslash before a mark shows the mark itself: `\*`.

Links in messages are never clickable in Phunes. Copy them.

### Replies

Point at a message and press `↩`. Then send a text, an image or a voice note: it goes out with a quote of the original. Click the quote to jump to the original. `✕` or Escape cancels.

A reply only points to the original. The quote comes from your own history; if you do not have the original, it says `↩ earlier message`.

### Marking as read

Point at someone's message and press `✓`. It tells the room you read up to there: that message and everything before it. It is optional: one small transaction, like a nudge, and nothing is added to the chat.

### Images

Press `img`, or drop an image on the window. A preview opens with a quality slider: black and white on the left (always one transaction), then colour at more size and cost. The `1 tx` mark shows the best quality that still fits in one transaction, and the slider starts there. `gray` makes the colour levels grayscale and a bit smaller. The preview is exactly what will arrive.

In the chat, every image is a square thumbnail. Click it to open the viewer: `save` downloads it as PNG, the arrow keys go to the previous or next image, and `✕`, Escape or a click outside closes it. An image that is no longer in memory shows as a square with its size: click it to fetch it again from the chain.

### Voice notes

Press `voice` to record and `stop` to end; a countdown shows the time left. Listen with `►`, then `discard` or `send`. About a minute fits in one transaction. Longer notes go in several, up to about 20 minutes. A note in a format Phunes cannot play shows only its length.

### Nudges

`nudge` sends a transaction with no message. Anyone with Phunes open who gets it within two minutes sees who nudged them; the window also shakes and buzzes (with `notification sound` on). Nothing is added to the chat.

### What it costs

Before you send, the composer shows what will go out. `1 tx · ≈ 0.0006 ETH` means one transaction and its estimated fee in the chain's coin. Big images and long voice notes go in several transactions: the preview says `N txs · ≈ fee` and the button says `send N txs`. `not enough gas` means the wallet's balance does not cover it.

### Message marks

- `…` sending.
- `○` sent, waiting for a block.
- `✓` in a block.
- `✓✓` someone marked it as read. Point at the message to see who.
- `✗` failed, with the reason and `retry`. After Phunes restarts, a failed image or voice note must be picked or recorded again.

A message in several transactions shows `3/7` to the others until every part arrives. `retry` resends only the parts the chain does not have. On a wide screen, the `#` number on a message is its block: click it to copy it.

### Notifications

**settings** has `notifications`, `message text in notifications` and `notification sound`. They come for rooms you are not looking at.

## Rooms

### People and names

The room's `ⓘ` lists the people who have written in it. Names are yours only: click someone's address on one of their messages, or `name` in that list, and call them what you like. Nobody else sees those names. Without a name you see a short address, like `0x5a45…24d4`.

### What the creator can do

Only the person who created a room can change it. In `ⓘ`, the creator has:

- `new key`: a new room key for everyone. Old invites stop working from then on.
- `remove`, next to a person: a new key for everyone but them.
- `move`: the room goes on at another address or on another chain, with the same people and history.

Each needs a second tap that asks `sure?`. A new key only reaches people who have written in the room. Whoever never wrote, or is marked `a new key leaves them out` in `ⓘ`, is left out and needs a new invite.

That power is a key kept on the creator's device and in its backups. If it is lost, the room keeps working but can never move or change its key again.

### Channels

A channel is a room where only its authors write; everyone else with the invite only reads. Readers see `read-only channel` instead of the message box. Channels have no nudges, read marks or leave notices; authors can reply to each other.

The creator is the first author. In `ⓘ`, under `authors`, the creator types a wallet address in `add author` and presses `add`, or presses `remove` next to an author (two taps). Each change is a transaction, like a move. An assistant's agent wallet can be an author too.

A channel has no `new key` and no `remove` for readers: readers never sent their key, so a new one would reach none of them. To cut readers off, make a new channel. `move` works: readers follow.

### 1:1 chats

A 1:1 chat is between your wallet and one other address, and only those two wallets can read or write it. It has no invite: you need the other person's wallet address, and they need yours.

- Press `+ new`, pick `1:1` and paste their address in `their address`. Pick the chain and your wallet. The name is optional: empty uses their name or their address.
- The other person does the same with your wallet's address, on the same chain (`copy my address` in the chat).
- Until it is set up, the message box says `Waiting for …`. One of you presses `say hi · 1 tx`, then the other presses `answer · 1 tx`, in any order of opening. Each is a larger transaction (about 16 kB), once per chat.
- Then it is a chat like any other, with replies, read marks and nudges, and the line `… is here · only you two can read this chat`.

Nobody can move a 1:1 chat, change its key or add anyone. Its address follows from the two wallet addresses: whoever knows both can see that those two wallets write to it, as with any room, but not what they say. A new 1:1 chat with the same person needs another wallet on one side.

Part of its key lives on this device and in its backups, not in the wallet: to have the chat on another device, restore a backup there.

### After a move or a new key

Everyone follows a move automatically, but needs gas and a node on the new chain (the header offers `add node` when there is none). A message sent right around a change may need a `retry`. Someone left out by a new key sees `Key changed. Ask for a new invite.` and `paste invite`.

### Leaving and deleting

`delete room` in `ⓘ` first posts a leave notice (the others see `bea left`), then deletes the room from this device. Your wallet stays in your list, with its coins. If the notice cannot go out, `delete anyway` deletes without it.

To get the coins back first, type an address in `withdraw to` and press `withdraw all`; a little stays for the fee.

### Rescan

If messages seem to be missing, type a block in `rescan from block` in `ⓘ` and press `rescan`: Phunes reads the room again from there (empty means from the start). The `#` number on a message gives you a block to start from.

## Wallets, backup and devices

### Wallets

**settings → wallets** lists your wallets, each with a name only you see. `new` makes one; `import` takes a seed phrase or a private key. On each wallet: `copy` its address, `seed` to see its seed phrase (to import it into Rabby or MetaMask), `withdraw`, and `delete` for a wallet that is in no room.

The same wallet in two rooms links them on the chain. Wallets are kept on this device: do not import one that holds your savings.

### Backup

**settings → backup → `export chats`** saves a file, and `copy` gives the same as text. It has keys, not messages: your wallets, names, nodes, imported themes, every room's key, and the creator key of the rooms you created. It is encrypted with your password. The history comes back from the chain.

- On a new device, press `restore backup` on the password screen. It asks for the backup's password, which becomes your password there.
- On a device already set up, `import chats` adds what is missing.

A backup only has what existed when you made it. Export a new one after you create or join rooms.

### Several devices

Restore the same backup on each device to have the same rooms and wallets everywhere. After that each device keeps its own copy: rooms and names you add later do not sync, so export again. Do not move a room or change its key from two devices at once.

## Chains and nodes

Phunes reads and sends through a node of each chain. Built in: Base, Optimism, Arbitrum One, Gnosis, Polygon, Ethereum, and the test chains Base Sepolia and Sepolia. `Anvil (local)` is for developers.

To use another chain or your own node, go to **settings → nodes**, type the chain id and the node's address (`https://…`) and press `add`. Your node replaces the built-in one for that chain.

`copy` on a node gives a node code (`PHUNES-NODE:` followed by the chain id and the address). Others paste it in the same place. When a room's chain only works with your node, its invite file carries the node, and the invite dialog shows `copy node`.

A public node sees which room you watch, your IP address and the transactions you send (those are public anyway). It cannot read messages or forge them.

The header shows how it is going: a green dot with the latest block when all is well, `connecting`, `syncing` or `locked` in amber, an error in red.

## Themes

Phunes follows your system's light or dark look until you pick a theme in **settings → theme**: `light`, `dark`, `classic` (the green terminal look) or one you imported.

A theme is a small JSON file. `import` takes a file or pasted text, `export` and `copy` give the JSON of the theme you see, and `delete` removes an imported one. Imported themes travel in your backup. The format is in `docs/themes.md` at github.com/hexshire/phunes.

## Updates

Phunes never updates itself and does not announce new versions: check the repository, `https://github.com/hexshire/phunes`, for them. To update, pull it and build again. Updates come only from that repository, never from a link in a message.

## Using Phunes from an AI assistant

`phunes-mcp` lets an AI assistant (Claude Code, Claude Desktop or any MCP client) list your rooms, read them, wait for messages and send. It runs on your computer, with its own encrypted store and its own agent wallet. You set it up in a terminal, never through the assistant: `docs/mcp.md` in the repository explains how.

Whatever the assistant reads goes to the company that runs the model, in clear. Room messages can also try to talk the assistant into things. Keep little in the agent wallet: it can only pay for messages, with a cap per session.

## FAQ

### Can anyone read my messages?

Only people with the room's invite. Messages are encrypted on your device before they are sent: nodes and the chain only see ciphertext.

You build Phunes yourself from its source code, so no server can hand you a different version.

### What can people see on the chain?

Which wallets send to the room's address, when, how many transactions and roughly how big. Not what they say, not room names, not the names you give people.

The same wallet in several rooms links those rooms. A new wallet per room, funded from an exchange, keeps them apart.

### What if I lose my password?

It cannot be recovered. `forgot it: start over` deletes everything on this device. Then `restore backup`, or ask for new invites. A backup made with the lost password cannot be opened either.

### What if I lose my device?

With a backup, `restore backup` on another device: your rooms, wallets and history come back. Without one, ask for new invites. The old wallets and their coins are gone unless you saved their seed phrases, and nobody can move or change the key of the rooms you created.

### Who can move a room or change its key?

Only its creator. In a channel, only the creator changes who the authors are. Every change is signed with a key that stays on the creator's device and in its backups, and invites carry a signed proof of where the room is.

### Why does each message cost gas, and how much?

Each message is a transaction, and the chain charges a fee for every transaction. It also leaves 1 wei (the smallest unit) in the room, which is how readers notice something new.

The fee depends on the chain and how busy it is; the composer shows it before you send. Base, Optimism and Arbitrum One cost far less than Ethereum. A black-and-white image costs up to about 45 texts; a voice note about 100 texts per minute. Long texts go compressed and cost less.

### Can a message be deleted?

No. It is a transaction on a public chain and stays there, encrypted, for good. `delete room` only removes the room from your device.

### What if a node lies or is down?

A node can't read or forge messages: Phunes takes each sender from the transaction's own signature, not from the node, and drops what doesn't match (`node sent a forged transaction: ignored`).

A node could still hide or delay messages, or misreport when they were sent. Phunes checks the blocks it reads against the room's balance and reads them again when they do not add up; a node that lies about both can still hide things. If a node is down, the header shows it and sending fails. Another node in **settings → nodes** solves both.

### Is there forward secrecy?

No. Whoever gets an invite can read every message from that key on, old ones included. A new key shuts out old invites and removed people from then on, but what they could read stays readable.

### Who can read a 1:1 chat?

Only its two wallets, on the devices where it was set up (or their backups). Frames from any other wallet are dropped before opening them.

### Is it post-quantum?

1:1 chats are: reading one takes breaking both secp256k1 and FrodoKEM-976 (post-quantum, and not a NIST standard). Rooms and channels are as safe as the way their invite travelled; a `new key` is not post-quantum.

### Can a reader post in a channel?

No. Every transaction is signed by the wallet that sends it, and Phunes drops anything in a channel that does not come from one of its authors before even opening it. A reader holding the invite could still pay to send junk to the channel's address; nobody sees it.

### Is Phunes audited?

No. It has had no independent security audit. It uses public, well-studied cryptography (XChaCha20-Poly1305, Argon2id, FrodoKEM), but treat it as experimental.

### What happens to someone who leaves or is removed?

Someone who leaves posts a leave notice and drops out of the people list, so the next new key leaves them out. Until then, a saved copy of the invite still opens the room.

Someone removed can't read or post new messages after the new key. What they could read before stays readable to them.

### Why do I see addresses instead of names?

Names are never sent. You name people yourself: click the address on one of their messages, or `name` in the room's `ⓘ`.

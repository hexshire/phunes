# How it works

- [Overview](#overview)
- [Frames](#frames)
- [Inside the plaintext](#inside-the-plaintext)
- [Segments: moving a room and changing its key](#segments-moving-a-room-and-changing-its-key)
- [Channels](#channels)
- [1:1 chats](#11-chats)
- [Reading the chain safely](#reading-the-chain-safely)
- [One message in several transactions](#one-message-in-several-transactions)
- [Images and voice](#images-and-voice)
- [What stays on your device](#what-stays-on-your-device)

The full byte layout is documented at the top of [`nucleo/src/sala5.rs`](../nucleo/src/sala5.rs) (in
Spanish, like all the code's comments).

## Overview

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

There is no smart contract, no server and no external wallet: the app keeps its own keys, signs its own
EIP-1559 transactions and talks JSON-RPC to any node.

## Frames

Every frame, whatever it carries, has the same shape:

```mermaid
flowchart LR
    D["detector<br/>8 bytes"] --- N["nonce<br/>24 bytes"] --- C["ciphertext<br/>padded plaintext"] --- T["Poly1305 tag<br/>16 bytes"]
```

- The **detector** is an HMAC-SHA256 under a key derived from the room secret, over the sending wallet and
  the nonce. Readers drop transactions that are not for them without trying to decrypt anything. This is
  what makes "no cold messages" cheap: anything else sent to the address costs the reader one HMAC.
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
- **Names never travel**: the name field in every frame is empty. You name people yourself; without a name
  you see the short address (`0x5a45…24d4`).

## Inside the plaintext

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
or ciphertext (15,792 bytes), in the clear. See [1:1 chats](#11-chats).

## Segments: moving a room and changing its key

A room is a list of **segments**. Each one is a number, a place (chain and address), a starting block and
a secret, and carries a **certificate** signed with the creator's Ed25519 key. That key is random per room
and lives only on the creator's device and in its backups, so **only the creator** can change the room:

- **move**: the room goes on at another address or on another chain, with the same people and history.
  The new secret is derived one-way from the old one, so everyone follows without being sent anything.
- **new key**: a fresh random secret, wrapped (X25519) to the key each member's frames carried. Old
  invites stop working from then on. Members who never wrote never sent their key, so they are left out.
- **remove**: a new key for everyone but the people removed.
- **channel authors**: a new segment at the same address with the new list, derived one-way like a move.

```mermaid
flowchart LR
    S0["segment 0<br/>Base · 0xa1…<br/>secret k0"] -->|"move<br/>k1 = derive(k0)"| S1["segment 1<br/>Optimism · 0x7c…<br/>secret k1"]
    S1 -->|"new key<br/>k2 random, wrapped to each member"| S2["segment 2<br/>Optimism · 0x7c…<br/>secret k2"]
```

Control frames go to a separate control address with no private key, derived from the room, the chain and
the segment number. Invites carry the signed certificate of where the room is, and pasting a newer invite
of a room you already have updates it.

## Channels

A channel is a room whose segment certificate lists its authors: 1 to 32 wallet addresses, signed by the
creator and carried in the invite. Only frames whose transaction comes from one of them count; anything
else is dropped before decrypting, since the sender is already known from the signature. Changing the
authors opens a new segment at the same address, with the secret derived one-way like a move, so readers
follow without being sent anything. A move keeps the authors. A channel never changes its key: readers
never sent theirs, so a new one would reach none of them.

## 1:1 chats

A 1:1 chat is a room nobody created and that has no invite, between two wallets. Each side builds the same
chat on its own, and nothing secret is ever sent.

```mermaid
sequenceDiagram
    participant A as Ana's Phunes
    participant Chain as Chat address
    participant B as Bea's Phunes
    Note over A,B: Both know the chain and both addresses → same chat address
    A->>Chain: hello: 1 || Ana's FrodoKEM public key (one tx, in the clear)
    Chain-->>B: Bea reads the hello
    B->>Chain: answer: 2 || a secret encapsulated for that key (one tx, in the clear)
    Chain-->>A: Ana reads the answer
    Note over A,B: Each takes the other's secp256k1 key from their transaction's signature
    Note over A,B: key = HKDF(ECDH secp256k1 || FrodoKEM secret) · the chat starts at the answer's block
```

- **Where**: an address that follows from the chain and the two wallet addresses: a hash with no private
  key. Whoever knows both addresses can find it and see that those two wallets write to it, as with any
  room both write to, but not what they say.
- **Who**: a channel with exactly those two authors. Frames from any other wallet are dropped before
  decrypting.
- **Nobody can change it**: its control key is a hash, not anyone's key, so no move, new key or author
  change is ever valid. There is no invite to export.
- **The key** is a hybrid: HKDF of two secrets together, the secp256k1 ECDH of the two wallets and a
  [FrodoKEM-976](https://frodokem.org) shared secret. To read the chat someone has to break both.
  - FrodoKEM is a post-quantum scheme on plain (unstructured) lattices. It is not a NIST standard (NIST
    passed on it for its size), and the German BSI and the French ANSSI recommend it. It is there so that
    recording today what is on the chain is not enough to read it the day secp256k1 falls.
  - The ECDH is there so that a flaw in FrodoKEM leaves the chat no worse than without it.
- **Setting it up takes two transactions, in the clear**, about 16 kB each (once per chat). One of the two
  sends a hello: a byte and their FrodoKEM public key. The other sends an answer: a byte and what they
  encapsulated for that key. The first hello on the chain is the one that counts (if both say hi, the later
  one answers), and the chat starts at the block of the answer. Each side also takes the other wallet's
  secp256k1 public key from the signature of its transaction. Until then the chat waits, reading its
  address from block 1 (one query while nothing has arrived).
- **The FrodoKEM side never comes from the wallet**: each device draws a random seed per chat, kept in its
  encrypted store and in its backups. A wallet's private key follows from its public key once secp256k1 is
  broken, and so would anything derived from it. So a seed phrase alone does not open a 1:1 chat, and
  another device needs the backup: without it, it sees that the chat was set up elsewhere and cannot open
  it. A backup carries the other address, the chain, the block it reads from, your FrodoKEM seed and, once
  set up, the other wallet's public key and the FrodoKEM secret.
- **Limits**: one 1:1 chat per pair of wallets per chain. The same wallet in several rooms or chats links
  them on chain, as always. Who sent each transaction still rests on its ECDSA signature: someone who could
  forge those live could get between two people setting up a new chat, but not read one already set up.

The FrodoKEM side is in [`nucleo/src/pq.rs`](../nucleo/src/pq.rs): FrodoKEM-976-SHAKE from the `frodo-kem`
crate, with its randomness derived from the per-chat seed.

## Reading the chain safely

New transactions are found by reading blocks directly, bisecting the room address's balance and nonce by
block, through Otterscan (`ots_searchTransactionsAfter`) or a Blockscout index, or by sweeping 20 blocks at
a time, which works on any node. What a node says about its last two blocks is not taken at face value: a
new balance is kept only if the blocks just read add up to it, wei by wei, and otherwise those blocks are
read again on the next pass. A quiet room costs one query per address each time the chain head moves. The
rules are in [`cliente/src/cadena.rs`](../cliente/src/cadena.rs).

## One message in several transactions

Voice notes past 60 kB and colour or grayscale JPEG images go as an **index** frame (what it is, its size,
a SHA-256 and a random id) plus numbered **parts**, sent back to back from your wallet; they can land in
any order and block. No part names another transaction (a hash changes if it is resent with another fee),
and one that is lost does not take the others with it.

```text
INDEX (class 8; may be a reply)
  what (1)       3 = voice note, 6 = image
  details        voice: codec (1) || tenths of a second (2)
                 image: format (1) || width (2) || height (2), each side 1 to 2048
  total (4)      size of the whole thing: 1 to 1,000,000
  frames (1)     ⌈total / 61,296⌉, the index included
  hash (32)      SHA-256 of the whole thing
  id (16)        random, one per message
  chunk          chunk 0
PART (class 9)
  id (16) || number (1, from 1 to frames − 1) || chunk (61,296 bytes; the last, what is left)
```

The receiver sees `3/7` until every part is in, and the result must match its length and hash. `retry`
resends only what the chain does not have. Parts only count from the same wallet and in the same room key;
after a move or key change, `retry` sends it all again.

## Images and voice

- **Black-and-white images**: 1 bit per pixel, dithered, rows top to bottom, raw DEFLATE, at most 512 px
  per side: always one frame.
- **Colour and grayscale images**: baseline JPEG that the app encodes and decodes itself (YCbCr with
  half-resolution colour, 4:2:0), with Huffman tables built for each image (ITU T.81, Annex K.2): about
  10 % smaller than with the standard's example tables, so more quality fits in each transaction. The
  preview is the image exactly as it will arrive.
- **Voice notes**: Opus at 8 kbps in WebM, encoded and decoded in Rust (no C compiler needed). The history
  keeps the entry; the audio is fetched again from the chain and verified when you play it.

## What stays on your device

- **The store**: Argon2id at 64 MiB, 3 passes, then XChaCha20-Poly1305, in files only for their owner
  (0600, in a 0700 folder). It holds your wallets, room keys, creator keys, 1:1 seeds, names, nodes,
  themes and the messages already read. Where it lives is in [Install](install.md#building-and-running-by-hand).
- **The backup** is the same kind of encryption under your password, with keys and no messages.
- **Only the chosen theme** (its colours, font and radius) is kept unencrypted, so the password screen
  already shows it.

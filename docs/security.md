# Security model and limits

**What is hidden**: what people say, room names and the names you give people. Messages are encrypted on
your device; nodes and the chain only see ciphertext. **What is public**: which wallets send to a room's
address, when, how many transactions and roughly how big.

> [!IMPORTANT]
> Phunes has had **no security audit**. It uses public, well-studied cryptography (XChaCha20-Poly1305,
> Argon2id, X25519, Ed25519, FrodoKEM), none of it made up here, but treat it as experimental.

## No cold messages

Nobody can write to you unless you let them in. A room needs its invite, a channel only takes its authors,
and a 1:1 chat needs both people to add each other. There is no directory, phone number or username to
find you by, and anything else sent to a room's address is dropped unread: without the room key its
detector does not match, and in a channel or a 1:1 chat a sender who is not an author is dropped before
anything is opened.

What this does not stop:

- **Anyone can send coins to your wallet's address**, or junk to a room's address: that is the chain, not a
  message. It costs them gas and you see nothing.
- **Whoever has an invite can write in that room**, including someone it was forwarded to. In a channel,
  only the authors write.

## Keys and invites

- **The invite is the key.** Whoever has it reads the room from that key on, until the creator changes it.
  Send it over a channel you trust.
- **No forward secrecy.** A key change shuts out old invites and removed wallets; what was readable stays
  readable.
- **A key change skips people who have not written yet**: they never sent their key, so they need a new
  invite. Messages sent around a move or key change can need a `retry`. After a move everyone needs gas
  and a node on the new chain.
- **The creator's key** lives on the creator's device and in its backups. Without a backup, losing it means
  the room keeps working but can never move or change key. Do not act as creator from two devices at once.

## Post-quantum

**Only 1:1 chats are post-quantum.** Their key needs both secp256k1 and FrodoKEM-976 broken; FrodoKEM is
not a NIST standard, on purpose (see [How it works](how-it-works.md#11-chats)). A room or a channel is as
safe as the way its invite travelled, and a `new key` is wrapped with X25519, which a quantum computer
would open. Signatures (ECDSA, Ed25519) are not post-quantum anywhere.

## Wallets and what links you

- **Which wallets write to a room is public** (not what they say). The same wallet in several rooms links
  them. A new wallet per room, funded from an exchange, keeps your rooms from being linked to each other.
- **A 1:1 chat's address follows from its two wallet addresses.** Whoever knows both can find it and see
  that those two wallets write to it (not what they say).
- **A seed phrase alone opens no room.** It controls a wallet (its balance and its signature), nothing
  else. Room keys live in invites and backups, never in the wallet, and the creator's key is random per
  room; a 1:1 chat's FrodoKEM side is random per device. Whoever has your seed phrase can spend the balance
  and send as you, but reads nothing and cannot move or rekey your rooms. With an old invite of a room as
  well, though, they could follow its key changes as you. To move to a new device, use the backup, not the
  seed phrase.
- **Sharing one wallet** between two people: each sees only their own rooms, but they share the balance,
  look like one person on-chain, and two sends at the same moment fail with `nonce too low`.
- **Wallets live in the app's store**, encrypted with your password: do not import one that holds your
  savings.

## Nodes

**Public nodes and Blockscout see which address you watch**, your IP address and the transactions you send.
They cannot read messages, and since every sender is recovered from the transaction's own signature, a
lying node cannot forge who wrote one. It can still hide, delay or reorder messages and misreport times,
balances and fees. Phunes checks the blocks it reads against the room's balance and reads them again when
they do not add up; a node that lies about both can still hide things. Your own node, or another one in
**settings → nodes**, solves both.

## What leaks through sizes

Frames are padded (64-byte steps up to 2 KiB, Padmé above that), so lengths leak little. **Long texts are
compressed before encrypting**, so a frame's size also says, within the same padding steps, how much a
text repeats itself. What it says stays hidden. Images and voice notes in several transactions show how
many parts they took.

## Nothing can be deleted

A message stays on the chain, encrypted, for good; **delete room** only removes the room from your device.
Whoever gets the room key later, from an invite or a backup, can read everything from that key on.

## A record nobody can alter, and no deniability

Every message is a transaction signed by its sender's wallet, in a block, in order, and it never changes.
In a room or a channel the key is also tied to the address: the certificate signed by the creator carries
a fingerprint of the key, and the address follows from the creator's key. So anyone holding the key can
show a third party what was really said. The third party reads the frames from the chain themselves, checks
the key against the certificate, and sees which wallet signed each one and in which block. Nobody can edit a
message or show a fake key, and leaving messages out shows, since every transaction to the address is
public.

- **It proves which wallet sent a message, not which person.** Names never travel.
- **Showing one message opens the whole segment.** There is one message key per segment (until the next
  move or key change). Phunes has no button for it: today you share the invite, which in a room also lets
  them write.
- **In a 1:1 chat nothing public fixes the key**: it comes from the two wallets. Either side can still show
  it, and a frame the other wallet sent opens only under the real key. Only the sender of a frame, on
  purpose, could make it read two ways under two keys, since XChaCha20-Poly1305 does not commit to its
  key; in rooms and channels the creator's certificate rules that out.

> [!WARNING]
> **There is no deniability.** Some messengers make sure nobody can prove to a third party what you said.
> In Phunes anyone in the room can, and so can anyone who gets the key later (a forwarded invite, a backup,
> a lost device), for as long as the chain exists. Write as if it could be shown.

## Where it comes from

This repository, `https://github.com/hexshire/phunes`, is the only official source of Phunes. There are no
official binaries, packages, mirrors or websites, and Phunes never updates itself: take updates only from
here, never from a link in a message. You build it yourself, so no server can hand you a different version.
An APK someone gives you is only as trustworthy as they are: check its SHA-256 with them
([Android](android.md#sharing-the-apk)).

## AI agents

An agent with [`phunes-mcp`](mcp.md) reads room messages that anyone with the invite can write, and what it
reads goes to the company that runs the model. Its spending is capped per session. See
[AI agents](mcp.md#before-you-use-it).

# FAQ

- [Can a stranger message me?](#can-a-stranger-message-me)
- [Can anyone read my messages?](#can-anyone-read-my-messages)
- [What can people see on the chain?](#what-can-people-see-on-the-chain)
- [Why does each message cost gas, and how much?](#why-does-each-message-cost-gas-and-how-much)
- [Can a message be deleted?](#can-a-message-be-deleted)
- [Can someone prove what I said?](#can-someone-prove-what-i-said)
- [What if a node lies or is down?](#what-if-a-node-lies-or-is-down)
- [Can a reader post in a channel?](#can-a-reader-post-in-a-channel)
- [Who can read a 1:1 chat?](#who-can-read-a-11-chat)
- [Is it post-quantum?](#is-it-post-quantum)
- [Is there forward secrecy?](#is-there-forward-secrecy)
- [What if I lose my password, or my device?](#what-if-i-lose-my-password-or-my-device)
- [What happens to someone who leaves or is removed?](#what-happens-to-someone-who-leaves-or-is-removed)
- [Can I use the same rooms on several devices?](#can-i-use-the-same-rooms-on-several-devices)
- [Why do I see addresses instead of names?](#why-do-i-see-addresses-instead-of-names)
- [Is Phunes audited?](#is-phunes-audited)
- [Where do I get Phunes?](#where-do-i-get-phunes)

## Can a stranger message me?

No. A room needs its invite, a channel only takes its authors, and a 1:1 chat needs both people to add each
other. There is no directory, phone number or username to find you by, and anything else sent to a room's
address is dropped unread. Anyone can still send coins to your wallet's address: that is the chain, not a
message. More in [Security](security.md#no-cold-messages).

## Can anyone read my messages?

Only people with the room's invite (or, in a 1:1 chat, the two wallets). Messages are encrypted on your
device before they are sent: nodes and the chain only see ciphertext. You build Phunes yourself from its
source code, so no server can hand you a different version.

## What can people see on the chain?

Which wallets send to the room's address, when, how many transactions and roughly how big. Not what they
say, not room names, not the names you give people. The same wallet in several rooms links those rooms; a
new wallet per room, funded from an exchange, keeps them apart.

## Why does each message cost gas, and how much?

Each message is a transaction, and the chain charges a fee for every transaction. It also leaves 1 wei (the
smallest unit) in the room, which is how readers notice something new. The fee depends on the chain and
how busy it is; the composer shows it before you send. Base, Optimism and Arbitrum One cost far less than
Ethereum. A black-and-white image costs up to about 45 texts; a voice note about 100 texts per minute. Long
texts go compressed and cost less. See [Costs](costs.md).

## Can a message be deleted?

No. It is a transaction on a public chain and stays there, encrypted, for good. `delete room` only removes
the room from your device.

## Can someone prove what I said?

Yes. Anyone in the room can show a third party what was said and which wallet said it, and the third party
can check it against the chain without trusting them. So can anyone who gets the room key later. Nobody can
alter a message, and there is no deniability. See
[Security](security.md#a-record-nobody-can-alter-and-no-deniability).

## What if a node lies or is down?

A node can't read messages, and it can't forge them or who sent them: Phunes checks every sender against
the transaction's signature, and drops what doesn't match (`node sent a forged transaction: ignored`). It
could hide some. Phunes checks the blocks it reads against the room's balance and reads them again when
they do not add up; a node that lies about both can still hide things. If a node is down, the header shows
it and sending fails. Another node in **settings → nodes** solves both.

## Can a reader post in a channel?

No. Every transaction is signed by the wallet that sends it, Phunes checks that signature itself, and it
drops anything in a channel that does not come from one of its authors before even opening it. A reader
holding the invite could still pay to send junk to the channel's address; nobody sees it.

## Who can read a 1:1 chat?

Only its two wallets, on the devices where it was set up (or their backups). Frames from any other wallet
are dropped before opening them. A seed phrase alone does not open it: part of its key is random per
device.

## Is it post-quantum?

1:1 chats are: reading one takes breaking both secp256k1 and FrodoKEM-976 (post-quantum, and not a NIST
standard). Rooms and channels are as safe as the way their invite travelled; a `new key` is not
post-quantum. See [How it works](how-it-works.md#11-chats).

## Is there forward secrecy?

No. Whoever gets an invite can read every message from that key on, old ones included. A new key shuts out
old invites and removed people from then on, but what they could read stays readable.

## What if I lose my password, or my device?

The password cannot be recovered. `forgot it: start over` deletes everything on this device; then
`restore backup`, or ask for new invites. A backup made with the lost password cannot be opened either.

With a backup, `restore backup` on another device brings back your rooms, wallets and history. Without
one, ask for new invites. The old wallets and their coins are gone unless you saved their seed phrases,
nobody can move or change the key of the rooms you created, and your 1:1 chats cannot be opened again (a
new one with the same person needs another wallet on one side).

## What happens to someone who leaves or is removed?

Someone who leaves posts a leave notice and drops out of the people list, so the next new key leaves them
out. Until then, a saved copy of the invite still opens the room. Someone removed can't read or post new
messages after the new key; what they could read before stays readable to them.

## Can I use the same rooms on several devices?

Restore the same backup on each device. After that each device keeps its own copy: rooms and names you add
later do not sync, so export again. Do not move a room or change its key from two devices at once.

## Why do I see addresses instead of names?

Names are never sent. You name people yourself: click the address on one of their messages, or `name` in
the room's **ⓘ**.

## Is Phunes audited?

No. It has had no independent security audit. It uses public, well-studied cryptography
(XChaCha20-Poly1305, Argon2id, X25519, Ed25519, FrodoKEM), but treat it as experimental.

## Where do I get Phunes?

Only from this repository, `https://github.com/hexshire/phunes`, and you build it yourself
([Install](install.md)). There are no official binaries, packages, mirrors, websites or APKs, and Phunes
never updates itself. Phunes is non-profit.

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
The app signs its own transactions and reads the chain itself, through any node. It runs on macOS, Linux
and Windows, with an [Android prototype](docs/android.md) and an [MCP server](docs/mcp.md) so an AI agent
can take part in your rooms. You build it from this repository.

> [!IMPORTANT]
> This repository, `https://github.com/hexshire/phunes`, is the only official source of Phunes. There are
> no official binaries, packages, mirrors or websites. Phunes is non-profit.

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/img/chat-dark.png">
    <img src="docs/img/chat-light.png" alt="A Phunes room: Markdown, an image, a voice note and a reply, with a channel and a second room in the sidebar" width="900">
  </picture>
</p>

## Features

- **No cold messages**: nobody can write to you unless you let them in. No directory, phone number or
  username to find you by.
- **Rooms, channels and 1:1 chats** on Base, Ethereum, Optimism, Arbitrum One, Gnosis, Polygon or any
  other EVM chain.
- **1:1 chats with a post-quantum key** (secp256k1 ECDH plus FrodoKEM-976): you only need the other
  person's wallet address.
- **End-to-end encrypted** with XChaCha20-Poly1305; nodes and the chain see only padded ciphertext.
- **A record nobody can alter**: every message is signed by its wallet and stays on the chain, in order.
  Anyone in a room can show a third party what was really said, and they can check it against the chain
  themselves. The flip side: nothing you write can be denied later.
- **Text with Markdown, images and voice notes**, plus replies, read marks and nudges.
- **The creator controls the room**: move it to another chain, change its key, remove someone.
- **Your own wallets**, an **encrypted backup**, and **themes**.

## Install

On macOS or Linux, with [Rust](https://rustup.rs) and a C toolchain:

```bash
git clone https://github.com/hexshire/phunes && cd phunes
app/instalar.sh
```

Prerequisites, Windows and where your data lives: [Install](docs/install.md). For a phone:
[Android](docs/android.md).

## Quick start

1. Pick a **password**. It encrypts everything on this device and cannot be recovered.
2. **+ new**: a name, a kind (`room`, `channel` or `1:1`), a chain and a wallet.
3. Share the invite over a channel you trust. **Whoever has it can read the room.**
4. Fund your wallet with a little gas on that chain.
5. The others press **join** with the invite, and fund their own wallet.

More in [Using Phunes](docs/guide.md), or in the app: **settings → help**.

## Documentation

| | |
| - | - |
| [Install](docs/install.md) | Build and install on macOS, Linux and Windows |
| [Android](docs/android.md) | The prototype APK: build, sign, share |
| [Using Phunes](docs/guide.md) | Rooms, channels, 1:1 chats, messages, wallets, backup |
| [Costs](docs/costs.md) | What each kind of message costs in gas |
| [How it works](docs/how-it-works.md) | The protocol: frames, segments, reading the chain, 1:1 chats |
| [Security](docs/security.md) | What is hidden, what is public, and the limits |
| [AI agents (MCP)](docs/mcp.md) | Let an assistant read and post in your rooms |
| [Themes](docs/themes.md) | The built-in looks and your own |
| [Development](docs/development.md) | Tests and project layout |
| [FAQ](docs/faq.md) | Short answers |

## Security in short

- **Hidden**: what people say, room names, the names you give people.
- **Public**: which wallets send to a room's address, when, how often and roughly how big.
- **The invite is the key**, and there is no forward secrecy.
- **Nothing can be deleted** from the chain.
- **No deniability**: anyone with the key can prove what you wrote, for good.
- **No security audit**: well-studied cryptography, none of it made up here, but treat it as experimental.

The full list: [Security](docs/security.md).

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

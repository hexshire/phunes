# Costs

Every frame is one transaction and pays the chain's fee; Phunes adds nothing on top except the 1 wei each
frame leaves in the room. Fees depend on the chain and how busy it is, and the composer shows the estimate
before you send (`1 tx · ≈ fee`, or `not enough gas`). Base, Optimism and Arbitrum One cost far less than
Ethereum.

## What each thing costs

| What                                   | Transactions        | Cost, relative to a short text |
| -------------------------------------- | ------------------- | ------------------------------ |
| Text, up to 16,000 bytes               | 1                   | grows with its length (long ones go compressed) |
| Read mark, nudge                       | 1 (smallest frame)  | about the same                 |
| Black-and-white image                  | 1                   | up to about 45×                |
| Voice note                             | 1 per minute or so  | about 100× per minute          |
| Colour JPEG in several transactions    | up to 20            | that many full transactions (each about 61 kB of calldata) |
| Setting up a 1:1 chat                  | 2, once per chat (one each side) | about 25× each    |

## Where the gas goes

A Phunes transaction runs no code: it only carries the encrypted frame as calldata. So its gas is the
21,000 every transaction pays plus about 40 per byte of frame (the calldata floor of
[EIP-7623](https://eips.ethereum.org/EIPS/eip-7623), since the frame is random-looking bytes and nothing is
executed):

| Frame                              | Bytes   | Gas, about  |
| ---------------------------------- | ------- | ----------- |
| smallest (short text, read mark, nudge) | 112 | 25,500      |
| 1:1 chat hello or answer           | 15,633 to 15,793 | 650,000 |
| largest (a full part, a minute of voice) | 61,488 | 2,480,000 |

The estimate in the composer adds a fifth on top as a margin and prices it at the chain's current maximum
fee, so what you pay is usually less. On Base and Optimism a transaction also pays for its data on
Ethereum, which the estimate does not count.

## Why texts got cheaper

Since 6.4 a text is compressed (raw DEFLATE) before encrypting when that saves at least one padding step of
its frame. Short texts go as they always did; long ones take a third to a half less calldata: a 1 kB text
about 28 % less gas, a full 16 kB one about 59 %. Images use JPEG Huffman tables built for each image, about
10 % smaller than the standard's example tables, so more quality fits in each transaction. Details in
[How it works](how-it-works.md#frames).

## Messages in several transactions

Every part of a multi-transaction message pays its own fee; if some never land, the message stays at `3/7`
for the others until you `retry`, which resends only what the chain does not have. A message in several
transactions is capped at 1 MB and 20 transactions. Small text in a black-and-white picture does not
survive. Voice notes are not tested yet on public chains.

# Development

How to build is in [Install](install.md) (and [Android](android.md) for the APK). Identifiers and comments
in the code are in Spanish; everything the user sees is in English.

## Project layout

| Path           | Crate            | What it is |
| -------------- | ---------------- | ---------- |
| `nucleo/`      | `phunes-nucleo`  | the protocol: rooms, segments, frames, invites, 1:1 chats, FrodoKEM |
| `cliente/`     | `phunes-cliente` | the engine, with no screen: state, encrypted store, chain reading, sending, signing, JPEG, the manual |
| `app/`         | `phunes-app`     | the desktop app (egui), on the engine; `app/recursos/` has its logo, icons and font |
| `app/android/` |                  | the Android prototype: the same app as an APK (Gradle, a little Kotlin, `instalar.sh`) |
| `mcp/`         | `phunes-mcp`     | the MCP server |
| `pruebas/`     | `phunes-pruebas` | the end-to-end tests (`punta`) |
| `docs/`        |                  | this documentation; `docs/img/` has its images |

Some files worth knowing:

| File | What is in it |
| ---- | ------------- |
| [`nucleo/src/sala5.rs`](../nucleo/src/sala5.rs) | the room format, documented at the top: frames, segments, channels, 1:1 chats, messages in several transactions |
| [`nucleo/src/pq.rs`](../nucleo/src/pq.rs) | FrodoKEM-976 for 1:1 chats |
| [`cliente/src/modelo.rs`](../cliente/src/modelo.rs) | the state: rooms, wallets, history, what goes in the store and the backup |
| [`cliente/src/cadena.rs`](../cliente/src/cadena.rs) | reading the chain, and the rules for not trusting a node |
| [`cliente/src/manual.md`](../cliente/src/manual.md) | the in-app manual (its length and paragraph sizes are tested) |
| [`cliente/src/temas/`](../cliente/src/temas/) | the built-in themes, in the [theme format](themes.md) |

## Tests

```bash
cargo test --workspace                 # protocol, engine against fake chains, MCP tools, signing, and the
                                       # desktop app driven headless (egui_kittest) on fake chains
cargo clippy --workspace --all-targets
cargo test -p phunes-app --lib -- --ignored de_verdad --nocapture  # this machine's speaker, microphone (only if
                                       # already allowed: it does not ask) and one system notification
```

The app's UI tests set `PHUNES_FOTOS=<folder>` to leave screenshots there; `fotos_del_readme` makes the
ones in `docs/img/` (at twice their size, with demo people and a fake chain).

## End to end

`punta` runs the real app (headless, driven through its accessibility labels: the `conductor` example of
`phunes-app`) and the real `phunes-mcp` against [Foundry](https://getfoundry.sh)'s `anvil`, which must be
on your `PATH` (nothing else: no browser, no node):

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

## Releases

There are no binaries: a release is a commit on `main` titled `Phunes X.Y.Z: …`. The version is
`VERSION_APP` in [`cliente/src/motor.rs`](../cliente/src/motor.rs) (the APK takes it from there too).
People update by pulling and building again.

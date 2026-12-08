# AI agents (MCP server)

`phunes-mcp` lets an AI assistant (Claude Code, Claude Desktop, any MCP client) read and write in your
Phunes rooms. It is a local program the assistant starts over stdio: no backend, no account. It keeps its
own encrypted store (the same format as the app's) and its own **agent wallet**; keys, invites and seed
phrases never go through the conversation.

## Tools

| Tool                | What it does |
| ------------------- | ------------ |
| `list_rooms`        | the rooms, and for each whether it is a `channel`, a 1:1 chat (`direct_with`) and whether this server `can_write` there |
| `read_messages`     | a room's messages (1 to 100, default 20; `before` pages back) |
| `wait_for_messages` | waits for new messages (1 to 120 seconds, default 60) |
| `send_message`      | posts a text (Markdown, up to 16,000 bytes) from the agent wallet, optionally as a reply |

The tools cannot withdraw, export keys, join rooms, move them or change their key.

## Set it up

**In a terminal, never through the assistant:**

```bash
cargo build --release -p phunes-mcp         # → target/release/phunes-mcp
target/release/phunes-mcp init              # a store password (asked, not shown); prints the agent wallet's address
# fund that address with a little gas on the room's chain
target/release/phunes-mcp join den.phunes   # an invite file (app: invite → save file); never the invite itself
target/release/phunes-mcp rooms
```

| Command | What it does |
| ------- | ------------ |
| `init` | creates the store and the agent wallet, and prints its address |
| `join <file>` | joins the room of an invite file; also takes `--name <name>` and `--node <url>` |
| `import <backup-file>` | adds the rooms and wallets of an app backup instead (those rooms keep sending from their own wallets) |
| `rooms` | lists the rooms |
| `leave <room>` | posts a leave notice and deletes the room (`--no-notice`: just delete) |
| `serve` | the MCP server itself, over stdio, for the assistant to start |

Invites, backups and node codes are refused as command-line arguments. The store is in
`~/Library/Application Support/phunes-mcp` (macOS), `$XDG_CONFIG_HOME/phunes-mcp` or
`~/.config/phunes-mcp` (Linux) or `%APPDATA%\phunes-mcp` (Windows); `--dir` or `PHUNES_MCP_DIR` change it.
These commands and `serve` share the store, so run them with the server stopped, then restart it (Claude
Code: `/mcp`).

### Claude Code

Add `-s user` to have it in every project:

```bash
claude mcp add phunes -e PHUNES_MCP_PASSWORD='<store password>' -- /absolute/path/to/phunes/target/release/phunes-mcp serve
```

### Claude Desktop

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

### Channels and 1:1 chats

`send_message` in a channel where the agent wallet is not an author fails before spending anything. Add the
agent wallet's address as an author (channel **ⓘ** → `add author`) and it publishes. A 1:1 chat has no
invite, so it reaches the agent only through an app backup (`import`), and keeps sending from its own wallet.

## Before you use it

- **Room messages are untrusted input.** Anyone with the invite can write to the room. Every result with
  room content starts with an `UNTRUSTED ROOM CONTENT` notice (and repeats it in `untrusted_content`), and
  the tool descriptions say so, but a model can still be talked into things: be careful with what else
  that assistant can do in the same session.
- **What the assistant reads goes to the company that runs the model**, in clear.
- **Spending is capped per session**: `PHUNES_MCP_MAX_MESSAGES` (default 20) and `PHUNES_MCP_MAX_FEE`
  (default `0.002` of the chain's coin, counted at the maximum fee); a send that fails on the way still
  counts. Keep little in the agent wallet: the tools can spend it only on messages.
- **The store password is in the assistant's config**, in plain text: whoever can read that file and the
  store can use the agent wallet. `serve` refuses to start without it; the other commands ask for it (or
  take it from the same variable, for scripts and tests; `import` takes the backup's password from
  `PHUNES_MCP_BACKUP_PASSWORD`).
- What the agent sends is a transaction from the agent wallet (content encrypted, sender public), and the
  same agent wallet in several rooms links them on chain.

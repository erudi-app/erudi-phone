# heyboss

Lets a coding agent reach its owner over iMessage, and get the replies as they arrive. Phone calls are planned.

An agent that needs a decision sends one message from its own Apple Account. The question stays open, with an hourly reminder, until you answer from your phone. Your answer lands in the agent's conversation and wakes it up.

```bash
heyboss send "SHOP: tests pass. Ship now or wait for your review?"   # opens a topic, reminded hourly
heyboss send --topic 3 "Monday's version."                           # follow-up
heyboss send --no-reply "It is live."                                # plain information
heyboss status                                                       # open topics, last message, health
heyboss close 3 / heyboss reopen 3
```

- **Event-driven.** The kernel wakes the service when Messages writes. Nothing polls the agent, nothing costs tokens while waiting.
- **Nothing gets lost.** An event comes back until it is marked `seen`. A message whose fate is unknown is never sent twice.
- **Voice messages** arrive as text, marked as an automatic transcript: made locally with Whisper, or Apple's when Whisper is not available. If the text takes more than 30 seconds, the message is announced first.
- **One permission, one program.** Only the background service gets Full Disk Access, not your terminal nor the agent. It lends that access to the commands named in its settings (`gate`, `model_lock`, `whisper-cli`), so only name programs you trust.

## Requirements

macOS 14 or newer, a second Apple Account signed in to Messages on this Mac, and `whisper-cli` (`brew install whisper-cpp`) with a model for voice messages.

## Install

```bash
cargo build --release
mkdir -p ~/.local/opt/heyboss && cp target/release/heyboss ~/.local/opt/heyboss/
scripts/sign.sh ~/.local/opt/heyboss/heyboss     # keeps permissions from one build to the next
ln -s ~/.local/opt/heyboss/heyboss ~/.local/bin/heyboss
heyboss install --chat-id N
```

Then allow `~/.local/opt/heyboss/heyboss` in System Settings > Privacy & Security > Full Disk Access. macOS asks once more, for Messages, at the first send.

To receive the messages in Claude Code, install the mod: `claude plugin marketplace add ./mod`, then `claude plugin install heyboss-inbox@heyboss`.

## Settings

`~/.config/heyboss/config.json`:

| Key | Meaning |
|---|---|
| `chat_id` | The conversation with you, as numbered in the Messages database |
| `reminder` | First line of a reminder |
| `gate` | Command run before anything is sent. Nothing leaves when it fails, freezes, prints nothing or prints `OFF` |
| `whisper_model`, `language` | Model file and spoken language for voice messages |
| `model_lock` | Command that takes a machine-wide lock before loading a model: `<command> acquire\|release heyboss` |

## Development

`cargo test` sends no real message. `src/core.rs` holds the behaviour and knows nothing about macOS; `src/imessage.rs` reads and sends; `src/service.rs` runs in the background.

# heyboss

Lets a coding agent reach its owner over iMessage or by phone (FaceTime Audio), and get the replies as they arrive.

An agent that needs a decision sends one message from its own Apple Account. The question stays open, with an hourly reminder, until you answer from your phone. Your answer lands in the agent's conversation and wakes it up.

```bash
heyboss send "SHOP: tests pass. Ship now or wait for your review?"   # opens a topic, reminded hourly
heyboss send --topic 3 "Monday's version."                           # follow-up
heyboss send --no-reply "It is live."                                # plain information
heyboss status                                                       # open topics, last message, health
heyboss close 3 / heyboss reopen 3
heyboss call "The migration failed. Shall I roll back?"               # rings, and says it once you have picked up
heyboss hangup                                                      # once the last sentence has been said
```

- **Event-driven.** The kernel wakes the service when Messages writes. Nothing polls the agent, nothing costs tokens while waiting.
- **Nothing gets lost.** An event comes back until it is marked `seen`. A message whose fate is unknown is never sent twice.
- **Voice messages** arrive as text, marked as an automatic transcript: made locally with Whisper, or Apple's when Whisper is not available. If the text takes more than 30 seconds, the message is announced first.
- **Phone calls** are real conversations: you can interrupt, hesitate, or ask it to wait. You can also call the agent. See [Phone calls](#phone-calls).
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

## Phone calls

The agent rings your iPhone from its own Apple Account. Your words are transcribed as you speak, reach the agent's conversation as an ordinary message, and its answer is spoken while it is being written.

What you need, on top of the above:

- [BlackHole](https://github.com/ExistentialAudio/BlackHole), both `blackhole-2ch` and `blackhole-16ch`, at 48 kHz. In FaceTime, the microphone is the 2-channel one and the output is the 16-channel one.
- Two more permissions for `~/.local/opt/heyboss/heyboss`: Accessibility, to press the call buttons, and Microphone.
- Your own keys, kept in the macOS keychain, never in a file: `security add-generic-password -a "$USER" -s heyboss-mistral -w` for listening, and the same with `heyboss-elevenlabs` for the voice. Both are optional: without them, Whisper listens and macOS speaks, slower and plainer.

If you share your screen or use AirPlay, allow notifications while doing so (System Settings > Notifications), or incoming calls stay invisible.

What leaves your Mac: your voice goes to Mistral while you speak, and the agent's sentences go to ElevenLabs. Silence is not sent. The answers themselves come from your agent, on your subscription.

| Key | Meaning |
|---|---|
| `mistral_ear` | Mistral model that listens, for instance `voxtral-mini-transcribe-realtime-3-1` |
| `vocabulary` | Names and words to recognise |
| `eleven_voice`, `eleven_model` | ElevenLabs voice |
| `mistral_voice`, `mac_voice` | A Mistral or macOS voice instead. The macOS one also takes over when a service fails |
| `voice_speed`, `voice_pitch` | 1.3 is faster, 0.93 slightly deeper |
| `answer_in` | Language of the answers, such as `English`. By default, the one you speak |
| `call_model` | Claude model used during calls only. A fast one makes the conversation more natural |
| `thinking_words`, `listening_words` | Short takes said while the agent prepares its answer, after a question or anything else. With ElevenLabs, `[quick breath in] Uh, so...` is a real breath |
| `fillers` | Said when an answer takes very long |
| `away_words` | When you have asked the agent to wait: said after a minute, then before hanging up a minute later |
| `answer_calls_from` | Your name exactly as FaceTime shows it. Only that caller is picked up, and only for audio. Nobody is when it is missing |
| `greeting` | Said at once when you call |
| `record_calls` | Keeps your side of the calls on disk. Off by default |

A long conversation makes the agent slower to answer. With the mod's option `compact_at`, its session is compacted when idle and that full, in percent: 20 works well with a context window of a million tokens.

## Development

`cargo test` sends no real message, and `claude plugin test mod/heyboss-inbox` checks the mod. `src/core.rs` holds the behaviour and knows nothing about macOS; `src/imessage.rs` reads and sends; `src/service.rs` runs in the background.

# Contributing

Thank you for helping. Bug reports from a fresh install are as useful as code.

## Build and test

```bash
cargo test                               # sends nothing, calls nobody
claude plugin test connectors/claude-code     # the Claude Code plugin
scripts/install.sh                       # builds, signs, and restarts the service
```

You need neither a second Apple Account nor BlackHole for the tests. Those marked `#[ignore]` use real services with your own keys.

Who talks when is decided in `src/conversation.rs`, without audio or network, so a problem heard on a call can almost always be written as a test first. [How it works](docs/architecture.md) shows where everything is.

## Good places to start

### Add a language

Erudi Phone finds FaceTime's buttons by their labels, in English and French so far. Add yours to `HANG_UP`, `CALL`, `ACCEPT` and `DECLINE` in `src/call.rs`, and the words that follow the caller's name in `is_from`. For how people say "ok" or "stop", see `only_listening` and `wants_silence` in `src/conversation.rs`.

### Add a voice

A variant of `Voice` in `src/speaker.rs` that calls `sound` with 48 kHz samples as they arrive. The rest follows: cutting into sentences, speed, interruptions, fallback.

### Add another agent

`erudi-phone listen` prints one JSON event per line, `erudi-phone seen` acknowledges it, and `erudi-phone speak` reads the answer during a call. The Claude Code plugin is about 200 lines around those three.

## Pull requests

- One subject per pull request, with a test when behaviour changes.
- Commit messages like `fix(call): what changed`.
- For calls, say what you tried on a real phone, and on which macOS version.
- No personal data in tests or logs: `+33600000000` and `Owner` will do.
- MIT-compatible dependencies only.

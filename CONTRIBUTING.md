# Contributing

Thank you for helping. Bug reports from a fresh install are as useful as code.

## Build and test

```bash
cargo test                               # sends nothing, calls nobody
claude plugin test connectors/claude-code     # the Claude Code plugin
scripts/install.sh --build               # builds, signs, and restarts the service
```

You need neither a second Apple Account nor BlackHole for the tests. Those marked `#[ignore]` use real services with your own keys.

Who talks when is decided in `src/conversation.rs`, without audio or network, so a problem heard on a call can almost always be written as a test first. [How it works](docs/architecture.md) shows where everything is.

## Good places to start

### Add a language

Erudi Phone finds FaceTime's buttons by their labels, in English and French so far. Add yours to `HANG_UP`, `CALL`, `ACCEPT` and `DECLINE` in `src/call.rs`, and the words that follow the caller's name in `is_from`. For how people say "ok" or "stop", see `only_listening` and `wants_silence` in `src/conversation.rs`.

### Add a voice

A variant of `Voice` in `src/speaker.rs` that calls `sound` with 48 kHz samples as they arrive. The rest follows: cutting into sentences, speed, interruptions, fallback.

### Add another agent

[Connectors](docs/connectors.md) explains the few lines of JSON to exchange. The Claude Code one is about 200 lines of TypeScript, the Codex one about 350 lines of Rust, tests aside.

### Add a check

Something was missing on your Mac, and it took you a while to find out? Add it to `src/check.rs`, with the exact steps to repair it.

### Make the wait sound better

Between your last word and the first one of the agent, a breath and a small sound fill the silence. They could be much better: see the [issues for a first contribution](https://github.com/erudi-app/erudi-phone/labels/good%20first%20issue).

## Pull requests

- `main` only changes through pull requests, and the tests must pass. Yours will be merged as one commit.
- One subject per pull request, with a test when behaviour changes.
- Commit messages like `fix(call): what changed`.
- For calls, say what you tried on a real phone, and on which macOS version.
- No personal data in tests or logs: `+33600000000` and `Owner` will do.
- MIT-compatible dependencies only.

## Releases

For maintainers. A version is a tag, and everything that goes with it is already on `main` when the tag is made: people read the README of the version they install.

1. **One pull request prepares it**: the version in `Cargo.toml`, `Cargo.lock` and `connectors/claude-code/.claude-plugin/plugin.json`, the date in the [changelog](CHANGELOG.md), the roadmap, and the installation instructions (README, `references/setup.md` in the skill, `docs/install.md`, `docs/calls.md`) if they change.
2. **Rehearse** from `main`: Actions > Release > Run workflow. It builds, signs and notarizes like the real one, and releases nothing. Download the result, run `scripts/install.test.sh <its folder>`, and try it on a Mac: messages, a call each way, `erudi-phone check`.
3. **Tag**: `git tag v1.2.3 && git push origin v1.2.3`. Tags cannot be moved or deleted. A mistake means a new version.
4. **Publish the draft** that the workflow prepared, once its notes say what changes for the reader. From then on, every Mac installs it within a day: there is no taking it back, only a higher version.

The plugin is updated only when its version changes, so a change to the skill or the plugin reaches people with the next release, not before.

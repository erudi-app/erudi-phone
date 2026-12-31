# Changelog

Versions follow [Semantic Versioning](https://semver.org). Before 1.0, a minor version may change settings; the notes say so.

## 0.7.1 - 2026-12-31

The first version that arrives by itself. Nothing changes in use: it proves that updates work, and brings a library up to date.

## 0.7.0 - 2026-12-31

### Added

- **Nothing to build any more**: the program is signed, checked by Apple, and downloaded by `scripts/install.sh`. It runs on Apple silicon and Intel. If you built it before, macOS asks for its permissions once more. `--build` still builds it.
- **It updates itself** once a day: only a program signed by Erudi, never during a call, and the version before comes back if the new one does not stay up. `erudi-phone update` does it now, `automatic_updates` turns it off.
- `erudi-phone check` goes through everything messages and calls need, repairs what it can, and says what to do about the rest. The service also checks by itself, and tells the agent (`needs_attention`).
- `erudi-phone check` says when voice messages cannot be turned into text, and how to install Whisper.
- A connector for Codex: `erudi-phone connect codex`.
- A guide to [write a connector](docs/connectors.md). Every line that concerns the agent now carries the `prompt` to give it.

### Changed

- Your agent installs everything with you, from the second Apple Account to the first call: the skill knows [how](connectors/claude-code/skills/erudi-phone/references/setup.md). Claude Code and Codex now share that skill. Three lines to paste in Terminal start it. The guides start from nothing too, say what does not change on your Mac, and cover what stopped us on a new one.

### Fixed

- Calls stopped working after a restart of the Mac, because macOS hid the buttons of FaceTime. They are shown again by themselves. [What this changes on your Mac](docs/privacy.md#what-erudi-phone-can-access).
- A voicemail that picks up is no longer taken for the owner: Erudi Phone hangs up at once, and says so (`voicemail` in `call_ended`). French and English.
- Adding a setting by hand could make the configuration unreadable: only what you set is written in it now.
- An owner's email address with a hyphen was not recognised.
- Your notes to yourself, from before the agent had its own account, could be taken for the conversation with the agent, and your answers were lost. A Mac that has already recorded the wrong conversation needs `erudi-phone install --owner <your number or address>` once.
- `erudi-phone check` no longer reports a missing agent while its connector is coming back.
- A voice whose key is missing no longer makes the call fail: the macOS voice speaks instead.

## 0.5.0 - 2026-12-31

First release under the name Erudi Phone. It was called heyboss.

### Added

- iMessage: questions that stay open with a reminder about every hour, answers by text, voice message or reaction.
- Phone calls over FaceTime Audio, both ways, with interruptions, hesitations and a way to ask the agent to wait.
- A Claude Code connector, installed as a plugin.
- Listening with Whisper on the Mac, or Mistral. Speaking with the macOS voice, ElevenLabs or Mistral.

### Known limits

- FaceTime in English has not been tried on a real call.
- To be built from source, with Rust.

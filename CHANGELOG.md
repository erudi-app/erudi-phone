# Changelog

Versions follow [Semantic Versioning](https://semver.org). Before 1.0, a minor version may change settings; the notes say so.

## 0.6.0 - 2026-12-31

### Added

- `erudi-phone check` goes through everything messages and calls need, repairs what it can, and says what to do about the rest. The service also checks by itself, and tells the agent (`needs_attention`).
- A connector for Codex: `erudi-phone connect codex`.
- A guide to [write a connector](docs/connectors.md). Every line that concerns the agent now carries the `prompt` to give it.

### Fixed

- Calls stopped working after a restart of the Mac, because macOS hid the buttons of FaceTime. They are shown again by themselves. [What this changes on your Mac](docs/privacy.md#what-erudi-phone-can-access).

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

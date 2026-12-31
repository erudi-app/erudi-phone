# Changelog

Versions follow [Semantic Versioning](https://semver.org). Before 1.0, a minor version may change settings; the notes say so.

## Unreleased

### Added

- `keep_session`: the session that receives your messages opens again by itself when it is closed, and after a restart of the Mac. `reopen_others` does the same for the others after a restart.
- A guide for your agent to become [an assistant that is always there](connectors/claude-code/skills/erudi-phone/references/assistant.md), with a role that you write together.

## 0.6.0 - 2026-12-31

### Added

- `erudi-phone check` goes through everything messages and calls need, repairs what it can, and says what to do about the rest. The service also checks by itself, and tells the agent (`needs_attention`).
- A connector for Codex: `erudi-phone connect codex`.
- A guide to [write a connector](docs/connectors.md). Every line that concerns the agent now carries the `prompt` to give it.

### Changed

- Your agent installs everything with you, from the second Apple Account to the first call: the skill knows [how](connectors/claude-code/skills/erudi-phone/references/setup.md). Claude Code and Codex now share that skill. The guide starts from nothing too, and says what does not change on your Mac.

### Fixed

- Calls stopped working after a restart of the Mac, because macOS hid the buttons of FaceTime. They are shown again by themselves. [What this changes on your Mac](docs/privacy.md#what-erudi-phone-can-access).
- Adding a setting by hand could make the configuration unreadable: only what you set is written in it now.
- An owner's email address with a hyphen was not recognised.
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

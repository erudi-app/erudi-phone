<h1 align="center">Erudi Phone</h1>
<p align="center"><b>Your coding agent texts and calls your iPhone when it needs you.</b></p>
<p align="center">
  <a href="https://github.com/erudi-app/erudi-phone/releases"><img alt="Latest release" src="https://img.shields.io/github/v/release/erudi-app/erudi-phone?label=release"></a>
  <a href="https://github.com/erudi-app/erudi-phone/actions/workflows/ci.yml"><img alt="Tests" src="https://github.com/erudi-app/erudi-phone/actions/workflows/ci.yml/badge.svg"></a>
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-green"></a>
  <img alt="macOS" src="https://img.shields.io/badge/platform-macOS-lightgrey">
</p>
<p align="center">
  <a href="#install">Install</a> ·
  <a href="#use-it">Use it</a> ·
  <a href="#documentation">Documentation</a> ·
  <a href="ROADMAP.md">Roadmap</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

You leave a long task running and walk away. Ten minutes later the agent has a question, and it sits there until you come back.

With Erudi Phone, it sends you an iMessage. If it is urgent, your phone rings, and you talk it through:

> **Agent:** The staging migration failed. Shall I roll back?<br>
> **You:** Wait, which table?<br>
> **Agent:** Orders. A column is missing, so nothing was written.<br>
> **You:** Then roll back, and send me a message when it's done.

*(An example of what a call sounds like.)*

The voice on the phone is **the very session that is doing the work**, with everything it already knows. It is not a second assistant that has to be briefed.

- **Real phone calls.** FaceTime Audio, both ways: it calls you, or you call it. Cut it off, hesitate, ask it to hold on.
- **iMessage that doesn't get lost.** A question stays open, with a reminder about every hour, until you answer by text, voice message or 👍.
- **Your answer wakes the agent up.** Nothing polls it, so waiting costs no tokens.
- **No phone number to rent, no server, no app to install.** Your Mac, your iPhone and a second Apple Account.

Works with [Claude Code](https://code.claude.com) and [Codex](connectors/codex). The program itself knows nothing about any agent: each one gets a small connector, and [a short guide](docs/connectors.md) explains how to write another. Sending messages works from anything that can run a command.

## Install

You need:

- a Mac with macOS 14 or newer (tested on macOS 26), and [Rust](https://rustup.rs) 1.95 or newer;
- **a second Apple Account** for the agent. Messages and FaceTime on this Mac will use it instead of yours, so a Mac you keep for your agents is ideal. Your iPhone keeps your own account.

Sign in to Messages with the agent's account, then exchange one iMessage each way with your iPhone.

**1. The program**

```bash
git clone https://github.com/erudi-app/erudi-phone && cd erudi-phone
scripts/install.sh "+15551234567"     # your own number, with its country code
```

It is built on your Mac. Then, in System Settings > Privacy & Security > **Full Disk Access**, click +, press ⇧⌘G, and paste `~/.local/opt/erudi-phone/erudi-phone`. Then see whether anything is missing:

```bash
erudi-phone check
```

It goes through everything messages and calls need, repairs what it can, and says what to do about the rest.

Send a first message while you are at the Mac, because macOS asks once whether Erudi Phone may control Messages:

```bash
erudi-phone send --no-reply "Hello from your Mac."
```

**2. Your agent**

For Codex, follow [its connector](connectors/codex). For Claude Code, install the plugin:

```
/plugin install erudi-phone --marketplace erudi-app/erudi-phone
```

Restart Claude Code, name the session that should receive your answers with `/rename main`, and send it any message. You can choose another name in the plugin's options. This needs Claude Code 2.1.275 or newer.

**3. Phone calls** take ten more minutes: two virtual audio devices, two permissions, and something to listen with. Follow [Set up phone calls](docs/calls.md).

## Use it

Ask your agent, in your own words: *"Message me if you need a decision"*, *"Call me when the tests are done"*. Or from a terminal:

```bash
erudi-phone send "SHOP: tests pass. Ship now or wait for your review?"   # opens a topic, reminded hourly
erudi-phone send --topic 3 "Monday's version."                           # follow-up
erudi-phone send --no-reply "It is live."                                # plain information
erudi-phone call "The migration failed. Shall I roll back?"              # rings, and says it once you have picked up and spoken
erudi-phone check                                                        # is everything there? repairs what it can
erudi-phone status                                                       # open topics
erudi-phone close 3                                                      # settled, no more reminders
```

## What leaves your Mac

Nothing beyond Apple and your agent, unless you choose otherwise: Whisper listens, once you have installed it, and macOS speaks. That is slower and plainer, so you can bring your own keys for [Mistral](docs/calls.md#better-ears-and-a-better-voice) (listening) and ElevenLabs (voice). Your voice then goes to Mistral during calls, and the agent's sentences go to ElevenLabs. In our calls that cost between 2 and 13 cents each.

Erudi Phone can read your Messages database, which is a lot to ask. It reads one conversation, only picks up calls from the name you set, and has no telemetry. [Privacy and security](docs/privacy.md) says exactly what it sees, and what it cannot protect you from.

## Documentation

| | |
|---|---|
| [Set up phone calls](docs/calls.md) | Audio devices, permissions, voices, and what to do when it stays silent |
| [Configuration](docs/configuration.md) | Every setting, and what we recommend |
| [Connectors](docs/connectors.md) | Connect another agent |
| [How it works](docs/architecture.md) | From your voice to the agent and back |
| [Design choices](docs/decisions.md) | Why Rust, why FaceTime, why the same session, and what we tried and dropped |
| [Performance](docs/performance.md) | What makes an answer fast or slow, with our measurements |
| [Privacy and security](docs/privacy.md) | What is read, stored and sent, and who can reach your agent |

## Good to know

- macOS only. Erudi Phone presses FaceTime's buttons by name: French is tested, English is there but has not been tried on a real call yet. [Adding a language](CONTRIBUTING.md#add-a-language) is a small change.
- Your Mac must be awake. Calls with a locked screen have not been tested.
- To remove it: `erudi-phone uninstall` stops the service and keeps the history. Then delete `~/.local/opt/erudi-phone`, `~/.local/state/erudi-phone`, `~/.config/erudi-phone` and `~/.config/erudi-phone-signing`.
- It uses Messages and FaceTime the way you would, on an account of your own. Apple may limit an account that sends too much; Erudi Phone stops by itself when something looks like a loop.

## Other projects

[call-me](https://github.com/ZeframLou/call-me) rings a real phone number through Twilio or Telnyx: pick it if you are not on a Mac. [mac-picks-up](https://github.com/kakarot0105/mac-picks-up) also uses FaceTime, with a separate voice assistant that drives Claude Code. Erudi Phone keeps you in the session itself, and adds iMessage.

## Part of Erudi

Erudi Phone is made by [Erudi](https://www.erudi.app), the sovereign, open source AI workspace. **[Erudi Desktop](https://github.com/erudi-app/erudi)** is its app for macOS, Windows and Linux: it runs open models on your own computer and lets you chat with them and with your documents. A connector between the two is on the [roadmap](ROADMAP.md).

## Contribute

New FaceTime languages, other voices, other agents: [CONTRIBUTING.md](CONTRIBUTING.md) says where each one plugs in. Most of the code can be tested without a phone. If the install breaks on your Mac, that is worth [an issue](https://github.com/erudi-app/erudi-phone/issues) too.

If Erudi Phone saved you a trip back to your desk, a ⭐ helps others find it.

[MIT](LICENSE)

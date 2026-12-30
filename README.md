<h1 align="center">heyboss</h1>
<p align="center"><b>Your coding agent calls your iPhone when it needs you.</b></p>
<p align="center">
  <a href="LICENSE"><img alt="MIT license" src="https://img.shields.io/badge/license-MIT-blue"></a>
  <img alt="macOS" src="https://img.shields.io/badge/platform-macOS-lightgrey">
  <img alt="Written in Rust" src="https://img.shields.io/badge/written%20in-Rust-orange">
</p>
<p align="center">
  <a href="#install">Install</a> ·
  <a href="#use-it">Use it</a> ·
  <a href="#documentation">Documentation</a> ·
  <a href="CONTRIBUTING.md">Contribute</a>
</p>

You leave a long task running and walk away. Ten minutes later the agent has a question, and it sits there until you come back.

With heyboss, it sends you an iMessage. If it is urgent, your phone rings, and you talk it through:

> **Agent:** The staging migration failed. Shall I roll back?
> **You:** Wait, which table?
> **Agent:** Orders. A column is missing, so nothing was written.
> **You:** Then roll back, and send me a message when it's done.

*(An example of what a call sounds like.)*

The voice on the phone is **the very session that is doing the work**, with everything it already knows. It is not a second assistant that has to be briefed.

- **Real phone calls.** FaceTime Audio, both ways: it calls you, or you call it. Cut it off, hesitate, ask it to hold on.
- **iMessage that doesn't get lost.** A question stays open, with a reminder every hour, until you answer by text, voice message or 👍.
- **Your answer wakes the agent up.** Nothing polls it, so waiting costs no tokens.
- **No phone number to rent, no server, no app to install.** Your Mac, your iPhone and a second Apple Account.

Made for [Claude Code](https://code.claude.com). iMessage works with anything that can run a command.

## Install

You need a Mac with macOS 14 or newer (tested on macOS 26), [Rust](https://rustup.rs), and **a second Apple Account** for the agent, signed in to Messages on that Mac. Exchange one iMessage each way between that account and your iPhone first.

**1. The program**

```bash
git clone https://github.com/rayanhanader/heyboss && cd heyboss
scripts/install.sh "+15551234567"     # your own number, with its country code
```

It is built on your Mac. Then allow `~/.local/opt/heyboss/heyboss` under System Settings > Privacy & Security > **Full Disk Access**. `heyboss status` should say `"receiving":true`.

**2. The Claude Code plugin**

```
/plugin install heyboss-inbox --marketplace rayanhanader/heyboss
```

Name the session that should receive your answers with `/rename main`, or choose another name in the plugin's options.

**3. Phone calls** take ten more minutes: two virtual audio devices and one permission. Follow [Set up phone calls](docs/calls.md).

## Use it

Ask your agent, in your own words: *"Message me if you need a decision"*, *"Call me when the tests are done"*. Or from a terminal:

```bash
heyboss send "SHOP: tests pass. Ship now or wait for your review?"   # opens a topic, reminded hourly
heyboss send --topic 3 "Monday's version."                           # follow-up
heyboss send --no-reply "It is live."                                # plain information
heyboss call "The migration failed. Shall I roll back?"              # rings, and says it once you have picked up
heyboss status                                                       # open topics, health
heyboss close 3                                                      # settled, no more reminders
```

## What leaves your Mac

Nothing beyond Apple and your agent, by default: Whisper listens and macOS speaks. That is slower and plainer, so you can bring your own keys for [Mistral](docs/calls.md#better-ears-and-a-better-voice) (listening) and ElevenLabs (voice). Your voice then goes to Mistral during calls, and the agent's sentences go to ElevenLabs. In our calls that cost between 2 and 13 cents each.

heyboss can read your Messages database, which is a lot to ask. It reads one conversation, only picks up calls from the name you set, and has no telemetry. See [Privacy and security](docs/privacy.md).

## Documentation

| | |
|---|---|
| [Set up phone calls](docs/calls.md) | Audio devices, permissions, voices, and what to do when it stays silent |
| [Configuration](docs/configuration.md) | Every setting, and what we recommend |
| [How it works](docs/architecture.md) | From your voice to the agent and back |
| [Design choices](docs/decisions.md) | Why Rust, why FaceTime, why the same session, and what we tried and dropped |
| [Performance](docs/performance.md) | What makes an answer fast or slow, with our measurements |
| [Privacy and security](docs/privacy.md) | What is read, stored and sent, and who can reach your agent |

## Good to know

- macOS only, and FaceTime must be in English or French: heyboss presses its buttons by name. [Adding a language](CONTRIBUTING.md#add-a-language) is a two-line change.
- Your Mac must be awake. Calls with a locked screen have not been tested.
- It uses Messages and FaceTime the way you would, on an account of your own. Apple may limit an account that sends too much; heyboss stops by itself when something looks like a loop.

## Other projects

[call-me](https://github.com/ZeframLou/call-me) rings a real phone number through Twilio or Telnyx: pick it if you are not on a Mac. [mac-picks-up](https://github.com/kakarot0105/mac-picks-up) also uses FaceTime, with a separate voice assistant that drives Claude Code. heyboss keeps you in the session itself, and adds iMessage.

## Contribute

New FaceTime languages, other voices, other agents: [CONTRIBUTING.md](CONTRIBUTING.md) says where each one plugs in. Most of the code can be tested without a phone. If the install breaks on your Mac, that is worth [an issue](https://github.com/rayanhanader/heyboss/issues) too.

If heyboss saved you a trip back to your desk, a ⭐ helps others find it.

[MIT](LICENSE)

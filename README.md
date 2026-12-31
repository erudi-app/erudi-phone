<h1 align="center">Erudi Phone</h1>
<p align="center"><b>Your coding agent can work for hours. Until it has a question, and you are not there.</b><br>
Erudi Phone lets it text you, call you, and get back to work.</p>

<p align="center"><img src="docs/assets/hero.svg" alt="A terminal where an agent has been waiting for an answer since 14:02, and the iPhone of its owner, ringing: the agent is calling." width="900"></p>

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

## The three hours you lose

You give your agent a long task, and you leave. Twenty minutes later it needs one word from you: *roll back, or wait?* Nobody answers. You come back at the end of the afternoon to a cursor, blinking under a question.

The agent was not slow. **You were the bottleneck, and nobody told you.** A notification does not fix that: it is one more among fifty, and you still have to walk back to the keyboard to answer it.

With Erudi Phone, the question comes to you, and you settle it from where you are:

| | Before | With Erudi Phone |
|---|---|---|
| **At lunch** | The question waits for you | An iMessage. You reply "ship it", and it ships |
| **Hands full** | You find out tonight | You answer with a voice message |
| **It is urgent** | You find out tomorrow | Your phone rings, and you talk it through |

## You talk to the agent that did the work

> **Agent:** The staging migration failed. Shall I roll back?<br>
> **You:** Wait, which table?<br>
> **Agent:** Orders. A column is missing, so nothing was written.<br>
> **You:** Then roll back, and send me a message when it's done.

*(An example of what a call sounds like.)*

It can answer "which table?" because it is **the very session that is doing the work**, not a second assistant reading you a summary. You hang up, and it carries on with what you said.

- **Calls that feel like calls.** Cut it off, hesitate, ask it to hold on. You can also call it, from anywhere.
- **Questions that do not get lost.** Each one stays open, with a reminder about every hour, until you answer by text, voice message or 👍.
- **Nothing to pay while it waits.** Your answer wakes the agent up, so waiting costs no tokens.
- **No phone number to rent, no server, no app to install.** Your Mac, your iPhone and a second Apple Account.

Works with [Claude Code](https://code.claude.com) and [Codex](connectors/codex), and [a short guide](docs/connectors.md) explains how to connect another agent. Sending messages works from anything that can run a command.

## Install

You need [Claude Code](https://code.claude.com) 2.1.275 or newer, already signed in. Paste this in Terminal, on the Mac. Claude Code opens, and does the rest with you:

```bash
claude plugin marketplace add erudi-app/erudi-phone &&
claude plugin install erudi-phone@erudi &&
mkdir -p ~/assistant && cd ~/assistant && claude --name main "Set up Erudi Phone with me"
```

If macOS offers to install its command line tools, accept, then paste it again. That session is the one your iPhone talks to. It has a folder of its own because Claude Code asks for your trust each time it starts in your home folder.

<details><summary>In Codex</summary>

```
$skill-installer install https://github.com/erudi-app/erudi-phone/tree/main/connectors/claude-code/skills/erudi-phone
Set up Erudi Phone with me
```

It is the same skill for both.

</details>

It does most of the work, and tells you exactly what to click for the rest: passwords, codes, Apple's terms and macOS permissions stay yours.

**What people ask before they start:**

- **Do I have to change the iCloud account of my Mac? No.** You sign in to the agent's account in two apps only, Messages and FaceTime. Your files, photos and App Store keep your own account.
- **And my own messages?** They stay on your iPhone. On this Mac, Messages and FaceTime show the agent's conversations instead of yours, so a Mac you keep for your agents is ideal.
- **Which number or address goes where?** The agent's account has its own email address, and that is what you see on your iPhone. The program needs *yours*: the number or address your iPhone sends iMessages from, in Settings > Apps > Messages > Send & Receive.
- **What does it cost?** Nothing, with the voice of macOS, which sounds like a robot. Better voices need your own ElevenLabs or Mistral key.

**Rather do it yourself?** [Install by hand](docs/install.md), then [set up phone calls](docs/calls.md).

### Keep the Mac awake

Your agent can only reach you while its Mac is awake. Plugged in, lid open, no automatic lock is ideal. Would you rather close your MacBook? [awake](https://github.com/rayanhanader/awake) keeps it working: `awake on` when you leave, `awake off` when you are back.

### Updates

Nothing to do. Once a day, Erudi Phone looks for a new version, checks that Erudi signed it, and installs it, never during a call. If the new one does not stay up, the one before comes back. Claude Code does the same for the plugin once you allow it: `/plugin`, **Marketplaces**, `erudi`, enable auto-update. To update the program now: `erudi-phone update`. To decide yourself: [`automatic_updates`](docs/configuration.md#updates).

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
| [Setup, for your agent](connectors/claude-code/skills/erudi-phone/references/setup.md) | What it follows to install everything with you |
| [Install by hand](docs/install.md) | Every step, without an agent |
| [Set up phone calls](docs/calls.md) | Audio devices, permissions, voices, and what to do when it stays silent |
| [Configuration](docs/configuration.md) | Every setting, and what we recommend |
| [Connectors](docs/connectors.md) | Connect another agent |
| [How it works](docs/architecture.md) | From your voice to the agent and back |
| [Design choices](docs/decisions.md) | Why Rust, why FaceTime, why the same session, and what we tried and dropped |
| [Performance](docs/performance.md) | What makes an answer fast or slow, with our measurements |
| [Privacy and security](docs/privacy.md) | What is read, stored and sent, and who can reach your agent |

## Good to know

- macOS only. Erudi Phone presses FaceTime's buttons by name: French is tested, English is there but has not been tried on a real call yet. [Adding a language](CONTRIBUTING.md#add-a-language) is a small change.
- Calls have not been tested with a locked screen or a closed lid.
- To remove it: `erudi-phone uninstall` stops the service and keeps the history. Then delete `~/.local/opt/erudi-phone`, `~/.local/state/erudi-phone`, `~/.config/erudi-phone` and `~/.config/erudi-phone-signing`.
- It uses Messages and FaceTime the way you would, on an account of your own. Apple may limit an account that sends too much; Erudi Phone stops by itself when something looks like a loop.

## Other projects

[call-me](https://github.com/ZeframLou/call-me) rings a real phone number through Twilio or Telnyx: pick it if you are not on a Mac. [mac-picks-up](https://github.com/kakarot0105/mac-picks-up) also uses FaceTime, with a separate voice assistant that drives Claude Code. Erudi Phone keeps you in the session itself, and adds iMessage.

## Part of Erudi

Erudi Phone is made by [Erudi](https://www.erudi.app), the ultimate open source AI workspace. **[Erudi Desktop](https://github.com/erudi-app/erudi)** is its app for macOS, Windows and Linux: it runs open models on your own computer and lets you chat with them and with your documents. A connector between the two is on the [roadmap](ROADMAP.md).

## Contribute

New FaceTime languages, other voices, other agents: [CONTRIBUTING.md](CONTRIBUTING.md) says where each one plugs in. Most of the code can be tested without a phone. If the install breaks on your Mac, that is worth [an issue](https://github.com/erudi-app/erudi-phone/issues) too.

If Erudi Phone saved you a trip back to your desk, a ⭐ helps others find it.

[MIT](LICENSE)

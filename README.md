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

**Let your agent do it.** Paste this into Claude Code or Codex, on the Mac:

```
Set up Erudi Phone on this Mac. Read https://github.com/erudi-app/erudi-phone#install
and docs/calls.md in the repository, then go step by step, messages first, calls next.
Run every command you can. Stop at what only I can do, tell me exactly where to click,
and wait for me. Never ask me for a password or a key in this conversation.
Finish with "erudi-phone check" and a real message to my iPhone.
```

Only you can create the agent's Apple Account, sign in, grant the macOS permissions, type your passwords and keys, and restart your agent. Your agent does the rest.

**Or do it yourself.** You need a Mac with macOS 14 or newer (tested on macOS 26), an iPhone, and two tools to build the program:

- Apple's command line tools: run `xcode-select --install`, then click Install;
- [Rust](https://rustup.rs) 1.95 or newer. Open a new terminal once it is installed.

### 1. An Apple Account for your agent

Your agent needs its own account, as a colleague would. That is how it can write to you and ring you. It is free.

1. **Create it** on [account.apple.com](https://account.apple.com) > Create Your Apple Account. Use an email address that has no Apple Account yet. Apple also asks for a phone number, to verify it is you: yours will do.
2. **Messages, on the Mac.** If your own account is there, sign out first: Messages > Settings > iMessage > Sign Out. Then sign in with the agent's account.
3. **FaceTime, on the Mac**, for phone calls. The same: FaceTime > Settings > General > Sign Out, then sign in with the agent's account.
4. **Say hello.** From your iPhone, send an iMessage to the agent's address, and answer it from the Mac. Both bubbles must be blue. Save that address as a contact on your iPhone, so that you see who is calling.

Your iPhone keeps your own account. On this Mac, Messages and FaceTime now belong to the agent and no longer show your own conversations, so a Mac you keep for your agents is ideal.

### 2. The program

```bash
git clone https://github.com/erudi-app/erudi-phone && cd erudi-phone
scripts/install.sh "+15551234567"     # your own number, with its country code
```

If your iPhone sends iMessages from an email address, give that address instead: it is the one you saw on the Mac in step 1.

It is built on your Mac. Then, in System Settings > Privacy & Security > **Full Disk Access**, click +, press ⇧⌘G, paste `~/.local/opt/erudi-phone/erudi-phone`, and switch it on. This lets it read your answers. Apply it, and send a first message while you are at the Mac, because macOS asks once whether Erudi Phone may control Messages:

```bash
erudi-phone install
erudi-phone send --no-reply "Hello from your Mac."
```

`command not found`? Run `echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc`, then open a new terminal.

### 3. Your agent

**Claude Code** (2.1.275 or newer). The plugin brings the connection and the skill that teaches your agent when to write and when to call:

```bash
claude plugin marketplace add erudi-app/erudi-phone
claude plugin install erudi-phone@erudi
```

Quit Claude Code, come back to the same conversation with `claude --continue`, name it with `/rename main`, and send it any message. That session now receives your answers. You can choose another name in the plugin's options.

**Codex** (0.173 or newer). Name the session with `/rename main`, then, from your copy of this repository:

```bash
mkdir -p ~/.codex/skills && cp -r connectors/codex/skills/erudi-phone ~/.codex/skills/
erudi-phone connect codex --session main     # in another terminal, keep it running
```

[More about Codex](connectors/codex). **Another agent**: [a short guide](docs/connectors.md).

### 4. See that it works

```bash
erudi-phone check
```

It goes through what messages need, and calls once you have set them up. It repairs what it can, and says what to do about the rest. When it is happy, tell your agent: *"Send me a message, and wait for my answer."* Reply from your iPhone: the answer appears in the session.

### 5. Phone calls

Ten more minutes: two virtual audio devices, two permissions, and something to listen with. Follow [Set up phone calls](docs/calls.md).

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

Erudi Phone is made by [Erudi](https://www.erudi.app), the ultimate open source AI workspace. **[Erudi Desktop](https://github.com/erudi-app/erudi)** is its app for macOS, Windows and Linux: it runs open models on your own computer and lets you chat with them and with your documents. A connector between the two is on the [roadmap](ROADMAP.md).

## Contribute

New FaceTime languages, other voices, other agents: [CONTRIBUTING.md](CONTRIBUTING.md) says where each one plugs in. Most of the code can be tested without a phone. If the install breaks on your Mac, that is worth [an issue](https://github.com/erudi-app/erudi-phone/issues) too.

If Erudi Phone saved you a trip back to your desk, a ⭐ helps others find it.

[MIT](LICENSE)

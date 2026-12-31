# Design choices

What we chose, why, and what we dropped.

## The session itself answers the phone

Most voice agents put a fast speech model on the line and give it a summary of the work. It answers quickly, and knows little. We wanted to ask "which file?" and get the real answer, so your words go to the working session as a normal prompt, and its text is read aloud. It also runs on the plan you already pay for.

The price is latency: a coding session is slower than a speech model. Much of the work in `conversation.rs` is about making that wait feel natural. See [Performance](performance.md).

## FaceTime rather than a phone number

No number to rent, no public server for webhooks, no per-minute fee, and the call arrives like any other. Macs have no public API for it, so Erudi Phone reads FaceTime's banner through Accessibility and presses its buttons. That is the most fragile part, and it lives in one file. It also ties us to macOS and to the languages we know the buttons in.

## A second Apple Account

The agent writes to you from its own address, so its messages are easy to tell apart, can have their own ringtone, and your replies cannot be confused with notes to yourself.

## Rust

The first version was a Python script. We rewrote it for three reasons:

- **Permissions.** macOS grants Full Disk Access to a program. For a script, that means its interpreter, and so every Python script on the Mac. Here it is granted to one signed program. That narrows it, without being [a wall](privacy.md#what-erudi-phone-can-access).
- **Sound.** The audio callback has a few milliseconds each time. No garbage collector, and data races are caught by the compiler.
- **One file to install,** with nothing to keep in step around it.

The plugin is TypeScript, because that is what Claude Code loads.

## Transcription while you speak

Whisper gives good text, but only starts once you have stopped. Mistral's live model has the text about 0.2 s after the pause, against 0.6 to 0.7 s for Whisper. So Mistral is the option for calls, and Whisper stays the default because it needs no account and no network. Voice messages always stay on the Mac.

## A real voice detector

Volume alone took taps, street noise and the ringing tone for speech. [earshot](https://crates.io/crates/earshot), a small neural detector in pure Rust, tells them apart. A much fainter voice than yours is taken for somebody behind you.

## Breaths rather than "let me think"

We first filled the wait with a chain of small words: "Hmm. Let me see. Let me think." Nobody talks like that. What works is one take, recorded in one go, that starts after a fixed second of silence and gives way at its next pause. A breath works better than a word. Too much enthusiasm is worse than silence.

## No trigger words

"Wait" first worked with a list of phrases. People say it in a hundred ways, and also say "wait, one more thing" when they do not want to wait at all. The model now decides.

## It checks itself

One night, calls stopped working. The program saw FaceTime's banner, but no button in it. The Mac had restarted, and a setting nobody had heard of was off. Finding that took an hour of debugging, which no user should go through. So `erudi-phone check` knows every condition we have met, repairs what a program can repair, and names the exact switch for the rest. When you meet a new one, [please add it](../CONTRIBUTING.md).

## Dropped along the way

- **Splitting answers into very short pieces** to speak sooner: the voice lost its tone. The first sentence goes alone, the rest together.
- **Two recognisers at once,** to correct each other: more complexity than gain.
- **Cloning a voice:** a stock one is enough, and raises no question of consent.

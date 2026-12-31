# Privacy and security

## What Erudi Phone can access

**Full Disk Access** lets it read the Messages database. macOS has no narrower permission for that. The program reads the messages of one conversation, yours with the agent, plus the counters it needs to notice new ones.

The permission is granted to that one signed program, not to your terminal or to the agent. **This is not a wall.** Erudi Phone lends its access to the commands named in its settings (`gate`, `model_lock`) and to `whisper-cli` and `whisper-server`. A program running as you, the agent included, could change those settings and obtain that access through Erudi Phone. If you would not trust your agent with your messages, do not install Erudi Phone next to it.

**Automation**, asked at the first message, lets it send through Messages.

**Accessibility**, for calls, would let a program control the whole Mac. To notice a call, Erudi Phone looks through what Notification Center shows, a few times a second, and through the windows of FaceTime and Phone. It keeps only the FaceTime banner, and presses only call buttons.

**One setting of macOS is changed**, only if you set up calls. FaceTime's banner is drawn like an iPhone app, and such apps show their buttons to other programs only when `ApplicationAccessibilityEnabled` is on. macOS can switch it off at a restart, and calls then stop working without a word, so Erudi Phone switches it on again. It gives no program a new permission: those you already allowed under Accessibility can also read apps of that kind. To put it back after uninstalling: `defaults delete com.apple.Accessibility ApplicationAccessibilityEnabled`, then restart.

**Updates** replace the program by themselves, so you also trust those who can publish a version. macOS keeps its permissions only for a program signed with the same Apple certificate, and Erudi Phone refuses any other. That signature covers the program and the skill inside it. The Claude Code plugin is not signed: it comes from the repository on GitHub, and is worth what its access is worth. To decide yourself, set `automatic_updates` to `false`.

**Microphone**, for calls, is used on BlackHole, which carries your voice from the call.

## What leaves the Mac

| To | What | When |
|---|---|---|
| Apple | Messages and calls | Always, as with any iMessage or FaceTime call |
| Your agent's provider | Your messages and the transcript of your words | Always: they are part of the conversation |
| Mistral | Your voice while you speak, plus `vocabulary` and `language` | Only with `mistral_ear` |
| ElevenLabs or Mistral | The agent's sentences | Only with one of their voices |
| GitHub | A request for the latest version, with nothing about you but your IP address | Once a day, unless `automatic_updates` is `false` |

Nothing else, and there is no telemetry. A voice behind you may be transcribed too.

## What stays on disk

- `~/.local/state/erudi-phone`, readable by you only: the messages sent, the answers received, call transcripts, the recorded small sounds, and a log. The log does not hold what was said. Until `answer_calls_from` is set, it notes the name shown by incoming calls, so that you can copy it.
- `~/.config/erudi-phone`: your settings, with your number.
- `~/.config/erudi-phone-signing`: the certificate that signs the program on this Mac.
- API keys are in the macOS keychain.

Your voice is not kept unless you turn `record_calls` on. A voice message is converted to a temporary file while it is transcribed.

## Who can reach your agent

This matters, because the agent acts on what it is told.

- **Messages:** only the owner's address, in that one conversation.
- **Calls:** only the exact name in `answer_calls_from`, only for audio, and nobody when it is not set. A name is weaker than a number: macOS shows the one in your Contacts, or the one a caller chose, marked "Maybe".
- **Somebody holding your phone** is you, as far as Erudi Phone can tell. The plugin's skill tells the agent to ask for the action in full words before anything that cannot be undone. That is an instruction, not a lock: keep Claude Code's own permissions for what really matters.

## Reporting a problem

Please use [a private report](https://github.com/erudi-app/erudi-phone/security/advisories/new) for a security problem, not a public issue.

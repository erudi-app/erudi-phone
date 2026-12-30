# Privacy and security

## What heyboss can access

**Full Disk Access** lets it read the Messages database. macOS has no narrower permission for that. The program reads the messages of one conversation, yours with the agent, plus the counters it needs to notice new ones. The permission belongs to that one signed program: your terminal and the agent do not get it.

It lends that access to the commands you name in the settings (`gate`, `model_lock`) and to `whisper-cli`. Only name programs you trust.

**Accessibility**, for calls, would let a program control the whole Mac. heyboss only reads and presses the FaceTime banner and FaceTime's own hang-up button.

## What leaves the Mac

| To | What | When |
|---|---|---|
| Apple | Messages and calls | Always, as with any iMessage or FaceTime call |
| Your agent's provider | Your messages and the transcript of your words | Always: they are part of the conversation |
| Mistral | Your voice while you speak | Only with `mistral_ear` |
| ElevenLabs or Mistral | The agent's sentences | Only with one of their voices |

Nothing else, and there is no telemetry. A voice behind you may be transcribed too.

## What stays on disk

In `~/.local/state/heyboss`, readable by you only: the history of topics and events, including call transcripts, a log without the words, and the recorded small sounds. Your voice is not kept unless you turn `record_calls` on. API keys are in the macOS keychain.

## Who can reach your agent

This matters, because the agent acts on what it is told.

- **Messages:** only the owner's address, in that one conversation.
- **Calls:** only the exact name in `answer_calls_from`, only for audio, and nobody when it is not set. A name is weaker than a number: macOS shows the one in your Contacts, or the one a caller chose, marked "Maybe".
- **Somebody holding your phone** is you, as far as heyboss can tell. The plugin's skill tells the agent to ask for the action in full words before anything that cannot be undone. That is an instruction, not a lock: keep Claude Code's own permissions for what really matters.

## Reporting a problem

Please use [a private report](https://github.com/rayanhanader/heyboss/security/advisories/new) for a security problem, not a public issue.

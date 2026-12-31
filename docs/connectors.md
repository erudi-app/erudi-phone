# Write a connector

A connector puts your messages and your spoken words into an agent's session, and reads its answers back during calls. Two exist: [Claude Code](../connectors/claude-code), a plugin, and [Codex](../connectors/codex), built into the program.

## What the agent must allow

| To | The agent must let you |
|---|---|
| Receive messages | Add a prompt to a session that is already open |
| Make calls | Read the answer **while it is being written**, and stop the turn that is running |

Without the second line, you can still make a connector for messages.

## Receive

Run `erudi-phone listen` for as long as the session lives. It prints one JSON object per line. Only one listener is accepted at a time. When a line has a `prompt`, give it to the agent as it is: it holds everything the agent needs to know, and the rules of a call.

**An event**, such as a reply:

```json
{"event": 12, "type": "reply", "text": "Go", "prompt": "iMessage from the owner ..."}
```

Put `prompt` in the session. If a turn is running, add it to that turn. Once it is there, and not before, run `erudi-phone seen 12`. Until then the event comes back at every new connection, so nothing gets lost.

An event can have an `error` of its own, such as a voice message that could not be read: pass it on like any other. Only a line with an `error` and neither `event` nor `call` means that the connection was refused.

**A call**, step by step:

| Line | What to do |
|---|---|
| `{"call": "preparing", "model": "...", "prompt": "..."}` | Open `erudi-phone speak`. If there is a `prompt`, submit it with that model and wait for the end of the turn. Then say you are ready |
| `{"call": "started"}` | Open `erudi-phone speak` if it is not open yet |
| `{"call": "said", "answer": 4, "interrupt": true, "prompt": "..."}` | Stop the running turn when `interrupt` is true, then submit `prompt`. Its answer carries the number 4 |
| `{"call": "ended"}` | Close `speak` |

If the owner speaks again before the turn has stopped, do not drop anything: submit both prompts together, with the latest number.

## Speak

Keep `erudi-phone speak` open during the call, and write one JSON object per line to it:

| Line | Meaning |
|---|---|
| `{"ready": true}` | The phone may ring |
| `{"answer": 4, "text": "It wor"}` | A piece of the answer, as soon as it exists |
| `{"answer": 4}` | A pause in the writing: a message is complete, or a tool starts |
| `{"answer": 4, "done": true}` | The turn is over |

Pass the text on as it comes. Cutting it into sentences, the voice, the interruptions and the `[wait]` mark are not your concern. Lines with an old number are ignored.

## Before you publish it

- **Speed is felt.** Measure the time from `said` to the first `text`. Under 1.5 s is comfortable. Thinking before answering is usually what costs most.
- **Never answer a permission request for the owner.** Leave it on their screen.
- **Leave the session as you found it:** if you change its model or effort for a call, put it back.
- **Test without a phone.** Anything that listens on `$ERUDI_PHONE_STATE_DIR/socket` and speaks this language can play the service.

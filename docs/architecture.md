# How it works

One Rust program runs in the background under launchd. A small [connector](connectors.md) links it to your agent: a TypeScript plugin inside Claude Code, or `erudi-phone connect codex`. They talk through a Unix socket. The drawings below show Claude Code; Codex works the same way.

```mermaid
flowchart LR
  you((You)) <-->|iMessage| messages[Messages]
  you <-->|FaceTime Audio| facetime[FaceTime]
  messages <-->|database, AppleScript| service[erudi-phone service]
  facetime <-->|BlackHole, Accessibility| service
  service <-->|Unix socket| plugin[Claude Code plugin]
  plugin <--> session[Your session]
```

## A message

1. `erudi-phone send` hands the text to the service, which sends it through Messages and checks in the database that it left.
2. The question becomes a *topic*, reminded about every hour until you answer. When a message does not get through, the next try waits six hours.
3. When you reply, Messages writes to its database and the kernel wakes the service up.
4. The plugin puts the event in the conversation. That starts a turn if the session is idle, or joins the running one.
5. The event is marked `seen` only once it is there. Until then it comes back after a crash or a restart.

A message whose fate is unknown is never sent again automatically: twice is worse than late.

## A call

```mermaid
sequenceDiagram
  participant Y as You
  participant S as erudi-phone service
  participant P as Plugin
  participant C as Claude Code session
  Y->>S: voice, 20 ms at a time
  Note over S: voice detection, live transcription
  S->>P: your words, once you seem done
  P->>C: an ordinary prompt
  Note over S: after 1 s of silence, if you set some: a breath, "uh, so..."
  C-->>P: the answer, word by word
  P-->>S: text
  S-->>Y: speech, from the first sentence on
  Y->>S: you talk again
  S-->>Y: the voice stops
  P->>C: the running answer is interrupted
```

**Have you finished?** Three signals decide: how long it has been quiet, whether the transcript ends like a sentence, and what the live recogniser thinks. A finished sentence is passed on after about half a second, an unfinished one after up to 2.2 seconds. In a long story, or once you have been cut short, a full stop needs a whole second. A question does not. A wrong guess is cheap: if you go on before hearing the answer, it is dropped and your words are glued back together.

**Is it an interruption?** Any voice makes the agent speak lower. Half a second of voice, more than two words, or "stop" makes it stop. "Ok" and "mm-hm" do not. The agent is told what you did not hear.

**Waiting.** The agent ends its answer with `[wait]` when you ask it to hold on, so it understands any wording. The mark is never read aloud. While waiting, what it hears is still passed on with a note, and it answers only if you were talking to it.

**During the call only,** the plugin sends the session's requests to `call_model`, and asks for answers without thinking first.

## Where things are

| File | What it does |
|---|---|
| `src/core.rs` | Topics, events, reminders. Knows nothing about macOS |
| `src/imessage.rs` | Reads the Messages database, sends through Messages |
| `src/voice.rs`, `src/recognizer.rs` | Voice messages, Whisper |
| `src/service.rs` | The background service, the socket, a call from beginning to end |
| `src/call.rs` | FaceTime's banner and buttons, the audio devices |
| `src/check.rs` | What messages and calls need, and how to repair it |
| `src/ear.rs` | When you start, pause and stop |
| `src/live.rs` | Live transcription over a WebSocket |
| `src/conversation.rs` | Who talks when. The heart of a call, without any audio or network |
| `src/speaker.rs`, `src/pitch.rs` | Sentences into speech, playback, speed and pitch |
| `src/prompt.rs` | What the agent reads, the same for every connector |
| `src/codex.rs` | The Codex connector |
| `src/tools.rs` | Which recogniser and which voice, and what replaces them when they fail |
| `connectors/claude-code` | The Claude Code connector, a plugin |

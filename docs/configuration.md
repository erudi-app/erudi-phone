# Configuration

Settings live in `~/.config/erudi-phone/config.json`. Run `erudi-phone install` after a change. Unknown keys are refused, so a typo cannot go unnoticed. Only `owner` is needed, and `erudi-phone install --owner` writes it.

## Messages

| Key | Meaning |
|---|---|
| `owner` | Your number or address, as in Messages |
| `chat_id` | The conversation, when it cannot be found from `owner` |
| `account` | The agent's own address. Recorded at the first start |
| `reminder` | First line of a reminder |
| `gate` | A command run before anything is sent, such as `["my-status"]`. Nothing leaves when it fails, prints nothing or prints `OFF`. Use it as a do-not-disturb switch. When you call the agent yourself, it still picks up |

## A session that stays open

Claude Code only. [What it is for](../connectors/claude-code/skills/erudi-phone/references/assistant.md).

| Key | Meaning |
|---|---|
| `keep_session` | Name of the session to keep open, the same as the plugin's `session`. Start it yourself once, in a folder of its own: in your home folder, Claude Code asks for your trust each time. It then opens again in Terminal within about a minute of being closed, and after a restart. After three attempts that fail, it tries once an hour |
| `session_role` | Whole path of a file that this session reads each time it opens again |
| `reopen_others` | After a restart of the Mac, also opens the other sessions that were open. `false` by default |

## Listening

| Key | Meaning |
|---|---|
| `whisper_model` | Path of a [whisper.cpp model](https://huggingface.co/ggerganov/whisper.cpp), after `brew install whisper-cpp`. Write the whole path: `~` is not understood. For voice messages, which otherwise use Apple's transcript when there is one, and for calls without Mistral. We use `ggml-large-v3-turbo-q5_0.bin` |
| `language` | Spoken language, such as `en`, or `auto` |
| `mistral_ear` | Mistral model for calls, such as `voxtral-mini-transcribe-realtime-3-1` |
| `vocabulary` | Names and words to recognise. Mistral only |
| `record_calls` | Keeps your side of the calls on disk, to compare recognisers. Off by default |
| `model_lock` | A command shared by programs that load local models: `<command> acquire\|release erudi-phone` |

## Voice

| Key | Meaning |
|---|---|
| `mac_voice` | A macOS voice, such as `Daniel`. By default, the one of your system. Also used when a service fails |
| `eleven_voice`, `eleven_model` | An ElevenLabs voice. By default with `eleven_v4_turbo` |
| `mistral_voice`, `mistral_model`, `mistral_expressiveness` | A Mistral voice instead |
| `voice_speed` | 1.0 by default. We like 1.2 to 1.3. Not for macOS voices |
| `voice_pitch` | 1.0 by default. 0.93 is slightly deeper. Not for macOS voices |

## Conversation

| Key | Meaning |
|---|---|
| `answer_in` | Language of the answers, such as `English`. By default, the one you speak |
| `call_model` | Claude model during calls only: the session goes back to its own afterwards. We recommend `sonnet` |
| `thinking_words`, `listening_words` | Short takes said while the agent prepares its answer, after a question and after anything else. They start after one second of silence, and give way to the answer. None by default |
| `fillers` | Three sentences for answers that take long: after 5, 15, then 40 seconds of silence |
| `away_words` | Two sentences for when you asked it to wait: after a minute, then before hanging up |
| `lost_agent` | Said before hanging up when the agent has gone |
| `answer_calls_from` | Your name exactly as FaceTime shows it. Without it, no call is picked up |
| `greeting` | Said at once when you call |

With ElevenLabs, directions in brackets become real sounds:

```json
"thinking_words": ["[relaxed, friendly] [quick breath in] Uh, so..."],
"listening_words": ["[relaxed, friendly] Uh... [inhales] so..."]
```

Write each one as a single take with "..." where the answer may cut in. Several separate words in a row sound like a machine.

## The Claude Code plugin

| Option | Meaning |
|---|---|
| `session` | Name of the one session that receives your messages and calls. `main` by default |
| `compact_at` | Compacts that session when it has been idle for a minute and its context is this full, in percent. 0, the default, never does |

**Our recommendation:** if you make calls from a session with a context window of a million tokens, set `compact_at` to 20. A long conversation makes every answer slower ([measurements](performance.md)). Compaction loses detail, so keep it off if you would rather decide yourself.

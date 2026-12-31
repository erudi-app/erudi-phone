# Performance

What you feel on the phone is the time between your last word and the first sound of the answer. These figures come from one Mac and real calls or small benchmarks in December 2026, with a handful of runs each. Take them as orders of magnitude.

## Where the time goes

| Step | Time |
|---|---|
| Deciding that you have finished | 0.3 to 1 s after a complete sentence, up to 2.2 s otherwise |
| Transcript ready after the pause | about 0.2 s with Mistral live, 0.6 to 0.7 s with Whisper |
| Passing it to Claude Code | about 0.1 s |
| **First words of the model** | **0.8 to 6 s, see below** |
| First sound of the voice | about 0.15 s with ElevenLabs |

## The model is what matters

**Thinking.** In our first calls, sentences started after 1.4 to 6 s, because the model thought before nearly every answer. Asking it to write at once was not enough, and asking for less effort made it worse. Sonnet, with about 230,000 tokens of conversation:

| Effort | Thought first | First words, on average |
|---|---|---|
| Changed to `low` for the call | 6 times out of 12 | 1.8 s |
| Left as in the session (`high`) | 4 times out of 44 | 1.1 s |

So the plugin changes the model during a call, and leaves the effort alone.

**Which model.** First words with about 95,000 tokens of conversation and no thinking:

| Model | First words |
|---|---|
| Sonnet | 0.8 to 0.9 s |
| Opus | 1.6 to 1.9 s |

**How long the conversation is.** Time for a short, complete answer with Opus:

| Conversation | Time |
|---|---|
| 258,000 tokens | 1.7 s |
| 314,000 tokens | 2.0 s |
| 554,000 tokens | 2.6 s |

At 540,000 tokens, Sonnet needed 2.7 to 4.5 s for its first sentence and lost its advantage. Hence our two recommendations: `call_model: "sonnet"`, and [`compact_at: 20`](configuration.md#the-claude-code-plugin).

Another model has to read the whole conversation once. Erudi Phone makes it do so before your phone rings.

## Telling a voice from a noise

Score given by the detector, from 0 to 1. A voice starts at 0.8 and goes on above 0.6:

| Sound | Score |
|---|---|
| Voices | 0.9 and more |
| Street, hiss | 0.55 at most |
| Ringing tone | 0.4 |
| Taps on the phone | 0.2 |

## Two surprises

- **launchd slows background programs down.** Short sleeps were stretched so much that a call rang for 16 s before Erudi Phone noticed it. With `ProcessType: Interactive`, 5 s.
- **A voice that has not been used for a while** can take ten seconds to wake up. Erudi Phone says a word to it, silently, before each call.

## Cost

Our calls cost from $0.02 to $0.13 each in listening and voice, for one to eleven minutes. Silence between turns is not sent, and the small sounds are recorded once. The answers count towards your Claude plan.

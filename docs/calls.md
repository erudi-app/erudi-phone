# Set up phone calls

First make iMessage work ([Install](../README.md#install)). FaceTime must be signed in on this Mac with the same account, the agent's: open it once to check.

## 1. Two audio devices

FaceTime must hear the agent instead of your microphone, and Erudi Phone must hear you instead of the speakers. [BlackHole](https://github.com/ExistentialAudio/BlackHole) provides both:

```bash
brew install blackhole-2ch blackhole-16ch
```

Type this one yourself in a terminal: it asks for the password of your Mac. If `brew` is missing, install [Homebrew](https://brew.sh) first, and follow the "Next steps" it prints.

Restart the Mac. In **Audio MIDI Setup**, set both to 48,000 Hz. In FaceTime's **Video** menu, choose:

| | |
|---|---|
| Microphone | BlackHole 2ch |
| Output | BlackHole 16ch |

FaceTime calls you make by hand on this Mac will use them too, until you change them back.

## 2. Permissions

System Settings > Privacy & Security, for `~/.local/opt/erudi-phone/erudi-phone`:

- **Accessibility**, to find and press the call buttons. Click +, then ⇧⌘G to paste the path.
- **Microphone**, asked at the first call, so make that one while you are at the Mac. It listens to BlackHole, not to your room.

If you use AirPlay or share your screen, allow notifications meanwhile (System Settings > Notifications). Otherwise macOS hides incoming calls, and Erudi Phone cannot see them.

## 3. Something to listen with

Either Whisper, on your Mac, or [Mistral](#better-ears-and-a-better-voice), faster. For Whisper:

```bash
brew install whisper-cpp
mkdir -p ~/.local/share/erudi-phone
curl -L -o ~/.local/share/erudi-phone/ggml-large-v3-turbo-q5_0.bin https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-large-v3-turbo-q5_0.bin
```

Then add its whole path (`~` is not understood) to `~/.config/erudi-phone/config.json`, and keep what is already there:

```json
"whisper_model": "/Users/you/.local/share/erudi-phone/ggml-large-v3-turbo-q5_0.bin"
```

**Whichever you chose**, say who may call the agent:

```json
"answer_calls_from": "Your Name"
```

It is your name exactly as FaceTime shows it on the Mac, so add yourself to Contacts there. Only that caller is picked up, and only for audio.

Apply, and see whether anything is missing for calls. `microphone` stays a problem until macOS has asked you, at the first call:

```bash
erudi-phone install
erudi-phone check
```

## 4. Try it

Ask the agent: *"Call me."* Your phone rings, **you speak first**, and it says why it called.

If macOS asks for the microphone, allow it. Then hang up, run `erudi-phone check` once more, and call the agent from FaceTime on your iPhone, audio only.

## Better ears and a better voice

Both are optional, and each needs your own key. Keys stay in the macOS keychain, never in a file. Each command asks for the key without showing it:

```bash
security add-generic-password -a "$USER" -s erudi-phone-mistral -w
security add-generic-password -a "$USER" -s erudi-phone-elevenlabs -w
```

Then add these to `~/.config/erudi-phone/config.json`, only for the services whose key you have, and keep what is already there. `mistral_ear` is for Mistral, `eleven_voice` and `voice_speed` for ElevenLabs. `call_model` needs no key, and only concerns Claude Code:

```json
"mistral_ear": "voxtral-mini-transcribe-realtime-3-1",
"eleven_voice": "<a voice id from your ElevenLabs library>",
"voice_speed": 1.2,
"call_model": "sonnet"
```

Run `erudi-phone install` to apply. Give the ElevenLabs key a monthly limit; when it is reached, the macOS voice takes over and the agent is told.

## During a call

- Interrupt whenever you like. A short "ok" or "mm-hm" does not stop it.
- Pause as long as you need inside a sentence. If it answers too early, keep talking: it stops, and puts your words back together.
- Ask it to wait, in your own words. It confirms, stays silent, asks after a minute whether you are back, and hangs up a minute later.
- Say goodbye, or just hang up. The agent gets the whole transcript.

## When something is wrong

Start with `erudi-phone check`. It covers the permissions, the audio devices, the voices, the connection with your agent and a setting of macOS, repairs what it can, and gives the exact steps for the rest. The service also looks by itself every hour, and tells your agent when something breaks, so that you hear about it before you need a call.

If the check is happy and something is still wrong:

| What you notice | Try |
|---|---|
| It does not ring | `erudi-phone status`: `listening` must be true, so the session must have the plugin and the right name. Then read the `error` that `erudi-phone call` prints |
| "macOS did not offer the call" | Look at the top right of the Mac's screen. If FaceTime shows its banner there, run `erudi-phone check`. If not, open FaceTime once and check the account |
| It rings, then silence | The two devices in FaceTime's Video menu, and 48,000 Hz |
| It does not hear you | The Microphone permission. In `~/.local/state/erudi-phone/service.log`, "heard N words" tells you what got through |
| It never picks up | `answer_calls_from` must match the name in the banner exactly. Remove it, run `erudi-phone install` and call again: the log then shows what the banner says |
| The voice suddenly changes | A voice service failed: `voice_trouble` in the event at the end of the call says why |
| Long silences before answers | The conversation is probably long: see [Performance](performance.md) |

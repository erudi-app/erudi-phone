# Set up phone calls

First make iMessage work ([Install](../README.md#install)): calls use the same Apple Account.

## 1. Two audio devices

FaceTime must hear the agent instead of your microphone, and heyboss must hear you instead of the speakers. [BlackHole](https://github.com/ExistentialAudio/BlackHole) provides both:

```bash
brew install blackhole-2ch blackhole-16ch
```

Restart the Mac if they do not show up. In **Audio MIDI Setup**, set both to 48,000 Hz. In FaceTime's **Video** menu, choose:

| | |
|---|---|
| Microphone | BlackHole 2ch |
| Output | BlackHole 16ch |

FaceTime calls you make by hand on this Mac will use them too, until you change them back.

## 2. Permissions

System Settings > Privacy & Security, for `~/.local/opt/heyboss/heyboss`:

- **Accessibility**, to press Call, Answer and End in FaceTime's banner.
- **Microphone**, asked at the first call. It listens to BlackHole, not to your room.

If you use AirPlay or share your screen, allow notifications meanwhile (System Settings > Notifications). Otherwise macOS hides incoming calls, and heyboss cannot see them.

## 3. Try it

Give Whisper a model first, unless you use Mistral: see [`whisper_model`](configuration.md#listening). Then ask the agent: *"Call me."* Your phone rings, **you speak first**, and it says why it called.

To call it yourself, set `answer_calls_from` to your name exactly as FaceTime shows it on the Mac. Only that caller is picked up, and only for audio.

## Better ears and a better voice

Both are optional, and each needs your own key. Keys stay in the macOS keychain, never in a file. Each command asks for the key without showing it:

```bash
security add-generic-password -a "$USER" -s heyboss-mistral -w
security add-generic-password -a "$USER" -s heyboss-elevenlabs -w
```

Then in `~/.config/heyboss/config.json`:

```json
{
  "mistral_ear": "voxtral-mini-transcribe-realtime-3-1",
  "eleven_voice": "<a voice id from your ElevenLabs library>",
  "voice_speed": 1.2,
  "call_model": "sonnet"
}
```

Run `heyboss install` to apply. Give the ElevenLabs key a monthly limit; when it is reached, the macOS voice takes over and the agent is told.

## During a call

- Interrupt whenever you like. A short "ok" or "mm-hm" does not stop it.
- Pause as long as you need inside a sentence. If it answers too early, keep talking: it stops, and puts your words back together.
- Ask it to wait, in your own words. It confirms, stays silent, asks after a minute whether you are back, and hangs up a minute later.
- Say goodbye, or just hang up. The agent gets the whole transcript.

## When something is wrong

| What you notice | Try |
|---|---|
| It does not ring | `heyboss status`: `listening` must be true, so the session must have the plugin and the right name. Then read the `error` that `heyboss call` prints |
| It rings, then silence | The two devices in FaceTime's Video menu, and 48,000 Hz |
| It does not hear you | The Microphone permission. In `~/.local/state/heyboss/service.log`, "heard N words" tells you what got through |
| It never picks up | `answer_calls_from` must match the name in the banner. The log shows what the banner said |
| The voice suddenly changes | A voice service failed: `voice_trouble` in the event at the end of the call says why |
| Long silences before answers | The conversation is probably long: see [Performance](performance.md) |

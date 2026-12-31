# Set up Erudi Phone with your user

You do the installation. The user only does what you cannot, and you tell them exactly what that is.

## How to work

- **Do it rather than explain it.** Run the commands. If you have tools for the browser or the Mac's apps, use them to open pages, fill in what is not secret, and go through settings. Without them, `open` still brings the user to the right place.
- **One thing at a time.** When you need them, give a single action, with the names on the screen in their language, then wait for "done". Check the result before going on.
- **Always theirs:** passwords, API keys, codes, "I am not a robot" tests, accepting Apple's terms, switching on a macOS permission. Never ask for a secret in the conversation, never try to get around a refusal.
- **Ask before** signing them out of anything, installing software, or restarting the Mac.
- **Look first.** Skip what is already done. This page can be started again at any point.
- **Your shell may forget** the PATH and the folder between two commands. Start each one with:

```bash
cd ~/erudi-phone && export PATH="$HOME/.local/bin:$HOME/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:$PATH" &&
```

## Say this first

People often think that they must change the account of their whole computer. They do not:

> Your agent gets its own Apple Account, like a colleague would, so that it can write to you and call you. You sign in to it in **two apps of this Mac only: Messages and FaceTime**. Your iCloud account does not change: your files, photos, passwords and App Store stay yours. Your iPhone does not change either.
>
> What does change: on this Mac, Messages and FaceTime show the agent's conversations and no longer yours, text messages included. You keep yours on your iPhone.

If they need their own Messages on this Mac, stop there: another Mac, kept for agents, is the way to go.

Then ask, in one message:

1. **Is it fine** that Messages and FaceTime on this Mac belong to the agent?
2. **An email address for the agent's account.** It must not have an Apple Account yet, so not the one they use with Apple. If they have none, they create a free mailbox first.
3. **Where their iPhone sends iMessages from.** This is *their* number or address, not the agent's: it is how the program recognises them. On the iPhone: Settings > Apps > Messages > Send & Receive, under "Start new conversations from". Usually their phone number, with its country code; sometimes an email address, even when they are sure it is the number. Step 3 shows which one is right.
4. **Messages only, or phone calls too?** Calls take about ten more minutes, and a restart of the Mac.

## 1. Look at the Mac

```bash
sw_vers -productVersion                      # 14 or newer
defaults read -g AppleLanguages | head -3    # for calls
xcode-select -p                              # Apple's command line tools
cargo --version                              # 1.95 or newer
brew --version                               # for calls only
claude --version                             # 2.1.275 or newer, if you are Claude Code
erudi-phone check                            # already installed?
```

- **Language.** Calls press FaceTime's buttons by name. French is tested. English is there but has not been tried on a real call: say so. In another language, only messages work for now.
- **Command line tools:** `xcode-select --install` opens a window, they click Install. Wait until `xcode-select -p` answers.
- **Rust:** `curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y`. If it is too old: `rustup update stable`.
- **Homebrew**, for calls: it asks for the password of the Mac, so they run the command from [brew.sh](https://brew.sh) in Terminal, with the "Next steps" it prints.

## 2. The agent's Apple Account

Skip this if it exists.

1. `open https://account.apple.com`, then **Create Your Apple Account**. If the page shows *their* account, change nothing there and use a private window. If your browser tools cannot open one, ask before signing them out: it only concerns that website, and they can sign in again afterwards.
2. With browser tools, fill in the name, the country and the email address. They give you the date of birth and a phone number, or type them. The phone number is only there so that Apple can verify who they are: their own is fine, and it does not become the agent's number.
3. They choose a password and save it in their password manager, pass the test, accept the terms, and type two codes: one from the email, one from the phone.

If Apple says that the account cannot be created at this time, stop: trying again and again makes it worse. They can wait, or [use another device](https://support.apple.com/en-us/108647).

## 3. Messages and FaceTime

**Not in System Settings**: the account at the top of System Settings is their iCloud. Do not touch it. If macOS offers to use the agent's account there too, decline.

Before they sign out, have them check on the iPhone that the conversations they care about are there. Apple does not say what happens to the history shown on the Mac, so do not promise anything. Delete nothing.

1. **Messages**: `open -a Messages`. If their account is there: Messages > Settings > iMessage > **Sign Out**. They sign in with the agent's address, its password and the code. macOS can refuse what you type in that window: do not insist. Then look at "Enable Messages in iCloud" in the same settings: signing in can switch it on, and their old conversations could be synced with an account they did not intend. Switch it off, and when macOS asks, choose **this Mac only**, never all devices: that would stop the sync of their iPhone.
2. **FaceTime**, for calls: `open -a FaceTime`. The same: FaceTime > Settings > General > **Sign Out**, then the agent's account.
3. **First contact**: from the iPhone, they send an iMessage to the agent's address. Somebody answers it in Messages on the Mac. Both bubbles must be blue. In that conversation, the Mac shows the number or address their iPhone really uses: it wins over the answer to question 3. Do this before step 4, which looks for that conversation.
4. On the iPhone, they save the agent's address as a contact, with a name they like. For calls it matters: an iPhone can silence unknown callers.
5. On the Mac, open that conversation and choose Conversation > **Hide Alerts**. Otherwise the Mac announces everything they write to you.

## 4. The program

```bash
git clone https://github.com/erudi-app/erudi-phone ~/erudi-phone
scripts/install.sh "+15551234567"        # question 3: their number, or their address
```

The first build can take several minutes: run it in the background. If it says that `erudi-phone` is not in the PATH, add the line it prints to `~/.zshrc`.

**Full Disk Access** lets the program read their answers. Before asking, tell them plainly:

> macOS has no smaller permission for Messages. The program reads one conversation, ours. But a program running as you, me included, could use it to read more. If you would not trust me with the messages on this Mac, we stop here.

[Privacy and security](https://github.com/erudi-app/erudi-phone/blob/main/docs/privacy.md) says the rest. Then leave them almost nothing to do:

```bash
printf %s "$HOME/.local/opt/erudi-phone/erudi-phone" | pbcopy
open "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles"
```

They click **+**, press Shift-Command-G, paste, press Return, click Open, and switch it on. macOS asks for the password of the Mac or Touch ID, in a window that your screenshots may not show: if nothing seems to happen, ask them to look at the screen. Dragging the file into the list is another way: `open -R ~/.local/opt/erudi-phone/erudi-phone` shows it. If another page opened: System Settings > Privacy & Security > Full Disk Access.

Then run `erudi-phone install`. It must say `"running":true`. If not, `why` tells what is missing: usually this permission, or the first contact.

**The first message.** Warn them before: macOS will ask whether Erudi Phone may control Messages, and they have one minute to click Allow.

```bash
erudi-phone send --no-reply "Hello from your Mac."
```

It must arrive on the iPhone. Exit code 4 means unknown: look at the iPhone before sending anything again. A new account can also fail once with error 22: if the iPhone shows nothing, wait a minute and try one more time. If they refused by mistake: Privacy & Security > Automation.

## 5. You

Messages and calls come to the session named `main`. This one has that name if it was started with `claude --name main`. If not, they type `/rename main`. If they would rather keep this session for something else, they open another terminal and run `mkdir -p ~/assistant && cd ~/assistant && claude --name main` there.

- **Claude Code**: the plugin connects this session by itself. If this skill did not come with it: `claude plugin marketplace add erudi-app/erudi-phone && claude plugin install erudi-phone@erudi`, then they type `/reload-plugins`.
- **Codex** (0.173 or newer): they keep this open in another terminal: `erudi-phone connect codex --session main`.

**Prove it.** Run `erudi-phone check`. If it says that no agent is connected, end your turn once: the plugin connects when a turn ends. Then ask something, and end your turn:

```bash
erudi-phone send "SETUP: did this reach you? Answer with any word."
```

Their answer comes into this conversation by itself. Close the topic: `erudi-phone close <number>`.

**Voice messages.** Ask for one as well. If its text does not arrive, Apple did not transcribe it: suggest Whisper, which is free and stays on this Mac (points 5 and 6 below, with Homebrew, `whisper_model` only, and `"language": "auto"` if they speak several languages). Then run `erudi-phone install`, or nothing changes.

If they wanted messages only, go to step 7.

## 6. Phone calls

[Set up phone calls](https://github.com/erudi-app/erudi-phone/blob/main/docs/calls.md) has the details (`docs/calls.md` in your copy). In this order:

1. **Audio devices.** They run `brew install blackhole-2ch blackhole-16ch` in Terminal: it asks for the password of the Mac. Then the Mac restarts, and this session with it. Before, write down for them what to paste in Terminal afterwards: `cd "<the folder this session started in>" && claude --continue`, then "continue the setup". With Codex: `codex resume`, and the connector again.
2. `system_profiler SPAudioDataType` must show both BlackHole devices at 48000. If not: `open -a "Audio MIDI Setup"`.
3. In FaceTime's **Video** menu: Microphone is BlackHole 2ch, Output is BlackHole 16ch.
4. **Accessibility**, to press the buttons of calls. It lets a program control the Mac, so say it. The same steps as Full Disk Access, with `Privacy_Accessibility` at the end of the address.
5. **Something to listen with.** Suggest Whisper: free, and on this Mac. `brew install whisper-cpp`, then the model from `docs/calls.md` (574 MB).
6. **The settings**, in `~/.config/erudi-phone/config.json`, without losing what is there: `answer_calls_from` and `whisper_model`, with its whole path. `answer_calls_from` is their name exactly as FaceTime shows it on this Mac, so they need a card in Contacts here, with the number or address they call from.
7. `erudi-phone install`, then `erudi-phone check`. `microphone` stays a problem until the first call.

**The first call.** Tell them that the iPhone is about to ring, that **they speak first**, and that this Mac will ask for the microphone: click Allow. Run it in the background, and end your turn:

```bash
erudi-phone call "It works. This is your agent, calling from your Mac."
```

If the microphone was asked during that call, make a second one. Then they call you, from FaceTime on the iPhone, audio only.

**A better voice** is optional: the one of macOS is free, and sounds like a robot. ElevenLabs and Mistral need a key, and cost a few cents a call. They type the key themselves, with the `security` command of `docs/calls.md`.

## 7. Finish

Run `erudi-phone check` once more. Then tell them in a few lines:

- what works, and what does not;
- how to use it: "message me if you need a decision", "call me when it is done". the Mac must be awake, and calls have not been tried with a locked screen or a closed lid. If they close their MacBook, offer [awake](https://github.com/rayanhanader/awake), and say what it does before installing it;
- how to go back: sign the agent out of Messages and FaceTime, sign in again with their own account, put FaceTime's Video menu back, and [remove the program](https://github.com/erudi-app/erudi-phone#good-to-know).

If a step here was wrong or unclear, offer to [report it](https://github.com/erudi-app/erudi-phone/issues), without their name, number or addresses. Few Macs have been through this yet, so it helps.

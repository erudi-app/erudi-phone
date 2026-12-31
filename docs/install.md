# Install by hand

Your agent can [do most of this for you](../README.md#install).

You need a Mac with macOS 14 or newer (tested on macOS 26) and an iPhone.

## 1. An Apple Account for your agent

Your agent needs its own account, as a colleague would. That is how it can write to you and ring you. It is free.

1. **Create it** on [account.apple.com](https://account.apple.com) > Create Your Apple Account. Use an email address that has no Apple Account yet. Apple also asks for a phone number, to verify it is you: yours will do, and it does not become the agent's.
2. **Messages, on the Mac.** In the app itself, not in System Settings: your iCloud account stays as it is. If your own account is there, sign out first: Messages > Settings > iMessage > Sign Out. Then sign in with the agent's account.
3. **FaceTime, on the Mac**, for phone calls. The same: FaceTime > Settings > General > Sign Out, then sign in with the agent's account.
4. **Say hello.** From your iPhone, send an iMessage to the agent's address, and answer it from the Mac. Both bubbles must be blue. Look at the number or address that the Mac shows for you: that is the one to give in step 2. Save the agent's address as a contact on your iPhone, which can otherwise silence its calls.
5. **Two settings, on the Mac.** In Messages > Settings > iMessage, switch "Enable Messages in iCloud" off, or your old conversations could be synced with an account you did not intend. When macOS asks, choose this Mac only, never all devices: that would stop the sync of your iPhone. In your conversation with the agent, choose Conversation > Hide Alerts, or the Mac announces every message you send it.

## 2. The program

```bash
curl -fsSL https://raw.githubusercontent.com/erudi-app/erudi-phone/main/scripts/install.sh | bash -s -- "+15551234567"     # your own number, with its country code
```

If your iPhone sends iMessages from an email address, give that address instead: it is the one you saw on the Mac in step 1.

This downloads the program, signed by Erudi and checked by Apple, and starts it. You can [read the script](../scripts/install.sh) first, or build the program yourself from a copy of the repository, with [Rust](https://rustup.rs) 1.95 or newer: `scripts/install.sh --build "+15551234567"`.

Then, in System Settings > Privacy & Security > **Full Disk Access**, click +, press ⇧⌘G, paste `~/.local/opt/erudi-phone/erudi-phone`, and switch it on. This lets it read your answers. Apply it, and send a first message while you are at the Mac, because macOS asks once whether Erudi Phone may control Messages:

```bash
erudi-phone install
erudi-phone send --no-reply "Hello from your Mac."
```

`command not found`? Run `echo 'export PATH="$HOME/.local/bin:$PATH"' >> ~/.zshrc`, then open a new terminal.

## 3. Your agent

**Claude Code** (2.1.275 or newer). The plugin brings the connection and the skill that teaches your agent when to write and when to call:

```bash
claude plugin marketplace add erudi-app/erudi-phone
claude plugin install erudi-phone@erudi
```

In the session that should receive your answers, type `/reload-plugins`, then `/rename main`, and send it any message. That session now receives your answers. You can choose another name in the plugin's options. So that the plugin stays up to date like the program, type `/plugin`, open **Marketplaces**, choose `erudi`, and enable auto-update.

**Codex** (0.173 or newer). Name the session with `/rename main`, then, from a copy of this repository:

```bash
mkdir -p ~/.codex/skills && cp -r connectors/claude-code/skills/erudi-phone ~/.codex/skills/
erudi-phone connect codex --session main     # in another terminal, keep it running
```

[More about Codex](../connectors/codex). **Another agent**: [a short guide](connectors.md).

## 4. See that it works

```bash
erudi-phone check
```

It goes through what messages need, and calls once you have set them up. It repairs what it can, and says what to do about the rest. When it is happy, tell your agent: *"Send me a message, and wait for my answer."* Reply from your iPhone: the answer appears in the session.

**Voice messages** use Apple's transcript when there is one, which is not always. For all of them to arrive as text, in any language, install Whisper, which runs on your Mac: follow [these steps](calls.md#3-something-to-listen-with) for Whisper only, stop before `answer_calls_from`, then run `erudi-phone install`.

## 5. Phone calls

Ten more minutes: two virtual audio devices, two permissions, and something to listen with. Follow [Set up phone calls](calls.md).

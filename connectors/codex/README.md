# Erudi Phone for Codex

Your open Codex session texts and calls you, and your answers arrive in it.

You need Codex 0.173 or newer, and [the program](../../docs/install.md).

**1. Name your session.** In Codex, type `/rename main`.

**2. Connect it.** In another terminal, and keep it running:

```bash
erudi-phone connect codex --session main
```

It says so once it is connected. Codex sessions live in a shared local server: after you close the window, the session may go on there, and keep receiving messages. Stop the connector when you are done.

**3. Teach Codex when to use it.** From your copy of this repository:

```bash
mkdir -p ~/.codex/skills && cp -r connectors/claude-code/skills/erudi-phone ~/.codex/skills/
```

Then ask: *"Message me if you need a decision."*

## Good to know

- Codex runs commands in a sandbox. Depending on your settings, it may ask you to allow `erudi-phone`, which talks to a local socket.
- The connector never answers a permission request for you: it stays on the screen of Codex.
- During a call, answers use the `low` effort, so that you do not wait. Your own effort comes back when the call ends.
- `call_model` is for Claude Code: here, your session keeps its model.
- It relies on the local server that Codex sessions share, which OpenAI still marks as experimental. An update of Codex may break it: please [tell us](https://github.com/erudi-app/erudi-phone/issues).

With a short conversation, first words took about 1.5 s on our first real call.

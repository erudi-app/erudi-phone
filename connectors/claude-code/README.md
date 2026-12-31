# erudi-phone

Claude Code plugin for [Erudi Phone](https://github.com/erudi-app/erudi-phone), which lets your agent iMessage and phone you. It needs the Erudi Phone program on the same Mac: [install it first](https://github.com/erudi-app/erudi-phone#install).

```
/plugin install erudi-phone --marketplace erudi-app/erudi-phone
```

In one session, chosen by its name (`main` unless you change the option), it puts your messages and calls into the conversation: it starts a turn when the session is idle, and joins the running one when it is busy. During a call, it reads the session's answers to you as they are written. Other sessions ignore it.

An event is marked `seen` only once it is in the conversation, so nothing is lost if the session, the listener or the Mac stops.

Options: `session`, and `compact_at` to keep that session short. See [Configuration](https://github.com/erudi-app/erudi-phone/blob/main/docs/configuration.md#the-claude-code-plugin).

# heyboss-inbox

Claude Code plugin for [heyboss](https://github.com/rayanhanader/heyboss), which lets your agent iMessage and phone you. It needs the heyboss program on the same Mac: [install it first](https://github.com/rayanhanader/heyboss#install).

```
/plugin install heyboss-inbox --marketplace rayanhanader/heyboss
```

In one session, chosen by its name (`main` unless you change the option), it puts your messages and calls into the conversation: it starts a turn when the session is idle, and joins the running one when it is busy. During a call, it reads the session's answers to you as they are written. Other sessions ignore it.

An event is marked `seen` only once it is in the conversation, so nothing is lost if the session, the listener or the Mac stops.

Options: `session`, and `compact_at` to keep that session short. See [Configuration](https://github.com/rayanhanader/heyboss/blob/main/docs/configuration.md#the-claude-code-plugin).

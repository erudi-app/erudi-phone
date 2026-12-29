# heyboss-inbox

Claude Code mod for [heyboss](../../README.md). In one session, chosen by its name (`ORCHESTRATOR` unless you change the option), it keeps `heyboss listen` running and puts each event in the conversation: it starts a turn when the session is idle, and enters the running turn after the current tool calls when it is busy.

An event is marked `seen` only once it is in the conversation, so nothing is lost if the session, the listener or the Mac stops. Other sessions ignore the mod.

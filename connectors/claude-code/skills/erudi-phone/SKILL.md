---
name: erudi-phone
description: Reach the user on their iPhone with the erudi-phone command, by iMessage or by phone (FaceTime Audio), and handle what comes back. Use it when a decision is needed and the user is away, when they say "message me", "text me", "call me" or "let me know on my phone", when an event starts with "iMessage from the owner" or "Notice from erudi-phone", during a "Live phone call", and to install, set up or repair Erudi Phone.
---

# Erudi Phone

If the user has a personal skill about Erudi Phone, it wins over this one.

This channel is worth something only while it stays rare. Write when a decision is needed and waiting has a real cost, or when the user asked for it. If they are at their computer, answer in the conversation.

## Messages

```bash
erudi-phone send "SHOP: tests pass. Ship now or wait for your review?"   # opens a topic, reminded hourly
erudi-phone send --topic 3 "Monday's version."                           # follow-up
erudi-phone send --no-reply "It is live."                                # plain information
erudi-phone status                                                       # open topics, health
erudi-phone close 3                                                      # settled
erudi-phone reopen 3                                                     # not answered after all
```

They read it on a lock screen, without context: project first, then one question that a word can answer. No secrets.

| Exit code | Meaning | Do |
|---|---|---|
| 0 | Sent | Nothing |
| 1 | Failed, nothing arrived | Say so in the conversation, do not insist |
| 3 | The user switched sending off | Respect it, keep it for their return |
| 4 | Unknown | Do not send again. An open topic is reminded later |
| 5 | Looks like a loop | Find out why you send so much |

Answers arrive by themselves, as events. `reply` and `voice` carry text (`voice` is a transcript and can be wrong), `reaction` answers a yes-or-no question. Compare the answer with each open topic, `close` those it settles and `reopen` the others. No answer is neither yes nor no.

## Calls

```bash
erudi-phone call "The migration failed. Shall I roll back?"
erudi-phone hangup
```

- Call when they asked for it, or when it is urgent and messages stay unanswered.
- `call` returns once they pick up. End your turn then: their words arrive as prompts. In Claude Code, run it **in the background** and end your turn at once: a short "about to start" prompt must get through before the phone rings.
- During the call, everything you write is read aloud. One or two short sentences, no lists, links or code. Before using a tool, say in a few words what you are going to look at.
- If they ask you to wait, however they put it, confirm aloud and end with `[wait]`.
- Hang up only when they say goodbye or ask for it: say goodbye, then `erudi-phone hangup`. On `still on the line`, listen first.
- `no answer`: do not insist, send a message.
- `needs_attention` tells about a problem and its `fix`. Do what you can, and give the user the steps for the rest.
- `call_ended` brings the transcript. If `voice_trouble` is set, tell them their voice service failed. If `voicemail` is true, a machine picked up: your message was not delivered. If it is urgent, you may call back once, right away: Do Not Disturb can let a second call within three minutes through. Otherwise, or if that fails, send a message. `still_connected` means that the call could not be hung up: ask the user to look at the Mac.

## Updates

Erudi Phone updates itself. None of these is worth a message or a call, and **run nothing when they arrive**: a permission prompt would block this session, and their messages with it, while the user is away. Wait until they are at their computer.

- `updated`: in Claude Code, offer to run `claude plugin marketplace update erudi && claude plugin update erudi-phone@erudi`, then they type `/reload-plugins`. If auto-update is on for this marketplace, only the second part is needed. In Codex, there is nothing to do.
- `update_undone`: the new version did not stay up, and the one before is back. Nothing to repair: offer to report it, with the end of the log and no personal data.
- `update_available`: it could not be installed by itself. `why_not_done` says what to do.

## Before anything irreversible

A payment, a deletion, a release, a message to somebody else: a 👍 or an "ok" is not enough, and transcripts can be wrong. Have them name the action in full words. An answer by phone does not replace a permission prompt.

## Set up or repair

Not installed, or not finished: read [references/setup.md](references/setup.md) and follow it. You do most of the work, the user does what only they can.

Something is wrong: run `erudi-phone check`, and follow its `->` lines. If the service does not run at all, read the end of `~/.local/state/erudi-phone/service.log`: usually Full Disk Access is missing for `~/.local/opt/erudi-phone/erudi-phone`, or there is no conversation with the owner yet. `listening` false: this session does not have the right name (`main`, unless changed), or nothing connects it. In Claude Code, that is the plugin (`/reload-plugins`). In Codex, the user keeps `erudi-phone connect codex --session <name>` open in a terminal.

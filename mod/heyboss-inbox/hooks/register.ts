import type { EngineInterface, Register } from 'claude-code'

const RETRY_MS = 10_000

type ChildToken = Awaited<ReturnType<EngineInterface['process']['open']>>['token']

type Entry = { id: number; text: string }

// Not yet in the conversation: refused after an interruption, tried again every minute and at the next turn's end.
let pending: Entry[] = []
let attached = false
let target = ''
/** The main conversation's turn, while one is running. */
let turn: string | null = null

/** A phone call in progress. `answer` numbers the owner's last words: every reply carries it. */
let call: { answer: number; speaker: ChildToken | null; turns: number; byOwner: boolean } | null = null

function prompt(line: string): Entry {
  const event = JSON.parse(line)
  const from = ['reply', 'reaction', 'voice', 'transcript', 'edited', 'unsent'].includes(event.type)
    ? 'iMessage from the owner'
    : 'Notice from heyboss'
  return { id: event.event, text: `${from} (follow the heyboss skill): ${line}` }
}

type Words = { answer: number; said: string; interrupted?: string; continued?: boolean; opening_not_said?: string }

/** The rules come with the first words, then now and then: a long call must not bury them. */
const RULES_EVERY = 8

function spoken(words: Words, turn: number, byOwner: boolean): string {
  const notes = []
  if (turn === 0 && byOwner) notes.push('They are the one calling: greet them in a few words and listen to what they want.')
  if (words.interrupted) notes.push(`They spoke over you and did not hear this, or only its start: "${words.interrupted}". Say again what still matters, or refer to it.`)
  if (words.continued) notes.push('You answered before they had finished, and they did not hear you. These are their whole words, put back together: they replace the beginning you already have.')
  if (words.opening_not_said) notes.push(`You have not said your message yet: "${words.opening_not_said}".`)
  return [
    `Live phone call. The owner says: "${words.said}"`,
    ...notes,
    turn % RULES_EVERY !== 0 ? 'Read aloud as you write it: short, spoken, at once.' : 'Everything you write now is read aloud as you write it. Answer at once, in the language they speak, without markdown, lists, links or code. Start with a very short sentence, then one more at most: details only if they ask. Answer from what you already know, with little thinking and no tool, unless the answer would be wrong without one or they ask for it. Before using a tool, say in a few words what you are going to look at. Hang up only if they ask you to or say goodbye; a question about hanging up is not a request. The transcript can be wrong: ask again rather than guess. (heyboss skill, "Appeler")',
  ].join('\n')
}

async function live($: EngineInterface, line: string): Promise<void> {
  const event = JSON.parse(line)
  if (event.call === 'started') {
    const home = await $.env.get('HOME')
    call = { answer: 0, speaker: null, turns: 0, byOwner: event.by === 'owner' }
    call.speaker = (await $.process.open({ argv: [`${home}/.local/bin/heyboss`, 'speak'] })).token
  } else if (event.call === 'said' && call) {
    // Set before submitting: the next model request is the one that reads these words.
    call.answer = event.words.answer
    // Like Ctrl+Enter: what the owner says must not wait for a long tool to finish.
    if (turn !== null) await $.turn.abort({ turnId: turn }).catch(error => $.ui.log(`not interrupted: ${error}`, { to: 'debug' }))
    const result = await $.prompt.submit({ text: spoken(event.words, call.turns++, call.byOwner), wait: false })
    if (result.drop !== undefined) $.ui.log(`words of the call not delivered: ${result.drop}`)
  } else if (event.call === 'ended' && call) {
    const { speaker } = call
    call = null
    if (speaker !== null) await $.process.close({ token: speaker })
  }
}

function speak($: EngineInterface, line: { answer: number; text?: string }): void {
  const speaker = call?.speaker
  if (speaker == null) return
  $.process.send({ token: speaker, text: `${JSON.stringify(line)}\n` }).catch(error => $.ui.log(`speaking failed: ${error}`, { to: 'debug' }))
}

async function isMine($: EngineInterface): Promise<boolean> {
  const { CLAUDE_PID } = await $.process.hookEnv()
  const home = await $.env.get('HOME')
  try {
    const session = JSON.parse(await $.fs.read(`${home}/.claude/sessions/${CLAUDE_PID}.json`))
    return session.sessionId === (await $.session.id()) && session.name === target
  } catch {
    return false
  }
}

async function deliver($: EngineInterface, entry: Entry): Promise<void> {
  const home = await $.env.get('HOME')
  try {
    // wait: false enters a running turn after its current tool calls, and starts one when idle.
    const result = await $.prompt.submit({ text: entry.text, wait: false })
    if (result.drop !== undefined) throw new Error(result.drop)
    await $.process.run([`${home}/.local/bin/heyboss`, 'seen', String(entry.id)])
  } catch (error) {
    $.ui.log(`message kept for later: ${error}`, { to: 'debug' })
    pending.push(entry)
    $.clock.after(60_000, () => flush($))
  }
}

function flush($: EngineInterface): void {
  const retry = pending
  pending = []
  for (const entry of retry) void deliver($, entry)
}

async function listen($: EngineInterface): Promise<void> {
  const home = await $.env.get('HOME')
  let buffer = ''
  for await (const { stream, text } of $.process.spawn({ argv: [`${home}/.local/bin/heyboss`, 'listen'] })) {
    if (stream !== 'stdout') continue
    buffer += text
    const lines = buffer.split('\n')
    buffer = lines.pop() ?? ''
    for (const line of lines) {
      if (line.startsWith('{"event"')) void deliver($, prompt(line))
      else if (line.startsWith('{"call"')) void live($, line).catch(error => $.ui.log(`call: ${error}`))
    }
  }
}

async function attach($: EngineInterface): Promise<void> {
  if (attached || !(await isMine($)) || attached) return
  attached = true
  try {
    await listen($)
  } catch (error) {
    $.ui.log(`listener failed: ${error}`, { to: 'debug' })
  }
  // The listener only ends when something went wrong: start another one.
  attached = false
  $.clock.after(RETRY_MS, () => attach($))
}

export const register: Register = (on, options) => {
  target = String(options.session ?? 'ORCHESTRATOR')

  on('session.start', async ($, e, next) => {
    const started = await next(e)
    if (e.isInteractive) {
      void attach($)
      // The session may get its name a little after it starts.
      $.clock.after(RETRY_MS, () => attach($))
    }
    return started
  })

  // During a call, what the main conversation writes is spoken while it is being written.
  on('turn.step', async function* ($, e, next) {
    const answer = e.agentId === undefined && call ? call.answer : 0
    if (!answer) return yield* next(e)
    const stream = next({ ...e, effort: 'low' })
    while (true) {
      const { value, done } = await stream.next()
      if (done) {
        speak($, { answer })
        return value
      }
      if (value.kind === 'text') speak($, { answer, text: value.text })
      yield value
    }
  })

  on('turn.start', ($, e, next) => {
    if (e.agentId === undefined) turn = e.turnId
    return next(e)
  })

  on('turn.complete', async ($, e, next) => {
    if (e.agentId === undefined && e.turnId === turn) turn = null
    flush($)
    void attach($)
    return next(e)
  })
}

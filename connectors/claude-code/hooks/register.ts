import type { EngineInterface, Register } from 'claude-code'

const RETRY_MS = 10_000
const QUIET_MS = 60_000

type ChildToken = Awaited<ReturnType<EngineInterface['process']['open']>>['token']

type Entry = { id: number; text: string }

// Not yet in the conversation: refused after an interruption, tried again every minute and at the next turn's end.
let pending: Entry[] = []
let attached = false
let target = ''
/** Percentage of the context window; 0 never compacts. */
let compactAt = 0
/** The main conversation's turn, while one is running. */
let turn: string | null = null
/** Which words that turn has been answering. */
let answering: { turnId: string; answer: number } | null = null

/** A phone call in progress. `answer` numbers the owner's last words: every reply carries it. */
let call: { answer: number; speaker: ChildToken | null; turns: number; byOwner: boolean; language: string | null; model: string | null } | null = null

function prompt(line: string): Entry {
  const event = JSON.parse(line)
  const from = ['reply', 'reaction', 'voice', 'transcript', 'edited', 'unsent'].includes(event.type)
    ? 'iMessage from the owner'
    : 'Notice from erudi-phone'
  return { id: event.event, text: `${from} (follow the Erudi Phone skill): ${line}` }
}

type Words = { answer: number; said: string; interrupted?: string; continued?: boolean; just_said?: string; unreadable?: boolean; opening_not_said?: string; waiting?: boolean; called?: boolean }

/** The rules come with the first words, then now and then: a long call must not bury them. */
const RULES_EVERY = 8

function spoken(words: Words, turn: number, byOwner: boolean, language: string | null): string {
  const notes = []
  const inLanguage = language ? `in ${language}, whatever language they speak` : 'in the language they speak'
  if (turn === 0 && byOwner) notes.push(words.opening_not_said ? 'They are the one calling: greet them in a word and answer.' : 'They are the one calling, and have already been greeted.')
  if (words.interrupted) notes.push(`They spoke over you and did not hear this, or only its start: "${words.interrupted}". Say again what still matters, or refer to it.`)
  if (words.continued) notes.push('You answered before they had finished, and they did not hear you. These are their whole words, put back together: they replace the beginning you already have.')
  if (words.just_said) notes.push(`You have just said "${words.just_said}" while they waited: go straight to the answer, without another small word.`)
  if (words.unreadable) notes.push('They spoke, but it could not be transcribed: ask them to say it again.')
  if (words.opening_not_said && !byOwner) notes.push(`You have not said your message yet: "${words.opening_not_said}".`)
  if (words.waiting) notes.push((words.called ? 'You have just asked them whether they were back. ' : '') + 'You are waiting for them. Words meant for somebody else, or that make no sense: reply with [wait] and nothing else. Words meant for you, even "wait, I am coming": always answer aloud, since silence would sound like a bug, and end with [wait] if they are still away.')
  else notes.push('If they ask you to wait, however they put it, always confirm it aloud ("Okay, I\'ll wait.") and end with [wait]; then carry on with your work, if any, without talking.')
  return [
    `Live phone call. The owner says: "${words.said}"`,
    ...notes,
    // Thinking first costs one to four seconds of silence.
    'Do not think before writing: your very first token is the first spoken word of the answer.',
    turn % RULES_EVERY !== 0 ? `Read aloud as you write it: short, spoken, at once, ${inLanguage}.` : `Everything you write now is read aloud as you write it. Answer at once, ${inLanguage}, without markdown, lists, links or code. Start with a very short sentence, then one more at most: details only if they ask. Answer from what you already know, with no tool, unless the answer would be wrong without one or they ask for it. Before using a tool, say in a few words what you are going to look at. Hang up only if they ask you to or say goodbye; a question about hanging up is not a request. The transcript can be wrong: ask again rather than guess. (Erudi Phone skill, phone calls)`,
  ].join('\n')
}

async function live($: EngineInterface, line: string): Promise<void> {
  const event = JSON.parse(line)
  if (event.call === 'preparing') {
    await open($, event.model ?? null)
    // One small turn with the model of the call, so that it has read the conversation before the owner speaks.
    if (event.model) void pass($, 'A phone call with the owner is about to start. Reply with one word: Ready.', 0, 3)
  } else if (event.call === 'started') {
    if (!call) await open($, event.model ?? null)
    if (!call) return
    call.byOwner = event.by === 'owner'
    call.language = event.answer_in ?? null
  } else if (event.call === 'said' && call) {
    // Set before submitting: the next model request is the one that reads these words.
    call.answer = event.words.answer
    const text = spoken(event.words, call.turns++, call.byOwner, call.language)
    // Like Ctrl+Enter: what the owner says must not wait for a long tool to finish.
    if (turn !== null && (!event.words.waiting || event.words.called)) await $.turn.abort({ turnId: turn }).catch(error => $.ui.log(`not interrupted: ${error}`, { to: 'debug' }))
    void pass($, text, event.words.answer, 3) // not awaited: the next words must be able to interrupt this turn
  } else if (event.call === 'ended') {
    await hangUp($)
  }
}

async function open($: EngineInterface, model: string | null): Promise<void> {
  await hangUp($)
  const home = await $.env.get('HOME')
  call = { answer: 0, speaker: null, turns: 0, byOwner: false, language: null, model }
  call.speaker = (await $.process.open({ argv: [`${home}/.local/bin/erudi-phone`, 'speak'] })).token
}

async function hangUp($: EngineInterface): Promise<void> {
  const speaker = call?.speaker ?? null
  call = null
  if (speaker !== null) await $.process.close({ token: speaker }).catch(() => {})
}

/** Words can be refused just after an interruption: tried again, unless newer ones have replaced them. */
async function pass($: EngineInterface, text: string, answer: number, tries: number): Promise<void> {
  let why: unknown
  try {
    why = (await $.prompt.submit({ text, wait: false })).drop
  } catch (error) {
    why = error
  }
  if (why === undefined || call?.answer !== answer) return
  if (tries > 0) $.clock.after(400, () => pass($, text, answer, tries - 1))
  else $.ui.log(`words of the call not delivered: ${why}`)
}

function speak($: EngineInterface, line: { answer?: number; text?: string; done?: boolean; ready?: boolean }): void {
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
    await $.process.run([`${home}/.local/bin/erudi-phone`, 'seen', String(entry.id)])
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
  let calls = Promise.resolve() // one after the other, in order
  for await (const { stream, text } of $.process.spawn({ argv: [`${home}/.local/bin/erudi-phone`, 'listen'] })) {
    if (stream !== 'stdout') continue
    buffer += text
    const lines = buffer.split('\n')
    buffer = lines.pop() ?? ''
    for (const line of lines) {
      if (line.startsWith('{"event"')) void deliver($, prompt(line))
      else if (line.startsWith('{"call"')) calls = calls.then(() => live($, line)).catch(error => $.ui.log(`call: ${error}`))
    }
  }
}

/** The longer the conversation, the slower the answers on the phone. Only once the session has been quiet for a minute. */
async function shorten($: EngineInterface): Promise<void> {
  const busy = () => !attached || call !== null || turn !== null
  if (!compactAt || busy()) return
  const { context } = await $.session.usage()
  if ((context.percent ?? 0) < compactAt || busy()) return
  const instructions = 'Keep in full: open topics, what each session is doing, what the owner decided or asked for, promises made to them, and the next step.'
  await $.session.compact({ instructions }).catch(error => $.ui.log(`not compacted: ${error}`, { to: 'debug' }))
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
  await hangUp($) // if a call is still going on, the next listener is told
  $.clock.after(RETRY_MS, () => attach($))
}

export const register: Register = (on, options) => {
  target = String(options.session ?? 'main')
  compactAt = Number(options.compact_at ?? 0) || 0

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
    if (e.agentId !== undefined || !call) return yield* next(e)
    const { answer, model } = call
    answering = { turnId: e.turnId, answer }
    // The effort is left alone: asking for 'low' made the model think first in half of its answers, against 4 in 44 without.
    const stream = next({ ...e, ...(model ? { model } : {}) })
    while (true) {
      const { value, done } = await stream.next()
      if (done) {
        if (answer) speak($, { answer })
        return value
      }
      if (answer && value.kind === 'text') speak($, { answer, text: value.text })
      yield value
    }
  })

  on('turn.start', ($, e, next) => {
    if (e.agentId === undefined) turn = e.turnId
    return next(e)
  })

  on('turn.complete', async ($, e, next) => {
    if (e.agentId === undefined && e.turnId === turn) turn = null
    if (e.agentId === undefined && answering?.turnId === e.turnId) {
      speak($, answering.answer ? { answer: answering.answer, done: true } : { ready: true })
      answering = null
    }
    flush($)
    void attach($)
    if (e.agentId === undefined && compactAt) $.clock.after(QUIET_MS, () => shorten($))
    return next(e)
  })
}

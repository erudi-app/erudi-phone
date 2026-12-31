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
let call: { answer: number; speaker: ChildToken | null; model: string | null } | null = null

async function live($: EngineInterface, line: string): Promise<void> {
  const event = JSON.parse(line)
  if (event.call === 'preparing') {
    await open($, event.model ?? null)
    // One small turn with the model of the call, so that it has read the conversation before the owner speaks.
    if (event.prompt) void pass($, event.prompt, 0, 3)
  } else if (event.call === 'started') {
    if (!call) await open($, event.model ?? null)
  } else if (event.call === 'said' && call) {
    // Set before submitting: the next model request is the one that reads these words.
    call.answer = event.answer
    // Like Ctrl+Enter: what the owner says must not wait for a long tool to finish.
    if (turn !== null && event.interrupt) await $.turn.abort({ turnId: turn }).catch(error => $.ui.log(`not interrupted: ${error}`, { to: 'debug' }))
    void pass($, event.prompt, event.answer, 3) // not awaited: the next words must be able to interrupt this turn
  } else if (event.call === 'ended') {
    await hangUp($)
  }
}

async function open($: EngineInterface, model: string | null): Promise<void> {
  await hangUp($)
  const home = await $.env.get('HOME')
  call = { answer: 0, speaker: null, model }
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
      if (line.startsWith('{"event"')) {
        const { event: id, prompt: text } = JSON.parse(line)
        if (text === undefined) {
          $.ui.toast('Erudi Phone: the program is older than its plugin. Update it: github.com/erudi-app/erudi-phone#update')
          continue
        }
        void deliver($, { id, text })
      }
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

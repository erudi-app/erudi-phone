import type { EngineInterface, Register } from 'claude-code'

const RETRY_MS = 10_000

type Entry = { id: number; text: string }

// Not yet in the conversation: refused after an interruption, tried again every minute and at the next turn's end.
let pending: Entry[] = []
let attached = false
let target = ''

function prompt(line: string): Entry {
  const event = JSON.parse(line)
  const from = ['reply', 'reaction', 'voice', 'transcript', 'edited', 'unsent'].includes(event.type)
    ? 'iMessage from the owner'
    : 'Notice from heyboss'
  return { id: event.event, text: `${from} (follow the heyboss skill): ${line}` }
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

  on('turn.complete', async ($, e, next) => {
    flush($)
    void attach($)
    return next(e)
  })
}

import { expect, mock, test } from 'claude-code/testing'

/** A session of that name with its context window that full. Returns how many times it was compacted after being idle. */
const compacted = async ($: any, on: any, name: string, percent: number): Promise<number> => {
  let times = 0
  const clock = mock.clock(on)
  on('env.get', () => ({ value: '/home/me' }))
  on('session.id', () => ({ value: 'S' }))
  on('process.hookEnv', () => ({ value: { CLAUDE_PID: '1' } }))
  on('fs.read', () => ({ value: JSON.stringify({ sessionId: 'S', name }) }))
  on('process.spawn', async function* () {
    await clock.sleep(10_000_000) // the listener stays connected
    return { code: 0 }
  })
  on('session.usage', () => ({ value: { context: { percent } } }))
  on('session.compact', () => {
    times++
    return { skip: 'only counted' }
  })
  on('session.start', () => ({ cwd: '/' }))
  on('turn.complete', () => ({ text: '' }))
  await $.session.start({ isInteractive: true, cwd: '/' })
  await clock.settle()
  await $.turn.complete({ turnId: 'T', answer: '' })
  await clock.advance(59_000)
  expect(times).toBe(0)
  await clock.advance(2_000)
  return times
}

const OPTIONS = { options: { session: 'BOSS', compact_at: 20 } }

test('compacts its session once idle, when it is too long', OPTIONS, async ($, on) => {
  expect(await compacted($, on, 'BOSS', 25)).toBe(1)
})

test('leaves a short conversation alone', OPTIONS, async ($, on) => {
  expect(await compacted($, on, 'BOSS', 12)).toBe(0)
})

test('leaves the other sessions alone', OPTIONS, async ($, on) => {
  expect(await compacted($, on, 'SHOP', 80)).toBe(0)
})

test('never compacts unless asked to', { options: { session: 'BOSS' } }, async ($, on) => {
  expect(await compacted($, on, 'BOSS', 80)).toBe(0)
})

/** What is asked of the model for one answer during a call. */
test('changes the model during a call, and nothing else', OPTIONS, async ($: any, on: any) => {
  const asked: unknown[] = []
  const clock = mock.clock(on)
  on('env.get', () => ({ value: '/home/me' }))
  on('session.id', () => ({ value: 'S' }))
  on('process.hookEnv', () => ({ value: { CLAUDE_PID: '1' } }))
  on('fs.read', () => ({ value: JSON.stringify({ sessionId: 'S', name: 'BOSS' }) }))
  on('process.spawn', async function* () {
    yield { stream: 'stdout', text: '{"call":"started","by":"owner","model":"sonnet"}\n' }
    await clock.sleep(10_000_000)
    return { code: 0 }
  })
  on('process.open', () => ({ value: { token: 'speaker' } }))
  on('process.send', () => ({ value: undefined }))
  on('session.start', () => ({ cwd: '/' }))
  on('turn.step', async function* (_: any, e: any) {
    asked.push([e.model, e.effort])
    yield { kind: 'text', index: 0, text: 'Hi.' }
    return { turnId: e.turnId, index: e.index, answer: 'Hi.', toolUses: [], stopReason: 'end_turn' }
  })
  await $.session.start({ isInteractive: true, cwd: '/' })
  await clock.settle()
  const stream = $.turn.step({ turnId: 'T', index: 0, model: 'opus', effort: 'high', messageCount: 1 })
  while (!(await stream.next()).done);
  expect(asked).toEqual([['sonnet', 'high']])
})

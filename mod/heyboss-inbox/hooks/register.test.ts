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

// The bridge against a fake DeepSeek Harness host: `node --test test/*.test.js`.

import assert from 'node:assert/strict'
import fs from 'node:fs'
import net from 'node:net'
import os from 'node:os'
import path from 'node:path'
import { test } from 'node:test'

import { Bridge, PROTOCOL, CONTROL_VERSION, apply, parseAnswers, serve, socketPath } from '../index.js'

function host() {
  const calls = []
  return {
    calls,
    agents: {
      list: () => [
        { id: 'session-a', status: 'running' },
        { id: 'session-b', status: 'idle' },
      ],
    },
    sessionController: {
      async prompt(request, signal) {
        assert.ok(signal instanceof AbortSignal)
        calls.push(['prompt', request])
        return { accepted: true }
      },
      async cancel(request) {
        calls.push(['cancel', request])
        return { accepted: true }
      },
    },
  }
}

const approval = (signal) => ({
  agent: { id: 'session-a' },
  toolName: 'bash',
  callId: 'call-1',
  reason: 'rm -rf build',
  signal,
})

const tick = () => new Promise((resolve) => setTimeout(resolve, 5))

function bound(bridge, op, extra = {}) {
  return { id: 'call-1', op, ...extra, control: { version: CONTROL_VERSION,
    domain: 'app', epoch: bridge.epoch, operationId: 'operation-a', sessionId: 'session-a' } }
}

test('the local contract binds App capabilities, epoch and session before host calls', async () => {
  const ctx = host()
  const bridge = new Bridge(ctx)
  const hello = await bridge.handle({ op: 'hello' })
  assert.equal(hello.protocol, 1, 'legacy protocol stays stable')
  assert.equal(hello.control.domain, 'app')
  assert.ok(hello.control.capabilities.includes('prompt.lookup'))
  for (const [field, value] of [['domain', 'cli'], ['epoch', 'old'], ['version', 2]]) {
    const req = bound(bridge, 'prompt', { sessionId: 'session-a', requestId: 'r1', text: 'hello' })
    req.control[field] = value
    await assert.rejects(bridge.handle(req), /binding/)
  }
  await assert.rejects(bridge.handle(bound(bridge, 'prompt', {
    sessionId: 'session-b', requestId: 'r1', text: 'hello',
  })), /another session/)
  await assert.rejects(bridge.handle(bound(bridge, 'set-model')), /not offered/)
  assert.equal(ctx.calls.length, 0)
  await bridge.handle(bound(bridge, 'prompt', { sessionId: 'session-a', requestId: 'r1', text: 'hello' }))
  assert.equal(ctx.calls.length, 1)
})

test('lookup projects only native user receipts and never resumes or prompts', async () => {
  const ctx = host()
  ctx.agents.get = (id) => id === 'session-a' ? {
    inbox: { nextTurn: [{ source: { kind: 'user', rpcId: 'queued' } }], nextStep: [] },
    session: { snapshotEvents: () => [
      { type: 'user/message', data: { source: { kind: 'user', rpcId: 'received' } } },
      { type: 'assistant/message', data: { source: { kind: 'user', rpcId: 'wrong' } } },
    ] },
  } : undefined
  const bridge = new Bridge(ctx)
  for (const requestId of ['queued', 'received', 'wrong', 'missing']) {
    const result = await bridge.handle(bound(bridge, 'prompt.lookup', { sessionId: 'session-a', requestId }))
    assert.equal(result.sessionId, 'session-a')
    assert.equal(result.requestId, requestId)
    assert.equal(result.records.length, ['queued', 'received'].includes(requestId) ? 1 : 0)
  }
  assert.deepEqual((await bridge.handle({ op: 'prompt.lookup', sessionId: 'cold', requestId: 'received' })).records, [])
  assert.equal(ctx.calls.length, 0)
})

test('host failures retain an unknown outcome, while validation is not submitted', async () => {
  const ctx = host()
  ctx.sessionController.prompt = async () => { throw new Error('lost host response') }
  const bridge = new Bridge(ctx)
  await assert.rejects(bridge.handle(bound(bridge, 'prompt', {
    sessionId: 'session-a', requestId: 'r1', text: 'hello',
  })), (error) => error.delivery === 'unknown')
  await assert.rejects(bridge.handle(bound(bridge, 'prompt', {
    sessionId: 'session-a', requestId: 'r1', text: '',
  })), (error) => error.delivery === undefined)
  await assert.rejects(bridge.handle(null), /object/)
})

test('an interaction is session-bound and consumed before a concurrent second answer', async () => {
  const bridge = new Bridge(host())
  const outcome = bridge.offer(bridge.approvals, approval(new AbortController().signal),
    () => new Promise(() => {}), () => ({}), () => false)
  await tick()
  const [id] = bridge.approvals.keys()
  const other = bound(bridge, 'approve', { approvalId: id, outcome: 'rejected' })
  other.control.sessionId = 'session-b'
  await assert.rejects(bridge.handle(other), /another session/)
  const req = bound(bridge, 'approve', { approvalId: id, outcome: 'rejected' })
  const first = bridge.handle(req)
  const second = bridge.handle(req)
  await first
  await assert.rejects(second, /no such approval/)
  assert.equal(await outcome, 'rejected')
})

test('state lists live sessions and what waits for a person', async () => {
  const bridge = new Bridge(host())
  const state = await bridge.handle({ op: 'state' })
  assert.deepEqual(state.sessions, [
    { id: 'session-a', running: true },
    { id: 'session-b', running: false },
  ])
  assert.deepEqual(state.approvals, [])
  assert.equal((await bridge.handle({ op: 'hello' })).protocol, PROTOCOL)
})

test('a prompt goes through the session controller with its request id', async () => {
  const ctx = host()
  const bridge = new Bridge(ctx)
  await bridge.handle({ op: 'prompt', sessionId: 'session-b', requestId: 'r1', text: 'hello' })
  assert.deepEqual(ctx.calls[0], [
    'prompt',
    { requestId: 'r1', sessionId: 'session-b', mode: 'queue', content: [{ type: 'text', text: 'hello' }] },
  ])
  await bridge.handle({ op: 'cancel', sessionId: 'session-a' })
  assert.deepEqual(ctx.calls[1], ['cancel', { sessionId: 'session-a' }])
  await assert.rejects(bridge.handle({ op: 'prompt', sessionId: 's', requestId: 'r', text: '  ' }))
  await assert.rejects(bridge.handle({ op: 'prompt', sessionId: 's', text: 'x' }))
  await assert.rejects(
    bridge.handle({ op: 'prompt', sessionId: 's', requestId: 'r', text: 'x', mode: 'later' }),
  )
  await assert.rejects(bridge.handle({ op: 'rename' }))
})

test("Muster's answer wins and withdraws the window's prompt", async () => {
  const bridge = new Bridge(host())
  const req = approval(new AbortController().signal)
  let windowSignal
  const window = Promise.withResolvers()
  const outcome = bridge.offer(
    bridge.approvals,
    req,
    () => {
      windowSignal = req.signal
      return window.promise
    },
    () => ({ toolName: 'bash' }),
    (o) => o === 'unavailable',
  )
  await tick()
  const [waiting] = (await bridge.handle({ op: 'state' })).approvals
  assert.equal(waiting.sessionId, 'session-a')
  assert.equal(waiting.toolName, 'bash')
  await bridge.handle({ op: 'approve', approvalId: waiting.id, outcome: 'rejected' })
  assert.equal(await outcome, 'rejected')
  assert.ok(windowSignal.aborted, 'the window prompt is withdrawn')
  assert.deepEqual((await bridge.handle({ op: 'state' })).approvals, [])
  await assert.rejects(bridge.handle({ op: 'approve', approvalId: waiting.id, outcome: 'rejected' }))
})

test("the window's answer wins and leaves nothing waiting", async () => {
  const bridge = new Bridge(host())
  const req = approval(new AbortController().signal)
  const outcome = await bridge.offer(
    bridge.approvals,
    req,
    async () => 'allowed-once',
    () => ({}),
    (o) => o === 'unavailable',
  )
  assert.equal(outcome, 'allowed-once')
  assert.equal(bridge.approvals.size, 0)
  assert.ok(!req.signal.aborted)
})

test('with no window open, a present Muster still answers', async () => {
  const bridge = new Bridge(host())
  await bridge.handle({ op: 'state' })
  const req = approval(new AbortController().signal)
  const outcome = bridge.offer(
    bridge.approvals,
    req,
    async () => 'unavailable',
    () => ({}),
    (o) => o === 'unavailable',
  )
  await tick()
  const [waiting] = (await bridge.handle({ op: 'state' })).approvals
  await bridge.handle({ op: 'approve', approvalId: waiting.id, outcome: 'allowed-once' })
  assert.equal(await outcome, 'allowed-once')
})

test('with no window and no Muster, the request fails closed at once', async () => {
  const bridge = new Bridge(host())
  const outcome = await bridge.offer(
    bridge.approvals,
    approval(new AbortController().signal),
    async () => 'unavailable',
    () => ({}),
    (o) => o === 'unavailable',
  )
  assert.equal(outcome, 'unavailable')
  const question = bridge.offer(
    bridge.questions,
    { agent: { id: 'session-a' }, questions: [] },
    async () => {
      throw new Error('no user-questions answerer accepted the request')
    },
    () => ({}),
    () => false,
  )
  await assert.rejects(question, /no user-questions answerer/)
})

test('a request cancelled by its tool stops waiting', async () => {
  const bridge = new Bridge(host())
  const abort = new AbortController()
  const outcome = bridge.offer(
    bridge.approvals,
    approval(abort.signal),
    () => new Promise(() => {}),
    () => ({}),
    (o) => o === 'unavailable',
  )
  abort.abort(new Error('tool cancelled'))
  await assert.rejects(outcome, /tool cancelled/)
  assert.equal(bridge.approvals.size, 0)
})

test('a request that cannot carry another signal stays with the window', async () => {
  const bridge = new Bridge(host())
  const req = Object.freeze(approval(new AbortController().signal))
  const outcome = await bridge.offer(bridge.approvals, req, async () => 'rejected', () => ({}), () => false)
  assert.equal(outcome, 'rejected')
  assert.equal(bridge.approvals.size, 0)
})

test('answers name only the questions and options asked', () => {
  const questions = [
    { id: 'q1', options: [{ label: 'A' }, { label: 'B' }], multiSelect: false },
    { id: 'q2', options: [{ label: 'X' }, { label: 'Y' }], multiSelect: true },
  ]
  assert.deepEqual(
    parseAnswers(questions, [
      { id: 'q1', selected: [], custom: 'my own' },
      { id: 'q2', selected: ['X', 'Y'] },
    ]),
    [
      { id: 'q1', selected: [], custom: 'my own' },
      { id: 'q2', selected: ['X', 'Y'] },
    ],
  )
  assert.throws(() => parseAnswers(questions, [{ id: 'q3', selected: [] }]))
  assert.throws(() => parseAnswers(questions, [{ id: 'q1', selected: ['C'] }]))
  assert.throws(() => parseAnswers(questions, [{ id: 'q1', selected: ['A', 'B'] }]))
  assert.throws(() =>
    parseAnswers(questions, [
      { id: 'q1', selected: ['A'] },
      { id: 'q1', selected: ['B'] },
    ]),
  )
})

test('a socket that cannot be served leaves the bridge off without throwing', async () => {
  const messages = []
  const close = serve(new Bridge(host()), `/tmp/${'x'.repeat(120)}/bridge.sock`, (m) => messages.push(m))
  assert.match(messages[0], /longer than/)
  await close()
  const file = path.join(fs.mkdtempSync(path.join(os.tmpdir(), 'dsh-')), 'file')
  fs.writeFileSync(file, '')
  const blocked = serve(new Bridge(host()), path.join(file, 'muster', 'bridge.sock'), (m) => messages.push(m))
  assert.match(messages[1], /not serving/)
  await blocked()
})

test('the plugin registers its socket as an effect of its fiber', () => {
  const effects = []
  const listeners = []
  const ctx = {
    ...host(),
    on: (name) => listeners.push(name),
    effect: (execute, label) => effects.push(label),
  }
  apply(ctx)
  assert.deepEqual(listeners, ['approval/request', 'user-questions/request'])
  assert.deepEqual(effects, ['muster bridge: socket'])
})

test('a question card is answered through the socket', async () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'dsh-'))
  const socket = socketPath({ DSH_HOME: dir })
  const bridge = new Bridge(host())
  const close = serve(bridge, socket)
  await new Promise((resolve) => setTimeout(resolve, 50))
  assert.equal(fs.statSync(socket).mode & 0o777, 0o600)
  assert.equal(fs.statSync(path.dirname(socket)).mode & 0o777, 0o700)
  const call = (request) =>
    new Promise((resolve, reject) => {
      const client = net.connect(socket)
      let data = ''
      client.setEncoding('utf8')
      client.on('data', (chunk) => {
        data += chunk
        if (data.includes('\n')) {
          client.end()
          resolve(JSON.parse(data))
        }
      })
      client.on('error', reject)
      client.write(`${JSON.stringify(request)}\n`)
    })
  await call({ id: 1, op: 'hello' })
  const answer = bridge.offer(
    bridge.questions,
    { agent: { id: 'session-a' }, questions: [{ id: 'q1', question: 'Which?', options: [{ label: 'A' }] }] },
    () => new Promise(() => {}),
    (req) => ({ questions: req.questions }),
    () => false,
  )
  await tick()
  const state = await call({ id: 2, op: 'state' })
  const [waiting] = state.result.questions
  assert.equal(waiting.questions[0].question, 'Which?')
  const reply = await call({ id: 3, op: 'answer', questionId: waiting.id, answers: [{ id: 'q1', selected: ['A'] }] })
  assert.deepEqual(reply, { id: 3, ok: true, result: { accepted: true } })
  assert.deepEqual(await answer, { answers: [{ id: 'q1', selected: ['A'] }] })
  const refused = await call({ id: 4, op: 'answer', questionId: waiting.id, answers: [] })
  assert.equal(refused.ok, false)
  await close()
  fs.rmSync(dir, { recursive: true, force: true })
})

test('task methods require a desktop host, fresh binding and matching native facts', async () => {
  const saved = process.env.DSH_HOME
  const store = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'dsh-task-')))
  process.env.DSH_HOME = store
  try {
    const id = 'session-aaaaaaaa-abcd-4abc-8abc-0123456789ab'
    let creates = 0
    let resolves = 0
    let header = { id, cwd: store }
    const ctx = { agents: { get: () => ({ session: { header } }) },
      sessionQuery: { observeSession: async () => ({ header, [Symbol.dispose]() {} }) },
      sessionController: {
        create: async () => { creates++; return { sessionId: id } },
        resolveAgent: async () => { resolves++; return { agent: { session: { header } } } },
      } }
    const bridge = new Bridge(ctx, true)
    const other = new Bridge(ctx, false)
    const request = { op: 'task.create.v1', sessionId: id, cwd: store, store }
    const bound = (b, op = request.op) => ({ ...request, op, control: { version: CONTROL_VERSION,
      domain: 'app', epoch: b.epoch, operationId: 'local-operation', sessionId: id } })
    await assert.rejects(bridge.handle(request), /binding/)
    await assert.rejects(other.handle(bound(other)), /not offered/)
    await assert.rejects(bridge.handle(bound(other)), /expired/)
    await assert.rejects(bridge.handle({ ...bound(bridge), store: store + '/other' }), /profile/)
    await assert.rejects(bridge.handle(bound(bridge)), /already exists/)
    header = { id, cwd: store + '/different' }
    await assert.rejects(bridge.handle(bound(bridge, 'task.resume.v1')), /identity differs/)
    assert.equal(creates + resolves, 0)
    ctx.sessionQuery.observeSession = async () => { throw new Error('storage offline') }
    await assert.rejects(bridge.handle(bound(bridge)), /storage offline/)
    assert.equal(creates, 0)
    ctx.sessionQuery.observeSession = async () => { throw Object.assign(new Error('missing'), { code: 'SESSION_QUERY_SESSION_NOT_FOUND' }) }
    await assert.rejects(bridge.handle(bound(bridge)), err => err.delivery === 'unknown')
    assert.equal(creates, 1)
    assert.equal(resolves, 0)
  } finally {
    if (saved === undefined) delete process.env.DSH_HOME
    else process.env.DSH_HOME = saved
    fs.rmSync(store, { recursive: true, force: true })
  }
})

test('desktop RPC reads a cold session without resume, bound to one epoch and session', async () => {
  const ctx = host()
  const header = { id: 'session-c', createdAt: 123, cwd: '/example' }
  const events = Array.from({length:1025}, (_, time) => ({time}))
  ctx.sessionQuery = {
    listSessions: async () => [{header}],
    readTitleSnapshots: async ids => [{status:'fulfilled',value:{session:{id:ids[0]},title:{title:'Example',updatedAt:234}}}],
    readSession: async () => ({session:header, events}),
  }
  ctx.workspaceRegistry = {list: () => [], archivedSessionIds: [], pinnedSessionIds: [header.id]}
  const bridge = new Bridge(ctx, true)
  const control = sessionId => ({version:1, domain:'app', epoch:bridge.epoch, sessionId, operationId:'read'})
  const list = {op:'session.list.v1', control:control('catalog')}
  const catalog = await bridge.handle(list)
  assert.equal(catalog.sessions[0].id, header.id)
  assert.equal(catalog.sessions[0].title, 'Example')
  assert.deepEqual(catalog.workspace.global.pinnedSessionIds, [header.id])
  const read = {op:'session.history.v1',sessionId:header.id,control:control(header.id),offset:0}
  const first = await bridge.handle(read)
  assert.equal(first.events.length, 1024)
  events.push({time:1025})
  const next = await bridge.handle({...read,offset:1024,total:first.total})
  assert.deepEqual(next.events,[{time:1024}])
  await assert.rejects(bridge.handle({...read,control:undefined}))
  await assert.rejects(bridge.handle({...read,sessionId:'session-b'}))
  await assert.rejects(new Bridge(ctx,true).handle(read))
  await assert.rejects(bridge.handle({...read,offset:1,total:3000}))
  assert.deepEqual(ctx.calls,[])
})

import assert from 'node:assert/strict'
import test from 'node:test'
import { Captions, DuplexPeer, isWaitingFiller } from '../public/duplex.js'
import { Conversation } from '../public/audio.js'
import { voiceLine, voiceToolName } from '../public/voice-receipts.js'

test('Overlapping live speakers retain separate captions, never interim text', () => {
  const queue = new Captions()
  const push = (id, kind, more = {}) =>
    queue.read({ transcript_id: id, event_type: 'output.transcript.' + kind, ...more })
  push('1', 'start', { source: 'user' })
  push('1', 'delta', { text: 'Discard', transcription_type: 'interim' })
  push('2', 'start', { source: 'model' })
  push('2', 'delta', { text: 'Starting ' })
  push('1', 'delta', { text: 'Wait' })
  push('2', 'delta', { text: 'now' })
  assert.deepEqual(push('1', 'stop'), { type: 'text', role: 'user', text: 'Wait', final: true })
  assert.deepEqual(push('2', 'stop'), { type: 'text', role: 'agent', text: 'Starting now', final: true })
  assert.equal(push('2', 'stop'), undefined)
  for (let i = 0; i < 100; i++) {
    push(String(i), 'start', { source: 'model' })
    push(String(i), 'delta', { text: 'X'.repeat(6000) })
  }
  assert.equal(queue.streams.size, 24)
  assert.equal(push('0', 'stop').text.length, 4000)
})
test('Duplex stream start and local speech leave the reply indicator quiet on both transports', () => {
  for (const network of ['webrtc', 'socket']) {
    const track = { enabled: true }
    const modes = []
    const peer = new DuplexPeer({
      media: { getAudioTracks: () => [track] },
      receive: (e) => modes.push(e.mode),
    })
    let rms = 0,
      playing = true
    if (network === 'webrtc') peer.leg = { output: { level: () => rms } }
    else
      peer.direct = {
        player: {
          get energy() {
            return rms
          },
          active: () => playing,
        },
        setMuted() {},
      }
    peer.input = { level: () => 0.9 }
    peer.setMuted(false)
    peer.content({ event_type: 'output.audio.start' })
    assert.equal(peer.sampleLevels(2000), 0.9)
    rms = 0.004
    peer.sampleLevels(4100)
    assert.deepEqual(modes, [])
    rms = 0.15
    peer.sampleLevels(4200)
    rms = 0.012
    peer.sampleLevels(4390)
    peer.content({ event_type: 'output.audio.stop' })
    rms = 0
    peer.sampleLevels(4610)
    assert.deepEqual(modes, ['speaking'])
    peer.sampleLevels(4660)
    peer.sampleLevels(5000)
    rms = 0.33
    playing = false
    if (network === 'socket') peer.sampleLevels(5100)
    assert.deepEqual(modes, ['speaking', 'listening'])
    playing = true
    peer.setMuted(true)
    assert.equal(peer.sampleLevels(5200), 0.33)
    assert.deepEqual(modes, ['speaking', 'listening'])
    peer.setMuted(false)
    peer.sampleLevels(5300)
    assert.equal(modes.at(-1), 'speaking')
    peer.setMuted(true)
    rms = 0
    peer.setMuted(false)
    peer.sampleLevels(5350)
    assert.deepEqual(modes, ['speaking', 'listening', 'speaking'])
    peer.reconnecting = true
    rms = 0.35
    assert.equal(peer.sampleLevels(5900), 0)
    peer.reconnecting = false
    peer.ending = true
    assert.equal(peer.sampleLevels(5990), 0)
    assert.equal(modes.length, 3)
  }
})

function rig(t, send = async () => ({ sdp: 'answer' })) {
  const received = [],
    pcs = []
  class Channel {
    label = 'events'
    readyState = 'open'
    output = []
    send(raw) {
      const event = JSON.parse(raw)
      this.output.push(event)
      if (event.event_type === 'interaction.complete') this.incoming({ event_type: 'interaction.completed' })
    }
    incoming(event) {
      this.onmessage({ data: new TextEncoder().encode(JSON.stringify(event)).buffer })
    }
    close() {
      this.readyState = 'closed'
      this.onclose?.()
    }
  }
  class PC {
    constructor() {
      pcs.push(this)
    }
    close() {
      this.closed = true
    }
    addTrack(track) {
      assert(!track.enabled)
    }
    createDataChannel() {
      return (this.local = new Channel())
    }
    async createOffer() {
      return { sdp: 'offer' }
    }
    async setLocalDescription(v) {
      this.localDescription = v
      this.onicecandidate?.({ candidate: { candidate: 'private' } })
    }
    async setRemoteDescription(v) {
      assert.equal(v.sdp, 'answer')
      this.remote = new Channel()
      this.ondatachannel({ channel: this.remote })
      this.remote.incoming({ event_type: 'interaction.connected' })
    }
  }
  const previous = globalThis.RTCPeerConnection
  globalThis.RTCPeerConnection = PC
  t.after(() => {
    if (previous) globalThis.RTCPeerConnection = previous
    else delete globalThis.RTCPeerConnection
  })
  const mic = { enabled: true }
  const peer = new DuplexPeer({
    id: 'test',
    media: { getAudioTracks: () => [mic] },
    send,
    receive: (e) => received.push(e),
  })
  t.after(() => peer.end())
  return { peer, pcs, mic, received }
}
test('Duplex replies on inbound events channel, honors mute and never issues a text/audio command over data', async (t) => {
  const operations = []
  const diags = []
  const { peer, pcs, mic } = rig(t, async (op, data) => {
    if (op === 'voice_diag') {
      diags.push(data)
      return { ok: true }
    }
    operations.push(op)
    if (op === 'voice_tool') {
      assert.equal(data.name, 'save_memory')
      return { saved: true }
    }
    return { sdp: 'answer' }
  })
  await peer.attach()
  const { local, remote } = pcs[0]
  const save = { call_id: 'a', arguments: { fact: 'sea' }, name: 'save_memory' }
  await peer.invoke(save)
  assert.equal(remote.output[0].is_error, true)
  assert(!mic.enabled)
  peer.setMuted(false)
  await peer.invoke({ ...save, call_id: 'b' })
  await peer.invoke({ ...save, name: 'approve', call_id: 'blocked' })
  assert(mic.enabled)
  assert.equal(remote.output[1].result.saved, true)
  assert.equal(remote.output[2].is_error, true)
  assert.deepEqual(operations, ['voice_offer', 'voice_tool'])
  assert.deepEqual(
    diags.map((d) => [d.kind, d.name, d.callId, d.preIpc]),
    [
      ['function_call_received', 'save_memory', 'a', false],
      ['function_call_error', 'save_memory', 'a', true],
      ['function_call_received', 'save_memory', 'b', false],
      ['function_call_received', 'approve', 'blocked', false],
      ['function_call_error', 'approve', 'blocked', true],
    ],
  )
  await peer.end()
  assert(!mic.enabled && pcs[0].closed && peer.acknowledged)
  assert.deepEqual(local.output, [])
  assert.deepEqual(
    remote.output.map((v) => v.event_type),
    ['function_result', 'function_result', 'function_result', 'interaction.complete'],
  )
})
test('A drain is scoped to the old leg, reuses one local session and preserves mute', async (t) => {
  const { peer, pcs, mic, received } = rig(t)
  await peer.attach()
  const { remote } = pcs[0]
  remote.incoming({ event_type: 'interaction.requires_reconnection' })
  remote.close()
  await new Promise((r) => setImmediate(r))
  assert.equal(pcs.length, 2)
  assert(pcs[0].closed && !pcs[1].closed && !mic.enabled)
  remote.incoming({ event_type: 'interaction.completed' })
  assert.deepEqual(
    received.map((e) => e.mode),
    ['reconnecting', 'listening'],
  )
  await peer.end()
  assert(pcs.every((pc) => pc.closed))
})
test('Hangup during signaling discards a late answer and never starts the mic', async (t) => {
  const pending = Promise.withResolvers()
  const { peer, pcs, mic } = rig(t, () => pending.promise)
  const start = peer.attach()
  await new Promise((r) => setImmediate(r))
  await peer.end()
  pending.resolve({ sdp: 'answer' })
  await start
  assert(pcs[0].closed && !mic.enabled)
  assert.equal(pcs[0].remote, undefined)
})
test('Stop preempts pending tools and stale results cannot replay after cancellation', async (t) => {
  const pending = Promise.withResolvers()
  const { peer, pcs } = rig(t, async (op, obj) =>
    op === 'voice_offer'
      ? { sdp: 'answer' }
      : op === 'voice_diag'
        ? { ok: true }
        : obj.name === 'pause_or_stop_agent'
          ? { stopped: true }
          : pending.promise,
  )
  await peer.attach()
  peer.setMuted(false)
  const task = peer.invoke({ name: 'run_desktop_task', call_id: 'run' })
  await peer.invoke({ name: 'pause_or_stop_agent', call_id: 'stop' })
  pending.resolve({ done: true })
  await task
  await peer.invoke({ name: 'run_desktop_task', call_id: 'next' })
  assert.deepEqual(
    pcs[0].remote.output.map((v) => v.call_id),
    ['stop', 'next'],
  )
})
test('Mute survives speaker and turn events in the unified voice controls', async () => {
  const states = []
  const c = new Conversation(
    async () => ({}),
    (s) => states.push(s),
  )
  c.open = c.ready = true
  const track = {
    enabled: true,
    stop() {
      this.stopped = true
    },
  }
  c.media = { getTracks: () => [track], getAudioTracks: () => [track] }
  await c.toggleMute()
  c.receive({ type: 'mode', mode: 'speaking' })
  c.receive({ type: 'turn' })
  assert(!track.enabled && c.muted)
  assert.deepEqual(states, ['Muted'])
  await c.toggleMute()
  assert(track.enabled)
  await c.end()
  assert(track.stopped)
})
test('Restricted ICE never signals a speculative offer or leaks gathered addresses', async () => {
  const { offerWithRoute } = await import('../public/duplex-audio.js')
  const pc = {
    createOffer: async () => ({ sdp: 'base' }),
    async setLocalDescription(v) {
      this.localDescription = v
    },
  }
  assert.equal(await offerWithRoute(pc, 4), null)
  assert.equal(pc.onicecandidate, null)
  pc.setLocalDescription = async () => {
    pc.localDescription = { sdp: 'base\r\na=candidate:private' }
    pc.onicecandidate({ candidate: { candidate: 'private' } })
  }
  assert.equal(await offerWithRoute(pc, 25), 'base')
})
test('Duplex never starts a second transport while stopping or resuming a call', async (t) => {
  const { peer, pcs, mic } = rig(t, async () => assert.fail('Unexpected signal'))
  const PC = globalThis.RTCPeerConnection
  PC.prototype.setLocalDescription = async function (v) {
    this.localDescription = v
    this.onicecandidate({ candidate: null })
  }
  peer.reconnecting = true
  await assert.rejects(peer.attach(), /WebRTC unavailable/)
  assert.equal(pcs.length, 1)
  assert(pcs[0].closed && !mic.enabled)
  await peer.end()
  await peer.fallback()
  assert.equal(peer.direct, undefined)
})
test('Mute, direct stream handover and stale frames keep the microphone closed until ready', async (t) => {
  const { peer, mic, received } = rig(t)
  const mutes = []
  peer.direct = { setMuted: (value) => mutes.push(value), end() {} }
  peer.setMuted(false)
  assert(mic.enabled)
  peer.bridge({ event_type: 'interaction.requires_reconnection' })
  assert(!mic.enabled)
  peer.setMuted(true)
  peer.bridge({ event_type: 'interaction.connected' })
  assert(!mic.enabled)
  assert.deepEqual(mutes, [false, true, true, true])
  assert.deepEqual(
    received.map((r) => r.mode),
    ['reconnecting', 'listening'],
  )
  await peer.end()
  peer.bridge({ event_type: 'interaction.connected' })
  assert.equal(received.length, 2)
})
test('Streaming audio schedules a shallow lead, drops surplus silence and clears on stop', async () => {
  const { Player, bytes64 } = await import('../public/playout.js')
  let count = 0
  const ctx = {
    currentTime: 0,
    createBuffer(_c, n, hz) {
      return { copyToChannel() {}, duration: n / hz }
    },
    createBufferSource() {
      return {
        connect() {},
        disconnect() {},
        start() {
          count++
        },
        stop() {},
      }
    },
  }
  const player = new Player(ctx, true)
  const silence = bytes64(new Int16Array(960)),
    speech = bytes64(new Int16Array(960).fill(9000))
  for (let i = 0; i < 120; i++) player.push(silence)
  assert(player.until <= 0.25 && player.samples === 0)
  assert(count > 0 && count < 7)
  for (let i = 0; i < 20; i++) player.push(speech)
  assert(player.samples > 0 && player.until <= 0.25)
  const stale = [...player.playing]
  player.stop()
  assert(stale.every((n) => !n.onended))
  assert.equal(player.samples, 0)
  assert.equal(player.until, 0)
  assert.equal(player.playing.size, 0)
})
test('Duplex accepts args/id fallbacks, parses JSON-stringified arguments and reports diagnostics on errors and drops', async (t) => {
  const toolCalls = []
  const diags = []
  const { peer, pcs, received } = rig(t, async (op, data) => {
    if (op === 'voice_offer') return { sdp: 'answer' }
    if (op === 'voice_diag') {
      diags.push(data)
      return { ok: true }
    }
    if (op === 'voice_tool') {
      toolCalls.push(data)
      if (data.callId === 'ipc-fail') throw Error('Desktop interlock busy')
      return { ok: true, goal: data.args.goal }
    }
    return {}
  })
  await peer.attach()
  peer.setMuted(false)
  const { remote } = pcs[0]

  // 1. `id` + `args` object fallback
  await peer.invoke({ name: 'run_desktop_task', id: 'c1', args: { goal: 'Close System Settings' } })
  // 2. JSON-stringified `arguments`
  await peer.invoke({
    name: 'run_desktop_task',
    call_id: 'c2',
    arguments: JSON.stringify({ goal: 'Quit Safari' }),
  })
  // 3. JSON-stringified `args`
  await peer.invoke({
    name: 'save_memory',
    id: 'c3',
    args: JSON.stringify({ fact: 'likes tea' }),
  })
  // 4. Malformed JSON string arguments -> pre-IPC error + function_result error
  await peer.invoke({ name: 'run_desktop_task', call_id: 'bad-json', arguments: '{not-json' })
  // 5. Missing call_id/name -> dropped with diagnostic
  await peer.invoke({ name: 'run_desktop_task' })
  // 6. IPC error -> function_call_error with preIpc: false
  await peer.invoke({ name: 'run_desktop_task', call_id: 'ipc-fail', arguments: { goal: 'Click' } })
  // 7. Malformed JSON on DataChannel -> event_dropped
  remote.onmessage({ data: '{broken' })
  // 8. Server error frame -> server_error diagnostic + fail
  remote.incoming({ event_type: 'error', error: { message: 'quota exhausted' } })

  assert.deepEqual(
    toolCalls.map((c) => [c.callId, c.name, c.args]),
    [
      ['c1', 'run_desktop_task', { goal: 'Close System Settings' }],
      ['c2', 'run_desktop_task', { goal: 'Quit Safari' }],
      ['c3', 'save_memory', { fact: 'likes tea' }],
      ['ipc-fail', 'run_desktop_task', { goal: 'Click' }],
    ],
  )
  assert.equal(remote.output[0].call_id, 'c1')
  assert.equal(remote.output[0].is_error, false)
  assert.equal(remote.output[1].call_id, 'c2')
  assert.equal(remote.output[1].is_error, false)
  assert.equal(remote.output[2].call_id, 'c3')
  assert.equal(remote.output[2].is_error, false)
  assert.equal(remote.output[3].call_id, 'bad-json')
  assert.equal(remote.output[3].is_error, true)
  assert.match(remote.output[3].result.error, /Malformed JSON/)
  assert.equal(remote.output[4].call_id, 'ipc-fail')
  assert.equal(remote.output[4].is_error, true)
  assert.equal(remote.output[4].result.error, 'Desktop interlock busy')

  assert(diags.some((d) => d.kind === 'function_call_received' && d.callId === 'c1'))
  assert(diags.some((d) => d.kind === 'function_call_error' && d.callId === 'bad-json' && d.preIpc === true))
  assert(diags.some((d) => d.kind === 'function_call_dropped' && d.name === 'run_desktop_task' && d.preIpc === true))
  assert(diags.some((d) => d.kind === 'function_call_error' && d.callId === 'ipc-fail' && d.preIpc === false))
  assert(diags.some((d) => d.kind === 'event_dropped' && /Malformed JSON/.test(d.detail)))
  assert(diags.some((d) => d.kind === 'server_error' && d.detail === 'quota exhausted'))
  assert(received.some((e) => e.type === 'ended'))
})

test('Duplex dispatches skydive_act tool calls and maps skydive_act receipts cleanly', async (t) => {
  const toolCalls = []
  const { peer, pcs } = rig(t, async (op, data) => {
    if (op === 'voice_offer') return { sdp: 'answer' }
    if (op === 'voice_diag') return { ok: true }
    if (op === 'voice_tool') {
      toolCalls.push(data)
      return { ok: true, action: data.args.action }
    }
    return {}
  })
  await peer.attach()
  peer.setMuted(false)
  const { remote } = pcs[0]

  await peer.invoke({
    name: 'skydive_act',
    call_id: 'sky-1',
    arguments: { action: 'click', x: 0.42, y: 0.68, label: 'Play button' },
  })
  await peer.invoke({
    name: 'skydive_act',
    id: 'sky-2',
    args: JSON.stringify({ action: 'key', key: 'cmd+l' }),
  })

  assert.deepEqual(
    toolCalls.map((c) => [c.callId, c.name, c.args]),
    [
      ['sky-1', 'skydive_act', { action: 'click', x: 0.42, y: 0.68, label: 'Play button' }],
      ['sky-2', 'skydive_act', { action: 'key', key: 'cmd+l' }],
    ],
  )
  assert.equal(remote.output[0].call_id, 'sky-1')
  assert.equal(remote.output[0].is_error, false)
  assert.equal(remote.output[1].call_id, 'sky-2')
  assert.equal(remote.output[1].is_error, false)

  assert.equal(voiceToolName('skydive_act'), 'Direct action')
  assert.deepEqual(voiceLine({ type: 'tool', name: 'skydive_act', ok: true, receipt: 'acted' }), {
    role: 'tool',
    final: true,
    tone: 'success',
    glyph: 'check-circle',
    firecrawl: false,
    text: 'Direct action sent',
  })
  assert.deepEqual(voiceLine({ type: 'tool', name: 'skydive_act', ok: true, receipt: 'preview' }), {
    role: 'tool',
    final: true,
    tone: 'note',
    glyph: 'eye',
    firecrawl: false,
    text: 'Preview only. No input sent.',
  })
  assert.deepEqual(
    voiceLine({ type: 'tool', name: 'skydive_act', ok: false, receipt: 'accessibility' }),
    {
      role: 'tool',
      final: true,
      tone: 'stopped',
      glyph: 'warning-circle',
      text: 'Check Accessibility in Desktop setup.',
      access: true,
    },
  )
})

test('Duplex stuck-waiting watchdog fires after 3 idle waiting fillers in 25s and stays quiet while a tool runs', async (t) => {
  const diags = []
  const pendingTool = Promise.withResolvers()
  const { peer } = rig(t, async (op) => {
    if (op === 'voice_offer') return { sdp: 'answer' }
    if (op === 'voice_diag') {
      diags.push(op)
      return { ok: true }
    }
    if (op === 'voice_tool') return pendingTool.promise
    return {}
  })
  const diagEvents = []
  const origSend = peer.send
  peer.send = async (op, data) => {
    if (op === 'voice_diag') diagEvents.push(data)
    return origSend(op, data)
  }
  await peer.attach()
  peer.setMuted(false)

  assert.equal(isWaitingFiller("I'm still waiting on confirmation."), true)
  assert.equal(isWaitingFiller('It is taking a second to finish.'), true)
  assert.equal(isWaitingFiller("I'll let you know the moment it lands."), true)
  assert.equal(isWaitingFiller('Done, I clicked the play button.'), false)

  // 1. While a real tool is in flight (activeTools > 0), 3 waiting fillers must NOT trigger.
  const inflight = peer.invoke({
    name: 'run_desktop_task',
    call_id: 'busy-1',
    arguments: { goal: 'Open Notes' },
  })
  await new Promise((r) => setImmediate(r))
  assert.equal(peer.activeTools, 1)
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: 'Still waiting on confirmation.' }, 1000), false)
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: 'Taking a second here.' }, 5000), false)
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: "I'll let you know the second it finishes." }, 9000), false)
  assert.equal(diagEvents.filter((d) => d.kind === 'duplex_stall_detected').length, 0)

  pendingTool.resolve({ ok: true })
  await inflight
  assert.equal(peer.activeTools, 0)
  assert.equal(peer.pending.size, 0)

  // 2. Non-filler or user speech resets the streak, and >25s spacing ages out old hits.
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: 'Still waiting on that.' }, 10000), false)
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: 'Taking a second.' }, 15000), false)
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: 'Okay, here is what I see.' }, 18000), false)
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: 'Still waiting on confirmation.' }, 20000), false)
  assert.equal(peer.trackStall({ type: 'text', role: 'agent', text: 'Taking a second.' }, 46000), false)
  assert.equal(diagEvents.filter((d) => d.kind === 'duplex_stall_detected').length, 0)

  // 3. Three consecutive idle waiting fillers within 25s emit duplex_stall_detected via live captions.
  const emitAgentCaption = (id, text) => {
    peer.content({ event_type: 'output.transcript.start', transcript_id: id, source: 'model' })
    peer.content({ event_type: 'output.transcript.delta', transcript_id: id, text })
    peer.content({ event_type: 'output.transcript.stop', transcript_id: id })
  }
  emitAgentCaption('s1', "I'm still waiting on confirmation.")
  emitAgentCaption('s2', 'It is taking a second.')
  assert.equal(diagEvents.filter((d) => d.kind === 'duplex_stall_detected').length, 0)
  emitAgentCaption('s3', "I'll let you know the moment it comes through.")
  const stalls = diagEvents.filter((d) => d.kind === 'duplex_stall_detected')
  assert.equal(stalls.length, 1)
  assert.equal(stalls[0].id, 'test')
  assert(diags.length > 0)
})

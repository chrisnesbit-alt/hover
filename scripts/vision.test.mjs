import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import {
  CAM_HEIGHT,
  CAM_WIDTH,
  COMPACT_MAX_WIDTH,
  COMPACT_MIN_WIDTH,
  COMPACT_PILL_HEIGHT,
  COMPACT_PIP_HEIGHT,
  COMPACT_PIP_MIN_WIDTH,
  MAX_JPEG_BYTES,
  VisionSession,
  base64ByteLength,
  cameraError,
  compactPillSize,
  compositeDualFrame,
  encodeCanvasJpeg,
  fitDimensions,
  stripDataUrl,
  triggerVisionSource,
} from '../public/vision.js'
import { consoleView } from '../public/layout.js'
import { canShowVisionControls } from '../public/voice-controls.js'
import { voiceLine } from '../public/voice-receipts.js'
import { DuplexPeer } from '../public/duplex.js'
import { Conversation } from '../public/audio.js'

const VALID_JPEG_B64 = Buffer.from([0xff, 0xd8, 0xff, 0xe0, 0x00, 0x10, 0x4a, 0x46, 0x49, 0x46, 0xff, 0xd9]).toString(
  'base64',
)

function fakeJpegOfBytes(byteCount) {
  const buf = Buffer.alloc(byteCount, 0xab)
  buf[0] = 0xff
  buf[1] = 0xd8
  buf[2] = 0xff
  buf[3] = 0xe0
  return buf.toString('base64')
}

function makeFakeCanvas(sizeForQuality) {
  const ops = []
  const ctx = {
    clearRect: (...a) => ops.push(['clearRect', ...a]),
    drawImage: (...a) => ops.push(['drawImage', ...a]),
    beginPath: () => ops.push(['beginPath']),
    moveTo: (...a) => ops.push(['moveTo', ...a]),
    arcTo: (...a) => ops.push(['arcTo', ...a]),
    closePath: () => ops.push(['closePath']),
    save: () => ops.push(['save']),
    restore: () => ops.push(['restore']),
    clip: () => ops.push(['clip']),
    fill: () => ops.push(['fill']),
    stroke: () => ops.push(['stroke']),
  }
  const calls = []
  return {
    width: 0,
    height: 0,
    ops,
    calls,
    getContext(kind) {
      return kind === '2d' ? ctx : null
    },
    toDataURL(mime, quality) {
      assert.equal(mime, 'image/jpeg')
      calls.push(quality)
      const bytes = sizeForQuality(quality)
      if (!bytes) return ''
      return 'data:image/jpeg;base64,' + fakeJpegOfBytes(bytes)
    },
  }
}

function makeFakeStream() {
  const listeners = new Map()
  const track = {
    stopped: false,
    stop() {
      this.stopped = true
    },
    addEventListener(name, fn) {
      listeners.set(name, fn)
    },
    trigger(name) {
      listeners.get(name)?.()
    },
  }
  return {
    track,
    stream: {
      getTracks: () => [track],
      getVideoTracks: () => [track],
    },
  }
}

function makeFakeVideo(width = CAM_WIDTH, height = CAM_HEIGHT) {
  return {
    videoWidth: width,
    videoHeight: height,
    readyState: 4,
    paused: false,
    srcObject: null,
    async play() {},
    pause() {
      this.paused = true
    },
  }
}

test('Vision helpers handle data URLs, byte sizing, aspect fitting and camera errors', () => {
  assert.equal(stripDataUrl('data:image/jpeg;base64,' + VALID_JPEG_B64), VALID_JPEG_B64)
  assert.equal(stripDataUrl(VALID_JPEG_B64), VALID_JPEG_B64)
  assert.equal(base64ByteLength(VALID_JPEG_B64), 12)
  assert.equal(base64ByteLength('data:image/jpeg;base64,' + fakeJpegOfBytes(44 * 1024)), 44 * 1024)
  assert.deepEqual(fitDimensions(2560, 1440, 1280, 720), { width: 1280, height: 720 })
  assert.deepEqual(fitDimensions(320, 180, 640, 360), { width: 320, height: 180 })
  assert.match(cameraError({ name: 'NotAllowedError' }).message, /Camera access is off/)
  assert.match(cameraError({ name: 'NotFoundError' }).message, /No camera was found/)
})

test('Adaptive JPEG encoder steps down quality until payload fits <= 44 KiB cap', () => {
  const canvas = makeFakeCanvas((q) => {
    if (q >= 0.78) return 70 * 1024
    if (q >= 0.65) return 52 * 1024
    if (q >= 0.52) return 44 * 1024
    return 20 * 1024
  })
  const result = encodeCanvasJpeg(canvas)
  assert(result)
  assert.equal(result.quality, 0.52)
  assert.equal(result.bytes, MAX_JPEG_BYTES)
  assert.deepEqual(canvas.calls, [0.78, 0.65, 0.52])

  const fallbackCanvas = makeFakeCanvas((q) => (q <= 0.28 ? 38 * 1024 : 60 * 1024))
  const fallback = encodeCanvasJpeg(fallbackCanvas)
  assert(fallback)
  assert.equal(fallback.quality, 0.28)
  assert(fallback.bytes <= MAX_JPEG_BYTES)

  const hugeCanvas = makeFakeCanvas(() => 80 * 1024)
  assert.equal(encodeCanvasJpeg(hugeCanvas), null)
})

test('Dual PiP compositor draws screen full-bleed and webcam in rounded bottom-right inset <= 44 KiB', () => {
  const canvas = makeFakeCanvas(() => 24 * 1024)
  const screenSource = { naturalWidth: 2560, naturalHeight: 1440 }
  const camSource = { videoWidth: 640, videoHeight: 360 }
  const encoded = compositeDualFrame({ screenSource, camSource, canvas })
  assert(encoded)
  assert(encoded.bytes <= MAX_JPEG_BYTES)
  assert.equal(canvas.width, 1280)
  assert.equal(canvas.height, 720)

  const draws = canvas.ops.filter(([op]) => op === 'drawImage')
  assert.equal(draws.length, 2)
  assert.deepEqual(draws[0], ['drawImage', screenSource, 0, 0, 1280, 720])
  const [, pipSrc, pipX, pipY, pipW, pipH] = draws[1]
  assert.equal(pipSrc, camSource)
  assert(pipW >= 96 && pipW <= 320)
  assert(pipH >= 54 && pipH <= 200)
  assert(pipX > 900 && pipY > 480)
  assert(canvas.ops.some(([op]) => op === 'clip'))
  assert(canvas.ops.some(([op]) => op === 'stroke'))
})

test('VisionSession enforces 1 FPS rate guard, Dual PiP mode, shielded zero-frame blackout and clean teardown', async () => {
  let clock = 10_000
  const sentOps = []
  const emittedFrames = []
  const statuses = []
  const previews = []
  const { stream, track } = makeFakeStream()
  const video = makeFakeVideo()
  const canvases = []
  let loadedScreen = 0

  const session = new VisionSession({
    send: async (op, data) => {
      sentOps.push([op, data])
      return {}
    },
    emitFrame: (b64) => emittedFrames.push(b64),
    onStatus: (s) => statuses.push(s),
    onPreview: (p) => previews.push(p),
    captureCamera: async () => stream,
    createVideo: () => video,
    createCanvas: () => {
      const c = makeFakeCanvas(() => 18 * 1024)
      canvases.push(c)
      return c
    },
    loadImage: async () => {
      loadedScreen++
      return { naturalWidth: 1920, naturalHeight: 1080 }
    },
    now: () => clock,
  })
  session.attach('sess-1')

  // Enable camera -> immediate first frame sent.
  await session.setCamera(true)
  assert.equal(session.mode(), 'camera')
  assert.equal(emittedFrames.length, 1)
  assert(base64ByteLength(emittedFrames[0]) <= MAX_JPEG_BYTES)

  // 1 FPS rate guard: calls within < 960 ms are dropped.
  clock += 400
  assert.equal(await session.tick(), false)
  assert.equal(emittedFrames.length, 1)

  // Advance >= 1000 ms -> allowed.
  clock += 650
  assert.equal(await session.tick(), true)
  assert.equal(emittedFrames.length, 2)

  // Enable screen -> Dual PiP mode when unshielded screen frame arrives.
  await session.setScreen(true)
  assert.equal(session.mode(), 'dual')
  session.receiveScreenFrame({ id: 'sess-1', jpeg: VALID_JPEG_B64, shielded: false })
  clock += 1000
  assert.equal(await session.tick(), true)
  assert.equal(loadedScreen, 1)
  assert.equal(emittedFrames.length, 3)

  // Privacy shield engages in Dual mode -> cached screen purged, preview cleared, falls back to camera only (zero screen decode).
  session.receiveScreenFrame({
    id: 'sess-1',
    jpeg: fakeJpegOfBytes(1024),
    shielded: true,
    reason: '1Password vault visible',
  })
  assert.equal(session.shielded, true)
  assert.equal(session.latestScreen.jpeg, '')
  assert.equal(session.mode(), 'camera')
  assert.equal(previews.at(-1).shielded, true)
  assert.equal(previews.at(-1).screenDataUrl, '')
  clock += 1000
  assert.equal(await session.tick(), true)
  assert.equal(loadedScreen, 1, 'shielded screen frame must never be decoded or composited')
  assert.equal(emittedFrames.length, 4)

  // Screen-only shielded blackout -> ZERO frames emitted.
  await session.setCamera(false)
  assert.equal(track.stopped, true)
  assert.equal(video.paused, true)
  assert.equal(video.srcObject, null)
  assert.equal(session.mode(), 'shielded')
  clock += 1000
  assert.equal(await session.tick(), false)
  assert.equal(emittedFrames.length, 4)

  // Unshielded screen frame resumes screen-only emission.
  session.receiveScreenFrame({ id: 'sess-1', jpeg: VALID_JPEG_B64, shielded: false })
  assert.equal(session.shielded, false)
  assert.equal(session.mode(), 'screen')
  // Wait microtask triggered by receiveScreenFrame
  await new Promise((r) => setImmediate(r))
  assert.equal(emittedFrames.length, 5)
  assert.equal(emittedFrames.at(-1), VALID_JPEG_B64)

  // Clean teardown stops screen loop, clears timer & broadcasts off state.
  await session.stop()
  assert.equal(session.timer, null)
  assert.equal(session.camera, false)
  assert.equal(session.screen, false)
  assert.equal(session.shielded, false)
  assert.equal(session.sessionId, '')
  assert(sentOps.some(([op, data]) => op === 'vision_screen' && data.id === 'sess-1' && data.enabled === false))
  assert.equal(statuses.at(-1).active, false)
})

test('DuplexPeer.sendVideoFrame sends input.video.append over DataChannel, enforces 64 KiB cap, and supports WS fallback', async (t) => {
  const pcs = []
  class Channel {
    label = 'events'
    readyState = 'open'
    bufferedAmount = 0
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
    }
  }
  class PC {
    sctp = { maxMessageSize: 65536 }
    constructor() {
      pcs.push(this)
    }
    close() {}
    addTrack() {}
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
    async setRemoteDescription() {
      this.remote = new Channel()
      this.ondatachannel({ channel: this.remote })
      this.remote.incoming({ event_type: 'interaction.connected' })
    }
  }
  const prev = globalThis.RTCPeerConnection
  globalThis.RTCPeerConnection = PC
  t.after(() => {
    if (prev) globalThis.RTCPeerConnection = prev
    else delete globalThis.RTCPeerConnection
  })

  const mic = { enabled: true }
  const peer = new DuplexPeer({
    id: 'dup-1',
    media: { getAudioTracks: () => [mic] },
    send: async () => ({ sdp: 'answer' }),
    receive: () => {},
  })
  t.after(() => peer.end())
  await peer.attach()

  // Valid frame sends exact Live Interactions input.video.append envelope.
  assert.equal(peer.sendVideoFrame(VALID_JPEG_B64), true)
  assert.deepEqual(pcs[0].remote.output.at(-1), {
    event_type: 'input.video.append',
    mime_type: 'image/jpeg',
    data: VALID_JPEG_B64,
    stream_id: 'main',
  })

  // Oversized frame exceeding 64 KiB DataChannel envelope cap is dropped.
  const huge = fakeJpegOfBytes(50 * 1024)
  assert.equal(peer.sendVideoFrame(huge), false)

  // Smaller SCTP maxMessageSize cap is respected.
  pcs[0].sctp.maxMessageSize = 1024
  assert.equal(peer.sendVideoFrame(fakeJpegOfBytes(900)), false)
  pcs[0].sctp.maxMessageSize = 65536

  // Backpressure when bufferedAmount > 64 KiB drops frame.
  pcs[0].remote.bufferedAmount = 70000
  assert.equal(peer.sendVideoFrame(VALID_JPEG_B64), false)
  pcs[0].remote.bufferedAmount = 0

  // Empty / non-string / draining / reconnecting frames are rejected.
  assert.equal(peer.sendVideoFrame(''), false)
  peer.leg.draining = true
  assert.equal(peer.sendVideoFrame(VALID_JPEG_B64), false)
  peer.leg.draining = false
  peer.reconnecting = true
  assert.equal(peer.sendVideoFrame(VALID_JPEG_B64), false)
  peer.reconnecting = false

  // WebSocket fallback routes via direct.input('duplex_video', b64) and enforces 64 KiB cap.
  const wsFrames = []
  peer.direct = {
    input(kind, payload) {
      wsFrames.push([kind, payload])
    },
    setMuted() {},
    end() {},
  }
  assert.equal(peer.sendVideoFrame(VALID_JPEG_B64), true)
  assert.deepEqual(wsFrames, [['duplex_video', VALID_JPEG_B64]])
  assert.equal(peer.sendVideoFrame('A'.repeat(65537)), false)
})

test('Conversation.sendVideoFrame routes Duplex, Gemini Bidi, rejects Fish and oversized payloads', () => {
  const sent = []
  const conv = new Conversation(
    async (op, data) => {
      sent.push([op, data])
      return {}
    },
    () => {},
  )
  conv.id = 'call-1'
  conv.open = true
  conv.ready = true

  // Gemini Bidi path -> voice_input(kind: 'video')
  assert.equal(conv.sendVideoFrame(VALID_JPEG_B64), true)
  assert.deepEqual(sent, [['voice_input', { id: 'call-1', kind: 'video', value: VALID_JPEG_B64 }]])

  // Oversized rejected
  assert.equal(conv.sendVideoFrame('A'.repeat(65537)), false)

  // Fish voice rejects video frames
  conv.fish = {}
  assert.equal(conv.sendVideoFrame(VALID_JPEG_B64), false)
  conv.fish = null

  // Duplex path delegates to duplex.sendVideoFrame
  const duplexFrames = []
  conv.duplex = {
    sendVideoFrame(b64) {
      duplexFrames.push(b64)
      return true
    },
  }
  assert.equal(conv.sendVideoFrame(VALID_JPEG_B64), true)
  assert.deepEqual(duplexFrames, [VALID_JPEG_B64])
})

test('Pre-call vision button visibility shows for Gemini/Duplex unless local_only is set', () => {
  assert.equal(canShowVisionControls('gemini', { local_only: false }), true)
  assert.equal(canShowVisionControls('duplex', { local_only: false }), true)
  assert.equal(canShowVisionControls('gemini4', { local_only: false }), true)
  assert.equal(canShowVisionControls('duplex', { local_only: true }), false)
  assert.equal(canShowVisionControls('fish', { local_only: false }), false)
  assert.equal(canShowVisionControls('fish_realtime', { local_only: false }), false)
  assert.equal(canShowVisionControls('text', { local_only: false }), false)
})

test('Pre-call triggerVisionSource auto-starts voice and enables requested video source once connected', async () => {
  const voice = { open: false, ready: false, id: '' }
  const calls = []
  const vision = {
    camera: false,
    screen: false,
    attach(id) {
      calls.push(['attach', id])
    },
    async setCamera(on) {
      calls.push(['setCamera', on])
      this.camera = on
    },
    async setScreen(on) {
      calls.push(['setScreen', on])
      this.screen = on
    },
    async stop() {
      calls.push(['stop'])
      this.camera = false
      this.screen = false
    },
  }

  let startedCount = 0
  const startVoice = async () => {
    startedCount++
    voice.open = true
    voice.id = 'call-auto-1'
    // Simulate Bidi warm-up where voice.ready flips shortly after start()
    setTimeout(() => {
      voice.ready = true
    }, 10)
  }

  // Click Camera while idle -> auto-starts voice, waits for ready, turns camera ON.
  const camResult = await triggerVisionSource({
    source: 'camera',
    service: 'duplex',
    localOnly: false,
    voice,
    vision,
    startVoice,
  })
  assert.deepEqual(camResult, { startedVoice: true, active: true })
  assert.equal(startedCount, 1)
  assert.equal(vision.camera, true)
  assert.deepEqual(calls, [
    ['attach', 'call-auto-1'],
    ['setCamera', true],
  ])

  // Click Camera again while active -> toggles camera OFF without restarting voice.
  const toggleOff = await triggerVisionSource({
    source: 'camera',
    service: 'duplex',
    localOnly: false,
    voice,
    vision,
    startVoice,
  })
  assert.deepEqual(toggleOff, { startedVoice: false, active: false })
  assert.equal(startedCount, 1)
  assert.equal(vision.camera, false)

  // Click Screen while idle -> auto-starts voice and turns screen ON.
  voice.open = false
  voice.ready = false
  voice.id = ''
  const screenResult = await triggerVisionSource({
    source: 'screen',
    service: 'gemini',
    localOnly: false,
    voice,
    vision,
    startVoice,
  })
  assert.deepEqual(screenResult, { startedVoice: true, active: true })
  assert.equal(vision.screen, true)

  // Aborts cleanly if startVoice opens settings instead of starting a call.
  voice.open = false
  voice.ready = false
  const aborted = await triggerVisionSource({
    source: 'camera',
    service: 'duplex',
    localOnly: false,
    voice,
    vision,
    startVoice: async () => {},
  })
  assert.deepEqual(aborted, { startedVoice: false, active: false })

  // Rejects localOnly and non-vision voice services.
  await assert.rejects(
    () =>
      triggerVisionSource({
        source: 'camera',
        service: 'duplex',
        localOnly: true,
        voice,
        vision,
        startVoice,
      }),
    /Device only/,
  )
  await assert.rejects(
    () =>
      triggerVisionSource({
        source: 'screen',
        service: 'fish',
        localOnly: false,
        voice,
        vision,
        startVoice,
      }),
    /Gemini Live/,
  )
})

test('VisionSession emits vision_preview immediately on camera start, loadeddata fallback, shielded zero-jpeg purge and stop', async () => {
  let clock = 20_000
  const previewOps = []
  const emittedFrames = []
  const { stream } = makeFakeStream()
  let videoListeners = new Map()
  const video = {
    videoWidth: 0,
    videoHeight: 0,
    readyState: 0,
    paused: false,
    srcObject: null,
    async play() {},
    pause() {
      this.paused = true
    },
    addEventListener(name, fn) {
      videoListeners.set(name, fn)
    },
  }

  const session = new VisionSession({
    send: async (op, data) => {
      if (op === 'vision_preview') previewOps.push(data)
      return {}
    },
    emitFrame: (b64) => emittedFrames.push(b64),
    captureCamera: async () => stream,
    createVideo: () => video,
    createCanvas: () => makeFakeCanvas(() => 14 * 1024),
    loadImage: async () => ({ naturalWidth: 1280, naturalHeight: 720 }),
    now: () => clock,
  })
  session.attach('sess-preview')

  // Camera enabled before first decoded frame -> immediate toggle-on preview sent (jpeg: '')
  await session.setCamera(true)
  assert.equal(previewOps.length, 1)
  assert.deepEqual(previewOps[0], {
    id: 'sess-preview',
    jpeg: '',
    camera: true,
    screen: false,
    shielded: false,
    reason: '',
  })

  // First decoded frame triggers loadeddata -> immediate live preview frame without waiting 1s
  video.videoWidth = CAM_WIDTH
  video.videoHeight = CAM_HEIGHT
  video.readyState = 4
  videoListeners.get('loadeddata')?.()
  await new Promise((r) => setImmediate(r))
  assert.equal(emittedFrames.length, 1)
  assert.equal(previewOps.length, 2)
  assert.equal(previewOps[1].camera, true)
  assert(previewOps[1].jpeg.length > 0)

  // Turn on screen and receive unshielded frame -> dual composite preview emitted
  await session.setScreen(true)
  assert.equal(previewOps.at(-1).screen, true)
  session.receiveScreenFrame({ id: 'sess-preview', jpeg: VALID_JPEG_B64, shielded: false })
  clock += 1000
  assert.equal(await session.tick(), true)
  assert.equal(previewOps.at(-1).camera, true)
  assert.equal(previewOps.at(-1).screen, true)
  assert.equal(previewOps.at(-1).shielded, false)
  assert(previewOps.at(-1).jpeg.length > 0)

  // Shield engages -> immediate zero-jpeg purge emitted to Console
  session.receiveScreenFrame({
    id: 'sess-preview',
    jpeg: fakeJpegOfBytes(1024),
    shielded: true,
    reason: '1Password visible',
  })
  assert.deepEqual(previewOps.at(-1), {
    id: 'sess-preview',
    jpeg: '',
    camera: true,
    screen: true,
    shielded: true,
    reason: '1Password visible',
  })

  // Turn off camera while screen is still shielded -> stays zero-jpeg purged
  await session.setCamera(false)
  assert.deepEqual(previewOps.at(-1), {
    id: 'sess-preview',
    jpeg: '',
    camera: false,
    screen: true,
    shielded: true,
    reason: '1Password visible',
  })

  // Stop session -> sends final cleared vision_preview with original session id
  await session.stop()
  assert.deepEqual(previewOps.at(-1), {
    id: 'sess-preview',
    jpeg: '',
    camera: false,
    screen: false,
    shielded: false,
    reason: '',
  })
})

test('Compact widget PiP resize logic matches native contract (height 72/224, width 268..392)', () => {
  assert.deepEqual(compactPillSize(150, false), { width: 150, height: COMPACT_PILL_HEIGHT })
  assert.deepEqual(compactPillSize(60, false), { width: COMPACT_MIN_WIDTH, height: COMPACT_PILL_HEIGHT })
  assert.deepEqual(compactPillSize(500, false), { width: COMPACT_MAX_WIDTH, height: COMPACT_PILL_HEIGHT })

  assert.deepEqual(compactPillSize(150, true), { width: COMPACT_PIP_MIN_WIDTH, height: COMPACT_PIP_HEIGHT })
  assert.deepEqual(compactPillSize(269, true), { width: 270, height: COMPACT_PIP_HEIGHT })
  assert.deepEqual(compactPillSize(500, true), { width: COMPACT_MAX_WIDTH, height: COMPACT_PIP_HEIGHT })
  assert.equal(COMPACT_PILL_HEIGHT, 72)
  assert.equal(COMPACT_PIP_HEIGHT, 224)
  assert.equal(COMPACT_PIP_MIN_WIDTH, 268)
  assert.equal(COMPACT_MAX_WIDTH, 392)
})

test('Console layout includes #console-vision-preview and compact CSS does not hide .vision-pip', () => {
  const html = consoleView()
  assert.match(html, /id="console-vision-preview"/)
  assert.match(html, /id="console-vision-img"/)
  assert.match(html, /data-action="vision-stop"/)

  const css = readFileSync(new URL('../public/app.css', import.meta.url), 'utf8')
  assert.doesNotMatch(css, /\.instrument\.compact\s+\.vision-pip\s*[,{][^}]*display\s*:\s*none/)
})

test('Voice receipts map cleared highlights and direct skydive actions clearly', () => {
  const cleared = voiceLine({ type: 'tool', name: 'point_on_screen', ok: true, receipt: 'cleared' })
  assert.equal(cleared.text, 'Cleared screen highlight')
  assert.equal(cleared.tone, 'success')
  assert.equal(cleared.glyph, 'check-circle')

  const pointed = voiceLine({ type: 'tool', name: 'point_on_screen', ok: true, receipt: 'pointed' })
  assert.equal(pointed.text, 'Highlighted on screen')
  assert.equal(pointed.tone, 'success')

  const acted = voiceLine({ type: 'tool', name: 'skydive_act', ok: true, receipt: 'acted' })
  assert.equal(acted.text, 'Direct action sent')
  assert.equal(acted.tone, 'success')
})

test('VisionSession handles idempotent vision_command toggles without duplicate starts or stops', async () => {
  let captureCount = 0
  const screenOps = []
  const session = new VisionSession({
    send: async (op, data) => {
      if (op === 'vision_screen') screenOps.push(data)
      return {}
    },
    emitFrame: () => {},
    captureCamera: async () => {
      captureCount++
      return makeFakeStream().stream
    },
    createVideo: () => makeFakeVideo(),
    createCanvas: () => makeFakeCanvas(() => 12 * 1024),
    loadImage: async () => ({ naturalWidth: 1280, naturalHeight: 720 }),
  })
  session.attach('sess-cmd')

  // Repeated camera ON is idempotent (only one getUserMedia capture).
  await session.setCamera(true)
  await session.setCamera(true)
  assert.equal(session.camera, true)
  assert.equal(captureCount, 1)

  // Repeated screen ON is idempotent (only one vision_screen enabled: true).
  await session.setScreen(true)
  await session.setScreen(true)
  assert.equal(session.screen, true)
  assert.deepEqual(screenOps, [{ id: 'sess-cmd', enabled: true }])

  // Repeated OFF calls are idempotent.
  await session.setCamera(false)
  await session.setCamera(false)
  assert.equal(session.camera, false)

  await session.setScreen(false)
  await session.setScreen(false)
  assert.equal(session.screen, false)
  assert.deepEqual(screenOps, [
    { id: 'sess-cmd', enabled: true },
    { id: 'sess-cmd', enabled: false },
  ])
})

test('Frontend app wires pinned Skydive annotations, vision_command routing, and bold theme-safe CSS', () => {
  const appJs = readFileSync(new URL('../public/app.js', import.meta.url), 'utf8')
  assert.match(appJs, /case 'vision_command':/)
  assert.match(appJs, /async function applyVisionCommand/)
  assert.match(appJs, /payload\.persist === true/)
  assert.match(appJs, /Number\(rawTtl\) === 0/)
  assert.match(appJs, /if \(!persist\)\s*\{/)
  assert.match(appJs, /else if \(kind === 'overlay_clear'\)/)

  const css = readFileSync(new URL('../public/app.css', import.meta.url), 'utf8')
  const skydiveSection = css.slice(
    css.indexOf('Skydive Full-Display Overlay'),
    css.indexOf('Guided macOS Permissions Walkthrough'),
  )
  assert.match(skydiveSection, /\.skydive-ring-main\s*\{[^}]*stroke-width:\s*5\s*;/)
  assert.match(skydiveSection, /\.skydive-box-stroke\s*\{[^}]*stroke-width:\s*4\.5\s*;/)
  assert.match(skydiveSection, /\.skydive-arrow-shaft,\s*\.skydive-arrow-head\s*\{[^}]*stroke-width:\s*5\s*;/)
  assert.match(skydiveSection, /\.skydive-item\s*\{[^}]*drop-shadow\(/)
  assert.match(skydiveSection, /@keyframes skydive-pop/)
  assert.match(skydiveSection, /\.skydive-pill\.pinned\s*\{/)
  // Never put raw color-mix(...) in a CSS `color:` property (breaks theme::tests::text_colours_are_read_from_the_stylesheet).
  assert.doesNotMatch(skydiveSection, /(?:^|[;{\s])color\s*:\s*color-mix\(/i)
})

test('the picture taken after an action is sent early, or at the first moment Duplex accepts it', async () => {
  for (const [fast, sentAt] of [
    [true, 0],
    [false, 650],
  ]) {
    const emitted = []
    let clock = 5000
    const session = new VisionSession({
      send: async () => ({}),
      emitFrame: (jpeg) => emitted.push(jpeg),
      fastRefresh: () => fast,
      now: () => clock,
    })
    const originalSet = globalThis.setTimeout
    const waits = []
    globalThis.setTimeout = (run, ms) => {
      waits.push([run, ms])
      return waits.length
    }
    try {
      session.attach('sess-r')
      await session.setScreen(true)
      const frame = { id: 'sess-r', jpeg: VALID_JPEG_B64, shielded: false }
      session.receiveScreenFrame(frame)
      await new Promise((r) => setImmediate(r))
      assert.equal(emitted.length, 1)
      clock += 350
      // An ordinary early frame is still dropped.
      session.receiveScreenFrame(frame)
      await new Promise((r) => setImmediate(r))
      assert.equal(emitted.length, 1)
      session.receiveScreenFrame({ ...frame, refresh: true })
      if (sentAt) {
        assert.equal(emitted.length, 1)
        assert.equal(waits.length, 1)
        assert.equal(waits[0][1], sentAt)
        clock += sentAt
        waits[0][0]()
      }
      await new Promise((r) => setImmediate(r))
      assert.equal(emitted.length, 2)
    } finally {
      globalThis.setTimeout = originalSet
      await session.stop()
    }
  }
})

export const MAX_JPEG_BYTES = 44 * 1024
export const MAX_DATACHANNEL_BYTES = 64 * 1024
export const MAX_PREVIEW_B64_CHARS = 96_000
export const FRAME_INTERVAL_MS = 1000
// The capture loop already spaces these by 350 ms. Leave room for timer jitter.
export const REFRESH_GAP_MS = 300
export const QUALITY_STEPS = [0.78, 0.65, 0.52, 0.40]
export const FALLBACK_QUALITY = 0.28
export const CAM_WIDTH = 640
export const CAM_HEIGHT = 360
export const SCREEN_WIDTH = 1280
export const SCREEN_HEIGHT = 720
export const PIP_WIDTH_RATIO = 0.22
export const COMPACT_PILL_HEIGHT = 72
export const COMPACT_PIP_HEIGHT = 224
export const COMPACT_MIN_WIDTH = 100
export const COMPACT_PIP_MIN_WIDTH = 268
export const COMPACT_MAX_WIDTH = 392

export function compactPillSize(rawWidth, pipVisible) {
  const even = Math.ceil(Math.max(0, Number(rawWidth) || 0) / 2) * 2
  const minWidth = pipVisible ? COMPACT_PIP_MIN_WIDTH : COMPACT_MIN_WIDTH
  return {
    width: Math.max(minWidth, Math.min(COMPACT_MAX_WIDTH, even)),
    height: pipVisible ? COMPACT_PIP_HEIGHT : COMPACT_PILL_HEIGHT,
  }
}

export async function waitForVoiceReady(voice, { timeoutMs = 6000, pollMs = 50 } = {}) {
  if (!voice?.open) return false
  if (voice.ready) return true
  const deadline = Date.now() + timeoutMs
  while (voice.open && !voice.ready && Date.now() < deadline) {
    await new Promise((resolve) => setTimeout(resolve, pollMs))
  }
  return !!(voice.open && voice.ready)
}

export async function triggerVisionSource({
  source,
  service,
  localOnly = false,
  voice,
  vision,
  startVoice,
  waitReady = waitForVoiceReady,
}) {
  if (source === 'stop') {
    if (vision) await vision.stop()
    return { startedVoice: false, active: false }
  }
  if (localOnly) throw Error('Device only keeps live video off.')
  if (!['gemini', 'duplex', 'gemini4'].includes(service)) {
    throw Error('Live vision requires Gemini Live or Gemini Live Duplex.')
  }
  let startedVoice = false
  if (!voice?.open) {
    startedVoice = true
    await startVoice()
    if (!voice?.open) return { startedVoice: false, active: false }
  }
  const ready = await waitReady(voice)
  if (!ready || !voice?.open) throw Error('Voice session did not finish connecting.')
  vision.attach(voice.id)
  if (source === 'camera') await vision.setCamera(startedVoice ? true : !vision.camera)
  else if (source === 'screen') await vision.setScreen(startedVoice ? true : !vision.screen)
  else throw Error('Unknown vision source.')
  return { startedVoice, active: !!(vision.camera || vision.screen) }
}

export function stripDataUrl(input = '') {
  if (typeof input !== 'string') return ''
  const idx = input.indexOf(',')
  return input.startsWith('data:') && idx !== -1 ? input.slice(idx + 1) : input
}

export function base64ByteLength(b64 = '') {
  const raw = stripDataUrl(b64).trim()
  if (!raw) return 0
  const pad = raw.endsWith('==') ? 2 : raw.endsWith('=') ? 1 : 0
  return Math.max(0, Math.floor((raw.length * 3) / 4) - pad)
}

export function cameraError(error) {
  const text =
    {
      NotAllowedError: 'Camera access is off for Hover. Allow Camera in system settings, then try again.',
      SecurityError: 'Camera access is off for Hover. Allow Camera in system settings, then try again.',
      NotFoundError: 'No camera was found. Connect one, then try again.',
      DevicesNotFoundError: 'No camera was found. Connect one, then try again.',
      OverconstrainedError: 'The camera could not start with the requested format.',
      NotReadableError: 'The camera is in use by another app or did not start. Close the other app, then try again.',
      AbortError: 'The camera did not start. Try again.',
    }[error?.name] || ''
  return text ? Object.assign(Error(text), { name: error.name, cause: error }) : error
}

export function fitDimensions(srcW, srcH, maxW, maxH) {
  const w = Math.max(1, Number(srcW) || maxW)
  const h = Math.max(1, Number(srcH) || maxH)
  const scale = Math.min(1, maxW / w, maxH / h)
  return {
    width: Math.max(2, Math.round((w * scale) / 2) * 2),
    height: Math.max(2, Math.round((h * scale) / 2) * 2),
  }
}

export function encodeCanvasJpeg(
  canvas,
  { maxBytes = MAX_JPEG_BYTES, qualities = QUALITY_STEPS, fallbackQuality = FALLBACK_QUALITY } = {},
) {
  if (!canvas || typeof canvas.toDataURL !== 'function') return null
  const steps = [...qualities]
  if (fallbackQuality && !steps.includes(fallbackQuality)) steps.push(fallbackQuality)
  for (const quality of steps) {
    const url = canvas.toDataURL('image/jpeg', quality)
    const jpeg = stripDataUrl(url)
    if (!jpeg) continue
    const bytes = base64ByteLength(jpeg)
    if (bytes > 0 && bytes <= maxBytes) return { jpeg, bytes, quality }
  }
  return null
}

export function drawRoundedRect(ctx, x, y, w, h, r) {
  const radius = Math.max(0, Math.min(r, w / 2, h / 2))
  ctx.beginPath()
  ctx.moveTo(x + radius, y)
  ctx.arcTo(x + w, y, x + w, y + h, radius)
  ctx.arcTo(x + w, y + h, x, y + h, radius)
  ctx.arcTo(x, y + h, x, y, radius)
  ctx.arcTo(x, y, x + w, y, radius)
  ctx.closePath()
}

export function compositeDualFrame({
  screenSource,
  camSource,
  canvas,
  maxBytes = MAX_JPEG_BYTES,
  qualities = QUALITY_STEPS,
  pipWidthRatio = PIP_WIDTH_RATIO,
}) {
  if (!canvas || !screenSource || !camSource) return null
  const sw = screenSource.naturalWidth || screenSource.videoWidth || screenSource.width || SCREEN_WIDTH
  const sh = screenSource.naturalHeight || screenSource.videoHeight || screenSource.height || SCREEN_HEIGHT
  const { width, height } = fitDimensions(sw, sh, SCREEN_WIDTH, SCREEN_HEIGHT)
  canvas.width = width
  canvas.height = height
  const ctx = canvas.getContext('2d')
  if (!ctx) return null
  ctx.clearRect(0, 0, width, height)
  ctx.drawImage(screenSource, 0, 0, width, height)

  const cw = camSource.videoWidth || camSource.naturalWidth || camSource.width || CAM_WIDTH
  const ch = camSource.videoHeight || camSource.naturalHeight || camSource.height || CAM_HEIGHT
  const camAspect = ch > 0 && cw > 0 ? ch / cw : 9 / 16
  const pipW = Math.max(96, Math.round(width * pipWidthRatio))
  const pipH = Math.max(54, Math.round(pipW * camAspect))
  const margin = Math.max(12, Math.round(width * 0.018))
  const x = Math.max(margin, width - pipW - margin)
  const y = Math.max(margin, height - pipH - margin)
  const radius = Math.max(8, Math.round(pipW * 0.08))

  ctx.save()
  ctx.shadowColor = 'rgba(0, 0, 0, 0.42)'
  ctx.shadowBlur = 14
  ctx.shadowOffsetY = 4
  drawRoundedRect(ctx, x, y, pipW, pipH, radius)
  ctx.fillStyle = '#09101d'
  ctx.fill()
  ctx.restore()

  ctx.save()
  drawRoundedRect(ctx, x, y, pipW, pipH, radius)
  ctx.clip()
  ctx.drawImage(camSource, x, y, pipW, pipH)
  ctx.restore()

  ctx.save()
  drawRoundedRect(ctx, x, y, pipW, pipH, radius)
  ctx.lineWidth = 2
  ctx.strokeStyle = 'rgba(255, 255, 255, 0.78)'
  ctx.stroke()
  ctx.restore()

  return encodeCanvasJpeg(canvas, { maxBytes, qualities })
}

function defaultCreateCanvas(width, height) {
  const canvas = document.createElement('canvas')
  canvas.width = width
  canvas.height = height
  return canvas
}

function defaultCreateVideo(stream) {
  const video = document.createElement('video')
  video.muted = true
  video.playsInline = true
  video.autoplay = true
  video.srcObject = stream
  return video
}

function defaultLoadImage(dataUrl) {
  return new Promise((resolve, reject) => {
    const img = new Image()
    img.onload = () => resolve(img)
    img.onerror = () => reject(Error('Failed to decode screen frame'))
    img.src = dataUrl
  })
}

export class VisionSession {
  constructor({
    send,
    emitFrame,
    onStatus,
    onPreview,
    captureCamera = (constraints) => navigator.mediaDevices.getUserMedia(constraints),
    createCanvas = defaultCreateCanvas,
    createVideo = defaultCreateVideo,
    loadImage = defaultLoadImage,
    intervalMs = FRAME_INTERVAL_MS,
    fastRefresh = () => true,
    maxBytes = MAX_JPEG_BYTES,
    now = () => Date.now(),
  } = {}) {
    this.send = send
    this.emitFrame = emitFrame
    this.onStatus = onStatus
    this.onPreview = onPreview
    this.captureCamera = captureCamera
    this.createCanvas = createCanvas
    this.createVideo = createVideo
    this.loadImage = loadImage
    this.intervalMs = intervalMs
    this.fastRefresh = fastRefresh
    this.refreshTimer = null
    this.maxBytes = maxBytes
    this.now = now

    this.sessionId = ''
    this.camera = false
    this.screen = false
    this.shielded = false
    this.reason = ''
    this.cameraStream = null
    this.videoEl = null
    this.camCanvas = null
    this.compositeCanvas = null
    this.latestScreen = null
    this.timer = null
    this.lastSentAt = 0
    this.lastPreviewJpeg = ''
    this.framesSent = 0
    this.sending = false
    this.epoch = 0
  }

  attach(sessionId) {
    this.sessionId = sessionId || ''
  }

  mode() {
    if (!this.camera && !this.screen) return 'off'
    if (this.screen && this.shielded) return this.camera ? 'camera' : 'shielded'
    if (this.camera && this.screen) return 'dual'
    return this.camera ? 'camera' : 'screen'
  }

  status() {
    return {
      id: this.sessionId,
      camera: this.camera,
      screen: this.screen,
      shielded: this.shielded,
      reason: this.reason,
      active: this.camera || this.screen,
      mode: this.mode(),
      framesSent: this.framesSent,
    }
  }

  notifyPreview() {
    this.onPreview?.({
      camera: this.camera,
      screen: this.screen,
      shielded: this.shielded,
      reason: this.reason,
      stream: this.camera ? this.cameraStream : null,
      screenDataUrl:
        this.screen && !this.shielded && this.latestScreen?.jpeg
          ? 'data:image/jpeg;base64,' + this.latestScreen.jpeg
          : '',
    })
  }

  broadcastStatus() {
    const current = this.status()
    this.onStatus?.(current)
    this.send?.('vision_status', {
      id: current.id,
      camera: current.camera,
      screen: current.screen,
      shielded: current.shielded,
      reason: current.reason,
    })?.catch?.(() => {})
  }

  sendPreview(jpeg = '', idOverride = '') {
    const id = idOverride || this.sessionId
    if (!id) return
    const active = this.camera || this.screen
    const screenOnlyShielded = this.screen && !this.camera && this.shielded
    const safeJpeg =
      active && !screenOnlyShielded && typeof jpeg === 'string' && jpeg.length <= MAX_PREVIEW_B64_CHARS
        ? jpeg
        : ''
    this.lastPreviewJpeg = safeJpeg
    this.send?.('vision_preview', {
      id,
      jpeg: safeJpeg,
      camera: this.camera,
      screen: this.screen,
      shielded: this.shielded,
      reason: this.reason,
    })?.catch?.(() => {})
  }

  ensureTimer() {
    if (this.timer || (!this.camera && !this.screen)) return
    this.timer = setInterval(() => {
      void this.tick()
    }, this.intervalMs)
  }

  clearTimerIfIdle() {
    if (this.camera || this.screen || !this.timer) return
    clearInterval(this.timer)
    this.timer = null
  }

  async setCamera(enabled) {
    const want = !!enabled
    if (want === this.camera) return this.status()
    if (!want) {
      this.teardownCamera()
      this.clearTimerIfIdle()
      this.notifyPreview()
      this.broadcastStatus()
      this.sendPreview(this.screen && !this.shielded ? this.latestScreen?.jpeg || '' : '')
      return this.status()
    }
    if (!this.sessionId) throw Error('Start a voice session before enabling the camera.')
    const epoch = this.epoch
    let stream
    try {
      stream = await this.captureCamera({
        video: {
          width: { ideal: CAM_WIDTH },
          height: { ideal: CAM_HEIGHT },
          frameRate: { ideal: 15 },
        },
        audio: false,
      })
    } catch (error) {
      throw cameraError(error)
    }
    if (epoch !== this.epoch || !this.sessionId) {
      stream?.getTracks?.().forEach((track) => track.stop())
      return this.status()
    }
    this.cameraStream = stream
    const track = stream?.getVideoTracks?.()[0]
    track?.addEventListener?.(
      'ended',
      () => {
        if (epoch === this.epoch && this.camera) void this.setCamera(false)
      },
      { once: true },
    )
    const video = this.createVideo(stream)
    this.videoEl = video
    await video?.play?.().catch?.(() => {})
    if (epoch !== this.epoch || !this.sessionId) {
      this.teardownCamera()
      return this.status()
    }
    this.camera = true
    this.ensureTimer()
    this.notifyPreview()
    this.broadcastStatus()
    const sent = await this.tick()
    if (epoch !== this.epoch || !this.camera || !this.sessionId) return this.status()
    if (!sent) {
      const immediate = !this.screen
        ? this.encodeCameraOnly()?.jpeg || ''
        : !this.shielded
          ? this.latestScreen?.jpeg || ''
          : ''
      this.sendPreview(immediate)
      if (
        !immediate &&
        video &&
        typeof video.addEventListener === 'function' &&
        video.readyState !== undefined &&
        video.readyState < 2 &&
        !video.videoWidth
      ) {
        video.addEventListener(
          'loadeddata',
          () => {
            if (epoch !== this.epoch || !this.camera || !this.sessionId) return
            void this.tick().then((didSend) => {
              if (!didSend && epoch === this.epoch && this.camera && this.sessionId && !this.lastPreviewJpeg) {
                const frame = this.encodeCameraOnly()?.jpeg || ''
                if (frame) this.sendPreview(frame)
              }
            })
          },
          { once: true },
        )
      }
    }
    return this.status()
  }

  teardownCamera() {
    if (this.videoEl) {
      try {
        this.videoEl.pause?.()
        this.videoEl.srcObject = null
      } catch {
        /* ignore cleanup */
      }
      this.videoEl = null
    }
    if (this.cameraStream) {
      this.cameraStream.getTracks?.().forEach((track) => track.stop())
      this.cameraStream = null
    }
    this.camera = false
  }

  async setScreen(enabled) {
    const want = !!enabled
    if (want === this.screen) return this.status()
    if (!want) {
      const id = this.sessionId
      this.screen = false
      this.shielded = false
      this.reason = ''
      this.latestScreen = null
      this.clearTimerIfIdle()
      if (id) await this.send?.('vision_screen', { id, enabled: false })?.catch?.(() => {})
      this.notifyPreview()
      this.broadcastStatus()
      this.sendPreview(this.camera ? this.encodeCameraOnly()?.jpeg || '' : '', id)
      return this.status()
    }
    if (!this.sessionId) throw Error('Start a voice session before sharing your screen.')
    const epoch = this.epoch
    const id = this.sessionId
    await this.send?.('vision_screen', { id, enabled: true })
    if (epoch !== this.epoch || this.sessionId !== id) {
      await this.send?.('vision_screen', { id, enabled: false })?.catch?.(() => {})
      return this.status()
    }
    this.screen = true
    this.shielded = false
    this.reason = ''
    this.latestScreen = null
    this.ensureTimer()
    this.notifyPreview()
    this.broadcastStatus()
    this.sendPreview(this.camera ? this.lastPreviewJpeg : '')
    return this.status()
  }

  receiveScreenFrame(payload = {}) {
    if (!this.screen) return
    if (payload.id && this.sessionId && payload.id !== this.sessionId) return
    if (payload.shielded === true) {
      const nextReason = String(payload.reason || 'Private window shielded')
      const changed = !this.shielded || this.reason !== nextReason
      this.shielded = true
      this.reason = nextReason
      // Purge cached pixels immediately so no shielded content can leak or linger in PiP.
      this.latestScreen = { jpeg: '', shielded: true, reason: nextReason, bounds: payload.bounds || null, at: this.now() }
      this.notifyPreview()
      if (changed) {
        this.broadcastStatus()
        this.sendPreview('')
      } else if (!this.camera && this.lastPreviewJpeg) {
        this.sendPreview('')
      }
      return
    }
    const jpeg = stripDataUrl(payload.jpeg || '')
    const wasShielded = this.shielded
    this.shielded = false
    this.reason = ''
    this.latestScreen = {
      jpeg,
      shielded: false,
      reason: '',
      bounds: payload.bounds || null,
      at: this.now(),
    }
    this.notifyPreview()
    if (wasShielded) {
      this.broadcastStatus()
      if (this.camera) this.sendPreview(this.lastPreviewJpeg)
    }
    if (!jpeg) return
    // Hover marks the picture it takes after its own click or key press.
    if (payload.refresh === true) this.refreshSoon()
    else if (!this.camera) void this.tick()
  }

  // The normal one-per-second limit used to discard the picture that shows
  // what an action did. Send it now, or at the first moment the service
  // accepts another frame. Duplex discards frames that arrive any faster.
  refreshSoon() {
    clearTimeout(this.refreshTimer)
    this.refreshTimer = null
    const gap = this.fastRefresh() ? REFRESH_GAP_MS : this.intervalMs
    const wait = this.lastSentAt ? gap - (this.now() - this.lastSentAt) : 0
    if (wait <= 0 && !this.sending) {
      void this.tick(gap)
      return
    }
    const epoch = this.epoch
    this.refreshTimer = setTimeout(() => {
      this.refreshTimer = null
      if (epoch === this.epoch) void this.tick(gap)
    }, Math.max(wait, 20))
  }

  encodeCameraOnly() {
    const video = this.videoEl
    if (!video) return null
    const vw = video.videoWidth || CAM_WIDTH
    const vh = video.videoHeight || CAM_HEIGHT
    if (video.readyState !== undefined && video.readyState < 2 && !video.videoWidth) return null
    const { width, height } = fitDimensions(vw, vh, CAM_WIDTH, CAM_HEIGHT)
    if (!this.camCanvas) this.camCanvas = this.createCanvas(width, height)
    this.camCanvas.width = width
    this.camCanvas.height = height
    const ctx = this.camCanvas.getContext('2d')
    if (!ctx) return null
    ctx.drawImage(video, 0, 0, width, height)
    return encodeCanvasJpeg(this.camCanvas, { maxBytes: this.maxBytes })
  }

  async encodeScreenRecompressed(rawBase64) {
    const img = await this.loadImage('data:image/jpeg;base64,' + rawBase64)
    const { width, height } = fitDimensions(
      img.naturalWidth || img.width || SCREEN_WIDTH,
      img.naturalHeight || img.height || SCREEN_HEIGHT,
      SCREEN_WIDTH,
      SCREEN_HEIGHT,
    )
    if (!this.compositeCanvas) this.compositeCanvas = this.createCanvas(width, height)
    this.compositeCanvas.width = width
    this.compositeCanvas.height = height
    const ctx = this.compositeCanvas.getContext('2d')
    if (!ctx) return null
    ctx.drawImage(img, 0, 0, width, height)
    return encodeCanvasJpeg(this.compositeCanvas, { maxBytes: this.maxBytes })
  }

  async tick(gap = this.intervalMs - 40) {
    if ((!this.camera && !this.screen) || !this.sessionId || this.sending) return false
    const now = this.now()
    if (this.lastSentAt && now - this.lastSentAt < gap) return false
    const epoch = this.epoch
    this.sending = true
    try {
      let encoded = null
      const screenAllowed = this.screen && !this.shielded && !!this.latestScreen?.jpeg
      if (this.camera && screenAllowed) {
        const videoReady = this.videoEl && (this.videoEl.readyState === undefined || this.videoEl.readyState >= 2 || this.videoEl.videoWidth > 0)
        if (videoReady) {
          try {
            const screenImg = await this.loadImage('data:image/jpeg;base64,' + this.latestScreen.jpeg)
            if (epoch !== this.epoch || this.shielded) return false
            if (!this.compositeCanvas) this.compositeCanvas = this.createCanvas(SCREEN_WIDTH, SCREEN_HEIGHT)
            encoded = compositeDualFrame({
              screenSource: screenImg,
              camSource: this.videoEl,
              canvas: this.compositeCanvas,
              maxBytes: this.maxBytes,
            })
          } catch {
            encoded = this.encodeCameraOnly()
          }
        }
      } else if (this.camera) {
        // Camera-only OR Dual with shielded screen (never leaks shielded screen pixels).
        encoded = this.encodeCameraOnly()
      } else if (screenAllowed) {
        const raw = this.latestScreen.jpeg
        const bytes = base64ByteLength(raw)
        if (bytes > 0 && bytes <= this.maxBytes) {
          encoded = { jpeg: raw, bytes, quality: 1 }
        } else if (bytes > this.maxBytes) {
          try {
            encoded = await this.encodeScreenRecompressed(raw)
          } catch {
            encoded = null
          }
        }
      }

      if (epoch !== this.epoch || !this.sessionId) return false
      if (!encoded?.jpeg) return false
      if (this.screen && !this.camera && this.shielded) return false
      if (base64ByteLength(encoded.jpeg) > this.maxBytes) return false

      this.lastSentAt = this.now()
      this.framesSent++
      this.emitFrame?.(encoded.jpeg)
      this.sendPreview(encoded.jpeg)
      return true
    } finally {
      this.sending = false
    }
  }

  async stop() {
    this.epoch++
    const wasActive = this.camera || this.screen || this.shielded
    const wasScreen = this.screen
    const id = this.sessionId
    if (this.timer) {
      clearInterval(this.timer)
      this.timer = null
    }
    clearTimeout(this.refreshTimer)
    this.refreshTimer = null
    this.teardownCamera()
    this.screen = false
    this.shielded = false
    this.reason = ''
    this.latestScreen = null
    this.sessionId = ''
    this.lastSentAt = 0
    this.lastPreviewJpeg = ''
    this.sending = false
    if (wasScreen && id) {
      await this.send?.('vision_screen', { id, enabled: false })?.catch?.(() => {})
    }
    if (wasActive) {
      this.notifyPreview()
      this.broadcastStatus()
      this.sendPreview('', id)
    }
  }
}

import { speechAnalyser } from './speech-spectrum.js'
import { DirectAudio, offerWithRoute } from './duplex-audio.js'
import { tools as voiceTools } from './voice-tools.js'
// WebRTC carries audio only. The native process owns Google authorization,
// interaction identity and the local capability checks on every tool call.
const stop = 'pause_or_stop_agent'
const tools = new Set(voiceTools)
const open = (channel) => channel?.readyState === 'open'
const STALL_WINDOW_MS = 25000
const STALL_THRESHOLD = 3
const WAITING_FILLER_RE =
  /\b(?:still waiting|waiting (?:on|for) (?:confirmation|the confirmation|a response|a result|it to finish|that to finish)|taking a (?:second|moment|sec|little while|bit)|let you know (?:the |as soon as )?(?:moment|second|minute)|(?:hold|hang) on (?:just )?a (?:second|moment|sec)|give (?:it|me) (?:just )?a (?:second|moment|sec)|still (?:working on|checking on|processing) (?:it|that))\b/i

export function isWaitingFiller(text) {
  return typeof text === 'string' && WAITING_FILLER_RE.test(text)
}
async function waitForClose(done, delay) {
  let timeout
  try {
    return await Promise.race([
      done,
      new Promise((resolve) => {
        timeout = setTimeout(() => resolve(false), delay)
      }),
    ])
  } finally {
    clearTimeout(timeout)
  }
}

export class Captions {
  streams = new Map()
  read(event) {
    const key = event.transcript_id
    if (typeof key !== 'string' || !key.length || key.length > 512) return
    if (event.event_type === 'output.transcript.start') {
      if (!['model', 'user'].includes(event.source) || this.streams.size >= 24) return
      this.streams.set(key, { role: event.source === 'user' ? 'user' : 'agent', text: '' })
      return
    }
    const item = this.streams.get(key)
    if (!item) return
    if (
      event.event_type === 'output.transcript.delta' &&
      event.transcription_type !== 'interim' &&
      typeof event.text === 'string'
    )
      item.text = (item.text + event.text).slice(0, 4000)
    if (event.event_type === 'output.transcript.stop') {
      this.streams.delete(key)
      if (item.text.trim()) return { type: 'text', ...item, final: true }
    }
  }
}

function meter(context, stream) {
  const source = context.createMediaStreamSource(stream)
  const analyser = speechAnalyser(context, 6)
  source.connect(analyser.node)
  return {
    spectrum: analyser.read,
    level: analyser.level,
    close() {
      source.disconnect()
      analyser.disconnect()
    },
  }
}

export class DuplexPeer {
  constructor({ media, send, receive, id }) {
    this.media = media
    this.send = send
    this.receive = receive
    this.id = id
    this.mic = media.getAudioTracks()[0]
    this.mic.enabled = false
    this.muted = true
    this.toolGeneration = 0
    this.speaking = false
    this.speakingUntil = 0
    this.captions = new Captions()
    this.pending = new Map()
    this.activeTools = 0
    this.stallHits = []
    this.done = new Promise((resolve) => {
      this.completed = resolve
    })
  }
  async start() {
    this.context = new AudioContext()
    this.input = meter(this.context, this.media)
    await this.context.resume()
    if (this.ending) return
    await this.attach()
  }
  async attach() {
    if (typeof RTCPeerConnection === 'undefined') return this.fallback()
    const pc = new RTCPeerConnection({ iceServers: [] })
    this.pc = pc
    const current = () => this.pc === pc
    const active = () => current() && !this.ending
    const leg = { pc, channels: new Set() }
    this.leg = leg
    const ready = new Promise((resolve, reject) => {
      leg.resolve = resolve
      leg.reject = reject
    })
    // A stop or transport error can settle this before SDP arrives.
    ready.catch(() => {})
    const timer = setTimeout(() => leg.reject(Error('Gemini audio connection timed out')), 20000)
    try {
      pc.addTrack(this.mic, this.media)
      pc.ontrack = ({ track }) => {
        if (!active() || track.kind !== 'audio' || leg.speaker) {
          track.stop()
          return
        }
        const stream = new MediaStream([track])
        leg.output = meter(this.context, stream)
        const speaker = document.createElement('audio')
        leg.speaker = speaker
        speaker.autoplay = true
        speaker.playsInline = true
        speaker.srcObject = stream
        speaker.play().catch(() => {
          if (active()) this.fail('Audio playback unavailable')
        })
      }
      const lost = () => {
        if (!active()) return
        if (leg.draining) this.resume(leg)
        else this.fail('Gemini audio disconnected')
      }
      pc.onconnectionstatechange = () => {
        if (!active()) return
        clearTimeout(leg.disconnected)
        if (['failed', 'closed'].includes(pc.connectionState)) lost()
        else if (pc.connectionState === 'disconnected') leg.disconnected = setTimeout(lost, 5000)
      }
      const listen = (channel) => {
        if (!active() || channel.label !== 'events') {
          channel.close()
          return
        }
        channel.binaryType = 'arraybuffer'
        leg.channels.add(channel)
        channel.onopen = () => {
          if (active() && !open(leg.events)) leg.events = channel
        }
        if (open(channel) && !open(leg.events)) leg.events = channel
        channel.onclose = () => {
          leg.channels.delete(channel)
          if (!active() || leg.events !== channel) return
          // A locally-created channel may stay open without ever receiving
          // server events. A lost signaling stream must never leave a hot mic.
          lost()
        }
        channel.onmessage = ({ data }) => {
          if (!current()) return
          let event
          try {
            if ((typeof data === 'string' ? data.length : data.byteLength) > 262144) {
              this.diag('event_dropped', '', '', 'DataChannel event exceeded 256 KiB limit')
              return
            }
            event = JSON.parse(typeof data === 'string' ? data : new TextDecoder().decode(data))
          } catch {
            this.diag('event_dropped', '', '', 'Malformed JSON on DataChannel')
            return
          }
          if (!event || typeof event.event_type !== 'string') {
            this.diag('event_dropped', '', '', 'Missing event_type on DataChannel')
            return
          }
          leg.events = channel
          this.event(event, leg)
        }
      }
      // Browser and service can each open an events channel. Always reply on
      // the channel that actually delivered the service event.
      pc.ondatachannel = (event) => listen(event.channel)
      listen(pc.createDataChannel('events'))
      const sdp = await offerWithRoute(pc)
      if (!active()) return
      if (!sdp) {
        this.detach()
        return this.fallback()
      }
      const answer = await this.send('voice_offer', { id: this.id, sdp })
      if (!active()) return
      await pc.setRemoteDescription({ type: 'answer', sdp: answer.sdp })
      await ready
    } finally {
      clearTimeout(timer)
    }
  }
  async fallback() {
    if (this.ending) return
    if (this.reconnecting) throw Error('WebRTC unavailable')
    this.direct = new DirectAudio(this)
    await this.direct.start()
  }
  bridge(event) {
    if (!this.direct || this.ending || !event) return
    if (event.event_type === 'output.audio.append') {
      try {
        this.direct.player.push(event.data)
      } catch {
        this.fail('Audio playback unavailable')
      }
    } else if (
      event.event_type === 'interaction.requires_reconnection' ||
      event.event_type === 'interaction.connected'
    ) {
      this.reconnecting = event.event_type !== 'interaction.connected'
      this.setMuted(this.muted)
      this.receive({ type: 'mode', mode: this.reconnecting ? 'reconnecting' : 'listening' })
    } else if (event.event_type === 'function_call') {
      this.invoke(event)
    } else this.content(event)
  }
  event(event, leg) {
    const type = event.event_type
    if (type === 'interaction.completed' || type === 'interaction.cancelled') {
      this.acknowledged = true
      this.completed(true)
      if (!this.ending) this.fail('Call ended')
      return
    }
    if (this.ending || this.leg !== leg) return
    if (type === 'interaction.connected') {
      leg.established = true
      leg.resolve()
      this.flush()
    } else if (type === 'interaction.requires_reconnection') {
      leg.draining = true
      // Allow the service to detach first. Never open a second live client.
      clearTimeout(leg.drain)
      leg.drain = setTimeout(() => this.resume(leg), 3500)
    } else if (type === 'error') {
      const detail =
        (typeof event.error?.message === 'string' && event.error.message) ||
        (typeof event.message === 'string' && event.message) ||
        (typeof event.error?.code === 'string' && event.error.code) ||
        'Gemini voice session failed'
      this.diag('server_error', '', '', detail)
      this.fail('Gemini voice session failed')
    } else if (type === 'function_call') {
      if (leg.established) this.invoke(event)
      else
        this.diag(
          'function_call_dropped',
          typeof event.name === 'string' ? event.name : '',
          typeof (event.call_id ?? event.id) === 'string' ? (event.call_id ?? event.id) : '',
          'function_call arrived before interaction.connected',
          true,
        )
    } else this.content(event)
  }
  diag(kind, name = '', callId = '', detail = '', preIpc = false) {
    if (typeof this.send !== 'function') return
    const clean = (value, max) =>
      typeof value === 'string' ? value.replace(/[\r\n\t]+/g, ' ').trim().slice(0, max) : ''
    try {
      Promise.resolve(
        this.send('voice_diag', {
          id: this.id,
          kind: clean(kind, 60),
          name: clean(name, 80),
          callId: clean(callId, 160),
          detail: clean(detail, 240),
          preIpc: Boolean(preIpc),
        }),
      ).catch(() => {})
    } catch {
      /* best-effort diagnostic */
    }
  }
  content(event) {
    // Duplex opens one continuous output stream, including digital silence.
    // Only audio at the point of playback tells us who is speaking.
    if (event.event_type.startsWith('output.transcript.')) {
      const caption = this.captions.read(event)
      if (caption) {
        this.receive(caption)
        this.trackStall(caption)
      }
    }
  }
  trackStall(caption, now = Date.now()) {
    if (!caption || caption.type !== 'text') return false
    if (caption.role === 'user') {
      this.stallHits = []
      return false
    }
    if (caption.role !== 'agent') return false
    if (this.pending.size > 0 || this.activeTools > 0) {
      this.stallHits = []
      return false
    }
    if (!isWaitingFiller(caption.text)) {
      this.stallHits = []
      return false
    }
    this.stallHits = this.stallHits.filter((t) => now - t <= STALL_WINDOW_MS)
    this.stallHits.push(now)
    if (this.stallHits.length >= STALL_THRESHOLD) {
      this.stallHits = []
      this.diag(
        'duplex_stall_detected',
        '',
        '',
        '3+ consecutive idle waiting transcripts within 25s with no active tool',
      )
      return true
    }
    return false
  }
  async invoke(event) {
    const name = event?.name
    const callId = event?.call_id ?? event?.id
    const rawArgs = event?.arguments ?? event?.args
    if (
      typeof name !== 'string' ||
      !name ||
      name.length > 80 ||
      typeof callId !== 'string' ||
      !callId ||
      callId.length > 160
    ) {
      this.diag(
        'function_call_dropped',
        typeof name === 'string' ? name : '',
        typeof callId === 'string' ? callId : '',
        'Invalid function_call name or call_id',
        true,
      )
      return
    }
    this.stallHits = []
    this.diag('function_call_received', name, callId, '')
    if (name === stop) {
      this.toolGeneration++
      this.pending.clear()
    }
    const generation = this.toolGeneration
    const reply = { event_type: 'function_result', call_id: callId, name, is_error: false }
    let preIpc = true
    this.activeTools++
    try {
      if (!tools.has(name)) throw Error('Unsupported tool')
      if (name !== stop && this.muted) throw Error('Microphone is muted')
      let parsedArgs = {}
      if (rawArgs !== undefined && rawArgs !== null && rawArgs !== '') {
        if (typeof rawArgs === 'string') {
          const trimmed = rawArgs.trim()
          if (trimmed) {
            let parsed
            try {
              parsed = JSON.parse(trimmed)
            } catch {
              throw Error('Malformed JSON tool arguments')
            }
            if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
              throw Error('Expected a JSON object for tool arguments')
            }
            parsedArgs = parsed
          }
        } else if (typeof rawArgs === 'object' && !Array.isArray(rawArgs)) {
          parsedArgs = rawArgs
        } else {
          throw Error('Expected an object for tool arguments')
        }
      }
      preIpc = false
      reply.result = await this.send('voice_tool', { id: this.id, callId, name, args: parsedArgs })
    } catch (err) {
      reply.is_error = true
      const raw = typeof err?.message === 'string' ? err.message : typeof err === 'string' ? err : ''
      const message = raw.replace(/[\r\n\t]+/g, ' ').trim().slice(0, 200)
      const detail = message || 'Tool failed'
      reply.result = { error: detail }
      this.diag('function_call_error', name, callId, detail, preIpc)
    } finally {
      this.activeTools = Math.max(0, this.activeTools - 1)
    }
    if (this.ending || generation !== this.toolGeneration) return
    if (this.direct) return this.direct.input('duplex_result', JSON.stringify(reply))
    if (this.pending.size >= 32) return this.fail('Voice channel busy')
    this.pending.set(callId, reply)
    this.flush()
  }
  flush() {
    const leg = this.leg
    if (!leg?.established || leg.draining || !open(leg.events)) return
    try {
      for (const [key, value] of this.pending) {
        leg.events.send(JSON.stringify(value))
        this.pending.delete(key)
      }
    } catch {
      this.fail('Voice channel unavailable')
    }
  }
  sendVideoFrame(base64Jpeg) {
    if (this.ending || this.reconnecting || typeof base64Jpeg !== 'string' || !base64Jpeg) return false
    if (this.direct) {
      if (base64Jpeg.length > 65536) return false
      this.direct.input('duplex_video', base64Jpeg)
      return true
    }
    const leg = this.leg
    if (!leg?.established || leg.draining || !open(leg.events)) return false
    if ((leg.events.bufferedAmount || 0) > 65536) return false
    const payload = JSON.stringify({
      event_type: 'input.video.append',
      mime_type: 'image/jpeg',
      data: base64Jpeg,
      stream_id: 'main',
    })
    const cap = Math.min(65536, leg.pc?.sctp?.maxMessageSize || 65536)
    if (payload.length > cap) return false
    try {
      leg.events.send(payload)
      return true
    } catch {
      return false
    }
  }
  setMuted(value) {
    this.muted = value
    this.mic.enabled = !this.ending && !this.reconnecting && !value
    if (!this.mic.enabled) this.resetSpeech()
    this.direct?.setMuted(!this.mic.enabled)
  }
  resetSpeech() {
    this.speaking = false
    this.speakingUntil = 0
  }
  meterSpectra(listening) {
    if (this.ending || this.reconnecting) return {}
    return {
      mic: listening && !this.muted ? this.input?.spectrum() : undefined,
      reply: this.leg?.output?.spectrum() ?? this.direct?.player.sampleSpectrum(),
    }
  }
  meterLevels() {
    if (this.ending || this.reconnecting) return { input: 0, output: 0 }
    const player = this.direct?.player
    return {
      input: this.muted ? 0 : this.input?.level() ?? 0,
      output: this.leg?.output?.level() ?? (player?.active() ? player.energy : 0),
    }
  }
  sampleLevels(now = performance.now()) {
    const { input, output } = this.meterLevels()
    if (this.ending || this.reconnecting || this.muted) return output
    // Use separate attack and release thresholds and bridge short pauses.
    // The input animates the meter, but cannot light up the reply indicator.
    if (output >= (this.speaking ? 0.009 : 0.018)) this.speakingUntil = now + 260
    const audible = now < this.speakingUntil
    if (audible !== this.speaking) {
      this.speaking = audible
      this.receive({ type: 'mode', mode: audible ? 'speaking' : 'listening' })
    }
    return Math.max(input, output)
  }
  async resume(leg) {
    if (this.ending || this.leg !== leg || this.reconnecting) return
    this.reconnecting = true
    this.resetSpeech()
    this.mic.enabled = false
    this.receive({ type: 'mode', mode: 'reconnecting' })
    if (open(leg.events)) {
      try {
        leg.events.send(JSON.stringify({ event_type: 'interaction.disconnect' }))
      } catch {
        /* draining */
      }
    }
    this.detach()
    try {
      await this.attach()
      if (this.ending) return
      this.reconnecting = false
      this.setMuted(this.muted)
      this.receive({ type: 'mode', mode: 'listening' })
    } catch {
      this.fail('Could not reconnect voice')
    }
  }
  fail(message) {
    if (this.ending) return
    this.leg?.reject(Error(message))
    this.mic.enabled = false
    this.receive({ type: 'ended', message })
  }
  detach() {
    const leg = this.leg
    if (!leg) return
    this.pc = this.leg = null
    leg.resolve()
    clearTimeout(leg.disconnected)
    clearTimeout(leg.drain)
    if (leg.speaker) {
      leg.speaker.pause()
      leg.speaker.srcObject = null
    }
    leg.output?.close()
    for (const channel of leg.channels) {
      channel.onmessage = channel.onopen = channel.onclose = null
      channel.close()
    }
    leg.pc.ontrack = leg.pc.onconnectionstatechange = leg.pc.ondatachannel = null
    leg.pc.close()
    this.captions.streams.clear()
    this.stallHits = []
  }
  async end() {
    if (this.ending) return
    this.ending = true
    this.mic.enabled = false
    const leg = this.leg
    if (leg?.speaker) leg.speaker.muted = true
    this.pending.clear()
    this.stallHits = []
    this.direct?.end()
    this.input?.close()
    this.context?.close().catch(() => {})
    try {
      if (!this.acknowledged && open(leg?.events)) {
        leg.events.send(JSON.stringify({ event_type: 'interaction.complete' }))
        // A clean drain can lag the last audio frame. Abort outstanding
        // inference if the service hasn't acknowledged our hangup.
        if (!(await waitForClose(this.done, 2400)) && open(leg.events)) {
          leg.events.send(JSON.stringify({ event_type: 'interaction.cancel' }))
          await waitForClose(this.done, 1600)
        }
      }
    } catch {
      /* Detach even if the server has already closed. */
    } finally {
      this.detach()
    }
  }
}

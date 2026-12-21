import { $, all, icon, voices, googleVoice, visionVoice } from './layout.js'
import { soundField } from './soundfield.js'
import { compactVoices } from './voice-catalog.js'

export function greeting(name, zone) {
  let hour
  try {
    hour = Number(
      new Intl.DateTimeFormat('en-GB', {
        hour: '2-digit',
        hourCycle: 'h23',
        timeZone: zone && zone !== 'local' ? zone : undefined,
      }).format(new Date()),
    )
  } catch {
    hour = new Date().getHours()
  }
  const period = hour < 5 ? 'evening' : hour < 12 ? 'morning' : hour < 18 ? 'afternoon' : 'evening'
  const who = name?.trim().replace(/[\u2013\u2014]/g, '-')
  return who ? ['Hello, ', who + '.'] : ['Good ', period + '.']
}
const builtInFish = [
  { id: '2321552f1b0d4120b89e59a108bfa9d7', name: 'Reese' },
  { id: '933563129e564b19a115bedd57b7406a', name: 'Sarah' },
]
const fishId = (id) => /^[0-9a-f]{32}$/i.test(id || '')
export const fishService = (service) => service === 'fish' || service === 'fish_realtime'
export const canShowVisionControls = (service, prefs = {}) =>
  visionVoice(service) && !prefs?.local_only
const presetField = (service) =>
  fishService(service)
    ? 'fish_voice'
    : service === 'duplex'
      ? 'duplex_voice'
      : googleVoice(service)
        ? 'gemini_voice'
        : null

export function voiceControls({ floating, send, read, readSpectra, readVision, state, save, config, notify, navigate }) {
  const redraw = soundField($('.wave'), floating ? 'bars' : 'ribbon', () => {
    const status = read()
    if (status.active) {
      const { mic, reply } = readSpectra()
      return { ...status, bands: status.text === 'Speaking' ? reply : mic }
    }
    return status
  })
  const redrawChannels = floating ? [] : [
    soundField($('.input-wave'), 'input', () => {
      const { active, muted, input } = read()
      return { active, level: input, bands: readSpectra().mic, muted }
    }),
    soundField($('.output-wave'), 'output', () => {
      const { active, output } = read()
      return { active, level: output, bands: readSpectra().reply }
    }),
  ]
  const chooser = $('#voice-chooser')
  const menu = $('.voice-menu')
  const clock = $('.call-time')
  const mute = $('.mute')
  const camBtn = $('.vision-cam')
  const screenBtn = $('.vision-screen')
  const chooserProactive = $('#chooser-proactive')
  const chooserProactiveInput = $('#chooser_proactive_video')
  let started = 0,
    tick,
    monitor,
    lastSampleAt = 0,
    lastMuteIcon = '',
    lastCamIcon = '',
    lastScreenIcon = '',
    lastMeterKey = ''
  const picker = $('#output-voice-picker')
  const output = $('#output-voice')
  const custom = $('#custom-output-voice')
  const voiceId = $('#custom-fish-id')
  const feedback = $('#output-voice-status')
  let request = 0,
    library = null,
    loading = null

  function renderPresets() {
    const { prefs } = state()
    const field = presetField(prefs.voice)
    picker.hidden = !field || prefs.local_only
    custom.hidden = true
    feedback.textContent = ''
    if (picker.hidden) return
    const configured = prefs[field]
    const fish = field === 'fish_voice'
    const selected = fish ? configured.toLowerCase() : configured
    const seen = new Set()
    output.replaceChildren()
    function add(items, title) {
      const group = title ? document.createElement('optgroup') : output
      if (title) group.label = title
      for (const { id, name } of items) {
        if (seen.has(id)) continue
        seen.add(id)
        group.append(new Option(name, id))
      }
      if (title && group.childElementCount) output.append(group)
    }
    if (fish) {
      add([{ id: '', name: 'Account default' }])
      if (library?.mine.length) add(library.mine, 'My Fish voices')
      add([...builtInFish, ...(library?.stock || [])], 'Fish Audio voices')
      if (selected && !seen.has(selected)) add([{ id: selected, name: 'Configured voice' }])
      add([{ id: 'custom', name: 'Enter a voice ID…' }])
      feedback.textContent = library
        ? library.owned_available
          ? ''
          : 'Could not load your Fish voices. You can enter a voice ID.'
        : state().keys.fish
          ? 'Loading your Fish voices…'
          : 'Add a Fish Audio key to load your voices.'
    } else {
      const names =
        field === 'duplex_voice' ? ['Fola', ...compactVoices] : compactVoices
      add(names.map((name) => ({ id: name, name })))
      if (selected && !seen.has(selected))
        add([{ id: selected, name: selected }])
    }
    if (seen.has(selected)) output.value = selected
  }

  async function loadPresets() {
    const version = ++request
    library = null
    renderPresets()
    if (
      picker.hidden ||
      !fishService(state().prefs.voice) ||
      !state().keys.fish
    )
      return
    try {
      loading = send('list_fish_voices')
      const result = await loading
      if (
        !chooser.open ||
        version !== request ||
        !fishService(state().prefs.voice)
      )
        return
      library = result
      // A slow catalog must leave an in-progress manual ID entry intact.
      if (custom.hidden) renderPresets()
    } catch {
      if (chooser.open && version === request)
        feedback.textContent =
          'Could not load your Fish voices. You can enter a voice ID.'
    } finally {
      if (version === request) loading = null
    }
  }

  async function applyPreset(value, customId = false) {
    const field = presetField(state().prefs.voice)
    if (
      !field ||
      picker.hidden ||
      (read().active && field !== 'fish_voice') ||
      chooser.inert ||
      !chooser.open
    )
      return
    let next = value
    if (field === 'fish_voice') {
      next = value.trim().toLowerCase()
      if ((next || customId) && !fishId(next)) {
        feedback.textContent = 'Enter the 32-character Fish Audio voice ID.'
        voiceId.focus()
        return
      }
    }
    chooser.inert = true
    try {
      if (loading) await loading.catch(() => {})
      if (!chooser.open || presetField(state().prefs.voice) !== field) return
      const call = read()
      let receipt
      if (next !== state().prefs[field]) {
        if (call.active && field === 'fish_voice') {
          receipt = await send('change_fish_voice', { id: call.id, voice: next })
        } else if (!call.active) await save({ [field]: next })
        else return
      }
      renderPresets()
      feedback.textContent = receipt?.answer || 'Voice saved as default.'
    } catch (error) {
      renderPresets()
      feedback.textContent = String(error?.message || error)
    } finally {
      chooser.inert = false
    }
    output.focus({ preventScroll: true })
  }

  if (!floating) {
    output.onchange = () => {
      if (!chooser.open || (read().active && !fishService(state().prefs.voice)) || chooser.inert) return
      if (output.value === 'custom') {
        custom.hidden = false
        voiceId.value = ''
        feedback.textContent = ''
        voiceId.focus()
      } else void applyPreset(output.value)
    }
    custom.onsubmit = (event) => {
      event.preventDefault()
      if (event.isTrusted) void applyPreset(voiceId.value, true)
    }
    if (chooserProactiveInput) {
      chooserProactiveInput.onchange = async () => {
        if (!chooser.open || read().active || chooser.inert) return
        const next = chooserProactiveInput.checked
        chooser.inert = true
        try {
          await save({ proactive_video: next })
        } catch (error) {
          chooserProactiveInput.checked = !!state().prefs.proactive_video
          notify(error, true)
        } finally {
          chooser.inert = false
        }
      }
    }
    chooser.addEventListener('close', () => {
      if (chooser.open) return
      request++
      loading = library = null
      output.replaceChildren()
      voiceId.value = ''
    })
  }

  function duration() {
    const seconds = Math.floor((performance.now() - started) / 1000)
    clock.textContent =
      String(Math.floor(seconds / 60)).padStart(2, '0') + ':' + String(seconds % 60).padStart(2, '0')
  }
  function redrawMeters() {
    redraw()
    for (const updateChannel of redrawChannels) updateChannel()
  }
  function sampleMeter(force = false) {
    if (!floating) return
    const now = performance.now()
    if (!force && now - lastSampleAt < 20) return
    const { active, id, input, output, text, muted } = read()
    if (!active || !id) return
    lastSampleAt = now
    const bands = readSpectra()
    const mic = Math.round(Math.min(1, input) * 100) / 100
    const reply = Math.round(Math.min(1, output) * 100) / 100
    const hasBands = bands.mic?.some(Boolean) || bands.reply?.some(Boolean) || false
    const key = [id, mic, reply, text, muted, hasBands].join('|')
    if (key === lastMeterKey && !mic && !reply && !hasBands) return
    redraw()
    lastMeterKey = key
    send('voice_meter', {
      id, input: mic, output: reply, status: text, muted,
      mic_bands: bands.mic && Array.from(bands.mic),
      reply_bands: bands.reply && Array.from(bands.reply),
    }).catch(() => {})
  }
  function update() {
    const { active, muted } = read()
    const service = state().prefs.voice
    const timeBilled = active && ['duplex', 'fish_realtime'].includes(service)
    if (active && !tick) {
      started = performance.now()
      duration()
      tick = setInterval(duration, 1000)
      if (floating) monitor = setInterval(() => sampleMeter(), 32)
    } else if (!active && tick) {
      clearInterval(monitor)
      clearInterval(tick)
      tick = monitor = null
      lastSampleAt = 0
      lastMeterKey = ''
    }
    clock.hidden = !active
    clock.title = timeBilled
      ? (service === 'duplex' ? 'Google' : 'Fish Audio') +
        ' bills connected time, even on mute. End the call to stop billing.'
      : 'Call duration'
    mute.hidden = !active
    mute.title = muted ? 'Unmute microphone' : 'Mute microphone'
    mute.setAttribute('aria-label', mute.title)
    mute.setAttribute('aria-pressed', String(!!muted))
    const nextMuteIcon = muted ? 'microphone-slash' : 'microphone'
    if (nextMuteIcon !== lastMuteIcon) {
      lastMuteIcon = nextMuteIcon
      mute.innerHTML = icon(nextMuteIcon)
    }
    const canVision = canShowVisionControls(service, state().prefs)
    const vision = readVision ? readVision() : { camera: false, screen: false, shielded: false, reason: '' }
    if (camBtn) {
      camBtn.hidden = !canVision
      camBtn.setAttribute('aria-pressed', String(!!vision.camera))
      camBtn.title = !active
        ? 'Start voice with camera'
        : vision.camera
          ? 'Turn off camera'
          : 'Share camera'
      camBtn.setAttribute('aria-label', camBtn.title)
      const nextCamIcon = vision.camera ? 'video-camera' : 'video-camera-slash'
      if (nextCamIcon !== lastCamIcon) {
        lastCamIcon = nextCamIcon
        camBtn.innerHTML = icon(nextCamIcon)
      }
    }
    if (screenBtn) {
      const screenShielded = !!(vision.screen && vision.shielded)
      screenBtn.hidden = !canVision
      screenBtn.setAttribute('aria-pressed', String(!!vision.screen))
      screenBtn.classList.toggle('shielded', screenShielded)
      screenBtn.title = !active
        ? 'Start voice with live screen'
        : vision.screen
          ? screenShielded
            ? 'Live screen shielded · Click to stop'
            : 'Stop sharing live screen'
          : 'Share live screen'
      screenBtn.setAttribute('aria-label', screenBtn.title)
      const nextScreenIcon = screenShielded ? 'shield-check' : 'monitor-play'
      if (nextScreenIcon !== lastScreenIcon) {
        lastScreenIcon = nextScreenIcon
        screenBtn.innerHTML = icon(nextScreenIcon)
      }
    }
    if (!floating && chooserProactive && chooserProactiveInput) {
      const supportsProactive = ['gemini', 'gemini4'].includes(service) && !state().prefs.local_only
      chooserProactive.hidden = !supportsProactive
      chooserProactiveInput.checked = !!state().prefs.proactive_video
      chooserProactiveInput.disabled = !!active
    }
    if (!floating) {
      menu.disabled = !!active && !fishService(service)
      if (menu.disabled && chooser.open) chooser.close()
      if (chooser.open) for (const button of all('#voice-chooser [data-service]')) {
        button.disabled = !!active || (!!state().prefs.local_only && button.dataset.service !== 'text')
      }

      $('.billing').hidden = !timeBilled
      const title = $('#session-name')
      const progress = {
        paused: ['You’re in ', 'control.'],
        review: ['Review ', 'action.'],
        running: ['Working', '…'],
      }
      const [first, emphasis] =
        progress[state().state] ||
        (active
          ? muted
            ? ['Mic ', 'muted.']
            : read().text === 'Speaking'
              ? ['Speaking.', '']
              : read().text === 'Reconnecting'
                ? ['Reconnecting.', '']
                : ['Voice ', 'session.']
          : greeting(state().prefs.display_name, state().prefs.timezone))
      if (title.textContent !== first + emphasis) {
        const highlight = document.createElement('em')
        highlight.textContent = emphasis
        title.replaceChildren(first, highlight)
        title.title = first + emphasis
        title.classList.toggle('long-name', title.textContent.length > 15)
        title.classList.toggle('very-long', title.textContent.length > 21)
      }
    }
    redrawMeters()
  }
  async function choose() {
    const active = read().active
    if (active && !fishService(state().prefs.voice)) return
    if (floating) return navigate('choose-voice')
    if (chooser.open) return
    if (config.dirty()) {
      await navigate()
      notify('Save or discard your connection changes first.')
      return
    }
    for (const b of all('#voice-chooser [data-service]')) {
      const key = b.dataset.service
      b.setAttribute('aria-pressed', String(state().prefs.voice === key))
      b.disabled = !!active || (!!state().prefs.local_only && key !== 'text')
    }
    $('#voice-chooser .hint').textContent = state().prefs.local_only
      ? 'Device only keeps cloud voice off. You can change this in Providers.'
      : active
        ? 'Choosing a Fish voice reconnects this call and saves your default.'
        : 'Your execution model stays the same. Start a call with the mic.'
    for (const choice of all('#voice-chooser [data-service]')) {
      const service = choice.dataset.service
      const needsSetup =
        service === 'fish'
          ? !state().keys.fish || !state().prefs.agent_id
          : service === 'fish_realtime'
            ? !state().keys.fish
            : googleVoice(service) && !state().keys.google
      const text = choice.querySelector('small')
      text.dataset.note ||= text.textContent
      text.textContent =
        needsSetup && !choice.disabled
          ? service === 'fish'
            ? 'Set up your private Fish Agent'
            : service === 'fish_realtime'
              ? 'Add a Fish Audio key to connect'
              : 'Add a Google AI key to connect'
          : text.dataset.note
    }
    chooser.showModal()
    if (chooserProactive && chooserProactiveInput) {
      const svc = state().prefs.voice
      chooserProactive.hidden = !['gemini', 'gemini4'].includes(svc) || !!state().prefs.local_only
      chooserProactiveInput.checked = !!state().prefs.proactive_video
      chooserProactiveInput.disabled = !!active
    }
    void loadPresets()
    chooser.querySelector('[aria-pressed="true"]')?.focus({ preventScroll: true })
  }
  async function select(key) {
    if (read().active || chooser.inert) return
    if (!Object.hasOwn(voices, key)) throw Error('Choose a voice service.')
    chooser.inert = true
    try {
      if (key !== state().prefs.voice) await save({ voice: key })
      chooser.close()
    } finally {
      chooser.inert = false
    }
    if (googleVoice(key) && !state().keys.google) {
      await navigate('keys')
      notify('Add your Google AI key to start a call.')
    } else if (key === 'fish_realtime' && !state().keys.fish) {
      await navigate('keys')
      notify('Add your Fish Audio key to start a call.')
    } else if (key === 'fish' && (!state().keys.fish || !state().prefs.agent_id)) {
      await navigate()
      notify('Set up a private Fish Agent to start a call.')
    }
  }
  return { update, redrawMeters, sampleMeter, choose, select, close: () => chooser?.close() }
}

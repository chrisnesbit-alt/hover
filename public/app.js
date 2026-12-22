import { holdToTalk } from './hold-to-talk.js'
import { desktopAccess, accessPrompt, desktopHint, firstMissingPermission } from './access.js'
import { createPermissionsWizard, permissionSummary } from './permissions-wizard.js'
import { widgetGesture } from './widget.js'
import { fishService, voiceControls } from './voice-controls.js'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import {
  $,
  all,
  icon,
  widget,
  overlay,
  confirm,
  consoleView,
  voices,
  googleVoice,
  visionVoice,
  providers,
  executionChoice,
  modeName,
  routeNote,
  fireIcon,
  option,
  safe,
  clockNames,
} from './layout.js'
import { Conversation } from './audio.js'
import {
  COMPACT_PILL_HEIGHT,
  COMPACT_PIP_HEIGHT,
  COMPACT_PIP_MIN_WIDTH,
  MAX_PREVIEW_B64_CHARS,
  VisionSession,
  compactPillSize,
  triggerVisionSource,
} from './vision.js'
import { voiceLine, reviseSpeech, finishSpeech } from './voice-receipts.js'
import { consoleUI } from './console.js'
import { renderMarkdown } from './markdown.js'
import { applyTheme, startTheme } from './theme.js'
import { hasModelChoice, modelLabel, modelPicker } from './chat-controls.js'
import { affectedWaylandSelects, installWaylandSelects } from './wayland-select.js'

const surfaces = { widget, overlay, confirm, console: consoleView }
const rawSurface =
  window.__TAURI_INTERNALS__?.metadata?.currentWindow?.label ||
  new URLSearchParams(location.search).get('surface') ||
  'console'
const surface = Object.hasOwn(surfaces, rawSurface) ? rawSurface : 'console'
const main = surface === 'console',
  floating = surface === 'widget'
startTheme()
document.body.dataset.surface = surface
$('#app').innerHTML = surfaces[surface]()
const send = (op, data = {}) => invoke('control', { op, data })
if (!main && !floating) send('appearance').then(applyTheme, () => {})
let noticeTimer,
  ui,
  permissionsWizard,
  state,
  waylandSelects,
  voice,
  vision,
  voiceUI,
  releaseTalk,
  muted = false,
  visionState = { camera: false, screen: false, shielded: false, reason: '' },
  consoleVisionPreviewState = { jpeg: '', camera: false, screen: false, shielded: false, reason: '' },
  overlayAnnotations = [],
  overlayTakeoverTimer = null,
  overlayNextId = 1,
  voiceText = '',
  connected = false,
  voiceSession = '',
  currentReq = '',
  submitted = null,
  snapshotId = 0,
  statusStep = '',
  fireTask = '',
  meterAt = 0,
  voiceBands = {},
  inputLevel = 0,
  outputLevel = 0,
  elapsed = 0,
  reviewId,
  reviewTimer,
  confirmed = false,
  widgetView = 'compose',
  restTimer,
  foldTimer,
  lastPillWidth = 0,
  lastPillHeight = 0,
  fitFrame = 0,
  draftFrame = 0,
  draftHeight = 52,
  draftWidth = 0,
  draftMeasure,
  compactResult = '',
  compactError = false,
  preferenceChange = null,
  lastRequest = null,
  pendingPreview = null,
  permissionIssue = '',
  seenSteps = new Set(),
  seenResults = new Set(),
  seenPrompts = new Set(),
  feedVersion = 0,
  chats = null,
  feedItems = []
const plain = (v) => String(v?.message || v || '').replace(/[\u2013\u2014]/g, '-')
function seen(store, key) {
  if (!key) return false
  if (store.has(key)) return true
  store.add(key)
  if (store.size > 300) store.delete(store.values().next().value)
  return false
}
// Size to the actual localized label and the visible buttons. Keep a native
// width cap so an unexpectedly long model reply cannot cover the screen.
function fitPill() {
  if (fitFrame) return
  fitFrame = requestAnimationFrame(() => {
    fitFrame = 0
    if (widgetView !== 'compact') return
    const range = document.createRange()
    range.selectNodeContents($('.status'))
    const voiceBadge = $('.live-service').offsetWidth
    const statusW = range.getBoundingClientRect().width
    const label = (voiceBadge ? Math.max(61, statusW) + voiceBadge + 6 : statusW)
    const buttons = all('.lower > button:not([hidden])').reduce((sum, b) => {
      const w = b.offsetWidth
      return sum + (w ? w + 3 : 0)
    }, 0)
    const waveWidth = $('.wave').offsetWidth
    const pipVisible = !!$('#vision-pip') && !$('#vision-pip').hidden
    const { width, height } = compactPillSize(
      label + buttons + (waveWidth ? waveWidth + 7 : 0) + 26,
      pipVisible,
    )
    if (width === lastPillWidth && height === lastPillHeight) return
    lastPillWidth = width
    lastPillHeight = height
    send('resize_widget', { view: 'compact', width, height }).catch(() => {
      lastPillWidth = 0
      lastPillHeight = 0
    })
  })
}
function fitDraft() {
  if (!floating || draftFrame) return
  draftFrame = requestAnimationFrame(() => {
    draftFrame = 0
    const field = $('#goal')
    if (!field.offsetWidth) return
    const scroll = field.scrollTop
    field.style.height = '23px'
    const limit = widgetView === 'welcome' ? 45 : 180
    const height = field.value ? Math.max(23, Math.min(limit, field.scrollHeight)) : 23
    field.style.height = `${height}px`
    field.scrollTop = scroll
    if (widgetView !== 'compose') return
    const windowHeight = Math.max(52, height + 16)
    const baseWidth = state?.widget_width || 424
    let width = baseWidth
    if (field.value) {
      draftMeasure ??= document.createElement('canvas').getContext('2d')
      const font = getComputedStyle(field)
      draftMeasure.font = `${font.fontWeight} ${font.fontSize} ${font.fontFamily}`
      const textWidth = Math.max(...field.value.split('\n').map(line => draftMeasure.measureText(line).width))
      const controlsWidth = innerWidth - field.getBoundingClientRect().width
      width = Math.ceil(Math.min(680, Math.max(baseWidth, textWidth + controlsWidth + 14)))
    }
    if (windowHeight === draftHeight && width === draftWidth) return
    draftHeight = windowHeight
    draftWidth = width
    send('resize_widget', { view: 'compose', width, height: windowHeight }).catch(() => {
      draftHeight = 52
      draftWidth = 0
    })
  })
}
function setWidgetView(next, native = false) {
  if (!floating) return
  if (next === widgetView) {
    if (native && next === 'compose') {
      draftHeight = 52
      draftWidth = 0
      fitDraft()
    }
    return
  }
  releaseTalk?.()
  const previous = widgetView
  widgetView = next
  waylandSelects?.close({ restore: false })
  const expanded = next === 'expanded'
  const controls = $('.instrument')
  const resting = next === 'rest' || next === 'pebble'
  const bar = next === 'compose' || next === 'welcome'
  controls.classList.toggle('resting', next === 'rest')
  controls.classList.toggle('pebble', next === 'pebble')
  controls
    .querySelector('.cursor-button')
    .setAttribute('aria-label', next === 'pebble' ? 'Show command bar' : 'Collapse to cursor')
  controls.querySelector('.cursor-button').title =
    next === 'pebble' ? 'Click to type · Drag to move' : 'Drag to move · Click to collapse'
  clearTimeout(restTimer)
  clearTimeout(foldTimer)
  controls.classList.toggle('bar', bar)
  controls.classList.toggle('sheet', !resting && !bar && next !== 'compact')
  controls.classList.toggle('options', next === 'controls')
  controls.classList.remove('breakdown')
  $('.compact-timing').hidden = true
  $('.latency').setAttribute('aria-expanded', 'false')
  $('.bar-history').setAttribute('aria-expanded', String(expanded))
  $('.quick-mode').setAttribute('aria-expanded', String(next === 'controls'))
  controls.classList.toggle('first-use', next === 'welcome')
  $('.welcome-line').hidden = next !== 'welcome'
  controls.classList.toggle('expanded', expanded)
  $('#goal').placeholder = expanded && feedItems.length ? 'Follow up' : 'Ask anything'
  controls.classList.toggle('compact', next === 'compact')
  $('#widget-drawer').hidden = !expanded
  $('.feed-toggle').setAttribute('aria-pressed', String(expanded))
  lastPillWidth = 0
  lastPillHeight = 0
  draftHeight = 52
  draftWidth = 0
  if (next === 'compact' || resting || bar) {
    clearTimeout(noticeTimer)
    $('#notice').hidden = true
    $('#goal').blur()
    voiceUI?.close()
  }
  renderAccess()
  renderStatus()
  if (expanded) {
    renderFeed()
    scrollToReply()
    focusCommand()
  }
  // Runtime view events follow the corresponding native window resize.
  if (native) fitDraft()
  else {
    const pipVisible = next === 'compact' && !!$('#vision-pip') && !$('#vision-pip').hidden
    const resizePayload =
      next === 'compact'
        ? pipVisible
          ? { view: 'compact', width: COMPACT_PIP_MIN_WIDTH, height: COMPACT_PIP_HEIGHT }
          : { view: 'compact', height: COMPACT_PILL_HEIGHT }
        : { view: next }
    send('resize_widget', resizePayload).then(fitDraft).catch(() => {
      if (widgetView !== next) return
      setWidgetView(previous, true)
      notify('Could not resize controls. Open the console for details.', true)
    })
  }
}
function scrollToReply() {
  if (widgetView !== 'expanded') return
  const el = $('#widget-feed')
  el.scrollTop = el.scrollHeight
}
function focusCommand() {
  const field = $('#goal')
  const view = widgetView
  field.focus({ preventScroll: true })
  if (floating && state?.native_glass && !document.hasFocus()) {
    send('focus_command').catch(() => {})
  }
  // WebKit can complete a native resize after the click that opened history.
  requestAnimationFrame(() => {
    if (widgetView === view && (document.activeElement === document.body || document.activeElement === field))
      field.focus({ preventScroll: true })
  })
}
function idleWidget() {
  return state?.state === 'idle' && !voice?.open && !currentReq
}
function fold() {
  if (!idleWidget()) return setWidgetView('compact')
  setWidgetView('pebble')
}
function leaveBar() {
  clearTimeout(restTimer)
  if (!floating || widgetView !== 'compose' || !idleWidget() || $('#goal').value) return
  restTimer = setTimeout(() => {
    if (!idleWidget() || widgetView !== 'compose' || $('#goal').value || $('.instrument').matches(':hover'))
      return
    setWidgetView('rest')
    foldTimer = setTimeout(() => {
      if (widgetView === 'rest' && !$('.instrument').matches(':hover') && idleWidget()) fold()
    }, 10000)
  }, 850)
}
function compose(native = false) {
  if (floating) setWidgetView(state?.prefs.onboarded === false ? 'welcome' : 'compose', native)
  focusCommand()
}
async function dismissIntro() {
  if (!floating || state.prefs.onboarded) return
  await send('dismiss_intro')
  await refresh()
}
function showControls() {
  setWidgetView('controls')
  $('#goal').focus({ preventScroll: true })
}
function workStatus(activity = 'Working') {
  statusStep = plain(activity)
  if (state && state.state === 'idle') state.state = 'running'
  renderStatus()
}
function minimizeForTask(activity) {
  if (!floating) return
  compactResult = ''
  compactError = false
  permissionIssue = ''
  lastPillWidth = 0
  lastPillHeight = 0
  setWidgetView('compact', true)
  workStatus(activity)
}
async function restoreFeed() {
  const version = feedVersion
  const saved = await send('conversation')
  if (version !== feedVersion) return
  const restored = (saved || []).filter((t) => !seenPrompts.has(t.id) && !seenResults.has(t.id))
  feedItems = [
    ...restored.flatMap((t) => [
      { kind: 'user', text: t.goal, id: t.id },
      { kind: t.error ? 'error' : 'assistant', text: t.text, via: t.via, trace: t.trace, id: t.id },
    ]),
    ...feedItems,
  ].slice(-60)
  renderFeed()
  if (widgetView === 'expanded') scrollToReply()
}
function showChats(index) {
  chats = index
  const picker = $('#chat-picker')
  picker.innerHTML = index.chats.map((chat) => option(chat.id, chat.title)).join('')
  picker.value = String(index.active)
  renderStatus()
}
async function refreshChats() {
  const version = feedVersion
  const index = await send('chat_index')
  if (version === feedVersion) showChats(index)
}
async function changeChat(action, id) {
  if (action === 'new_chat' && floating) await endVoice()
  await send(action, id === undefined ? {} : { id })
}
function visionSummaryLabel(v = {}) {
  if (v.shielded && v.camera) return 'Camera · Screen shielded'
  if (v.shielded && v.screen) return 'Shielded'
  if (v.camera && v.screen) return 'Camera + Screen'
  if (v.camera) return 'Live Camera'
  if (v.screen) return 'Live Screen'
  return ''
}
function renderWidgetVisionPreview(preview = {}) {
  if (!floating) return
  const pip = $('#vision-pip')
  if (!pip) return
  const active = !!(preview.camera || preview.screen)
  const wasHidden = pip.hidden
  pip.hidden = !active
  $('.instrument')?.classList.toggle('has-vision', active)
  pip.classList.toggle('dual', !!(preview.camera && preview.screen && !preview.shielded))
  pip.classList.toggle('shielded', !!(preview.screen && preview.shielded))
  const video = $('#vision-cam-video')
  if (video) {
    if (preview.camera && preview.stream) {
      video.muted = true
      video.playsInline = true
      video.autoplay = true
      if (video.srcObject !== preview.stream) {
        video.srcObject = preview.stream
        video.addEventListener?.(
          'loadedmetadata',
          () => {
            if (video.srcObject === preview.stream && video.paused) video.play?.().catch?.(() => {})
          },
          { once: true },
        )
      }
      video.hidden = false
      video.play?.().catch?.(() => {})
    } else {
      if (video.srcObject) {
        video.pause?.()
        video.srcObject = null
      }
      video.hidden = true
    }
  }
  const img = $('#vision-screen-img')
  if (img) {
    if (preview.screen && !preview.shielded && preview.screenDataUrl) {
      img.src = preview.screenDataUrl
      img.hidden = false
    } else {
      img.removeAttribute('src')
      img.hidden = true
    }
  }
  const shieldLayer = $('#vision-shield-layer')
  if (shieldLayer) {
    shieldLayer.hidden = !(preview.screen && preview.shielded && !preview.camera)
    const reasonEl = $('#vision-shield-reason')
    if (reasonEl) reasonEl.textContent = plain(preview.reason || 'Private window hidden')
  }
  const shieldChip = $('#vision-shield-chip')
  if (shieldChip) {
    shieldChip.hidden = !(preview.screen && preview.shielded && preview.camera)
    shieldChip.title = plain(preview.reason || 'Private window hidden')
  }
  const label = $('#vision-pip-label')
  if (label) label.textContent = visionSummaryLabel(preview) || 'Live Vision'
  if (widgetView === 'compact' && (wasHidden !== pip.hidden || active)) fitPill()
}
function renderConsoleVisionPreview() {
  if (!main) return
  const card = $('#console-vision-preview')
  if (!card) return
  const active = connected && !!(visionState.camera || visionState.screen)
  card.hidden = !active
  const img = $('#console-vision-img')
  const placeholder = $('#console-vision-placeholder')
  const placeholderText = $('#console-vision-placeholder-text')
  const shield = $('#console-vision-shield')
  const shieldReason = $('#console-vision-shield-reason')
  const shieldChip = $('#console-vision-shield-chip')
  if (!active) {
    if (img) {
      img.removeAttribute('src')
      img.hidden = true
    }
    if (placeholder) placeholder.hidden = true
    if (shield) shield.hidden = true
    if (shieldChip) shieldChip.hidden = true
    return
  }
  const shielded = !!(visionState.screen && visionState.shielded)
  const screenOnlyShielded = shielded && !visionState.camera
  const dualShielded = shielded && visionState.camera
  const jpeg = !screenOnlyShielded ? consoleVisionPreviewState.jpeg : ''
  card.classList.toggle('shielded', shielded)
  card.classList.toggle('dual', !!(visionState.camera && visionState.screen && !shielded))
  if (img) {
    if (jpeg) {
      const nextSrc = 'data:image/jpeg;base64,' + jpeg
      if (img.getAttribute('src') !== nextSrc) img.src = nextSrc
      img.hidden = false
    } else {
      img.removeAttribute('src')
      img.hidden = true
    }
  }
  if (shield) {
    shield.hidden = !screenOnlyShielded
    if (shieldReason) shieldReason.textContent = plain(visionState.reason || 'Private window hidden')
  }
  if (shieldChip) {
    shieldChip.hidden = !dualShielded
    shieldChip.title = plain(visionState.reason || 'Private window hidden')
  }
  if (placeholder) {
    placeholder.hidden = !!jpeg || screenOnlyShielded
    if (placeholderText) {
      placeholderText.textContent =
        visionState.camera && visionState.screen
          ? 'Starting camera & screen…'
          : visionState.camera
            ? 'Starting camera…'
            : 'Starting screen preview…'
    }
  }
  const label = $('#console-vision-preview-label')
  if (label) label.textContent = visionSummaryLabel(visionState) || 'Live Vision'
  const glyph = $('#console-vision-preview-icon')
  if (glyph) {
    glyph.innerHTML = icon(shielded ? 'shield-check' : visionState.camera ? 'video-camera' : 'monitor-play')
  }
}
function renderConsoleVisionPill() {
  if (!main) return
  const pill = $('#console-vision-pill')
  if (!pill) return
  const previewCard = $('#console-vision-preview')
  const active = connected && !!(visionState.camera || visionState.screen)
  pill.hidden = !active || !!previewCard
  if (pill.hidden) return
  const shielded = !!(visionState.screen && visionState.shielded)
  pill.classList.toggle('shielded', shielded)
  const label = $('#console-vision-label')
  if (label) label.textContent = visionSummaryLabel(visionState) || 'Live Vision'
  pill.title = shielded && visionState.reason ? plain(visionState.reason) : visionSummaryLabel(visionState)
  const glyph = pill.querySelector('.console-vision-icon')
  if (glyph) {
    glyph.innerHTML = icon(shielded ? 'shield-check' : visionState.camera ? 'video-camera' : 'monitor-play')
  }
}
function renderOverlayVisionPill() {
  if (surface !== 'overlay') return
  const pill = $('#overlay-vision-pill')
  if (!pill) return
  const targetMode = !$('.reticle')?.hidden || !$('.label')?.hidden
  const active = !targetMode && !!(visionState.camera || visionState.screen)
  pill.hidden = !active
  if (!active) return
  const shielded = !!(visionState.screen && visionState.shielded)
  pill.classList.toggle('shielded', shielded)
  const text = $('#overlay-vision-text')
  if (text) text.textContent = visionSummaryLabel(visionState) || 'Live Vision'
  const glyph = $('#overlay-vision-icon')
  if (glyph) {
    glyph.innerHTML = icon(shielded ? 'shield-check' : visionState.camera ? 'video-camera' : 'monitor-play')
  }
}
function hideOverlayReticle() {
  if (surface !== 'overlay') return
  const reticle = $('.reticle')
  const label = $('.label')
  if (reticle) reticle.hidden = true
  if (label) label.hidden = true
}
function hideOverlayTakeover() {
  if (surface !== 'overlay') return
  clearTimeout(overlayTakeoverTimer)
  overlayTakeoverTimer = null
  const toast = $('#overlay-takeover')
  if (toast) {
    toast.hidden = true
    toast.classList.remove('fading')
  }
}
function clearOverlayAnnotations() {
  if (surface !== 'overlay') return
  for (const item of overlayAnnotations) {
    clearTimeout(item.fadeTimer)
    clearTimeout(item.removeTimer)
  }
  overlayAnnotations = []
  const svg = $('#skydive-svg')
  const labels = $('#skydive-labels')
  if (svg) svg.replaceChildren()
  if (labels) labels.replaceChildren()
}
function renderOverlayAnnotations() {
  if (surface !== 'overlay') return
  const svg = $('#skydive-svg')
  const labels = $('#skydive-labels')
  if (!svg || !labels) return
  const vw = Math.max(1, window.innerWidth || 1280)
  const vh = Math.max(1, window.innerHeight || 720)
  svg.setAttribute('viewBox', `0 0 ${vw} ${vh}`)
  svg.setAttribute('width', String(vw))
  svg.setAttribute('height', String(vh))
  const svgParts = [
    '<defs><filter id="skydive-glow" x="-40%" y="-40%" width="180%" height="180%"><feDropShadow dx="0" dy="3" stdDeviation="6" flood-opacity="0.52"/></filter></defs>',
  ]
  const labelParts = []
  for (const ann of overlayAnnotations) {
    const cx = Math.max(28, Math.min(vw - 28, ann.x * vw))
    const cy = Math.max(28, Math.min(vh - 28, ann.y * vh))
    const bw = ann.w > 0 ? Math.max(44, Math.min(vw - 28, ann.w * vw)) : 0
    const bh = ann.h > 0 ? Math.max(36, Math.min(vh - 28, ann.h * vh)) : 0
    const cls = `skydive-item${ann.persist ? ' pinned' : ''}${ann.fading ? ' fading' : ''}`
    let labelX = cx
    let labelY = cy - 58
    if (ann.style === 'box') {
      const rw = bw || 176
      const rh = bh || 84
      const rx = Math.max(14, Math.min(vw - rw - 14, cx - rw / 2))
      const ry = Math.max(14, Math.min(vh - rh - 14, cy - rh / 2))
      svgParts.push(
        `<g class="${cls} skydive-box" filter="url(#skydive-glow)">` +
          `<rect class="skydive-box-fill" x="${rx}" y="${ry}" width="${rw}" height="${rh}" rx="14" ry="14"/>` +
          `<rect class="skydive-box-stroke" x="${rx}" y="${ry}" width="${rw}" height="${rh}" rx="14" ry="14"/>` +
          `</g>`,
      )
      labelX = rx + rw / 2
      labelY = ry > 64 ? ry - 20 : ry + rh + 32
    } else if (ann.style === 'arrow') {
      const fromRight = cx > vw * 0.65
      const fromBottom = cy > vh * 0.68
      const sx = cx + (fromRight ? -94 : 94)
      const sy = cy + (fromBottom ? -76 : 76)
      const angle = Math.atan2(cy - sy, cx - sx)
      const headLen = 19
      const ax1 = cx - headLen * Math.cos(angle - 0.45)
      const ay1 = cy - headLen * Math.sin(angle - 0.45)
      const ax2 = cx - headLen * Math.cos(angle + 0.45)
      const ay2 = cy - headLen * Math.sin(angle + 0.45)
      const ctrlX = (sx + cx) / 2 + (fromRight ? -12 : 12)
      const ctrlY = (sy + cy) / 2 - 16
      svgParts.push(
        `<g class="${cls} skydive-arrow" filter="url(#skydive-glow)">` +
          `<circle class="skydive-dot-pulse" cx="${cx}" cy="${cy}" r="18"/>` +
          `<circle class="skydive-dot-core" cx="${cx}" cy="${cy}" r="5.5"/>` +
          `<path class="skydive-arrow-shaft" d="M ${sx} ${sy} Q ${ctrlX} ${ctrlY} ${cx} ${cy}"/>` +
          `<path class="skydive-arrow-head" d="M ${ax1} ${ay1} L ${cx} ${cy} L ${ax2} ${ay2}"/>` +
          `</g>`,
      )
      labelX = sx
      labelY = fromBottom ? sy - 22 : sy + 26
    } else {
      const r = bw || bh ? Math.max(28, Math.min(220, Math.max(bw, bh) / 2)) : 46
      svgParts.push(
        `<g class="${cls} skydive-circle" filter="url(#skydive-glow)">` +
          `<circle class="skydive-ring-halo" cx="${cx}" cy="${cy}" r="${r + 12}"/>` +
          `<circle class="skydive-ring-main" cx="${cx}" cy="${cy}" r="${r}"/>` +
          `<circle class="skydive-dot-core" cx="${cx}" cy="${cy}" r="5"/>` +
          `</g>`,
      )
      labelX = cx
      labelY = cy - r > 68 ? cy - r - 24 : cy + r + 32
    }
    if (ann.label) {
      const clampedX = Math.max(120, Math.min(vw - 120, labelX))
      const clampedY = Math.max(40, Math.min(vh - 40, labelY))
      labelParts.push(
        `<div class="skydive-pill${ann.persist ? ' pinned' : ''}${ann.fading ? ' fading' : ''}" style="left:${Math.round(clampedX)}px;top:${Math.round(clampedY)}px">${safe(plain(ann.label))}</div>`,
      )
    }
  }
  svg.innerHTML = svgParts.join('')
  labels.innerHTML = labelParts.join('')
}
function addOverlayAnnotation(payload = {}) {
  if (surface !== 'overlay') return
  hideOverlayReticle()
  hideOverlayTakeover()
  renderOverlayVisionPill()
  const x = Number(payload.x)
  const y = Number(payload.y)
  if (!Number.isFinite(x) || !Number.isFinite(y)) return
  const norm = (v, dim) => (v > 1 ? Math.max(0, Math.min(1, v / Math.max(1, dim))) : Math.max(0, Math.min(1, v)))
  const vw = window.innerWidth || 1280
  const vh = window.innerHeight || 720
  const rawTtl = payload.ttl_ms
  const persist =
    payload.persist === true ||
    (rawTtl !== undefined && rawTtl !== null && rawTtl !== '' && Number(rawTtl) === 0)
  const ttl = persist ? 0 : Math.max(800, Math.min(15000, Number(rawTtl) || 4500))
  const style = ['circle', 'box', 'arrow'].includes(payload.style) ? payload.style : 'circle'
  const item = {
    id: overlayNextId++,
    x: norm(x, vw),
    y: norm(y, vh),
    w: Number(payload.w) > 0 ? norm(Number(payload.w), vw) : 0,
    h: Number(payload.h) > 0 ? norm(Number(payload.h), vh) : 0,
    label: typeof payload.label === 'string' ? payload.label.slice(0, 120) : '',
    style,
    persist,
    fading: false,
    fadeTimer: null,
    removeTimer: null,
  }
  if (persist) {
    overlayAnnotations = overlayAnnotations.filter((entry) => {
      if (!entry.persist) return true
      clearTimeout(entry.fadeTimer)
      clearTimeout(entry.removeTimer)
      return false
    })
  }
  while (overlayAnnotations.length >= 6) {
    const oldest = overlayAnnotations.shift()
    clearTimeout(oldest.fadeTimer)
    clearTimeout(oldest.removeTimer)
  }
  if (!persist) {
    item.fadeTimer = setTimeout(() => {
      item.fading = true
      renderOverlayAnnotations()
    }, Math.max(300, ttl - 380))
    item.removeTimer = setTimeout(() => {
      overlayAnnotations = overlayAnnotations.filter((entry) => entry.id !== item.id)
      renderOverlayAnnotations()
    }, ttl)
  }
  overlayAnnotations.push(item)
  renderOverlayAnnotations()
}
function showOverlayTakeover(message = "You're in control") {
  if (surface !== 'overlay') return
  clearOverlayAnnotations()
  hideOverlayReticle()
  renderOverlayVisionPill()
  const toast = $('#overlay-takeover')
  if (!toast) return
  const text = $('#overlay-takeover-text')
  if (text) text.textContent = plain(message || "You're in control")
  toast.classList.remove('fading')
  toast.hidden = false
  clearTimeout(overlayTakeoverTimer)
  overlayTakeoverTimer = setTimeout(() => {
    toast.classList.add('fading')
    overlayTakeoverTimer = setTimeout(() => {
      toast.hidden = true
      toast.classList.remove('fading')
      overlayTakeoverTimer = null
    }, 320)
  }, 2000)
}
async function toggleVision(source) {
  if (preferenceChange) await preferenceChange
  if (floating) {
    await triggerVisionSource({
      source,
      service: state?.prefs?.voice,
      localOnly: !!state?.prefs?.local_only,
      voice,
      vision,
      startVoice: toggleVoice,
    })
    renderStatus()
    return
  }
  if (source === 'stop') {
    if (connected) await send('vision_toggle', { source })
    return
  }
  if (state?.prefs?.local_only) throw Error('Device only keeps live video off.')
  if (!visionVoice(state?.prefs?.voice)) throw Error('Live vision requires Gemini Live or Gemini Live Duplex.')
  if (!connected) {
    if (!state?.keys?.google) {
      await voiceUI.choose()
      return
    }
    await send('voice_toggle')
  }
  await send('vision_toggle', { source })
}
async function applyVisionCommand(payload = {}) {
  if (!floating || !vision) return
  const { source, enabled } = payload
  if ((source !== 'camera' && source !== 'screen') || typeof enabled !== 'boolean') return
  if (preferenceChange) await preferenceChange
  if (enabled) {
    if (state?.prefs?.local_only) return
    if (!visionVoice(state?.prefs?.voice)) return
    if (!voice?.open || !voice?.id) return
    if (vision.sessionId !== voice.id) vision.attach(voice.id)
    if (source === 'camera') {
      if (!vision.camera) await vision.setCamera(true)
    } else if (!vision.screen) {
      await vision.setScreen(true)
    }
  } else if (source === 'camera') {
    if (vision.camera) await vision.setCamera(false)
  } else if (vision.screen) {
    await vision.setScreen(false)
  }
  renderStatus()
}
let feedFrame = 0,
  lastMicIcon = ''
function renderFeedDeferred() {
  if (!floating) return
  if (feedFrame) return
  feedFrame = requestAnimationFrame(() => {
    feedFrame = 0
    renderFeed()
  })
}
function renderFeed() {
  if (!floating) return
  if (feedFrame) {
    cancelAnimationFrame(feedFrame)
    feedFrame = 0
  }
  const el = $('#widget-feed')
  if (!el) return
  if (widgetView === 'expanded') $('#goal').placeholder = feedItems.length ? 'Follow up' : 'Ask anything'
  const atEnd = el.scrollHeight - el.scrollTop - el.clientHeight < 32
  el.innerHTML = feedItems.length
    ? feedItems
        .map((item) => {
          if (item.kind === 'step') {
            const msText = item.ms ? `<b>${Math.round(item.ms)} ms</b>` : ''
            return `<div class="feed-step" data-phase="${safe(item.phase)}"><span>${item.firecrawl ? fireIcon : ''}${safe(plain(item.text))}</span>${msText}</div>`
          }
          const media = /^data:image\/(?:png|jpeg|webp);base64,/.test(item.image || '')
            ? `<div class="feed-media"><img src="${safe(item.image)}" alt="Generated image"><button type="button" class="soft feed-open-tab" data-action="open-asset">Open in Studio</button></div>`
            : ''
          const driveBtn =
            item.needsDrive && pendingPreview?.id === item.id
              ? `<div class="feed-actions"><button type="button" class="primary feed-btn" data-action="drive-rerun" data-preview="${safe(item.id)}">Run with Safety</button></div>`
              : ''
          const productBtn = item.listing
            ? `<div class="feed-actions"><button type="button" class="soft feed-btn" data-action="open-product" data-listing="${safe(item.listing)}">Open listing</button></div>`
            : ''
          const others = item.alternatives?.length
            ? `<div class="other-picks">${item.alternatives.map((p) => `<button type="button" data-action="open-product" data-listing="${safe(p.url)}"><span>${safe(p.name)}</span><b>${safe(p.price || '')} ${p.stars ? '· ' + safe(p.stars) + '/5' : ''}</b>${icon('arrow-square-out')}</button>`).join('')}</div>`
            : ''
          const editBtn =
            item.kind === 'error' &&
            item.id &&
            item.id === lastRequest?.id &&
            !/\[(?:private|address)\]/.test(lastRequest.goal)
              ? `<div class="feed-actions"><button type="button" class="soft" data-action="edit-request" data-request="${safe(item.id)}">Edit request</button></div>`
              : ''
          const tabBtn =
            !media && item.tab
              ? `<div class="feed-actions"><button type="button" class="soft feed-btn" data-open-tab="${safe(item.tab)}">Open ${safe(item.tab)}</button></div>`
              : ''
          const hint = item.kind === 'error' ? desktopHint(item.text) : ''
          const speaker = item.speech
            ? ` role="group" aria-label="${item.kind === 'user' ? 'Your voice' : 'Hover reply'}"`
            : ''
          let text
          if (item.kind === 'assistant') {
            const clean = plain(item.text)
            if (item._mdText !== clean) {
              item._mdText = clean
              item._mdHtml = renderMarkdown(clean)
            }
            text = `<div class="markdown-message">${item._mdHtml}</div>`
          } else {
            text = `<p>${safe(plain(item.text))}</p>`
          }
          return `<div class="feed-msg ${safe(item.kind)}"${speaker}>${item.via ? routeNote(item.via, item.trace) : ''}${item.interrupted ? '<small>Interrupted</small>' : ''}${text}${hint ? `<div class="stop-help">${safe(hint)}</div>` : ''}${media}${driveBtn}${productBtn}${others}${editBtn}${tabBtn}</div>`
        })
        .join('')
    : `<div class="feed-empty">Ask a question, speak with the mic, or run any desktop or Studio action.</div>`
  if (atEnd || ['user', 'error'].includes(feedItems.at(-1)?.kind)) {
    el.scrollTop = el.scrollHeight
    const top = el.scrollTop
    // Decoding a generated image can resize the message after the first paint.
    // Keep the latest result in view unless the reader has scrolled away.
    for (const image of el.querySelectorAll('img')) {
      if (!image.complete)
        image.addEventListener(
          'load',
          () => {
            if (image.isConnected && el.scrollTop >= top - 10) el.scrollTop = el.scrollHeight
          },
          { once: true },
        )
    }
  }
}
function pushFeed(item) {
  if (!floating) return
  feedItems.push(item)
  if (item.image) {
    const images = feedItems.filter((entry) => entry.image)
    for (const older of images.slice(0, -6)) {
      delete older.image
      older.text = 'Earlier Studio preview released.'
    }
  }
  if (feedItems.length > 60) feedItems = feedItems.slice(-60)
  if (['assistant', 'error'].includes(item.kind) || item.phase === 'stopped') {
    compactResult = plain(item.summary || item.text)
    compactError = item.kind === 'error'
    renderStatus()
  }
  renderFeed()
}
function speechInFeed(event) {
  const prior = feedItems.at(-1)
  if (event.type === 'turn' || event.type === 'interrupt') {
    if (prior?.speech && finishSpeech(prior, event.type)) renderFeed()
    return
  }
  const line = voiceLine(event)
  if (!line) return
  if (line.role === 'tool') {
    if (line.access) renderAccess(line.text)
    if (
      ['generate_image', 'run_desktop_task'].includes(event.name) &&
      ['studio', 'generated'].includes(event.receipt)
    )
      return
    pushFeed({
      kind: 'step',
      firecrawl: line.firecrawl,
      phase: line.tone === 'stopped' ? 'stopped' : 'voice',
      text: line.text,
    })
    return
  }
  const kind = line.role === 'user' ? 'user' : 'assistant'
  if (reviseSpeech(feedItems, line, event.id)) {
    if (kind === 'assistant' && prior?.segment === line.segment) compactResult = plain(line.text)
    if (line.final) renderFeed()
    else renderFeedDeferred()
    return
  }
  if (
    !line.segment &&
    prior?.speech &&
    !prior.segment &&
    prior.session === event.id &&
    !prior.final &&
    prior.kind === kind &&
    !line.final
  ) {
    prior.text += line.text
    if (kind === 'assistant') compactResult = plain(prior.text)
    renderFeedDeferred()
  } else pushFeed({ kind, speech: true, session: event.id, ...line })
}
const desktopReady = () => desktopAccess(state.permissions).ready
const revealButton =
  '<button type="button" class="soft" data-action="reveal-app" title="Select the running copy in Finder">Show Hover</button>'
function permissionButtons(steps) {
  return steps
    .map(
      ([key, label]) =>
        `<button type="button" class="soft" data-perm="${key}">${label} ${icon('arrow-square-out')}</button>`,
    )
    .join('')
}
function renderAccess(errorText = '') {
  if (!state) return
  if (main) {
    const access = desktopAccess(state.permissions)
    const prompt = accessPrompt({ ...state, prefs: { screen: true } }, '', true)
    const summary = permissionSummary(state.permissions)
    const countEl = $('#setup-perm-count')
    if (countEl) {
      countEl.textContent = summary.allReady ? 'All 5 ready' : `${summary.readyCount}/${summary.totalCount}`
      countEl.dataset.complete = String(summary.allReady)
    }
    $('#access-hint').textContent = prompt.hint
    $('#access-steps').innerHTML = access.ready
      ? `<span class="access-ready">${icon('check-circle')} Ready</span>`
      : permissionButtons(prompt.steps) + (prompt.reveal ? revealButton : '')
    return
  }
  if (!floating) return
  const banner = $('#widget-banner')
  const setup = widgetView === 'setup'
  if (errorText) permissionIssue = accessPrompt(state, errorText).label ? errorText : ''
  const prompt = accessPrompt(state, permissionIssue, setup)
  if (!prompt.label && permissionIssue) {
    permissionIssue = ''
    if (compactError) {
      compactError = false
      compactResult = 'Access ready · Edit request'
    }
  }
  banner.hidden = !setup && (!prompt.label || widgetView !== 'expanded')
  if (banner.hidden) return
  const hint = prompt.hint
  const missingStep = firstMissingPermission(state, permissionIssue)
  const guidedBtn = `<button type="button" class="soft" data-action="open-permissions-wizard" data-step="${safe(missingStep)}">Guided setup</button>`
  const buttons = prompt.enable
    ? '<button type="button" class="primary" data-action="enable-screen">Enable desktop</button>' + guidedBtn
    : permissionButtons(prompt.steps) + (prompt.reveal ? revealButton : '') + guidedBtn
  banner.innerHTML = `<span>${safe(hint)}</span><div class="banner-actions">${buttons}${setup ? '<button type="button" class="soft" data-action="compose">Done</button>' : ''}</div>`
}
async function chooseMode(mode, setup = false) {
  if (preferenceChange || (mode === state.mode && !setup)) return
  preferenceChange = send('mode', { mode, setup }).then(refresh)
  renderStatus()
  try {
    await preferenceChange
    if (floating && ['welcome', 'setup', 'controls'].includes(widgetView)) compose()
    if (main && setup) $('#goal').focus({ preventScroll: true })
  } finally {
    preferenceChange = null
    renderStatus()
  }
}
async function chooseModel(field, choice) {
  if (preferenceChange || (floating ? voice?.open : connected) || state.state !== 'idle')
    throw new Error('Finish the current task or call before changing the model.')
  const now = field === 'vessel' ? executionChoice(state.prefs)
    : field === 'model' ? state.prefs[state.prefs.vessel + '_model'] : state.prefs[field]
  if (choice === now && (field !== 'model' || executionChoice(state.prefs) === state.prefs.vessel)) return
  preferenceChange = send('select_model', { field, choice, expected: state.settings_id }).then(refresh)
  renderStatus()
  try {
    await preferenceChange
  } finally {
    preferenceChange = null
    renderStatus()
    if (floating) {
      $('#widget-planner').value = executionChoice(state.prefs)
      $('#widget-voice').value = state.prefs.voice
      waylandSelects?.sync()
    }
  }
}
const canPickModel = (p) => hasModelChoice(p) && (!p.local_only || p.vessel === 'local')
function showModelPicker() {
  if (!canPickModel(state.prefs) || preferenceChange ||
      state.state !== 'idle' || (floating ? voice.open : connected)) return
  if (floating) setWidgetView('expanded')
  const expected = state.settings_id
  const unchanged = () => {
    if (expected !== state.settings_id) throw Error('Settings changed. Reopen the model picker.')
  }
  modelPicker($('#dialog'), state.prefs, () => {
    unchanged()
    return send('list_models', { expected })
  }, (field, choice) => {
    unchanged()
    return chooseModel(field, choice)
  })
}
const modeHints = {
  dry_run: 'I’ll show you where I’d click.',
  guide: 'I’ll point to the next step. You click.',
  drive: 'I’ll ask before sensitive actions.',
  yolo: 'I’ll act without asking. Press Esc twice to stop.',
  background: 'Research and chat without desktop control.',
}
function notify(message, error = false) {
  const text = plain(message)
  if (floating && error) {
    renderAccess(text)
    pushFeed({ kind: 'error', text })
    if (widgetView === 'compact' || widgetView === 'expanded') return
  }
  const n = $('#notice')
  if (!n) return
  n.textContent = text
  n.title = n.textContent
  n.classList.toggle('error', error)
  n.hidden = false
  clearTimeout(noticeTimer)
  noticeTimer = setTimeout(
    () => {
      n.hidden = true
    },
    error ? 5500 : 3200,
  )
}
async function protect(b, fn) {
  if (b) b.disabled = true
  let ok = false
  try {
    const result = await fn()
    ok = true
    return result
  } catch (error) {
    notify(error, true)
  } finally {
    if (b && !(ok && b.classList.contains('clear-chat')))
      b.disabled = b.dataset.use
        ? $('#planner').value === b.dataset.use
        : b.id === 'vessel' && !!(state?.prefs.local_only || connected || state?.state !== 'idle')
  }
}
function ask(title, body, action) {
  return new Promise((resolve) => {
    const d = $('#dialog')
    if (!d || d.open) return resolve(false)
    d.returnValue = ''
    d.innerHTML = `<form method="dialog"><h2 id="confirmation-title">${safe(title)}</h2><p class="dialog-detail">${safe(body)}</p><div class="button-row"><button class="soft push" value="no" autofocus>Cancel</button><button class="primary" value="yes">${safe(action)}</button></div></form>`
    d.setAttribute('aria-labelledby', 'confirmation-title')
    d.onclose = () => {
      d.removeAttribute('aria-labelledby')
      d.replaceChildren()
      resolve(d.returnValue === 'yes')
    }
    d.showModal()
  })
}
function renderStatus() {
  if (!state) return
  const status = state.state || 'idle'
  const live = floating ? voice?.open : connected
  document.body.dataset.status = status
  document.body.classList.toggle('using-firecrawl', !!fireTask && status === 'running')
  document.body.classList.toggle('live', !!live)
  const setupStatus = floating && widgetView === 'setup' && accessPrompt(state, '', true).label
  const msg =
    {
      idle: live ? voiceText || 'Voice on' : setupStatus || (state?.needs ? 'Set up a model' : 'Ready'),
      review: 'Review action',
      paused: 'Paused by input',
      running: statusStep || 'Working',
    }[status] || 'Ready'
  const compact = floating && widgetView === 'compact'
  const showResult = compact && status === 'idle' && !live && !!compactResult
  const line = showResult
    ? compactError && permissionIssue
      ? accessPrompt(state, permissionIssue).label || compactResult
      : compactResult
    : live && (compact || main)
      ? {
          'Ready · speak now': 'Listening',
          'Calibrating microphone': 'Starting',
          'Starting microphone': 'Starting',
          'Connecting to Fish': 'Joining',
        }[msg] || plain(msg)
      : plain(msg)
  $('.status').textContent = line
  $('.status').title = status === 'paused' ? 'Desktop input paused this task. Resume to continue, or Stop to cancel.' : line
  $('.resume').title = 'Continue the paused task'
  const chatBusy = status !== 'idle' || !!preferenceChange
  const activeChat = chats?.chats.find((chat) => chat.id === chats.active)
  $('.new-chat').disabled = chatBusy
  $('#chat-picker').disabled = chatBusy || !!live || (chats?.chats.length || 0) < 2
  $('.clear-chat').disabled = chatBusy || !!live || !(activeChat?.filled || (floating && feedItems.length))
  const chatModel = $('.chat-model')
  chatModel.hidden = !hasModelChoice(state.prefs) || (floating && widgetView !== 'expanded')
  chatModel.disabled = chatBusy || !!live || !canPickModel(state.prefs)
  if (!chatModel.hidden) {
    const label = modelLabel(state.prefs)
    chatModel.querySelector('span').textContent = label
    chatModel.title = `Change model · ${label}`
    chatModel.setAttribute('aria-label', chatModel.title)
  }
  $('.resume').hidden = status !== 'paused'
  const stopBtn = $('.stop')
  if (stopBtn) stopBtn.hidden = status === 'idle'
  for (const el of all('[data-mode]')) {
    el.disabled = !!preferenceChange || status !== 'idle'
    el.setAttribute('aria-pressed', el.dataset.mode === state.mode)
  }
  if (floating) {
    const planner = $('#widget-planner')
    const busy = status !== 'idle' || !!live || !!preferenceChange
    planner.disabled = $('#widget-voice').disabled = busy || state.prefs.local_only
    $('.widget-access').hidden = busy
    const mode = modeName(state.mode)
    const v = state.prefs.vessel
    const model = $('.quick-model')
    const preset = { astra_fast: ['Astra', 'Fast'], sol_ultrafast: ['Sol', 'Ultra'] }[
      executionChoice(state.prefs)
    ]
    const title = state.executor || providers[v]
    model.title = 'Execution model · ' + title
    model.querySelector('span').textContent =
      preset?.[0] ||
      {
        gemini: 'Neon',
        carbon: 'Carbon',
        codex: state.prefs.codex_model || 'Codex',
        claude: state.prefs.claude_model || 'Claude',
      }[v] ||
      state.prefs[v + '_model'] ||
      providers[v]
    model.querySelector('small').textContent =
      preset?.[1] || { local: 'Local', codex: 'CLI', claude: 'CLI' }[v] || 'API'
    $('.quick-mode span').textContent = mode
    $('.quick-mode').setAttribute('aria-label', 'Mode · ' + mode)
    $('.quick-mode').classList.toggle('bypass', state.mode === 'yolo')
    const voiceBadge = $('.live-service')
    voiceBadge.hidden = !live || status !== 'idle' || !compact
    voiceBadge.textContent =
      {
        fish: 'Fish Audio',
        fish_realtime: 'Fish Audio',
        gemini: 'Gemini Live',
        gemini4: 'Gemini 4',
        duplex: 'Gemini Duplex',
      }[state.prefs.voice] || ''
    voiceBadge.title = voices[state.prefs.voice] || ''
    if (live && voiceBadge.textContent) {
      const engine = model.querySelector('span').textContent
      model.title = voiceBadge.title + ' · Execution model · ' + title
      model.querySelector('span').textContent = voiceBadge.textContent
      model.querySelector('small').textContent = engine
    }
    $('.mini-end').hidden = !live || status !== 'idle'
    $('.new-request').hidden = status !== 'idle' || !!live
    $('.summary-open').title = showResult ? line : mode + ' · Show conversation'
    $('.mini-status').classList.toggle('issue', showResult && compactError)
    $('.mini-status').hidden = status === 'idle' && !live && !setupStatus && !compact
    $('.instrument').classList.toggle('chat-model-visible', !chatModel.hidden)
    $('.instrument').classList.toggle('listening', !!live && !voice?.muted)
    const hold = $('.hold-talk')
    hold.title = voice?.service === 'duplex'
      ? 'Hold until the action starts. Duplex blocks new actions on mute. Maximum 30 seconds.'
      : 'Hold to talk for up to 30 seconds. Release to mute.'
    hold.hidden = !compact || status !== 'idle' || !voice?.ready || !(voice.muted || voice.hold)
    if (hold.hidden || !voice.hold) releaseTalk?.()
    if (compact) fitPill()
  }
  const mic = $('.mic')
  mic.title = live
    ? 'End voice session'
    : state.prefs.voice === 'text'
      ? 'Choose a voice service'
      : 'Start voice'
  mic.setAttribute('aria-label', mic.title)
  if (!live && state.prefs.voice !== 'text')
    mic.title += ' · ' + voices[state.prefs.voice] + (state.prefs.direct_mic ? ' · Direct input' : '')
  mic.setAttribute('aria-pressed', String(!!live))
  const nextMicIcon = live ? 'phone-disconnect' : 'microphone'
  if (nextMicIcon !== lastMicIcon) {
    lastMicIcon = nextMicIcon
    mic.innerHTML = icon(nextMicIcon)
  }
  if (main) {
    ui.callState(live)
    $('#setup').hidden = !!state.prefs.onboarded || !!live || status !== 'idle'
    $('#vessel').disabled = !!state.prefs.local_only || !!live || status !== 'idle'
    const duplex = state.prefs.voice === 'duplex'
    const fish = ['fish', 'fish_realtime'].includes(state.prefs.voice)
    $('#mode-hint').textContent =
      status === 'paused'
        ? 'Desktop input paused this task. Resume to continue, or Stop to cancel.'
        : status === 'review'
          ? 'Review the highlighted action before it runs.'
          : status === 'running'
            ? 'Press Esc twice to stop.'
            : live && (floating ? voice?.muted : muted)
              ? 'Unmute to keep talking or end the call.'
              : live && fish
                ? 'Talk naturally. You can interrupt Fish Audio at any time.'
                : live && duplex
                  ? 'You can speak while Gemini replies.'
                  : modeHints[state.mode]
    $('#model-state').textContent = state.prefs.screen
      ? (state.prefs.pixels ? 'Screen + images' : 'Screen labels') +
        (state.prefs.incognito_shield !== false ? ' · Incognito off' : '')
      : 'Screen off'
    $('.voice-screen-link span').textContent = $('#model-state').textContent
    for (const link of all('.screen-link')) link.classList.toggle('sharing', !!state.prefs.screen)
    renderConsoleVisionPreview()
    renderConsoleVisionPill()
  }
  voiceUI?.update()
  waylandSelects?.sync()
}
function ensureWaylandSelects() {
  if (waylandSelects || !state?.wayland || !(floating || main)) return
  waylandSelects = installWaylandSelects({
    selects: affectedWaylandSelects(surface),
    preferDown: true,
    onOpen: ({ rect, desiredHeight }) => {
      if (!floating || widgetView !== 'controls') return
      const bottomMargin = 42
      const height = Math.min(520, Math.max(232, Math.ceil(rect.bottom + 4 + desiredHeight + bottomMargin)))
      send('resize_widget', { view: 'controls', height }).catch(() => {})
      return { viewportHeight: height, bottomMargin }
    },
    onClose: ({ restore }) => {
      if (!floating || !restore || widgetView !== 'controls') return
      send('resize_widget', { view: 'controls' }).catch(() => {})
    },
  })
}
const focusChoice = (selector) =>
  waylandSelects ? waylandSelects.focus(selector) : $(selector)?.focus({ preventScroll: true })
function renderSettings(data) {
  if (main && data.settings_recovery && !state?.settings_recovery)
    notify('Saved settings could not be read. Device only is on. Review Connections before saving. Hover will back up the original file.', true)
  const waitingForGrant = floating && widgetView === 'setup' && state && !desktopReady()
  if (data.mode && data.mode !== 'dry_run' && pendingPreview) {
    pendingPreview = null
    renderFeed()
  }
  state = { ...state, ...data }
  ensureWaylandSelects()
  applyTheme(data.appearance)
  const { prefs: p, keys: k, cost } = state
  if (floating) document.body.classList.toggle('native-glass', !!state.native_glass)
  if ('voice_active' in data) connected = !!data.voice_active
  const decision = p.reflex && k.google
  if (floating) {
    if (data.widget_width && document.activeElement !== $('#bar-width')) {
      $('#bar-width').value = String(data.widget_width)
      $('.width-setting output').textContent = data.widget_width
    }
    $('#widget-planner').value = executionChoice(p)
    $('#widget-voice').value = p.voice
    waylandSelects?.sync()
  }
  if (main) {
    $('.voice-label').textContent = voices[p.voice]
    $('#vessel').value = executionChoice(p)
    waylandSelects?.sync()
    $('#code-provider').textContent = 'Send to ' + providers[p.vessel]
    $('#reflex-label').textContent = decision ? 'Decision 2' : 'Model targeting'
    $('.reflex-link').classList.toggle('on', !!decision)
    const launcher = $('.float-launch')
    if (state.shortcut) launcher.setAttribute('aria-keyshortcuts', state.shortcut)
    else launcher.removeAttribute('aria-keyshortcuts')
    $('#hotkey').textContent = (state.shortcut || 'Tray')
      .replace('Alt+', navigator.platform.includes('Mac') ? '⌥ ' : 'Alt ')
      .replace('+', ' ')
    $('#fire-status').textContent = k.firecrawl ? 'Firecrawl · Key available' : 'Connect Firecrawl'
    $('#memory-mode').textContent = p.embedding
      ? 'Local storage · Google embeddings'
      : 'Stored on this device'
    $('#price').textContent = cost?.[2] || 0 ? '$' + cost[2].toFixed(6) : '$0.00'
    $('#usage').textContent = cost?.[0]
      ? cost[0].toLocaleString() + ' in · ' + cost[1].toLocaleString() + ' out'
      : 'No recorded calls'
    ui.workspace(!!p.workspace && !p.local_only)
    ui.config.render(state)
  } else if (!elapsed) {
    $('.latency span').textContent = decision ? 'Decision 2' : 'Model targeting'
  }
  renderAccess()
  renderStatus()
  if (main) permissionsWizard?.sync(state)
  if (waitingForGrant && state.prefs.screen && desktopReady()) compose()
  if (floating && widgetView === 'welcome' && p.onboarded) compose()
}
async function refresh() {
  const serial = ++snapshotId
  const data = await send('snapshot')
  if (serial === snapshotId) renderSettings(data)
}
async function save(patch, expected = state.settings_id) {
  await send('prefs', { expected, draft: { ...state.prefs, ...patch } })
  await refresh()
}
function showConsole(tab, panel, step) {
  return send('show', { surface: 'console', tab, panel, ...(step ? { step } : {}) })
}
async function openWidgetPermissionsWizard(step = '') {
  try {
    await send('open_permissions_wizard', step ? { step } : {})
  } catch {
    await showConsole('connections', 'permissions_wizard', step)
  }
}
let restartingFishVoice
function endVoice() {
  // Stop also owns the gap between the old and replacement Fish calls.
  restartingFishVoice?.abort()
  void vision?.stop()?.catch?.(() => {})
  return voice.end()
}
function muteVoice() {
  return restartingFishVoice ? endVoice() : voice.toggleMute()
}
async function restartFishVoice(id, next) {
  if (restartingFishVoice) throw Error('A voice change is already in progress.')
  const previous = state.prefs
  if (!voice.open || voice.id !== id || !fishService(previous.voice)) throw Error('The Fish Audio call has ended.')
  const { signal } = (restartingFishVoice = new AbortController())
  const muted = !!(voice.muted || voice.hold || voice.changingMute)
  releaseTalk?.()
  const setVoice = (from, to) => send('set_fish_voice', { service: previous.voice, previous: from, voice: to })
  const start = async (prefs) => {
    signal.throwIfAborted()
    await voice.start(prefs, navigator.platform.includes('Mac'), muted)
    for (let i = 0; i < 30 && voice.open && !voice.ready; i++) await new Promise(resolve => setTimeout(resolve, 100))
    signal.throwIfAborted()
    if (!voice.ready) throw Error('The Fish Audio call did not reconnect.')
  }
  let stopped = false
  let changed = false
  try {
    if (next === previous.fish_voice) {
      notify('That is already your default Fish voice.')
      return
    }
    voiceText = 'Switching Fish voice'
    renderStatus()
    await voice.end()
    signal.throwIfAborted()
    stopped = true
    await setVoice(previous.fish_voice, next)
    changed = true
    await refresh()
    await start(state.prefs)
    notify('Fish Audio reconnected. Voice saved as default.')
  } catch (error) {
    if (stopped && !signal.aborted) {
      try {
        if (voice.open) await voice.end()
        if (changed) await setVoice(next, previous.fish_voice)
        await refresh()
        await start(state.prefs)
      } catch (recovery) {
        throw Error('Could not restore the previous Fish call: ' + (recovery?.message || recovery))
      }
    }
    throw error
  } finally {
    restartingFishVoice = null
  }
}
async function toggleVoice() {
  if (floating && restartingFishVoice) return endVoice()
  if (preferenceChange) await preferenceChange
  const p = state.prefs
  if (
    p.voice === 'text' ||
    (p.voice === 'fish' && (!p.agent_id || !state.keys.fish)) ||
    (p.voice === 'fish_realtime' && !state.keys.fish) ||
    (googleVoice(p.voice) && !state.keys.google)
  ) {
    if (main) await voiceUI.choose()
    else if (p.voice === 'text' && !p.local_only) {
      showControls()
      focusChoice('#widget-voice')
    } else
      await showConsole('connections', googleVoice(p.voice) || p.voice === 'fish_realtime' ? 'keys' : 'voice')
    return
  }
  if (main) {
    await send('voice_toggle')
    return
  }
  if (voice.open) {
    await vision?.stop()
    await voice.end()
  } else {
    await dismissIntro()
    compactResult = ''
    compactError = false
    permissionIssue = ''
    if (widgetView !== 'expanded') setWidgetView('compact')
    await voice.start(p, navigator.platform.includes('Mac'))
    if (voice.open && voice.id) vision?.attach(voice.id)
  }
}
function started({ req_id: id, goal, desktop, widget }) {
  if (!id || seenResults.has(id) || seen(seenPrompts, id)) return
  clearTimeout(noticeTimer)
  $('#notice').hidden = true
  if (floating) {
    if (desktop) minimizeForTask()
    else if (widget) {
      setWidgetView('expanded', true)
      workStatus()
    }
    elapsed = 0
    const chip = $('.latency')
    chip.disabled = true
    chip.onclick = null
    chip.removeAttribute('aria-expanded')
    chip.title = 'Timing appears after a target is selected.'
    $('.compact-timing').hidden = true
    $('.instrument').classList.remove('breakdown')
    $('.segments').hidden = true
    $('.latency span').textContent = state?.prefs.reflex && state.keys.google ? 'Decision 2' : 'Model'
  }
  lastRequest = submitted?.id === id ? submitted : { id, goal }
  pendingPreview = null
  statusStep = 'Working'
  if (main) ui.answer('')
  else pushFeed({ kind: 'user', text: goal, id })
}
function failed(id, message) {
  if (seen(seenResults, id)) return
  if (plain(message) === 'Stopped') {
    if (floating) pushFeed({ kind: 'step', phase: 'stopped', text: 'Stopped' })
    return
  }
  // The console already has a terminal error row in Activity.
  if (main) {
    ui.answer(plain(message), { errorId: id })
  } else {
    const text = plain(message)
    renderAccess(text)
    pushFeed({ kind: 'error', id, text })
    if (!seenPrompts.has(id) && widgetView !== 'compact' && widgetView !== 'expanded') notify(text)
  }
}
const productPage = (url) =>
  typeof url === 'string' &&
  (/^https:\/\/www\.amazon\.(?:ca|com|co\.uk|com\.au|de|fr|es|it|in|co\.jp)\/dp\/[A-Z0-9]{10}$/.test(url) ||
    (/^https:\/\/www\.bestbuy\.ca\/en-ca\/product\/[A-Za-z0-9][A-Za-z0-9._-]{1,245}\/[0-9]{7,10}$/.test(
      url,
    ) &&
      !url.includes('..')))
function answer(payload) {
  const id = payload?.req_id
  if (seen(seenResults, id)) return
  if (lastRequest?.id === id) {
    pendingPreview =
      payload.needs_drive && state.mode === 'dry_run' && !/\[(?:private|address)\]/.test(lastRequest.goal)
        ? lastRequest
        : null
  }
  const text =
    payload.answer ||
    payload.matches?.map((m) => m.body).join('\n') ||
    (payload.saved
      ? 'Memory saved'
      : payload.proposed
        ? payload.message || 'Preview · ' + payload.proposed
        : payload.matches
          ? 'No matching memories'
          : payload.rows
            ? `${payload.rows.length} results ready in Research.`
            : payload.message)
  if (!text && !payload.image) return
  const listing =
    payload.listing_source === 'public_results' && productPage(payload.listing) ? payload.listing : ''
  if (main) {
    if (payload.answer || payload.matches || payload.proposed || payload.image)
      ui.answer(text, { image: payload.image, listing, via: payload.via, trace: payload.trace })
    else notify(text)
  } else {
    pushFeed({
      kind: 'assistant',
      id,
      text: text || 'Done',
      via: payload.via,
      trace: payload.trace,
      listing,
      alternatives:
        listing && Array.isArray(payload.alternatives)
          ? payload.alternatives
              .filter((a) => productPage(a.url) && new URL(a.url).origin === new URL(listing).origin)
              .slice(0, 2)
          : [],
      summary: listing && payload.summary,
      image: payload.image,
      needsDrive: !!payload.needs_drive,
      tab: payload.rows ? 'research' : payload.tab || '',
    })
  }
}
async function run(previewId = '', listing = '') {
  const input = $('#goal')
  const rawGoal = listing ? `Open ${listing}` : input.value.trim()
  if (!rawGoal && !previewId) return
  if (!previewId && /^(stop|pause|cancel)$/i.test(rawGoal)) {
    input.value = ''
    await send('stop')
    return
  }
  // A fast Return must use the new model or mode. If the settings write
  // failed, leave the command in place without running the old choice.
  if (preferenceChange) {
    try {
      await preferenceChange
    } catch {
      return
    }
  }
  if (currentReq || state?.state !== 'idle') {
    notify('Finish or stop the current task first.')
    return
  }
  if (previewId && pendingPreview?.id !== previewId) return
  const retry =
    pendingPreview &&
    state.mode === 'dry_run' &&
    (previewId || /^(yes|yes go|go|do it|run it|proceed|run)[.!]?$/i.test(rawGoal))
  const goal = retry ? pendingPreview.goal : rawGoal
  const id = (currentReq = crypto.randomUUID())
  submitted = { id, goal }
  if (!previewId && !listing) {
    input.value = ''
    fitDraft()
  }
  try {
    if (retry) {
      pendingPreview = null
      renderFeed()
      await send('mode', { mode: 'drive' })
      await refresh()
      if (id !== currentReq || state.mode !== 'drive') return
    }
    if (floating && !state.prefs.onboarded) await dismissIntro()
    if (currentReq !== id) return
    const result = await send('run', { id, goal })
    if (id !== currentReq) return
    answer({ ...result, req_id: id })
  } catch (err) {
    if (currentReq === id) {
      if (!previewId && !listing && !input.value && !seenPrompts.has(id)) {
        input.value = goal
        fitDraft()
      }
      failed(id, err)
    }
  } finally {
    if (currentReq === id) currentReq = ''
    if (submitted?.id === id) submitted = null
  }
}
function renderClocks(step) {
  const metrics = Object.entries(clockNames).map(([key, name], i) => ({
    name,
    ms: step.clocks[key] || 0,
    abbr: ['Cap', 'AX', 'Pick', 'Safe', 'Act', 'Check'][i],
  }))
  const chip = $('.latency')
  elapsed = step.clocks.decision
  $('.latency span').textContent =
    (step.pick?.model === 'gemini-decision-2' ? 'Decision 2' : 'Model') + ' · ' + Math.round(elapsed) + ' ms'
  chip.disabled = false
  chip.title =
    metrics.map(({ name, ms }) => name + ' ' + ms.toFixed(1) + ' ms').join('\n') +
    (step.elapsed_ms ? '\nElapsed ' + step.elapsed_ms.toFixed(1) + ' ms' : '')
  $('.compact-timing').innerHTML = metrics
    .map(
      ({ name, abbr, ms }) =>
        '<span title="' +
        name +
        '"><b>' +
        abbr +
        '</b> ' +
        (ms ? (ms < 1 ? ms.toFixed(1) : Math.round(ms)) : '·') +
        '</span>',
    )
    .join('')
  const bars = $('.segments')
  bars.hidden = false
  bars.replaceChildren(
    ...metrics.map(({ ms }) => {
      const bar = document.createElement('i')
      bar.style.flexGrow = String(Math.max(1, Math.sqrt(ms)))
      bar.style.opacity = String(ms ? 1 : 0.18)
      return bar
    }),
  )
  chip.onclick = () => {
    const open = $('.compact-timing').hidden
    $('.compact-timing').hidden = !open
    $('.instrument').classList.toggle('breakdown', open)
    chip.setAttribute('aria-expanded', String(open))
  }
}
function displayReview(card) {
  if (!card || card.nonce === reviewId) return
  reviewId = card.nonce
  confirmed = false
  $('#action-title').textContent = plain(card.label)
  $('#action-title').title = plain(card.label)
  const details = $('[data-action="details"]'),
    context = $('#review-context')
  details.hidden = !card.details
  function expand(open) {
    details.textContent = open ? 'Summary' : 'Details'
    details.setAttribute('aria-expanded', String(open))
    context.classList.toggle('expanded', open)
    context.textContent = open ? card.details : plain(card.context)
    context.scrollTop = 0
    context.tabIndex = open ? 0 : -1
  }
  details.onclick = (e) => {
    if (e.isTrusted) expand(!context.classList.contains('expanded'))
  }
  expand(!!card.details && /^(Type in |Drag )/.test(card.details))
  $('#reason').textContent = plain(card.reason)
  $('#risk-score').textContent = Math.round(card.probability * 100) + '% risk'
  clearInterval(reviewTimer)
  function tick() {
    const remaining = Math.ceil((card.expires - Date.now()) / 1000)
    $('.confirm-card').style.setProperty(
      '--remaining',
      Math.max(0, Math.min(100, (card.expires - Date.now()) / 450)) + '%',
    )
    $('.timer').textContent = remaining > 0 ? remaining + 's' : 'Expired'
    for (const b of all('button')) b.disabled = confirmed || remaining <= 0
    if (remaining <= 0) clearInterval(reviewTimer)
  }
  tick()
  reviewTimer = setInterval(tick, 200)
  $('[data-action="cancel"]').focus({ preventScroll: true })
}
async function review(allow) {
  if (!reviewId || confirmed) return
  confirmed = true
  all('button').forEach((b) => (b.disabled = true))
  try {
    await send('review', { nonce: reviewId, allow })
  } catch {
    $('#reason').textContent = 'This approval is no longer active.'
  }
}
function event(kind, payload) {
  if (kind === 'theme') return applyTheme(payload)
  if (surface === 'overlay') {
    if (kind === 'label' || kind === 'focus_target') {
      clearOverlayAnnotations()
      hideOverlayTakeover()
      const isLabel = kind === 'label'
      $('.reticle').hidden = isLabel
      $('.label').hidden = !isLabel
      renderOverlayVisionPill()
      if (isLabel) {
        $('.label').textContent = plain(payload.message)
        return
      }
      $('.reticle span').textContent = String(payload.step || 1).padStart(2, '0')
      $('.reticle').dataset.phase = payload.phase
    } else if (kind === 'overlay_annotate') {
      addOverlayAnnotation(payload)
    } else if (kind === 'overlay_clear') {
      clearOverlayAnnotations()
      if (!payload.keep_takeover) hideOverlayTakeover()
      hideOverlayReticle()
    } else if (kind === 'vision_state') {
      visionState = {
        camera: payload.camera !== undefined ? !!payload.camera : visionState.camera,
        screen: payload.screen !== undefined ? !!payload.screen : visionState.screen,
        shielded: !!payload.shielded,
        reason: payload.reason || '',
      }
      renderOverlayVisionPill()
    } else if (kind === 'overlay_takeover') {
      showOverlayTakeover(payload.message || "You're in control")
    } else if (kind === 'halt') {
      clearOverlayAnnotations()
      hideOverlayTakeover()
      hideOverlayReticle()
      if (payload.end_voice !== false) {
        visionState = { camera: false, screen: false, shielded: false, reason: '' }
        renderOverlayVisionPill()
      }
    }
    return
  }
  if (surface === 'confirm') {
    if (kind === 'review') displayReview(payload)
    return
  }
  switch (kind) {
    case 'settings':
      snapshotId++
      renderSettings(payload)
      break
    case 'workflows_changed':
      ui?.refreshWorkflows()
      break
    case 'state':
      if (state) {
        snapshotId++
        state.state = payload.state
        renderStatus()
      }
      break
    case 'studio_start':
      if (main) ui.startImage(payload)
      else minimizeForTask('Generating in Studio')
      break
    case 'research_start':
      fireTask = payload.req_id
      if (floating) workStatus('Searching with Firecrawl')
      else renderStatus()
      break
    case 'voice_result':
      answer(payload)
      break
    case 'ui_request':
      if (main) protect(null, () => ui.control(payload))
      break
    case 'desktop':
      if (!seenResults.has(payload.req_id)) minimizeForTask(payload.activity)
      break
    case 'request':
      started(payload)
      break
    case 'run_error':
      failed(payload.req_id, payload.message)
      break
    case 'step':
      if (payload.req_id && seen(seenSteps, payload.req_id + '|' + payload.sequence)) break
      if (main) ui.step(payload)
      else {
        statusStep = plain(payload.message)
        if (fireTask === payload.req_id && statusStep === 'Comparing evidence')
          statusStep = 'Firecrawl · Comparing sources'
        if (payload.clocks?.decision) {
          renderClocks(payload)
        }
        if (payload.phase === 'routing') {
          statusStep = payload.message?.startsWith('Generating image')
            ? 'Generating image'
            : payload.message === 'Answering'
              ? 'Answering'
              : 'Working'
        } else if (
          // Progress belongs in the live status. Keep the durable activity
          // record in the console without leaving "Checking..." in the chat.
          payload.phase &&
          !['complete', 'stopped', 'preview', 'observed', 'research', 'review'].includes(payload.phase) &&
          payload.message &&
          !(seenPrompts.has(payload.req_id) && ['blocked', 'unverified'].includes(payload.phase)) &&
          !(payload.source === 'System launcher' && ['verified', 'dispatched'].includes(payload.phase))
        ) {
          pushFeed({
            kind: 'step',
            phase: payload.phase,
            text: payload.reason ? `${payload.message} · ${payload.reason}` : payload.message,
            ms: payload.elapsed_ms || payload.clocks?.decision || 0,
          })
        } else if (payload.phase === 'stopped' && payload.message && !seenPrompts.has(payload.req_id)) {
          failed(payload.req_id, payload.message)
        }
        renderStatus()
      }
      break
    case 'plan':
      ui?.plan(payload)
      break
    case 'settled':
      ui?.settle(payload.req_id)
      if (fireTask === payload.req_id) fireTask = ''
      statusStep = ''
      protect(null, refresh)
      break
    case 'halt':
      fireTask = ''
      if (lastRequest?.id && !seenResults.has(lastRequest.id)) failed(lastRequest.id, 'Stopped')
      currentReq = ''
      ui?.halt()
      ui?.config.stopPreview()
      if (payload.end_voice !== false) {
        if (voice) endVoice()
        connected = false
        voiceSession = ''
        voiceText = ''
        visionState = { camera: false, screen: false, shielded: false, reason: '' }
        consoleVisionPreviewState = { jpeg: '', camera: false, screen: false, shielded: false, reason: '' }
      }
      statusStep = ''
      if (state) {
        state.state = 'idle'
        renderStatus()
      }
      break
    case 'widget_blur':
      releaseTalk?.()
      leaveBar()
      break
    case 'widget_key':
      clearTimeout(restTimer)
      break
    case 'focus':
      if (!floating) break
      clearTimeout(restTimer)
      if (payload.view === 'compact') {
        lastPillWidth = 0
        lastPillHeight = 0
        setWidgetView('compact', true)
        fitPill()
      } else {
        if (payload.view) setWidgetView(payload.view, true)
        else compose()
        focusCommand()
      }
      break
    case 'voice_workspace_closed':
      if (main) ui?.tab('session')
      break
    case 'navigate':
      if (main && payload.panel === 'permissions_wizard') {
        ui?.tab('connections', '', 'permissions')
        permissionsWizard?.open({ step: payload.step || '' })
        break
      }
      ui?.tab(payload.tab, payload.goal, payload.panel, payload.proposal)
      if (main && payload.tab === 'session' && payload.panel === 'choose-voice') protect(null, voiceUI.choose)
      break
    case 'dataset':
      ui?.dataset(payload)
      if (floating && payload.origin !== 'local') notify('Dataset ready in Research')
      break
    case 'research_summary':
      ui?.researchSummary(payload)
      break
    case 'result':
      answer(payload)
      break
    case 'notice':
      notify(payload.message, payload.error !== false)
      break
    case 'voice_mute':
      if (floating) protect(null, muteVoice)
      break
    case 'vision_toggle':
      if (floating) protect(null, () => toggleVision(payload.source || 'camera'))
      break
    case 'vision_command':
      if (floating) protect(null, () => applyVisionCommand(payload))
      break
    case 'vision_frame':
      if (floating) vision?.receiveScreenFrame(payload)
      break
    case 'vision_state':
      visionState = {
        camera: payload.camera !== undefined ? !!payload.camera : visionState.camera,
        screen: payload.screen !== undefined ? !!payload.screen : visionState.screen,
        shielded: !!payload.shielded,
        reason: payload.reason || '',
      }
      if (main) {
        const active = !!(visionState.camera || visionState.screen)
        const screenOnlyShielded = !!(visionState.screen && visionState.shielded && !visionState.camera)
        consoleVisionPreviewState = {
          jpeg: active && !screenOnlyShielded ? consoleVisionPreviewState.jpeg : '',
          camera: visionState.camera,
          screen: visionState.screen,
          shielded: visionState.shielded,
          reason: visionState.reason,
        }
      }
      if (floating && vision && payload.screen === false && vision.screen) {
        void vision.setScreen(false)
      }
      renderStatus()
      break
    case 'vision_preview': {
      if (!main) break
      if (payload.id && voiceSession && payload.id !== voiceSession) break
      const active = !!(payload.camera || payload.screen)
      const shielded = !!(payload.screen && payload.shielded)
      const screenOnlyShielded = shielded && !payload.camera
      const jpeg =
        active &&
        !screenOnlyShielded &&
        typeof payload.jpeg === 'string' &&
        payload.jpeg.length <= MAX_PREVIEW_B64_CHARS
          ? payload.jpeg
          : ''
      visionState = {
        camera: !!payload.camera,
        screen: !!payload.screen,
        shielded,
        reason: payload.reason !== undefined ? String(payload.reason || '') : visionState.reason,
      }
      consoleVisionPreviewState = {
        jpeg,
        camera: visionState.camera,
        screen: visionState.screen,
        shielded: visionState.shielded,
        reason: visionState.reason,
      }
      renderConsoleVisionPreview()
      renderConsoleVisionPill()
      voiceUI?.update()
      break
    }
    case 'voice_toggle':
      if (floating) {
        const reqId = payload.reqId
        toggleVoice()
          .then(() => send('ack', { reqId, acked: true }))
          .catch(async (err) => {
            notify(err, true)
            await send('ack', { reqId, acked: false }).catch(() => {})
          })
      }
      break
    case 'fish_voice_restart':
      if (floating) {
        restartFishVoice(payload.id, payload.voice)
          .then(() => payload.reqId && send('ack', { reqId: payload.reqId, acked: true }))
          .catch(async (error) => {
            notify(error, true)
            if (payload.reqId) await send('ack', { reqId: payload.reqId, acked: false }).catch(() => {})
          })
      }
      break
    case 'voice_state':
      if (!payload.active && payload.id && voiceSession && payload.id !== voiceSession) break
      if (payload.active) voiceSession = payload.id || ''
      connected = payload.active
      if (connected) ui?.config.stopPreview()
      if (!connected) {
        voiceText = ''
        muted = false
        inputLevel = outputLevel = 0
        voiceBands = {}
        visionState = { camera: false, screen: false, shielded: false, reason: '' }
        consoleVisionPreviewState = { jpeg: '', camera: false, screen: false, shielded: false, reason: '' }
      }
      renderStatus()
      break
    case 'voice_meter_tick':
      if (floating && voice?.open && (!payload.id || payload.id === voice.id)) {
        voice.nudgeDirect?.()
        voiceUI?.sampleMeter()
        if (vision && (vision.camera || vision.screen)) void vision.tick()
      }
      break
    case 'voice_meter':
      if (main && connected && (!payload.id || !voiceSession || payload.id === voiceSession)) {
        meterAt = performance.now()
        voiceBands = { mic: payload.mic_bands, reply: payload.reply_bands }
        inputLevel = payload.input ?? (payload.status === 'Speaking' ? 0 : payload.value)
        outputLevel = payload.output ?? (payload.status === 'Speaking' ? payload.value : 0)
        voiceUI?.redrawMeters()
        if (voiceText !== payload.status || muted !== !!payload.muted) {
          muted = !!payload.muted
          voiceText = payload.status
          renderStatus()
        }
      }
      break
    case 'turn_saved':
      if (main) protect(null, ui.restoreTurns)
      void protect(null, refreshChats)
      break
    case 'chat_changed':
      feedVersion++
      if (main) ui.resetConversation()
      lastRequest = null
      pendingPreview = null
      feedItems = []
      seenPrompts.clear()
      seenResults.clear()
      if (payload.action !== 'clear_chat') $('#goal').value = ''
      fitDraft()
      showChats(payload)
      if (main) void protect(null, ui.restoreTurns)
      if (floating) {
        renderFeed()
        compactResult = ''
        permissionIssue = ''
        renderStatus()
        $('#goal').focus({ preventScroll: true })
        void protect(null, restoreFeed)
      }
      break
    case 'voice_asset':
      if (floating && payload.image)
        pushFeed({
          kind: 'assistant',
          text: payload.loaded
            ? 'Image ready in Studio.'
            : 'Image ready. Open it in Studio to retry the import.',
          image: payload.image,
        })
      break
    case 'voice':
      if (floating) {
        if (voice.open && (!payload.id || payload.id === voice.id) && !payload.final && !payload.segmentId)
          speechInFeed(payload)
        if (payload.type === 'ended' && !payload.id) restartingFishVoice?.abort()
        voice.receive(payload)
      } else if (!payload.id || !voiceSession || payload.id === voiceSession) ui.speech(payload)
      break
  }
}
async function init() {
  if (main) {
    permissionsWizard = createPermissionsWizard({
      send,
      save,
      refresh,
      current: () => state,
      notify,
      protect,
      onPermissions: (perms, raw) => {
        if (!state) return
        state = {
          ...state,
          permissions: { ...state.permissions, ...perms },
          ...(typeof raw?.can_reveal === 'boolean' ? { can_reveal: raw.can_reveal } : {}),
        }
        ui?.config.render(state)
        renderAccess()
      },
    })
    ui = consoleUI({
      send,
      notify,
      protect,
      ask,
      refresh,
      save,
      current: () => state,
      openPermissionsWizard: (step = '') => permissionsWizard?.open({ step }),
    })
  }
  if (floating)
    voice = new Conversation(send, (msg, t) => {
      if (t) {
        if (state.prefs.voice !== 'fish_realtime') send('voice_transcript', t).catch(() => {})
        if (t.text) speechInFeed({ ...t, type: 'text' })
      }
      if (msg && (msg !== voiceText || !voice.open)) {
        voiceText = msg
        if (!voice.open) void vision?.stop()
        if (!voice.open && !['Voice off', 'Call ended'].includes(msg)) notify(msg, true)
        renderStatus()
      }
    })
  if (floating)
    vision = new VisionSession({
      send,
      emitFrame: (b64) => voice?.sendVideoFrame(b64),
      fastRefresh: () => !voice?.duplex,
      onStatus: (next) => {
        visionState = {
          camera: !!next.camera,
          screen: !!next.screen,
          shielded: !!next.shielded,
          reason: next.reason || '',
        }
        renderStatus()
      },
      onPreview: renderWidgetVisionPreview,
    })
  if (floating) {
    releaseTalk = holdToTalk($('.hold-talk'), voice)
    widgetGesture($('.instrument'), send, notify)
    $('#bar-width').oninput = (e) => {
      $('.width-setting output').textContent = e.target.value
    }
    $('#bar-width').onchange = (e) => {
      const width = Number(e.target.value)
      protect(null, async () => {
        await send('widget_size', { width })
        state.widget_width = width
      })
    }
    window.addEventListener('pagehide', endVoice)
    // WebKit may lay out the drawer one frame after the native resize.
    new ResizeObserver(scrollToReply).observe($('#widget-feed'))
  }
  await listen(
    'desk',
    (e) => {
      const kind = e.payload.kind
      if (surface !== 'overlay' && surface !== 'confirm' && !state && kind !== 'halt') return
      event(kind, e.payload.payload || {})
    },
    { target: surface },
  )
  if (surface === 'overlay') {
    window.addEventListener('resize', renderOverlayAnnotations)
    return
  }
  if (surface === 'confirm') {
    document.onclick = (e) => {
      if (!e.isTrusted) return
      const b = e.target.closest('button')
      if (b && !b.disabled && ['approve', 'cancel'].includes(b.dataset.action))
        review(b.dataset.action === 'approve')
    }
    document.onkeydown = (e) => {
      if (e.isTrusted && e.key === 'Escape') review(false)
    }
    const initial = await send('card')
    if (!reviewId) displayReview(initial)
    return
  }
  voiceUI = voiceControls({
    floating,
    send,
    state: () => state,
    save,
    config: ui?.config,
    notify,
    readSpectra: () => floating ? voice.visualSpectra() : performance.now() - meterAt < 400 ? voiceBands : {},
    readVision: () => (floating && vision ? vision.status() : visionState),
    read: () => {
      const { input, output } = floating
        ? voice.visualLevels()
        : performance.now() - meterAt < 400
          ? { input: inputLevel, output: outputLevel }
          : { input: 0, output: 0 }
      return {
        active: floating ? !!voice.open : connected,
        level: Math.max(input, output),
        input,
        output,
        id: floating ? voice.id : voiceSession,
        text: voiceText,
        muted: floating ? voice.muted : muted,
      }
    },
    navigate: (panel = 'voice') =>
      main
        ? ui.tab('connections', '', panel)
        : showConsole(panel === 'choose-voice' ? 'session' : 'connections', panel),
  })
  await refresh()
  if (main) permissionsWizard?.maybeAutoOpen(state)
  void protect(null, refreshChats)
  $('#chat-picker').onchange = (e) => protect(null, async () => {
    try {
      await changeChat('switch_chat', Number(e.target.value))
    } finally {
      if (chats) $('#chat-picker').value = String(chats.active)
    }
  })
  if (main) {
    protect(null, ui.history)
    protect(null, () => ui.restoreVoiceHistory(voiceSession))
  }
  else {
    // A slow or damaged history database must not block the microphone or composer.
    void protect(null, restoreFeed)
    for (const [id, field] of [
      ['#widget-planner', 'vessel'],
      ['#widget-voice', 'voice'],
    ])
      $(id).onchange = (event) => {
        const choice = event.target.value
        protect(null, () => chooseModel(field, choice))
      }
    const field = $('#goal')
    field.addEventListener('input', fitDraft)
    window.addEventListener('resize', fitDraft)
    field.addEventListener('keydown', (event) => {
      if (event.key !== 'Enter' || event.shiftKey || event.isComposing || event.keyCode === 229) return
      event.preventDefault()
      event.stopPropagation()
      if (!event.repeat) $('#composer').requestSubmit()
    })
    compose()
  }
  $('#composer').onsubmit = (e) => {
    e.preventDefault()
    protect(null, run)
  }
  document.addEventListener('click', (e) => {
    const link = e.target.closest('.markdown-message a[href]')
    if (link) {
      e.preventDefault()
      if (e.isTrusted) protect(null, () => send('open_chat_link', { url: link.href }))
      return
    }
    const b = e.target.closest('button')
    if (!b || b.closest('#dialog,#connections,#studio,#permissions-wizard')) return
    const { action, mode, perm, openTab } = b.dataset
    if (action === 'edit-request') {
      if (!lastRequest || b.dataset.request !== lastRequest.id) return
      const input = $('#goal')
      if (input.value && input.value !== lastRequest.goal) {
        notify('Finish your draft before editing this request.')
        return
      }
      input.value = lastRequest.goal
      fitDraft()
      input.focus()
      return
    }
    if (action === 'open-product' && e.isTrusted && productPage(b.dataset.listing)) {
      protect(b, () => run('', b.dataset.listing))
      return
    }
    if (action === 'open-asset') {
      const image = b.parentElement.querySelector('img')?.getAttribute('src')
      if (image) protect(b, () => send('open_asset', { image }))
      return
    }
    if (openTab) {
      protect(null, () => showConsole(openTab))
      return
    }
    if (action === 'reveal-app' && e.isTrusted) {
      protect(b, () => send('reveal_app'))
      return
    }
    if (perm) {
      protect(null, () => send('permission', { kind: perm }))
      return
    }
    if (action === 'keep-drive' && e.isTrusted) {
      protect(b, async () => {
        if (state.mode !== 'drive') await chooseMode('drive')
        await dismissIntro()
        compose()
      })
      return
    }
    if (action === 'reset-place')
      return protect(b, async () => {
        await send('widget_size', { reset: true })
        $('#bar-width').value = '424'
        $('.width-setting output').textContent = '424'
        state.widget_width = 424
      })
    if (action === 'fold') return widgetView === 'pebble' ? compose() : fold()
    if (action === 'fold-rest') return fold()
    if (action === 'rest-mic') {
      compose()
      return protect(null, toggleVoice)
    }
    if (action === 'task-controls' && idleWidget()) return compose()
    if (action === 'controls' || action === 'task-controls')
      return widgetView === 'controls' ? compose() : showControls()
    if (action === 'model-controls') {
      if (widgetView === 'controls') return compose()
      setWidgetView('controls')
      focusChoice('#widget-planner')
      return
    }
    if (action === 'pick-model') return showModelPicker()
    if (action === 'history') return widgetView === 'expanded' ? compose() : setWidgetView('expanded')
    if (action === 'open-permissions-wizard') {
      const step = b.dataset.step || ''
      if (main) permissionsWizard?.open({ step })
      else protect(b, () => openWidgetPermissionsWizard(step))
      return
    }
    if (action === 'desktop-access') {
      // Turning on screen access is a choice in Hover, not a system grant, so
      // the setup view has to come before the guided system permissions.
      if (!state.prefs?.screen) return setWidgetView('setup')
      protect(b, () => openWidgetPermissionsWizard(firstMissingPermission(state, permissionIssue)))
      return
    }
    if (action === 'start-yolo' && e.isTrusted) {
      protect(b, () => chooseMode('yolo', true))
      return
    }
    if (action === 'compose') return compose()
    if (action === 'minimize') return state.state !== 'idle' || voice.open ? setWidgetView('compact') : fold()
    if (action === 'show-conversation') return setWidgetView('expanded')
    if (action === 'connections') {
      protect(null, () => showConsole('connections', 'planner'))
      return
    }
    if (action === 'new-chat') {
      protect(b, () => changeChat('new_chat'))
      return
    }
    if (action === 'clear-chat') {
      protect(b, async () => {
        if (await ask('Clear this chat?', 'This deletes the messages in the current chat.', 'Clear chat'))
          await changeChat('clear_chat')
      })
      return
    }
    if (action === 'toggle-feed') {
      if (widgetView === 'expanded') compose()
      else setWidgetView('expanded')
      return
    }
    if (action === 'enable-screen' && e.isTrusted) {
      protect(b, async () => {
        await send('enable_screen', { screen: true })
        await refresh()
        if (widgetView === 'setup' && desktopReady()) compose()
      })
      return
    }
    if (action === 'drive-rerun') {
      protect(b, () => run(b.dataset.preview))
      return
    }
    if (mode && e.isTrusted) protect(null, () => chooseMode(mode, mode === 'yolo' && !state.prefs.onboarded))
    if (action === 'stop') {
      currentReq = ''
      protect(null, () => send('stop'))
    }
    if (action === 'resume') protect(null, () => send('resume'))
    if (action === 'console') protect(null, () => showConsole())
    if (action === 'widget') protect(null, () => send('show', { surface: 'widget' }))
    if (action === 'hide')
      protect(null, async () => {
        if (voice) await endVoice()
        await send('hide')
      })
    if (action === 'minimize-voice' && main) protect(null, () => send('voice_minimize'))
    if (action === 'mic') protect(null, toggleVoice)
    if (action === 'mute') protect(null, () => (floating ? muteVoice() : send('voice_mute')))
    if (action === 'vision-camera') protect(b, () => toggleVision('camera'))
    if (action === 'vision-screen') protect(b, () => toggleVision('screen'))
    if (action === 'vision-stop') protect(b, () => toggleVision('stop'))
    if (action === 'choose-voice')
      protect(null, () => {
        if (main && state.prefs.voice === 'fish_realtime' && $('#session').dataset.view !== 'voice') {
          ui.tab('voice')
        } else return voiceUI.choose()
      })
    if (action === 'dismiss-voice') voiceUI.close()
    if (action === 'voice-settings') {
      voiceUI.close()
      ui.tab('connections', '', 'voice')
    }
    if (b.dataset.service) protect(b, async () => {
      const service = b.dataset.service
      await voiceUI.select(service)
      if (main && service === 'fish_realtime' && state.keys.fish && state.prefs.voice === service)
        ui.tab('voice')
    })
  })
  let lastEsc = -1000
  document.addEventListener('keydown', (e) => {
    if (e.repeat || !e.isTrusted) return
    if (
      floating &&
      ['compact', 'rest', 'pebble'].includes(widgetView) &&
      !e.metaKey &&
      !e.ctrlKey &&
      !e.altKey &&
      !e.isComposing &&
      !e.target.closest('button') &&
      (e.key === 'Enter' || (e.key.length === 1 && e.key !== ' '))
    ) {
      compose()
      if (e.key === 'Enter') e.preventDefault()
      return
    }
    if (e.key === 'Escape' && !e.isComposing) {
      if ($('dialog[open]')) return
      if (main && state?.state === 'idle' && $('#session').dataset.view === 'voice') {
        e.preventDefault()
        ui.tab('session')
        return
      }
      if (floating && state?.state === 'idle' && !voice?.open) {
        e.preventDefault()
        if (['controls', 'setup', 'expanded'].includes(widgetView)) compose()
        else protect(null, () => send('hide'))
        return
      }
      const t = performance.now()
      if (t - lastEsc < 430) {
        protect(null, () => send('stop'))
        lastEsc = -1000
      } else lastEsc = t
    }
    if (
      e.code === 'Space' &&
      !e.repeat &&
      !e.isComposing &&
      !e.altKey &&
      !e.ctrlKey &&
      !e.metaKey &&
      !e.shiftKey &&
      !e.target.closest('input,button,textarea,select,summary,a,[contenteditable],[role="button"]') &&
      !$('dialog[open]')
    ) {
      if (main && ui.active() === 'studio') return
      if (state?.prefs.voice === 'text') return
      e.preventDefault()
      if (floating && voice.open) {
        voice.stopSpeaking()
      } else if (main && connected) protect(null, () => send('voice_interrupt'))
      else protect(null, toggleVoice)
    }
  })
}
// An automated launch check asks for proof that this view really started.
const reportReady = (ready, error) => {
  if (!state?.smoke || !(floating || main)) return
  const missing = [...document.querySelectorAll('use')].filter((node) => {
    const id = (node.getAttribute('href') || '').slice(1)
    return !id || !document.getElementById(id)
  }).length
  send('smoke_ready', { ready, missing_icons: missing, error: error ? String(error.message || error) : '' }).catch(() => {})
}
init()
  .then(() => {
    document.body.dataset.ready = 'true'
    reportReady(true)
  })
  .catch((e) => {
    document.body.dataset.ready = 'failed'
    notify(e, true)
    reportReady(false, e)
  })

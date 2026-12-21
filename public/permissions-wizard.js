import { $, icon, safe, sw } from './layout.js'
import { desktopAccess } from './access.js'

export const WIZARD_POLL_MS = 1200
export const AUTO_ADVANCE_DELAY_MS = 650
const SESSION_DISMISS_KEY = 'hover:permissions-wizard-dismissed'

export const WIZARD_STEPS = [
  {
    key: 'accessibility',
    shortLabel: 'Accessibility',
    title: 'Accessibility',
    badge: 'Required',
    subtitle: 'Required for clicking & typing',
    icon: 'cursor-click',
    description:
      'Lets Hover click buttons, type text, and inspect controls across your Mac apps whenever you ask it to act.',
    actionLabel: 'Open Accessibility Settings',
    grantedActionLabel: 'Open Accessibility Settings',
    settingsHint: 'Switch Hover ON in System Settings → Privacy & Security → Accessibility.',
    staleHelper: true,
    featureToggles: false,
    nativePrompt: false,
  },
  {
    key: 'monitor',
    shortLabel: 'Input',
    title: 'Input Monitoring',
    badge: 'Required',
    subtitle: 'Required for instant mouse & Escape takeover',
    icon: 'keyboard',
    description:
      'Detects the instant you move your mouse, click, or press Escape twice so you can pause or take over immediately.',
    actionLabel: 'Open Input Monitoring Settings',
    grantedActionLabel: 'Open Input Monitoring Settings',
    settingsHint: 'Switch Hover ON in System Settings → Privacy & Security → Input Monitoring.',
    staleHelper: true,
    featureToggles: false,
    nativePrompt: false,
  },
  {
    key: 'capture',
    shortLabel: 'Screen',
    title: 'Screen Recording',
    badge: 'Recommended',
    subtitle: 'For Live Screen sharing & reading controls',
    icon: 'monitor-play',
    description:
      'Powers live screen previews during voice calls and visual control reading. Private windows stay hidden with Incognito shield.',
    actionLabel: 'Open Screen Recording Settings',
    grantedActionLabel: 'Open Screen Recording Settings',
    settingsHint: 'Switch Hover ON in System Settings → Privacy & Security → Screen & System Audio Recording.',
    staleHelper: false,
    featureToggles: true,
    nativePrompt: false,
  },
  {
    key: 'microphone',
    shortLabel: 'Microphone',
    title: 'Microphone',
    badge: 'Voice',
    subtitle: 'For Gemini Live Duplex voice',
    icon: 'microphone',
    description:
      'Enables natural two-way voice conversations with Hover and instant barge-in interruption while you work.',
    actionLabel: 'Allow Microphone',
    grantedActionLabel: 'Open Microphone Settings',
    settingsHint: 'Click Allow when macOS asks, or enable Hover in Privacy & Security → Microphone.',
    staleHelper: false,
    featureToggles: false,
    nativePrompt: true,
  },
  {
    key: 'camera',
    shortLabel: 'Camera',
    title: 'Camera',
    badge: 'Vision',
    subtitle: 'For Skydive live webcam vision',
    icon: 'video-camera',
    description:
      'Lets you share your webcam live during voice sessions so Hover can see sketches, notes, or objects you show it.',
    actionLabel: 'Allow Camera',
    grantedActionLabel: 'Open Camera Settings',
    settingsHint: 'Click Allow when macOS asks, or enable Hover in Privacy & Security → Camera.',
    staleHelper: false,
    featureToggles: false,
    nativePrompt: true,
  },
]

export function mediaAuthStatus(stepKey, permissions = {}) {
  if (stepKey === 'microphone') return permissions?.microphone_status || (permissions?.microphone ? 'authorized' : 'not_determined')
  if (stepKey === 'camera') return permissions?.camera_status || (permissions?.camera ? 'authorized' : 'not_determined')
  return ''
}

export function stepActionMeta(step, permissions = {}) {
  const status = stepStatus(step, permissions)
  if (status === 'granted') {
    return {
      label: step.grantedActionLabel,
      iconName: 'arrow-square-out',
      variant: 'soft',
      directSettings: true,
      hint: step.settingsHint,
    }
  }
  if (step.nativePrompt) {
    const auth = mediaAuthStatus(step.key, permissions)
    if (auth === 'denied' || auth === 'restricted') {
      return {
        label: step.grantedActionLabel,
        iconName: 'arrow-square-out',
        variant: 'primary',
        directSettings: false,
        hint: `Previously denied in macOS. Switch Hover ON in Privacy & Security → ${step.title}.`,
      }
    }
    return {
      label: step.actionLabel,
      iconName: step.icon,
      variant: 'primary',
      directSettings: false,
      hint: `Click Allow when macOS prompts, or enable Hover in Privacy & Security → ${step.title}.`,
    }
  }
  return {
    label: step.actionLabel,
    iconName: 'arrow-square-out',
    variant: 'primary',
    directSettings: false,
    hint: step.settingsHint,
  }
}

export function stepIndexForKey(key) {
  if (!key) return -1
  const normalized = key === 'input' ? 'monitor' : key
  return WIZARD_STEPS.findIndex((s) => s.key === normalized)
}

export function stepStatus(step, permissions = {}) {
  const key = typeof step === 'string' ? step : step?.key
  if (!key) return 'missing'
  if (permissions?.[key]) return 'granted'
  if (key === 'monitor' && permissions?.monitor_allowed) return 'reconnecting'
  return 'missing'
}

export function findNextMissingIndex(permissions = {}, afterIndex = -1) {
  const total = WIZARD_STEPS.length
  for (let offset = 1; offset <= total; offset++) {
    const idx = (afterIndex + offset + total) % total
    if (stepStatus(WIZARD_STEPS[idx], permissions) !== 'granted') return idx
  }
  return -1
}

export function permissionSummary(permissions = {}) {
  const totalCount = WIZARD_STEPS.length
  let readyCount = 0
  let firstMissingIndex = -1
  for (let i = 0; i < totalCount; i++) {
    if (stepStatus(WIZARD_STEPS[i], permissions) === 'granted') {
      readyCount++
    } else if (firstMissingIndex === -1) {
      firstMissingIndex = i
    }
  }
  const allReady = readyCount === totalCount
  const desktopReady = desktopAccess(permissions).ready
  const percent = Math.round((readyCount / totalCount) * 100)
  return { readyCount, totalCount, allReady, desktopReady, firstMissingIndex, percent }
}

export function computeAutoAdvance({
  prevPermissions = null,
  nextPermissions = {},
  currentIndex = 0,
  manualSelection = false,
  completed = false,
}) {
  const clamped = Math.max(0, Math.min(WIZARD_STEPS.length - 1, currentIndex))
  const currentStep = WIZARD_STEPS[clamped]
  const prevSummary = prevPermissions ? permissionSummary(prevPermissions) : null
  const nextSummary = permissionSummary(nextPermissions)

  const wasGranted = prevPermissions ? stepStatus(currentStep, prevPermissions) === 'granted' : false
  const isGrantedNow = stepStatus(currentStep, nextPermissions) === 'granted'
  const flipped = !!prevPermissions && !wasGranted && isGrantedNow
  const flippedKey = flipped ? currentStep.key : ''

  if (completed) {
    return {
      flippedKey,
      shouldCelebrate: false,
      shouldAdvance: false,
      nextIndex: clamped,
      completed: nextSummary.allReady,
    }
  }

  // If the last remaining permission just turned green, celebrate.
  if (nextSummary.allReady && (!prevSummary || !prevSummary.allReady)) {
    if (!manualSelection || flipped) {
      return {
        flippedKey: flippedKey || currentStep.key,
        shouldCelebrate: true,
        shouldAdvance: false,
        nextIndex: clamped,
        completed: true,
      }
    }
  }

  if (flipped && !manualSelection) {
    const nextIdx = findNextMissingIndex(nextPermissions, clamped)
    if (nextIdx !== -1 && nextIdx !== clamped) {
      return {
        flippedKey,
        shouldCelebrate: false,
        shouldAdvance: true,
        nextIndex: nextIdx,
        completed: false,
      }
    }
  }

  return {
    flippedKey,
    shouldCelebrate: false,
    shouldAdvance: false,
    nextIndex: clamped,
    completed: false,
  }
}

export function shouldOfferWizardOnLaunch({
  surface = 'console',
  smoke = false,
  prefs = {},
  permissions = {},
  dismissedThisSession = false,
}) {
  if (surface !== 'console' || smoke || dismissedThisSession) return false
  // Auto-launch when core desktop permissions (Accessibility or Input Monitoring)
  // are missing on first open. When they are already ready, Quick setup offers
  // a one-click walkthrough button without blocking the workspace.
  const p = permissions || {}
  const coreMissing = !p.accessibility || (!p.monitor && !p.monitor_allowed)
  return coreMissing
}

export function permissionsWizardInnerHtml() {
  return `<div class="pw-shell">
      <header class="pw-header">
        <div class="pw-heading">
          <div class="pw-eyebrow">
            ${icon('shield-check')}
            <span>macOS Permissions</span>
            <span id="pw-progress-pill" class="pw-progress-pill">0 of 5 ready</span>
          </div>
          <h2 id="pw-title">Set up Hover permissions</h2>
          <p id="pw-subtitle" class="pw-subtitle">Hover needs macOS access to see your screen, hear your voice, and help you take action.</p>
        </div>
        <button type="button" class="icon-button pw-close" data-pw-action="close" aria-label="Close permissions setup" title="Close">${icon('x')}</button>
      </header>

      <div class="pw-progress-wrap">
        <div class="pw-progress-track" role="progressbar" aria-valuemin="0" aria-valuemax="5" aria-valuenow="0" aria-label="Permissions granted">
          <div id="pw-progress-fill" class="pw-progress-fill"></div>
        </div>
        <div class="pw-steps" role="tablist" aria-label="Permission steps">
          ${WIZARD_STEPS.map(
            (step, index) => `
            <button type="button" class="pw-step-tab" role="tab" id="pw-tab-${step.key}" data-pw-step="${index}" aria-selected="${index === 0}">
              <span class="pw-step-dot" data-pw-dot="${step.key}">
                <span class="pw-step-num">${index + 1}</span>
                ${icon('check')}
              </span>
              <span class="pw-step-label">${safe(step.shortLabel)}</span>
            </button>`,
          ).join('')}
        </div>
      </div>

      <div id="pw-stage" class="pw-stage" role="tabpanel"></div>

      <footer class="pw-footer">
        <button type="button" class="quiet pw-later" data-pw-action="close">Do later</button>
        <div class="pw-nav">
          <button type="button" class="soft pw-back" data-pw-action="back">${icon('arrow-left')}<span>Back</span></button>
          <button type="button" class="soft pw-next" data-pw-action="next"><span>Next</span>${icon('arrow-right')}</button>
          <button type="button" class="primary pw-done" data-pw-action="done" hidden>${icon('check')}<span>Done</span></button>
        </div>
      </footer>
    </div>`
}

export function permissionsWizardHtml() {
  return `<dialog id="permissions-wizard" class="perm-wizard" aria-labelledby="pw-title" aria-describedby="pw-subtitle">${permissionsWizardInnerHtml()}</dialog>`
}

function readSessionDismissed() {
  try {
    return sessionStorage.getItem(SESSION_DISMISS_KEY) === '1'
  } catch {
    return false
  }
}

function writeSessionDismissed(value) {
  try {
    if (value) sessionStorage.setItem(SESSION_DISMISS_KEY, '1')
    else sessionStorage.removeItem(SESSION_DISMISS_KEY)
  } catch {}
}

export function createPermissionsWizard({
  send,
  save,
  refresh,
  current,
  notify,
  protect,
  onPermissions,
}) {
  let openState = false
  let dismissedThisSession = readSessionDismissed()
  let autoChecked = false
  let currentIndex = 0
  let manualSelection = false
  let completed = false
  let prevPermissions = null
  let justGrantedKey = ''
  let justGrantedTimer = null
  let advanceTimer = null
  let pollTimer = null
  let polling = false
  let renderedViewKey = ''
  let staleExpandedKeys = new Set()
  let savingToggle = false

  const dialog = () => $('#permissions-wizard')

  function clearTimers() {
    clearInterval(pollTimer)
    pollTimer = null
    clearTimeout(advanceTimer)
    advanceTimer = null
    clearTimeout(justGrantedTimer)
    justGrantedTimer = null
  }

  function permissionsNow() {
    return current()?.permissions || {}
  }

  function prefsNow() {
    return current()?.prefs || {}
  }

  function renderStepMarkup(step, perms, prefs) {
    const status = stepStatus(step, perms)
    const canReveal = current()?.can_reveal !== false
    const staleOpen = staleExpandedKeys.has(step.key) ? ' open' : ''
    const togglesHtml = step.featureToggles
      ? `<div class="pw-toggles" aria-label="Screen sharing controls">
          <div class="pw-toggles-head">${icon('sliders-horizontal')}<span>In-app screen controls</span></div>
          ${sw('pw-toggle-screen', 'Read active window', 'Allow Hover to see the active window title and UI control labels.')}
          ${sw('pw-toggle-pixels', 'Include window images', 'Share a screenshot when visual context is needed.')}
          ${sw('pw-toggle-incognito', 'Incognito shield', 'Automatically hide Incognito, InPrivate, and Private Browsing windows.')}
        </div>`
      : ''

    const staleHtml = step.staleHelper
      ? `<details class="pw-stale-helper" data-pw-stale="${step.key}"${staleOpen}>
          <summary>${icon('caret-right')}<span>Already switched ON?</span></summary>
          <div class="pw-stale-body">
            <p>After an app update or rebuild, macOS can keep a stale entry. Select the old <strong>Hover</strong> entry → click <code>−</code> → click <code>+</code> (or drag Hover in) to authorize this build.</p>
            <div class="pw-stale-actions"${canReveal ? '' : ' hidden'}>
              <button type="button" class="soft pw-reveal-btn" data-pw-action="reveal-app">${icon('folder-open')}<span>Reveal Hover in Finder</span></button>
            </div>
          </div>
        </details>`
      : ''

    const action = stepActionMeta(step, perms)
    const actionClass = `${action.variant} pw-primary-btn`

    return `<div class="pw-card" data-step-key="${step.key}" data-status="${status}">
      <div class="pw-step-head">
        <div class="pw-step-icon">${icon(step.icon)}</div>
        <div class="pw-step-title">
          <div class="pw-title-row">
            <h3>${safe(step.title)}</h3>
            <span class="pw-role-tag">${safe(step.badge)}</span>
          </div>
          <p class="pw-step-sub">${safe(step.subtitle)}</p>
        </div>
        <span class="pw-status-pill" data-pw-status-pill="${step.key}" data-status="${status}">
          ${icon(status === 'granted' ? 'check-circle' : status === 'reconnecting' ? 'arrow-clockwise' : 'warning-circle')}
          <span class="pw-status-text">${status === 'granted' ? 'Enabled' : status === 'reconnecting' ? 'Reconnecting' : 'Needs access'}</span>
        </span>
      </div>

      <p class="pw-step-desc">${safe(step.description)}</p>

      <div class="pw-action-box">
        <div class="pw-action-row">
          <button type="button" class="${actionClass}" data-pw-action="grant" data-pw-kind="${step.key}">
            <span>${safe(action.label)}</span>
            ${icon(action.iconName)}
          </button>
          <span class="pw-live-note" data-pw-live-note="${step.key}">
            <span class="pw-live-dot" aria-hidden="true"></span>
            <span class="pw-live-text"></span>
          </span>
        </div>
        <p class="pw-settings-hint">${safe(action.hint)}</p>
      </div>

      ${staleHtml}
      ${togglesHtml}
    </div>`
  }

  function renderCompleteMarkup(perms) {
    return `<div class="pw-complete">
      <div class="pw-complete-badge">${icon('check-circle')}</div>
      <h3>All set — Hover is ready</h3>
      <p class="pw-complete-copy">All 5 macOS permissions are enabled. You can revisit this walkthrough or adjust screen sharing anytime in <strong>Connections → Desktop access</strong>.</p>
      <div class="pw-summary-grid">
        ${WIZARD_STEPS.map((step, index) => {
          const st = stepStatus(step, perms)
          return `<button type="button" class="pw-summary-item" data-pw-step="${index}" data-status="${st}">
            <span class="pw-summary-icon">${icon(step.icon)}</span>
            <span class="pw-summary-text">
              <strong>${safe(step.title)}</strong>
              <small>${safe(step.subtitle)}</small>
            </span>
            <span class="pw-summary-check">${icon(st === 'granted' ? 'check-circle' : 'warning-circle')}</span>
          </button>`
        }).join('')}
      </div>
    </div>`
  }

  function syncInPlace(perms, prefs) {
    const d = dialog()
    if (!d) return
    const summary = permissionSummary(perms)

    // Header progress pill & bar
    const pill = d.querySelector('#pw-progress-pill')
    if (pill) {
      pill.textContent = summary.allReady
        ? `All ${summary.totalCount} ready`
        : `${summary.readyCount} of ${summary.totalCount} ready`
      pill.dataset.complete = String(summary.allReady)
    }
    const track = d.querySelector('.pw-progress-track')
    const fill = d.querySelector('#pw-progress-fill')
    if (track) track.setAttribute('aria-valuenow', String(summary.readyCount))
    if (fill) {
      fill.style.width = `${summary.percent}%`
      fill.dataset.complete = String(summary.allReady)
    }

    // Step tabs
    WIZARD_STEPS.forEach((step, idx) => {
      const tab = d.querySelector(`#pw-tab-${step.key}`)
      if (!tab) return
      const st = stepStatus(step, perms)
      const active = !completed && idx === currentIndex
      tab.classList.toggle('active', active)
      tab.setAttribute('aria-selected', String(active))
      tab.dataset.status = st
      tab.classList.toggle('just-granted', justGrantedKey === step.key)
    })

    // Stage content: only replace innerHTML when switching step/view
    const stage = d.querySelector('#pw-stage')
    const step = WIZARD_STEPS[currentIndex]
    const viewKey = completed ? 'complete' : `step:${step.key}`
    if (stage && renderedViewKey !== viewKey) {
      renderedViewKey = viewKey
      stage.innerHTML = completed ? renderCompleteMarkup(perms) : renderStepMarkup(step, perms, prefs)
      stage.setAttribute('aria-labelledby', completed ? 'pw-title' : `pw-tab-${step.key}`)
    }

    // Update dynamic status & toggles in place without disrupting focus or <details>
    if (!completed && stage) {
      const st = stepStatus(step, perms)
      const card = stage.querySelector('.pw-card')
      if (card) {
        card.dataset.status = st
        card.classList.toggle('just-granted', justGrantedKey === step.key)
      }
      const statusPill = stage.querySelector(`[data-pw-status-pill="${step.key}"]`)
      if (statusPill) {
        statusPill.dataset.status = st
        const labelEl = statusPill.querySelector('.pw-status-text')
        const nextLabel = st === 'granted' ? 'Enabled' : st === 'reconnecting' ? 'Reconnecting' : 'Needs access'
        if (labelEl && labelEl.textContent !== nextLabel) labelEl.textContent = nextLabel
        const iconUse = statusPill.querySelector('use')
        const nextHref = `#i-${st === 'granted' ? 'check-circle' : st === 'reconnecting' ? 'arrow-clockwise' : 'warning-circle'}`
        if (iconUse && iconUse.getAttribute('href') !== nextHref) iconUse.setAttribute('href', nextHref)
      }
      const action = stepActionMeta(step, perms)
      const primaryBtn = stage.querySelector('[data-pw-action="grant"]')
      if (primaryBtn) {
        primaryBtn.className = `${action.variant} pw-primary-btn`
        const span = primaryBtn.querySelector('span')
        if (span && span.textContent !== action.label) span.textContent = action.label
        const btnIconUse = primaryBtn.querySelector('use')
        const wantHref = `#i-${action.iconName}`
        if (btnIconUse && btnIconUse.getAttribute('href') !== wantHref) btnIconUse.setAttribute('href', wantHref)
      }
      const hintEl = stage.querySelector('.pw-settings-hint')
      if (hintEl && hintEl.textContent !== action.hint) hintEl.textContent = action.hint
      const liveNote = stage.querySelector(`[data-pw-live-note="${step.key}"]`)
      if (liveNote) {
        liveNote.dataset.status = st
        const textEl = liveNote.querySelector('.pw-live-text')
        const nextLive =
          st === 'granted'
            ? justGrantedKey === step.key
              ? 'Enabled — advancing automatically…'
              : 'Enabled and verified by Hover.'
            : st === 'reconnecting'
              ? 'Allowed — restart Hover if Input Monitoring stays offline.'
              : 'Checking automatically every second…'
        if (textEl && textEl.textContent !== nextLive) textEl.textContent = nextLive
      }
      const revealWrap = stage.querySelector('.pw-stale-actions')
      if (revealWrap) revealWrap.hidden = current()?.can_reveal === false

      if (step.featureToggles && !savingToggle) {
        const screenEl = stage.querySelector('#pw-toggle-screen')
        const pixelsEl = stage.querySelector('#pw-toggle-pixels')
        const incognitoEl = stage.querySelector('#pw-toggle-incognito')
        const screenOn = !!prefs?.screen
        if (screenEl) screenEl.checked = screenOn
        if (pixelsEl) {
          pixelsEl.checked = screenOn && !!prefs?.pixels
          pixelsEl.disabled = !screenOn
        }
        if (incognitoEl) incognitoEl.checked = prefs?.incognito_shield !== false
      }
    }

    // Footer buttons
    const laterBtn = d.querySelector('.pw-later')
    const backBtn = d.querySelector('.pw-back')
    const nextBtn = d.querySelector('.pw-next')
    const doneBtn = d.querySelector('.pw-done')
    if (laterBtn) {
      laterBtn.textContent = completed || summary.allReady ? 'Close' : 'Do later'
    }
    if (backBtn) {
      backBtn.hidden = !completed && currentIndex === 0
      const backLabel = backBtn.querySelector('span')
      if (backLabel) backLabel.textContent = completed ? 'Review steps' : 'Back'
    }
    if (nextBtn && doneBtn) {
      if (completed) {
        nextBtn.hidden = true
        doneBtn.hidden = false
      } else {
        const st = stepStatus(step, perms)
        const isLast = currentIndex === WIZARD_STEPS.length - 1
        if (isLast && summary.allReady) {
          nextBtn.hidden = true
          doneBtn.hidden = false
        } else {
          nextBtn.hidden = false
          doneBtn.hidden = true
          nextBtn.className = st === 'granted' ? 'primary pw-next' : 'soft pw-next'
          const nextLabel = nextBtn.querySelector('span')
          if (nextLabel) {
            nextLabel.textContent = isLast
              ? 'Finish'
              : st === 'granted'
                ? 'Next'
                : 'Skip'
          }
        }
      }
    }
  }

  function applyPermissionsUpdate(nextPermissions) {
    if (!nextPermissions || !openState) return
    const transition = computeAutoAdvance({
      prevPermissions,
      nextPermissions,
      currentIndex,
      manualSelection,
      completed,
    })
    prevPermissions = { ...nextPermissions }

    if (completed && !transition.completed) {
      completed = false
      const missingIdx = permissionSummary(nextPermissions).firstMissingIndex
      if (missingIdx >= 0) currentIndex = missingIdx
      renderedViewKey = ''
      syncInPlace(nextPermissions, prefsNow())
      return
    }

    if (transition.flippedKey) {
      justGrantedKey = transition.flippedKey
      clearTimeout(justGrantedTimer)
      justGrantedTimer = setTimeout(() => {
        justGrantedKey = ''
        if (openState) syncInPlace(permissionsNow(), prefsNow())
      }, AUTO_ADVANCE_DELAY_MS + 900)
    }

    syncInPlace(nextPermissions, prefsNow())

    if (transition.shouldCelebrate) {
      clearTimeout(advanceTimer)
      advanceTimer = setTimeout(() => {
        advanceTimer = null
        if (!openState) return
        completed = true
        renderedViewKey = ''
        syncInPlace(permissionsNow(), prefsNow())
      }, AUTO_ADVANCE_DELAY_MS)
    } else if (transition.shouldAdvance) {
      const targetIndex = transition.nextIndex
      clearTimeout(advanceTimer)
      advanceTimer = setTimeout(() => {
        advanceTimer = null
        if (!openState || manualSelection) return
        currentIndex = targetIndex
        renderedViewKey = ''
        syncInPlace(permissionsNow(), prefsNow())
      }, AUTO_ADVANCE_DELAY_MS)
    }
  }

  async function pollOnce() {
    if (!openState || polling) return
    polling = true
    try {
      let nextPerms = null
      try {
        const res = await send('permissions')
        if (res && typeof res === 'object' && ('accessibility' in res || 'permissions' in res)) {
          nextPerms = res.permissions || res
          onPermissions?.(nextPerms, res)
        }
      } catch {
        // Fallback when backend uses snapshot only
      }
      if (!nextPerms) {
        await refresh()
        nextPerms = permissionsNow()
      }
      if (openState) applyPermissionsUpdate(nextPerms)
    } catch {
      // Quietly ignore transient poll errors while dialog is open
    } finally {
      polling = false
    }
  }

  function startPolling() {
    clearInterval(pollTimer)
    pollTimer = setInterval(() => {
      if (openState && !document.hidden) void pollOnce()
    }, WIZARD_POLL_MS)
    void pollOnce()
  }

  function handleWindowFocus() {
    if (openState) void pollOnce()
  }

  function handleVisibilityChange() {
    if (openState && !document.hidden) void pollOnce()
  }

  function open({ step = '', auto = false } = {}) {
    const d = dialog()
    if (!d) return
    const perms = permissionsNow()
    const summary = permissionSummary(perms)
    const explicitIdx = stepIndexForKey(step)

    if (explicitIdx >= 0) {
      currentIndex = explicitIdx
      manualSelection = true
      completed = false
    } else if (summary.allReady && !auto) {
      completed = true
      currentIndex = 0
      manualSelection = false
    } else {
      currentIndex = summary.firstMissingIndex >= 0 ? summary.firstMissingIndex : 0
      manualSelection = false
      completed = false
    }

    prevPermissions = { ...perms }
    justGrantedKey = ''
    renderedViewKey = ''
    openState = true
    syncInPlace(perms, prefsNow())

    if (!d.open) d.showModal()
    window.addEventListener('focus', handleWindowFocus)
    document.addEventListener('visibilitychange', handleVisibilityChange)
    startPolling()
  }

  function close({ dismiss = true } = {}) {
    const d = dialog()
    openState = false
    clearTimers()
    window.removeEventListener('focus', handleWindowFocus)
    document.removeEventListener('visibilitychange', handleVisibilityChange)
    if (dismiss) {
      dismissedThisSession = true
      writeSessionDismissed(true)
    }
    if (d?.open) d.close()
  }

  async function requestPermission(kind, btn) {
    const step = WIZARD_STEPS.find((s) => s.key === kind)
    if (!step) return
    // Clicking the primary action on a step means the user wants to complete it;
    // allow smooth auto-advance once macOS flips the permission ON.
    manualSelection = false
    const action = stepActionMeta(step, permissionsNow())
    await protect(btn, async () => {
      if (action.directSettings) {
        try {
          await send('open_permissions', { kind })
        } catch {
          await send('permission', { kind })
        }
      } else {
        try {
          await send('request_permission', { kind })
        } catch {
          await send('permission', { kind })
        }
      }
      setTimeout(() => {
        if (openState) void pollOnce()
      }, 350)
    })
  }

  async function handleToggleChange(input) {
    const prefs = prefsNow()
    let patch = null
    if (input.id === 'pw-toggle-screen') {
      const checked = input.checked
      patch = checked ? { screen: true } : { screen: false, pixels: false, thumbnails: false }
    } else if (input.id === 'pw-toggle-pixels') {
      patch = input.checked ? { screen: true, pixels: true } : { pixels: false }
    } else if (input.id === 'pw-toggle-incognito') {
      patch = { incognito_shield: input.checked }
    }
    if (!patch) return
    savingToggle = true
    input.disabled = true
    try {
      await save(patch)
    } catch (error) {
      notify(error, true)
    } finally {
      savingToggle = false
      input.disabled = false
      if (openState) syncInPlace(permissionsNow(), prefsNow())
    }
  }

  function bindEvents() {
    const d = dialog()
    if (!d) return
    if (!d.querySelector('.pw-shell')) d.innerHTML = permissionsWizardInnerHtml()
    if (d.dataset.pwBound) return
    d.dataset.pwBound = '1'

    d.addEventListener('cancel', (e) => {
      e.preventDefault()
      close({ dismiss: true })
    })

    // Clicking the dark backdrop outside the wizard closes it safely.
    d.addEventListener('click', (e) => {
      if (e.target === d) {
        close({ dismiss: true })
        return
      }
      const btn = e.target.closest('button')
      if (!btn) return

      if (btn.dataset.pwStep !== undefined) {
        const idx = Number(btn.dataset.pwStep)
        if (Number.isInteger(idx) && idx >= 0 && idx < WIZARD_STEPS.length) {
          clearTimeout(advanceTimer)
          advanceTimer = null
          completed = false
          currentIndex = idx
          manualSelection = true
          renderedViewKey = ''
          syncInPlace(permissionsNow(), prefsNow())
        }
        return
      }

      const action = btn.dataset.pwAction
      if (action === 'close' || action === 'done') {
        close({ dismiss: true })
        return
      }
      if (action === 'back') {
        clearTimeout(advanceTimer)
        advanceTimer = null
        if (completed) {
          completed = false
          currentIndex = WIZARD_STEPS.length - 1
          manualSelection = true
        } else if (currentIndex > 0) {
          currentIndex--
          manualSelection = true
        }
        renderedViewKey = ''
        syncInPlace(permissionsNow(), prefsNow())
        return
      }
      if (action === 'next') {
        clearTimeout(advanceTimer)
        advanceTimer = null
        if (currentIndex < WIZARD_STEPS.length - 1) {
          currentIndex++
          manualSelection = false
          renderedViewKey = ''
          syncInPlace(permissionsNow(), prefsNow())
        } else {
          const summary = permissionSummary(permissionsNow())
          if (summary.allReady) {
            completed = true
            renderedViewKey = ''
            syncInPlace(permissionsNow(), prefsNow())
          } else {
            close({ dismiss: true })
          }
        }
        return
      }
      if (action === 'grant') {
        const kind = btn.dataset.pwKind
        if (kind) void requestPermission(kind, btn)
        return
      }
      if (action === 'reveal-app' && e.isTrusted) {
        void protect(btn, () => send('reveal_app'))
      }
    })

    d.addEventListener('toggle', (e) => {
      const details = e.target
      if (details?.matches?.('[data-pw-stale]')) {
        const key = details.dataset.pwStale
        if (details.open) staleExpandedKeys.add(key)
        else staleExpandedKeys.delete(key)
      }
    }, true)

    d.addEventListener('change', (e) => {
      const input = e.target
      if (input?.matches?.('#pw-toggle-screen, #pw-toggle-pixels, #pw-toggle-incognito')) {
        void handleToggleChange(input)
      }
    })

    d.addEventListener('keydown', (e) => {
      if (!e.target?.closest?.('.pw-steps')) return
      if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return
      e.preventDefault()
      const total = WIZARD_STEPS.length
      const next =
        e.key === 'Home'
          ? 0
          : e.key === 'End'
            ? total - 1
            : (currentIndex + total + (e.key === 'ArrowRight' ? 1 : -1)) % total
      completed = false
      currentIndex = next
      manualSelection = true
      renderedViewKey = ''
      syncInPlace(permissionsNow(), prefsNow())
      d.querySelector(`#pw-tab-${WIZARD_STEPS[next].key}`)?.focus()
    })
  }

  function sync(state) {
    if (!state) return
    bindEvents()
    if (openState && state.permissions) {
      applyPermissionsUpdate(state.permissions)
    }
  }

  function maybeAutoOpen(state) {
    if (autoChecked || !state) return
    autoChecked = true
    bindEvents()
    if (
      shouldOfferWizardOnLaunch({
        surface: 'console',
        smoke: !!state.smoke,
        prefs: state.prefs,
        permissions: state.permissions,
        dismissedThisSession,
      })
    ) {
      open({ auto: true })
    }
  }

  bindEvents()

  return {
    open,
    close,
    sync,
    maybeAutoOpen,
    pollOnce,
    isOpen: () => openState,
    isDismissed: () => dismissedThisSession,
  }
}

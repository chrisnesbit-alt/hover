// A working physical-input listener is required even after a grant. Keep
// unrelated errors out of setup and never submit work from a settings update.
export function desktopAccess(permissions = {}) {
  const missing = []
  if (!permissions.accessibility) missing.push(['accessibility', 'Accessibility'])
  if (!permissions.monitor && !permissions.monitor_allowed) missing.push(['monitor', 'Input Monitoring'])
  const reconnecting = !permissions.monitor && !!permissions.monitor_allowed
  return { missing, reconnecting, ready: !missing.length && !reconnecting }
}

export function accessPrompt(state, issue = '', setup = false) {
  const p = state.permissions || {}
  const desktop =
    setup ||
    /screen access|screen context|active window|accessibility|input monitor|desktop (access|control|setup)/i.test(
      issue,
    )
  const access = desktopAccess(p)
  const enable = desktop && !state.prefs.screen
  const focus = /^Check (Accessibility|Input Monitoring|Screen Recording|Camera) in Desktop setup\.$/.exec(issue)?.[1]
  const steps =
    !desktop || (!setup && (focus === 'Screen Recording' || focus === 'Camera'))
      ? []
      : setup || !focus
        ? access.missing
        : access.missing.filter(([, label]) => label === focus)
  if (/Screen Recording|Screen capture/i.test(issue) && !p.capture)
    steps.push(['capture', 'Screen Recording'])
  if (/camera|webcam/i.test(issue) && !p.camera)
    steps.push(['camera', 'Camera'])
  if (/microphone|audio input|NotAllowedError/i.test(issue) && !p.microphone)
    steps.push(['microphone', 'Microphone'])
  if (enable)
    return {
      enable,
      steps: [],
      label: 'Enable desktop',
      hint: 'Share active window labels with your model to use desktop controls.',
    }
  if (steps.length) {
    const reveal = !!state.can_reveal && steps.some(([key]) => ['accessibility', 'monitor'].includes(key))
    return {
      steps,
      reveal,
      label: 'Check ' + steps[0][1],
      hint: reveal
        ? 'Already on? Remove the old Hover entry, then add this copy.'
        : 'Allow access in system settings. Hover will check again automatically.',
    }
  }
  if (desktop && access.reconnecting && (setup || !focus || focus === 'Input Monitoring'))
    return {
      steps,
      label: 'Reconnecting input',
      hint: 'Access is on. Restart Hover if the input monitor stays offline.',
    }
  return { steps, label: '', hint: 'Desktop control is ready.' }
}

export function firstMissingPermission(state, issue = '') {
  const prompt = accessPrompt(state || { permissions: {}, prefs: { screen: true } }, issue, false)
  if (prompt.steps?.length) return prompt.steps[0][0]
  const p = state?.permissions || {}
  if (!p.accessibility) return 'accessibility'
  if (!p.monitor) return 'monitor'
  if (!p.capture) return 'capture'
  if (!p.microphone) return 'microphone'
  if (!p.camera) return 'camera'
  return ''
}

// Match only known stop reasons. Never render an instruction, URL or
// action supplied by a page or provider as part of Hover's own help.
export function desktopHint(message) {
  switch (message) {
    case 'A different app is covering this control':
    case 'Another window of this app is in front':
    case 'Move the floating controls away from the target':
    case 'Couldn’t verify that the target window would receive input. No input sent.':
      return 'Bring the target window forward. Move any overlapping panels, including Hover, away from the control.'
    case 'The target moved or the screen changed. I discarded the action.':
    case 'Target window changed. Start a new task.':
    case 'Screen changed. Discarded the action.':
    case 'Front window changed during capture':
    case 'The source window changed. No destination opened.':
    case 'Focus changed. I stopped before working in a different window.':
      return 'Keep the intended window in front and wait for it to finish loading. Check what changed before trying again.'
    case 'Input sent once. I couldn’t confirm a change and won’t repeat it.':
    case 'Input sent once. No stable change verified.':
    case 'Action sent once. Check its result.':
    case 'Input sent. Focus changed, so verification stopped.':
      return 'The action may have worked. Check the destination for changes before sending anything again.'
    case 'Untrusted instructions detected':
    case 'I stopped before sharing an untrusted screen or taking another action.':
      return 'Review the page yourself. Close untrusted content and keep Hover’s safety checks on.'
    case 'Approval timed out':
    case 'Approval expired. Repeat the task.':
      return 'Review a fresh request. The 45 seconds include time spent paused before input.'
    default:
      return ''
  }
}

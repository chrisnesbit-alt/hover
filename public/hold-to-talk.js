// A press belongs to one physical gesture on the call-owning widget.
// Never turn a click, a synthetic event or a stale release into an unmute.
export function holdToTalk(button, voice) {
  let owner
  function release() {
    if (!owner) return
    owner = null
    button.setAttribute('aria-pressed', 'false')
    voice.releaseTalk()
  }
  function press(key) {
    if (!voice.beginTalk()) return
    owner = key
    button.setAttribute('aria-pressed', 'true')
  }
  button.addEventListener('pointerdown', (e) => {
    if (!e.isTrusted || !e.isPrimary || e.button !== 0 || owner != null) return
    button.setPointerCapture(e.pointerId)
    press('pointer:' + e.pointerId)
  })
  for (const name of ['pointerup', 'pointercancel', 'lostpointercapture']) {
    button.addEventListener(name, (e) => {
      if (owner === 'pointer:' + e.pointerId) release()
    })
  }
  button.addEventListener('keydown', (e) => {
    if (!e.isTrusted || e.isComposing || e.ctrlKey || e.metaKey || e.altKey || e.shiftKey) return
    if (e.key !== ' ' && e.key !== 'Enter') return
    e.preventDefault()
    if (!e.repeat && !owner) press(e.key)
  })
  window.addEventListener('keyup', (e) => { if (e.key === owner) release() })
  window.addEventListener('keydown', (e) => { if (e.key === 'Escape') release() })
  button.addEventListener('blur', release)
  window.addEventListener('blur', release)
  window.addEventListener('pagehide', release)
  document.addEventListener('visibilitychange', () => { if (document.hidden) release() })
  return release
}

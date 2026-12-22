import { $ } from './layout.js'

export const phoneForm = () => `<div class="group" id="phone-panel">
  <div class="panel-head"><h2>Phone companion</h2><span class="hint" id="phone-status" role="status">Off</span></div>
  <p class="hint">Request a visible button by name. Review every click here in Safety mode. Requires desktop access and a private connection. Your phone sees only request status.</p>
  <div id="phone-setup" hidden>
    <p class="hint">With Tailscale on both devices, run this in a terminal on this computer. Open the private HTTPS address it prints on your phone.</p>
    <code id="phone-command"></code>
    <div class="button-row"><button type="button" class="quiet" id="phone-reveal">Show code</button><code id="phone-code"></code></div>
    <p class="hint">Pair within five minutes. Keep the code private. Only use Tailscale Serve.</p>
  </div>
  <p class="hint" id="phone-end" hidden>Leave the phone page open. Press Ctrl+C in the terminal when done to close the private link.</p>
  <div id="phone-cleanup" hidden>
    <p class="hint" role="status">Session ended. If you started Tailscale Serve, press Ctrl+C in that terminal to close the private link.</p>
    <button type="button" class="quiet" id="phone-dismiss">Dismiss</button>
  </div>
  <div class="button-row"><button type="button" class="soft" id="phone-toggle">Pair phone</button></div>
</div>`

export function phonePanel({ send, protect, notify }) {
  const toggle = $('#phone-toggle')
  const reveal = $('#phone-reveal')
  const code = $('#phone-code')
  const cleanup = $('#phone-cleanup')
  $('#phone-dismiss').onclick = () => { cleanup.hidden = true }
  let active = false,
    revision = 0,
    timer,
    mask,
    showing = false
  function conceal() {
    clearTimeout(mask)
    showing = false
    code.textContent = ''
    reveal.textContent = 'Show code'
  }
  async function sync(action = 'status') {
    const version = ++revision
    clearTimeout(timer)
    try {
      const data = await send('phone', { action })
      if (version !== revision) return
      const ended = active && !data.active
      active = data.active
      toggle.textContent = active ? 'End session' : 'Pair phone'
      $('#phone-status').textContent = !active
        ? 'Off'
        : data.paired
          ? 'Paired'
          : 'Waiting for phone'
      $('#phone-setup').hidden = !active || data.paired
      $('#phone-end').hidden = !active
      $('#phone-command').textContent =
        active && !data.paired ? 'tailscale serve --https=8743 http://127.0.0.1:' + data.port : ''
      if (!active || data.paired) conceal()
      if (showing && data.code && !document.hidden) {
        code.textContent = data.code.match(/.{4}/g).join(' ')
        reveal.textContent = 'Hide code'
        mask = setTimeout(conceal, 30000)
      }
      if (active) cleanup.hidden = true
      if (ended) {
        cleanup.hidden = false
        notify('Session ended. Stop Tailscale Serve with Ctrl+C.')
      }
    } finally {
      if (version === revision && active)
        timer = setTimeout(() => sync().catch((error) => notify(error, true)), 2000)
    }
  }
  toggle.onclick = (e) => {
    if (!e.isTrusted) return
    conceal()
    protect(toggle, () => sync(active ? 'stop' : 'start'))
  }
  reveal.onclick = (e) => {
    if (!e.isTrusted) return
    if (showing) return conceal()
    showing = true
    protect(reveal, () => sync('show'))
  }
  window.addEventListener('blur', conceal)
  window.addEventListener('pagehide', conceal)
  document.addEventListener('visibilitychange', conceal)
  return { sync, conceal }
}

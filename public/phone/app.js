import { $, all } from '../dom.js'
import { startTheme } from '../theme.js'

startTheme()
const messages = {
  ready: 'Connected',
  running: 'Checking the active window…',
  review: 'Waiting for approval on your computer',
  finished: 'Button changed. Check your computer.',
  stopped: 'Stopped. Check for any previous input.',
  check: 'Could not confirm a change. Check your computer before retrying.',
}
// Pairing lives only in this page. Mutations never retry automatically.
let lastSeen, poll
let token = '',
  sequence = 0,
  timer,
  pending = false,
  closed = false
function closeSession() {
  closed = true
  token = ''
  clearTimeout(timer)
  $('#label').value = $('#code').value = $('#error').textContent = ''
  $('#pair').hidden = $('#remote').hidden = true
  $('#closed').hidden = false
}
async function call(action, data = {}) {
  if (closed) return
  const signal = new AbortController()
  if (action === 'status') poll = signal
  const timeout = setTimeout(() => signal.abort(), 6000)
  try {
    const headers = { 'Content-Type': 'application/json' }
    if (token) headers.Authorization = 'Bearer ' + token
    const response = await fetch('/api', {
      method: 'POST',
      headers,
      credentials: 'omit',
      redirect: 'error',
      body: JSON.stringify({ action, ...data }),
      signal: signal.signal,
    })
    if (action === 'status' && signal !== poll) return
    if (action === 'disconnect' || closed) return closeSession()
    if (response.status === 410 || (token && response.status === 401)) return closeSession()
    if (!response.ok) {
      if (response.status >= 500 || action === 'status') throw Error('Connection lost')
      $('#error').textContent =
        action === 'pair'
          ? 'Check the code or start a new pairing on your computer.'
          : response.status === 429
            ? 'Session limit reached. Disconnect and pair again.'
            : response.status === 409
              ? 'Request changed. Check its status before trying again.'
              : action === 'click' && response.status === 400
                ? 'Use a short button name with letters, numbers and spaces.'
                : 'Request failed. Check your computer before retrying.'
      return
    }
    const result = await response.json()
    if (closed || (action === 'status' && signal !== poll)) return
    lastSeen = Date.now()
    if (action === 'pair') {
      token = result.token
      $('#code').value = ''
      $('#pair').hidden = true
      $('#remote').hidden = false
      return
    }
    sequence = result.sequence
    pending = ['running', 'review'].includes(result.phase)
    $('#send').hidden = pending
    $('#stop').hidden = !pending
    $('#label').disabled = pending
    const message = messages[result.phase]
    if ($('#status').textContent !== message) $('#status').textContent = message
  } catch {
    if (action === 'status' && signal !== poll) return
    if (closed || action === 'disconnect' || (token && Date.now() - lastSeen >= 30000))
      return closeSession()
    if (!token) $('#error').textContent = 'Connection lost. Check the private link on your computer.'
    else {
      $('#error').textContent = ''
      $('#status').textContent = 'Connection lost. Checking status…'
      $('#send').hidden = true
    }
  } finally {
    clearTimeout(timeout)
  }
}
let busy = false
async function run(action, data) {
  if (busy || closed) return
  clearTimeout(timer)
  if (action !== 'status') {
    busy = true
    poll?.abort()
    poll = null
    $('#error').textContent = ''
    for (const b of all('button')) b.disabled = true
  }
  try {
    await call(action, data)
  } finally {
    if (action !== 'status') {
      busy = false
      for (const b of all('button')) b.disabled = false
    }
    if (token && !busy) {
      clearTimeout(timer)
      timer = setTimeout(() => run('status'), 1200)
    }
  }
}
$('#login').onsubmit = (e) => {
  e.preventDefault()
  run('pair', { code: $('#code').value.replaceAll(' ', '').toUpperCase() })
}
$('#request').onsubmit = (e) => {
  e.preventDefault()
  if (!pending && !$('#send').hidden) run('click', { sequence, label: $('#label').value.trim() })
}
$('#stop').onclick = () => run('stop', { sequence })
$('#end').onclick = () => run('disconnect')
window.addEventListener('pagehide', () => {
  if (token)
    fetch('/api', {
      method: 'POST',
      credentials: 'omit',
      redirect: 'error',
      keepalive: true,
      headers: { 'Content-Type': 'application/json', Authorization: 'Bearer ' + token },
      body: JSON.stringify({ action: 'disconnect' }),
    }).catch(() => {})
  closeSession()
})

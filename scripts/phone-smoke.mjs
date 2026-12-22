// Run through the isolated Rust test fixture in tests/loop/phone.rs.
import { chromium, webkit } from 'playwright'
import assert from 'node:assert/strict'
import { join } from 'node:path'
const engine = process.argv[2]
const url = process.env.HOVER_TEST_URL
assert.match(url, /^http:\/\/127\.0\.0\.1:\d+$/)
const browsers = { chromium, webkit }
const browser = await browsers[engine].launch()
const scheme = engine === 'webkit' ? 'light' : 'dark'
try {
  const page = await browser.newPage({
    viewport: { width: engine === 'webkit' ? 390 : 360, height: 800 },
    isMobile: true,
    hasTouch: true,
    colorScheme: scheme,
  })
  page.setDefaultTimeout(8000)
  const errors = []
  page.on('pageerror', (e) => errors.push(e.message))
  page.on('request', (req) => {
    if (new URL(req.url()).origin !== url) errors.push('External request')
  })
  const res = await page.goto(url)
  assert.match(res.headers()['content-security-policy'], /frame-ancestors 'none'/)
  assert.equal(res.headers()['cache-control'], 'no-store')
  await page.waitForFunction((mode) => document.documentElement.dataset.theme === mode, scheme)
  const assets = await page.evaluate(async () => {
    await document.fonts.ready
    const heading = document.querySelector('h1')
    return {
      heading: getComputedStyle(heading).fontFamily,
      loaded: document.fonts.check('470 36px Newsreader'),
      brand: document.querySelector('header img').naturalWidth,
    }
  })
  assert.match(assets.heading, /Newsreader/)
  assert.ok(assets.loaded && assets.brand)
  assert.equal(await page.getByText('Font licenses').getAttribute('target'), '_blank')
  const licenses = await page.request.get(url + '/fonts.txt')
  assert.match(await licenses.text(), /SIL Open Font License/)
  assert.equal((await page.request.get(url + '/index.html')).status(), 404)
  assert.equal((await page.request.get(url + '/input-worklet.js')).status(), 404)
  const snap = async (name) => {
    assert.equal(
      await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      true,
    )
    if (process.env.HOVER_TEST_SHOTS)
      await page.screenshot({
        path: join(process.env.HOVER_TEST_SHOTS, engine + '-' + name + '.png'),
      })
  }
  await snap('pair')
  await page.emulateMedia({ colorScheme: scheme === 'dark' ? 'light' : 'dark' })
  await page.waitForFunction((mode) => document.documentElement.dataset.theme !== mode, scheme)
  await page.emulateMedia({ colorScheme: scheme })
  await page.waitForFunction((mode) => document.documentElement.dataset.theme === mode, scheme)
  await page.fill('#code', process.env.HOVER_TEST_CODE)
  await page.tap('#login button')
  await page.waitForSelector('#label')
  assert.equal(await page.inputValue('#code'), '')
  // Simulate a reverse proxy losing the desktop. Never retry a click.
  let offline = true
  await page.route('**/api', (route) =>
    offline && route.request().postDataJSON().action === 'status'
      ? route.fulfill({ status: 502, body: 'Bad gateway' })
      : route.continue(),
  )
  await page.getByText('Connection lost.', { exact: false }).waitFor()
  assert(await page.isHidden('#send'))
  assert.equal(await page.textContent('#error'), '')
  offline = false
  await page.getByText('Connected', { exact: true }).waitFor()
  await page.fill('#label', 'Refresh Metrics')
  await page.tap('#send')
  await page.getByText('Waiting for approval on your computer').waitFor()
  await snap('review')
  assert.equal(await page.evaluate(() => localStorage.length + sessionStorage.length), 0)
  await page.tap('#stop')
  await page.getByText('Stopped.', { exact: false }).waitFor()
  // Advance the clock in a separate fixture so the real disconnect below
  // still exercises the server's cancellation path.
  const expired = await browser.newPage()
  await expired.route('**/api', (route) =>
    route.request().postDataJSON().action === 'pair'
      ? route.fulfill({ json: { token: 'fixture' } })
      : route.fulfill({ status: 502, body: 'Bad gateway' }),
  )
  await expired.clock.setFixedTime(new Date('2026-01-01T00:00:00Z'))
  await expired.goto(url)
  await expired.fill('#code', '000000000000')
  await expired.click('#login button')
  await expired.waitForSelector('#remote')
  await expired.clock.setFixedTime(new Date('2026-01-01T00:00:31Z'))
  await expired.waitForSelector('#closed', { timeout: 6000 })
  await expired.close()
  await page.tap('#end')
  await page.getByText('Session ended').waitFor()
  assert.deepEqual(errors, [])
} finally {
  await browser.close()
}

import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import { resolveTheme } from '../public/theme.js'

const tokyo = {
  name: 'Tokyo Night',
  dark: true,
  low_contrast: null,
  colors: {
    background: '#1a1b26',
    foreground: '#c0caf5',
    accent: '#7aa2f7',
    red: '#f7768e',
    green: '#9ece6a',
    yellow: '#e9c47e',
    orange: '#ff8b4d',
    magenta: '#b7a1ff',
    cyan: '#5ccff8',
  },
}

test('Fixed choices override the OS and system appearance tracks it', () => {
  assert.deepEqual(resolveTheme({ theme: 'dark' }, false), { mode: 'dark', colors: {} })
  assert.deepEqual(resolveTheme({ theme: 'light' }, true), { mode: 'light', colors: {} })
  assert.equal(resolveTheme({ theme: 'system' }, true).mode, 'dark')
  assert.equal(resolveTheme({ theme: 'system' }, false).mode, 'light')
  assert.equal(resolveTheme(undefined, true).mode, 'dark')
})

test('Only a chosen Omarchy theme applies its palette', () => {
  assert.deepEqual(resolveTheme({ theme: 'omarchy', omarchy: tokyo }, false), { mode: 'dark', colors: tokyo.colors })
  assert.deepEqual(resolveTheme({ theme: 'light', omarchy: tokyo }, false), { mode: 'light', colors: {} })
  const light = { ...tokyo, dark: false }
  assert.equal(resolveTheme({ theme: 'omarchy', omarchy: light }, true).mode, 'light')
})

test('A low contrast Omarchy palette uses the matching built-in palette', () => {
  const dim = { ...tokyo, colors: null, low_contrast: 'approval text' }
  assert.deepEqual(resolveTheme({ theme: 'omarchy', omarchy: dim }, false), { mode: 'dark', colors: {} })
  const pale = { ...dim, dark: false }
  assert.deepEqual(resolveTheme({ theme: 'omarchy', omarchy: pale }, true), { mode: 'light', colors: {} })
})

test('A missing or malformed Omarchy palette changes no colours', () => {
  assert.deepEqual(resolveTheme({ theme: 'omarchy', omarchy: null }, true), { mode: 'dark', colors: {} })
  for (const bad of ['red;}', 'url(x)', '#fff', undefined]) {
    const broken = { ...tokyo, colors: { ...tokyo.colors, cyan: bad } }
    assert.deepEqual(resolveTheme({ theme: 'omarchy', omarchy: broken }), { mode: 'dark', colors: {} })
  }
})

test('Interface colours are drawn from the theme roles', async () => {
  const css = (await Promise.all(['theme.css', 'app.css', 'phone/style.css'].map(
    (name) => readFile(new URL('../public/' + name, import.meta.url), 'utf8'),
  ))).join('\n')
  const themed = css.replace(/:root(\[data-theme='dark'\])? \{[^}]*--theme-scheme[^}]*\}/g, '')
  const fixed = /\.iris|voice-channel|voice-output|\.resting|\.rest-fold/
  const literals = []
  for (const [, selector, body] of themed.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (fixed.test(selector)) continue
    for (const [decl] of body.matchAll(/[-\w]+\s*:[^;]*/g))
      if (!/^\s*(-webkit-)?mask/.test(decl) && /#[0-9a-f]{3,8}\b|\brgba?\(|(?<![-\w])(white|black)(?![-\w])/i.test(decl))
        literals.push(selector.trim() + ' ' + decl.trim())
  }
  assert.deepEqual(literals, [])
})

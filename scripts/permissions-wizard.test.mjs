import test from 'node:test'
import assert from 'node:assert/strict'
import { readFile } from 'node:fs/promises'
import {
  WIZARD_STEPS,
  stepIndexForKey,
  stepStatus,
  stepActionMeta,
  findNextMissingIndex,
  permissionSummary,
  computeAutoAdvance,
  shouldOfferWizardOnLaunch,
  permissionsWizardHtml,
} from '../public/permissions-wizard.js'
import { firstMissingPermission } from '../public/access.js'
import { consoleView } from '../public/layout.js'

test('Wizard defines the 5 macOS permissions in priority order with expected helpers', () => {
  assert.deepEqual(
    WIZARD_STEPS.map((s) => s.key),
    ['accessibility', 'monitor', 'capture', 'microphone', 'camera'],
  )
  assert.equal(WIZARD_STEPS[0].staleHelper, true)
  assert.equal(WIZARD_STEPS[1].staleHelper, true)
  assert.equal(WIZARD_STEPS[2].staleHelper, false)
  assert.equal(WIZARD_STEPS[2].featureToggles, true)
  assert.equal(WIZARD_STEPS[3].nativePrompt, true)
  assert.equal(WIZARD_STEPS[4].nativePrompt, true)
  assert.equal(stepIndexForKey('input'), 1)
  assert.equal(stepIndexForKey('monitor'), 1)
  assert.equal(stepIndexForKey('camera'), 4)
  assert.equal(stepIndexForKey('unknown'), -1)
})

test('permissionSummary and stepStatus track granted, reconnecting, and missing states', () => {
  const empty = permissionSummary({})
  assert.equal(empty.readyCount, 0)
  assert.equal(empty.totalCount, 5)
  assert.equal(empty.allReady, false)
  assert.equal(empty.desktopReady, false)
  assert.equal(empty.firstMissingIndex, 0)
  assert.equal(empty.percent, 0)

  const partial = {
    accessibility: true,
    monitor: false,
    monitor_allowed: true,
    capture: true,
    microphone: true,
    camera: false,
  }
  assert.equal(stepStatus('accessibility', partial), 'granted')
  assert.equal(stepStatus('monitor', partial), 'reconnecting')
  assert.equal(stepStatus('camera', partial), 'missing')

  const pSum = permissionSummary(partial)
  assert.equal(pSum.readyCount, 3)
  assert.equal(pSum.firstMissingIndex, 1)
  assert.equal(pSum.percent, 60)
  assert.equal(pSum.allReady, false)
  assert.equal(pSum.desktopReady, false)

  const full = permissionSummary({
    accessibility: true,
    monitor: true,
    capture: true,
    microphone: true,
    camera: true,
  })
  assert.equal(full.readyCount, 5)
  assert.equal(full.allReady, true)
  assert.equal(full.desktopReady, true)
  assert.equal(full.firstMissingIndex, -1)
  assert.equal(full.percent, 100)
})

test('Microphone and Camera CTAs adapt to not_determined vs denied/restricted vs authorized', () => {
  const micStep = WIZARD_STEPS[3]
  const camStep = WIZARD_STEPS[4]

  const micUndetermined = stepActionMeta(micStep, { microphone: false, microphone_status: 'not_determined' })
  assert.equal(micUndetermined.label, 'Allow Microphone')
  assert.equal(micUndetermined.iconName, 'microphone')
  assert.equal(micUndetermined.variant, 'primary')

  const micDenied = stepActionMeta(micStep, { microphone: false, microphone_status: 'denied' })
  assert.equal(micDenied.label, 'Open Microphone Settings')
  assert.equal(micDenied.iconName, 'arrow-square-out')
  assert.match(micDenied.hint, /Previously denied/)

  const camRestricted = stepActionMeta(camStep, { camera: false, camera_status: 'restricted' })
  assert.equal(camRestricted.label, 'Open Camera Settings')

  const camGranted = stepActionMeta(camStep, { camera: true, camera_status: 'authorized' })
  assert.equal(camGranted.variant, 'soft')
  assert.equal(camGranted.directSettings, true)
})

test('computeAutoAdvance advances to the next ungranted step and respects manual selection', () => {
  // Step 0 (accessibility) flips false -> true; step 1 (monitor) is missing -> auto-advance to 1.
  const t1 = computeAutoAdvance({
    prevPermissions: { accessibility: false, monitor: false, capture: false, microphone: false, camera: false },
    nextPermissions: { accessibility: true, monitor: false, capture: false, microphone: false, camera: false },
    currentIndex: 0,
    manualSelection: false,
    completed: false,
  })
  assert.equal(t1.flippedKey, 'accessibility')
  assert.equal(t1.shouldAdvance, true)
  assert.equal(t1.nextIndex, 1)
  assert.equal(t1.shouldCelebrate, false)

  // Wraps around when later steps are granted and an earlier step is still missing.
  const tWrap = computeAutoAdvance({
    prevPermissions: { accessibility: false, monitor: true, capture: true, microphone: true, camera: false },
    nextPermissions: { accessibility: false, monitor: true, capture: true, microphone: true, camera: true },
    currentIndex: 4,
    manualSelection: false,
    completed: false,
  })
  assert.equal(tWrap.flippedKey, 'camera')
  assert.equal(tWrap.shouldAdvance, true)
  assert.equal(tWrap.nextIndex, 0)
  assert.equal(findNextMissingIndex({ accessibility: false, monitor: true, capture: true, microphone: true, camera: true }, 4), 0)

  // Manual step selection still flags flippedKey without auto-advancing away.
  const tManual = computeAutoAdvance({
    prevPermissions: { accessibility: false, monitor: false, capture: false, microphone: false, camera: false },
    nextPermissions: { accessibility: false, monitor: false, capture: true, microphone: false, camera: false },
    currentIndex: 2,
    manualSelection: true,
    completed: false,
  })
  assert.equal(tManual.flippedKey, 'capture')
  assert.equal(tManual.shouldAdvance, false)
  assert.equal(tManual.nextIndex, 2)

  // Granting the 5th and final permission triggers celebratory completion.
  const tDone = computeAutoAdvance({
    prevPermissions: { accessibility: true, monitor: true, capture: true, microphone: true, camera: false },
    nextPermissions: { accessibility: true, monitor: true, capture: true, microphone: true, camera: true },
    currentIndex: 4,
    manualSelection: false,
    completed: false,
  })
  assert.equal(tDone.flippedKey, 'camera')
  assert.equal(tDone.shouldCelebrate, true)
  assert.equal(tDone.completed, true)
})

test('shouldOfferWizardOnLaunch opens only on console when core permissions are missing and not dismissed', () => {
  assert.equal(
    shouldOfferWizardOnLaunch({
      surface: 'console',
      smoke: false,
      prefs: { onboarded: false },
      permissions: { accessibility: false, monitor: true },
      dismissedThisSession: false,
    }),
    true,
  )
  assert.equal(
    shouldOfferWizardOnLaunch({
      surface: 'console',
      smoke: false,
      prefs: { onboarded: true },
      permissions: { accessibility: true, monitor: false },
      dismissedThisSession: false,
    }),
    true,
  )
  assert.equal(
    shouldOfferWizardOnLaunch({
      surface: 'console',
      smoke: false,
      prefs: { onboarded: true },
      permissions: { accessibility: false, monitor: false },
      dismissedThisSession: true,
    }),
    false,
  )
  assert.equal(
    shouldOfferWizardOnLaunch({
      surface: 'console',
      smoke: true,
      prefs: { onboarded: false },
      permissions: { accessibility: false, monitor: false },
      dismissedThisSession: false,
    }),
    false,
  )
  assert.equal(
    shouldOfferWizardOnLaunch({
      surface: 'widget',
      smoke: false,
      prefs: { onboarded: false },
      permissions: { accessibility: false, monitor: false },
      dismissedThisSession: false,
    }),
    false,
  )
  assert.equal(
    shouldOfferWizardOnLaunch({
      surface: 'console',
      smoke: false,
      prefs: { onboarded: false },
      permissions: { accessibility: true, monitor: true, capture: true, microphone: false, camera: false },
      dismissedThisSession: false,
    }),
    false,
  )
})

test('firstMissingPermission prioritizes issue-specific permission then required desktop steps', () => {
  assert.equal(
    firstMissingPermission({ permissions: { accessibility: true, monitor: true, camera: false }, prefs: { screen: true } }, 'Camera access required'),
    'camera',
  )
  assert.equal(
    firstMissingPermission({ permissions: { accessibility: false, monitor: true }, prefs: { screen: true } }, ''),
    'accessibility',
  )
  assert.equal(
    firstMissingPermission({ permissions: { accessibility: true, monitor: true, capture: false }, prefs: { screen: true } }, ''),
    'capture',
  )
  assert.equal(
    firstMissingPermission({ permissions: { accessibility: true, monitor: true, capture: true, microphone: true, camera: true }, prefs: { screen: true } }, ''),
    '',
  )
})

test('Wizard dialog markup and Console layout include required controls and accessibility landmarks', async () => {
  const html = permissionsWizardHtml()
  assert.match(html, /id="permissions-wizard"/)
  assert.match(html, /Set up Hover permissions/)
  assert.match(html, /role="progressbar"/)
  assert.match(html, /role="tablist"/)
  assert.equal((html.match(/data-pw-step="/g) || []).length, 5)
  assert.match(html, /data-pw-action="back"/)
  assert.match(html, /data-pw-action="next"/)
  assert.match(html, /data-pw-action="close"/)
  assert.match(html, /data-pw-action="done"/)

  const view = consoleView()
  assert.match(view, /id="permissions-wizard"/)
  assert.match(view, /data-action="open-permissions-wizard"/)

  // Verify no raw color-mix(...) appears in any color: property we added in app.css
  const css = await readFile(new URL('../public/app.css', import.meta.url), 'utf8')
  const wizardSection = css.slice(css.indexOf('Guided macOS Permissions Walkthrough'))
  assert(wizardSection.length > 500, 'Expected wizard CSS section in public/app.css')
  for (const match of wizardSection.matchAll(/(?:^|[;{\s])color\s*:([^;}]+)/g)) {
    assert(!match[1].includes('color-mix('), 'Forbidden color-mix() in text color: ' + match[0])
  }
})

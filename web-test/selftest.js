/*
 * Microphone Utilities v1.2.3 preview self-test harness (v1.2.0 design baseline).
 *
 * Runs real preview code (app.js + views-extra.js + isolation-sim.js) against
 * the live DOM in tests.html. Each entry is one assertion-style check; several
 * checks contain more than one assert() call. Use tests.html?autorun=1 to run
 * automatically, or call window.MUSelfTest.runAll().
 */
(function () {
  'use strict';

  const P = window.MUPreview;
  const S = P.MUSim;
  const tests = [];
  let currentGroup = '';
  let assertCount = 0;

  function group(name) {
    currentGroup = name;
  }

  function test(name, fn) {
    tests.push({ group: currentGroup, name, fn });
  }

  function fail(msg) {
    throw new Error(msg || 'assertion failed');
  }

  function assert(cond, msg) {
    assertCount += 1;
    if (!cond) fail(msg || 'expected truthy value');
    return true;
  }

  function eq(actual, expected, msg) {
    assertCount += 1;
    if (actual !== expected) fail(`${msg || 'not equal'}: got ${JSON.stringify(actual)}, expected ${JSON.stringify(expected)}`);
    return true;
  }

  function near(actual, expected, tol, msg) {
    assertCount += 1;
    if (!(Math.abs(actual - expected) <= tol)) fail(`${msg || 'not near'}: got ${actual}, expected ${expected} ± ${tol}`);
    return true;
  }

  function includes(haystack, needle, msg) {
    assertCount += 1;
    if (String(haystack).indexOf(needle) === -1) fail(`${msg || 'missing text'}: ${JSON.stringify(needle)} not in ${JSON.stringify(String(haystack).slice(0, 180))}`);
    return true;
  }

  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const page = () => document.getElementById('page');
  const reset = (search) => P.resetPreviewState(search || '');
  const go = (id) => {
    P.state.tab = id;
    P.render();
    return page();
  };
  const click = (sel) => {
    const el = document.querySelector(sel);
    if (!el) fail(`missing element ${sel}`);
    el.click();
    return el;
  };
  const fireChange = (el, value) => {
    el.value = value;
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };
  const fireInput = (el, value) => {
    el.value = value;
    el.dispatchEvent(new Event('input', { bubbles: true }));
  };
  const fireKey = (key, opts) => {
    document.dispatchEvent(new KeyboardEvent('keydown', Object.assign({ key, bubbles: true, cancelable: true }, opts || {})));
  };
  const uninstall = (id) => {
    go('features');
    const btn = document.querySelector(`[data-feature="${id}"]`);
    if (!btn) fail(`feature button ${id} not found`);
    btn.click();
  };
  const labProfileA = () => S.enrollProfile('A');
  const labProfileB = () => S.enrollProfile('B');

  /* ================================================================
   * 1. Pure helpers and color math
   * ================================================================ */
  group('Helpers and color math');

  test('normHex expands 3-digit hex', () => eq(P.normHex('#abc'), '#aabbcc'));
  test('normHex lowercases 6-digit hex', () => eq(P.normHex('ABCDEF'), '#abcdef'));
  test('normHex trims and strips #', () => eq(P.normHex('  #0D9488 '), '#0d9488'));
  test('normHex rejects words', () => eq(P.normHex('teal'), null));
  test('normHex rejects 5-digit hex', () => eq(P.normHex('#12345'), null));
  test('normHex rejects 8-digit hex', () => eq(P.normHex('#11223344'), null));
  test('hexRgb parses channels', () => eq(P.hexRgb('#ff8000').join(','), '255,128,0'));
  test('rgbHex clamps and rounds channels', () => eq(P.rgbHex(300, -5, 127.6), '#ff0080'));
  test('mixHex blends to midpoint', () => eq(P.mixHex('#000000', '#ffffff', 0.5), '#808080'));
  test('mixHex clamps t above 1', () => eq(P.mixHex('#000000', '#ffffff', 2), '#ffffff'));
  test('mixHex clamps t below 0', () => eq(P.mixHex('#123456', '#ffffff', -1), '#123456'));
  test('rgba formats alpha', () => eq(P.rgba('#ff0000', 0.5), 'rgba(255, 0, 0, 0.5)'));
  test('contrast white on black is 21', () => near(P.contrast('#ffffff', '#000000'), 21, 0.01));
  test('contrast same color is 1', () => near(P.contrast('#4f46e5', '#4f46e5'), 1, 0.0001));
  test('relLum of white is 1', () => near(P.relLum('#ffffff'), 1, 0.001));
  test('ensureContrast fixes low contrast color', () => {
    const out = P.ensureContrast('#fef08a', '#ffffff', 4.5);
    assert(P.contrast(out, '#ffffff') >= 4.5, `contrast ${P.contrast(out, '#ffffff')}`);
  });
  test('ensureContrast leaves accessible color unchanged', () => eq(P.ensureContrast('#4f46e5', '#ffffff', 4.5), '#4f46e5'));
  test('ensureContrastAll works on every surface', () => {
    const surfaces = ['#f5f6fa', '#ffffff', '#f7f8fc'];
    const out = P.ensureContrastAll('#fde047', surfaces, 4.5);
    assert(surfaces.every((s) => P.contrast(out, s) >= 4.5), `out=${out}`);
  });
  test('constrainSurface lightens near-black for light theme', () => {
    assert(P.relLum(P.constrainSurface('#000000', false)) >= 0.2);
  });
  test('constrainSurface darkens near-white for dark theme', () => {
    assert(P.relLum(P.constrainSurface('#ffffff', true)) <= 0.16);
  });
  test('bestOn black returns white', () => eq(P.bestOn('#000000'), '#ffffff'));
  test('bestOn white returns black', () => eq(P.bestOn('#ffffff'), '#000000'));
  test('bestOn mid yellow picks black', () => eq(P.bestOn('#facc15'), '#000000'));
  test('accentVars keeps accent readable on surfaces', () => {
    const v = P.accentVars('#fde047', '#f5f6fa', '#ffffff', false, '#ffffff');
    assert(P.contrast(v['--accent'], '#f5f6fa') >= 4.5);
    assert(P.contrast(v['--accent'], '#ffffff') >= 4.5);
  });
  test('monochromeVars dark uses grayscale accent', () => {
    const v = P.monochromeVars(true);
    const [r, g, b] = P.hexRgb(v['--accent']);
    assert(r === g && g === b, `accent ${v['--accent']}`);
    eq(v['--on-accent'], '#111111');
  });
  test('monochromeVars light uses light surfaces', () => eq(P.monochromeVars(false)['--bg'], '#f4f4f4'));
  test('resolveIconColor app follows accent', () => {
    reset();
    P.state.accent = '#4f46e5';
    P.state.iconAccent = 'app';
    eq(P.resolveIconColor(), '#4f46e5');
  });
  test('resolveIconColor windows follows Windows accent', () => {
    reset();
    P.state.iconAccent = 'windows';
    eq(P.resolveIconColor(), P.state.windowsAccent);
  });
  test('resolveIconColor monochrome is #111111', () => {
    reset();
    P.state.iconAccent = 'monochrome';
    eq(P.resolveIconColor(), '#111111');
  });
  test('resolveIconColor custom normalizes hex', () => {
    reset();
    P.state.iconAccent = 'ABC';
    eq(P.resolveIconColor(), '#aabbcc');
  });
  test('esc escapes HTML special characters', () => {
    eq(P.esc('<a href="x">&\'</a>'), '&lt;a href=&quot;x&quot;&gt;&amp;&#39;&lt;/a&gt;');
  });

  /* ================================================================
   * 2. Version and catalog
   * ================================================================ */
  group('Version and catalog');

  test('APP_VERSION is 1.2.3', () => eq(P.APP_VERSION, '1.2.3'));
  test('NEXT_VERSION is 1.2.4', () => eq(P.NEXT_VERSION, '1.2.4'));
  test('title bar version pill shows v1.2.3', () => {
    reset();
    eq(document.querySelector('.version-pill').textContent, 'v1.2.3');
  });
  test('document title shows v1.2.3', () => {
    reset();
    includes(document.title, 'v1.2.3');
  });
  test('TABS has eight pages', () => eq(P.TABS.length, 8));
  test('TABS includes isolation and diagnostics', () => {
    assert(P.TABS.some((t) => t.id === 'isolation'));
    assert(P.TABS.some((t) => t.id === 'diagnostics'));
  });
  test('first six TABS keep the legacy shortcut order', () => {
    eq(P.TABS.slice(0, 6).map((t) => t.id).join(','), 'home,calibration,features,updates,recommendations,settings');
  });
  test('TABS ids are unique', () => eq(new Set(P.TABS.map((t) => t.id)).size, 8));
  test('FEATURES has 14 modules', () => eq(P.FEATURES.length, 14));
  test('voice-isolation is core and installed', () => {
    const f = P.FEATURES.find((x) => x.id === 'voice-isolation');
    assert(f && f.core && f.installed);
  });
  test('voice-isolation description mentions schema v3', () => includes(P.FEATURES[0].desc, 'Schema v3'));
  test('FEATURES ids are unique', () => eq(new Set(P.FEATURES.map((f) => f.id)).size, 14));
  test('Spanish nav labels cover new pages', () => {
    includes(P.NAV_LABELS.es.isolation, 'Laboratorio');
    includes(P.NAV_LABELS.es.diagnostics, 'Diagnóstico');
  });
  test('German nav labels cover new pages', () => {
    includes(P.NAV_LABELS.de.isolation, 'Isolationslabor');
    includes(P.NAV_LABELS.de.diagnostics, 'Diagnose');
  });

  /* ================================================================
   * 3. Navigation and shortcuts
   * ================================================================ */
  group('Navigation and shortcuts');

  test('renderNav renders eight nav items', () => {
    reset();
    eq(document.querySelectorAll('.nav-item').length, 8);
  });
  test('clicking Isolation Lab nav switches tab', () => {
    reset();
    click('[data-tab="isolation"]');
    eq(P.state.tab, 'isolation');
  });
  test('clicking Diagnostics nav switches tab', () => {
    reset();
    click('[data-tab="diagnostics"]');
    eq(P.state.tab, 'diagnostics');
  });

  for (const t of [
    ['home', 'Voice processing'],
    ['calibration', 'Calibration'],
    ['features', 'Features'],
    ['updates', 'Updates'],
    ['recommendations', 'Uninstall recommendations'],
    ['settings', 'Settings'],
    ['isolation', 'Isolation Lab'],
    ['diagnostics', 'Diagnostics'],
  ]) {
    test(`tab "${t[0]}" renders heading "${t[1]}"`, () => {
      reset();
      go(t[0]);
      eq(document.querySelector('.page-head h1').textContent, t[1]);
    });
  }

  test('active nav item has aria-current page', () => {
    reset();
    go('diagnostics');
    eq(document.querySelector('[data-tab="diagnostics"]').getAttribute('aria-current'), 'page');
  });
  test('clicking a nav item clears the toast', () => {
    reset();
    P.setToast('hello');
    P.render();
    click('[data-tab="features"]');
    eq(P.state.toast, '');
  });
  test('unknown tab falls back to Home view', () => {
    reset();
    P.state.tab = 'does-not-exist';
    P.render();
    eq(document.querySelector('.page-head h1').textContent, 'Voice processing');
  });

  for (const [num, id] of [['1', 'home'], ['2', 'calibration'], ['3', 'features'], ['4', 'updates'], ['5', 'recommendations'], ['6', 'settings'], ['7', 'isolation'], ['8', 'diagnostics']]) {
    test(`Ctrl+${num} switches to ${id}`, () => {
      reset();
      go('home');
      fireKey(num, { ctrlKey: true });
      eq(P.state.tab, id);
    });
  }

  test('Ctrl+1 is ignored while typing in an input', () => {
    reset();
    go('settings');
    const inputEl = document.createElement('input');
    page().appendChild(inputEl);
    inputEl.dispatchEvent(new KeyboardEvent('keydown', { key: '1', ctrlKey: true, bubbles: true, cancelable: true }));
    eq(P.state.tab, 'settings');
  });
  test('F5 on Home sets Refreshed toast', () => {
    reset();
    go('home');
    fireKey('F5');
    eq(P.state.toast, 'Refreshed.');
  });
  test('F5 on Updates includes the running version', () => {
    reset();
    go('updates');
    fireKey('F5');
    includes(P.state.toast, 'v1.2.3');
  });

  /* ================================================================
   * 4. Home and controls
   * ================================================================ */
  group('Home and controls');

  test('Home has Start enabled and Stop disabled when stopped', () => {
    reset();
    assert(!document.querySelector('[data-action="start"]').disabled);
    assert(document.querySelector('[data-action="stop"]').disabled);
  });
  test('Start button starts the processor', () => {
    reset();
    click('[data-action="start"]');
    eq(P.state.running, true);
  });
  test('Stop button stops the processor', () => {
    reset();
    P.state.running = true;
    P.render();
    click('[data-action="stop"]');
    eq(P.state.running, false);
  });
  test('running Home shows new telemetry stats', () => {
    reset();
    click('[data-action="start"]');
    const stats = Array.from(document.querySelectorAll('.stat-label')).map((e) => e.textContent);
    for (const label of ['Profile score', 'VAD', 'Isolation gain']) assert(stats.includes(label), `missing ${label}`);
  });
  test('running Home shows profile/VAD/isolation chips', () => {
    reset();
    P.state.running = true;
    P.render();
    const chips = Array.from(document.querySelectorAll('.chip')).map((e) => e.textContent).join('|');
    includes(chips, 'Profile 0.91');
    includes(chips, 'VAD 92%');
    includes(chips, 'Isolation -6.3 dB');
  });
  test('uninstalling Live IPC control disables Start and shows a notice', () => {
    reset();
    uninstall('ipc-control');
    go('home');
    assert(document.querySelector('[data-action="start"]').disabled);
    includes(page().textContent, 'Install \'Live IPC control\'');
  });
  test('Bypass toggle flips state and label', () => {
    reset();
    P.state.running = true;
    P.render();
    click('[data-toggle="bypass"]');
    eq(P.state.bypass, true);
    includes(page().textContent, 'Bypass: ON');
  });
  test('Auto-level toggle flips state', () => {
    reset();
    P.state.running = true;
    P.render();
    click('[data-toggle="autoLevel"]');
    eq(P.state.autoLevel, false);
  });
  test('Auto-level toggle is disabled when feature is uninstalled', () => {
    reset();
    uninstall('auto-level');
    P.state.running = true;
    go('home');
    assert(document.querySelector('[data-toggle="autoLevel"]').disabled);
  });
  test('Stereo presence toggle flips state', () => {
    reset();
    P.state.running = true;
    P.render();
    click('[data-toggle="presence"]');
    eq(P.state.presence, false);
  });
  test('This is me label increments me frames', () => {
    reset();
    P.state.running = true;
    P.render();
    const before = P.state.profiles.find((p) => p.name === P.state.activeProfile).me;
    click('[data-action="label-me"]');
    eq(P.state.profiles.find((p) => p.name === P.state.activeProfile).me, before + 1);
  });
  test('Not me label increments not-me frames', () => {
    reset();
    P.state.running = true;
    P.render();
    const before = P.state.profiles.find((p) => p.name === P.state.activeProfile).notMe;
    click('[data-action="label-not-me"]');
    eq(P.state.profiles.find((p) => p.name === P.state.activeProfile).notMe, before + 1);
  });
  test('Refresh device list shows toast', () => {
    reset();
    click('[data-action="refresh"]');
    eq(P.state.toast, 'Device list refreshed.');
  });
  test('Save and apply shows toast', () => {
    reset();
    click('[data-action="save"]');
    eq(P.state.toast, 'Settings saved and applied.');
  });
  test('Voice gain clamps high values to +120 dB', () => {
    reset();
    fireChange(document.querySelector('[data-gain]'), '200 dB');
    eq(P.state.gain, 120);
    eq(document.querySelector('[data-gain]').value, '120.0 dB');
  });
  test('Voice gain clamps low values to -120 dB', () => {
    reset();
    fireChange(document.querySelector('[data-gain]'), '-999');
    eq(P.state.gain, -120);
  });
  test('Voice gain falls back to 0 on invalid text', () => {
    reset();
    P.state.gain = 5;
    P.render();
    fireChange(document.querySelector('[data-gain]'), 'loud');
    eq(P.state.gain, 0);
  });
  test('Isolation slider updates state and value box', () => {
    reset();
    fireInput(document.querySelector('[data-range="isolation"]'), '75');
    eq(P.state.isolation, 0.75);
    eq(document.querySelector('[data-value-for="isolation"]').value, '0.75');
  });
  test('Presence slider updates state', () => {
    reset();
    fireInput(document.querySelector('[data-range="presenceStrength"]'), '30');
    eq(P.state.presenceStrength, 0.3);
  });
  test('Auto-level checkbox updates state', () => {
    reset();
    const box = document.querySelector('[data-check="autoLevel"]');
    box.checked = false;
    box.dispatchEvent(new Event('change', { bubbles: true }));
    eq(P.state.autoLevel, false);
  });
  test('Device selects exist for input and output', () => eq(document.querySelectorAll('#page select').length, 2));
  test('Home profile line shows schema v3 and variance', () => {
    reset();
    const text = page().textContent;
    includes(text, 'Schema v3');
    includes(text, 'variance');
  });
  test('Enroll starts enrollment and disables Start', () => {
    reset();
    click('[data-action="enroll"]');
    eq(P.state.enroll, true);
    includes(page().textContent, 'Recording your voice');
    assert(document.querySelector('[data-action="start"]').disabled);
  });
  test('Cancel enrollment clears state and shows toast', () => {
    reset();
    click('[data-action="enroll"]');
    P.render();
    click('[data-action="enroll-cancel"]');
    eq(P.state.enroll, false);
    eq(P.state.toast, 'Enrollment cancelled.');
  });
  test('Invalid profile name is rejected', () => {
    reset();
    go('calibration');
    fireInput(document.getElementById('profile-name'), 'bad name!');
    click('[data-action="profile-save"]');
    includes(P.state.toast, 'Profile names use letters');
  });
  test('Saving a new profile creates and activates it', () => {
    reset();
    go('calibration');
    fireInput(document.getElementById('profile-name'), 'studio');
    click('[data-action="profile-save"]');
    assert(P.state.profiles.some((p) => p.name === 'studio'));
    eq(P.state.activeProfile, 'studio');
  });
  test('Saving over an existing profile copies current counts', () => {
    reset();
    go('calibration');
    const source = P.state.profiles.find((p) => p.name === P.state.activeProfile);
    source.me = 77;
    fireInput(document.getElementById('profile-name'), 'office');
    click('[data-action="profile-save"]');
    eq(P.state.profiles.find((p) => p.name === 'office').me, 77);
    eq(P.state.activeProfile, 'office');
  });
  test('Enter in profile name field saves the profile', () => {
    reset();
    go('calibration');
    const el = document.getElementById('profile-name');
    fireInput(el, 'desk');
    el.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    assert(P.state.profiles.some((p) => p.name === 'desk'));
  });

  /* ================================================================
   * 5. Calibration
   * ================================================================ */
  group('Calibration and profiles');

  test('Calibration stopped shows the start tip', () => {
    reset();
    go('calibration');
    includes(page().textContent, 'Start the processor on Home');
  });
  test('Calibration running shows live meters', () => {
    reset();
    P.state.running = true;
    go('calibration');
    includes(page().textContent, 'Live calibration');
    assert(document.querySelectorAll('.meter-row').length >= 2);
  });
  test('Calibration running shows profile and pitch stats', () => {
    reset();
    P.state.running = true;
    go('calibration');
    const stats = Array.from(document.querySelectorAll('.stat-label')).map((e) => e.textContent);
    for (const label of ['Pitch', 'Profile']) assert(stats.includes(label));
  });
  test('Calibration ME button labels me', () => {
    reset();
    P.state.running = true;
    go('calibration');
    const before = P.state.profiles.find((p) => p.name === P.state.activeProfile).me;
    click('[data-action="label-me"]');
    eq(P.state.profiles.find((p) => p.name === P.state.activeProfile).me, before + 1);
  });
  test('Calibration NOT ME button labels not-me', () => {
    reset();
    P.state.running = true;
    go('calibration');
    const before = P.state.profiles.find((p) => p.name === P.state.activeProfile).notMe;
    click('[data-action="label-not-me"]');
    eq(P.state.profiles.find((p) => p.name === P.state.activeProfile).notMe, before + 1);
  });
  test('Use profile switches the active profile', () => {
    reset();
    go('calibration');
    click('[data-profile-use="home-desk"]');
    eq(P.state.activeProfile, 'home-desk');
    includes(P.state.toast, 'home-desk');
  });
  test('Active profile shows an Active badge', () => {
    reset();
    go('calibration');
    includes(page().textContent, 'Active');
  });
  test('Profile rows show me and not-me counts', () => {
    reset();
    go('calibration');
    includes(page().textContent, 'me 42 / not-me 18');
  });

  /* ================================================================
   * 6. Features
   * ================================================================ */
  group('Features');

  test('Features page renders 14 cards', () => {
    reset();
    go('features');
    eq(document.querySelectorAll('.feature-card').length, 14);
  });
  test('Uninstall auto-level turns auto-level off', () => {
    reset();
    uninstall('auto-level');
    eq(P.state.autoLevel, false);
  });
  test('Uninstall stereo-presence turns presence off', () => {
    reset();
    uninstall('stereo-presence');
    eq(P.state.presence, false);
  });
  test('Uninstall voice-isolation sets isolation to 0', () => {
    reset();
    uninstall('voice-isolation');
    eq(P.state.isolation, 0);
  });
  test('Uninstall neural-isolation turns mlEnabled off', () => {
    reset();
    uninstall('neural-isolation');
    eq(P.state.mlEnabled, false);
  });
  test('Uninstall neural-vad turns neuralVad off', () => {
    reset();
    uninstall('neural-vad');
    eq(P.state.neuralVad, false);
  });
  test('Uninstall echo-cancellation turns aec off', () => {
    reset();
    uninstall('echo-cancellation');
    eq(P.state.aec, false);
  });
  test('Uninstall loopback-reference turns loopback off', () => {
    reset();
    uninstall('loopback-reference');
    eq(P.state.loopback, false);
  });
  test('Uninstall tray-ui turns closeToTray off', () => {
    reset();
    uninstall('tray-ui');
    eq(P.state.closeToTray, false);
  });
  test('Uninstall autostart resets startup to off', () => {
    reset();
    P.state.startup = 'tray';
    uninstall('autostart');
    eq(P.state.startup, 'off');
  });
  test('Uninstall auto-update clears staged update', () => {
    reset();
    P.state.updateState = 'ready';
    uninstall('auto-update');
    eq(P.state.updateState, 'idle');
  });
  test('Uninstall ipc-control stops the running processor', () => {
    reset();
    P.state.running = true;
    uninstall('ipc-control');
    eq(P.state.running, false);
    includes(P.state.toast, 'processor was stopped');
  });
  test('Uninstall from Recommendations page works too', () => {
    reset();
    go('recommendations');
    click('[data-feature="calibration"]');
    eq(P.state.features.find((f) => f.id === 'calibration').installed, false);
  });
  test('Installing an uninstalled feature flips it back', () => {
    reset();
    uninstall('auto-level');
    go('features');
    click('[data-feature="auto-level"]');
    eq(P.state.features.find((f) => f.id === 'auto-level').installed, true);
  });
  test('Feature button label changes between Uninstall and Install', () => {
    reset();
    uninstall('calibration');
    go('features');
    eq(document.querySelector('[data-feature="calibration"]').textContent.trim(), 'Install');
  });
  test('Neural isolation switch toggles mlEnabled', () => {
    reset();
    go('features');
    click('[data-switch="mlEnabled"]');
    eq(P.state.mlEnabled, false);
    includes(P.state.toast, 'Neural speaker isolation off');
  });
  test('Neural VAD switch toggles neuralVad', () => {
    reset();
    go('features');
    click('[data-switch="neuralVad"]');
    eq(P.state.neuralVad, false);
  });
  test('Echo cancellation switch toggles aec', () => {
    reset();
    go('features');
    click('[data-switch="aec"]');
    eq(P.state.aec, true);
  });
  test('Loopback switch toggles loopback', () => {
    reset();
    go('features');
    click('[data-switch="loopback"]');
    eq(P.state.loopback, true);
  });
  test('AI controls disappear when their feature is uninstalled', () => {
    reset();
    uninstall('neural-isolation');
    go('features');
    eq(document.querySelector('[data-switch="mlEnabled"]'), null);
  });
  test('Uninstalled feature card shows Not installed badge', () => {
    reset();
    uninstall('debug-capture');
    go('features');
    const cards = Array.from(document.querySelectorAll('.feature-card'));
    const card = cards.find((c) => c.textContent.includes('debug-capture'));
    includes(card.textContent, 'Not installed');
  });

  /* ================================================================
   * 7. Updates
   * ================================================================ */
  group('Updates');

  test('Check for updates is enabled by default', () => {
    reset();
    go('updates');
    assert(!document.querySelector('[data-action="check"]').disabled);
  });
  test('Clicking Check enters checking state', () => {
    reset();
    go('updates');
    click('[data-action="check"]');
    eq(P.state.updateState, 'checking');
    includes(document.querySelector('[data-action="check"]').textContent, 'Checking');
  });
  test('finishUpdateCheck stages v1.2.4', () => {
    reset();
    go('updates');
    click('[data-action="check"]');
    eq(P.finishUpdateCheck(), true);
    eq(P.state.updateState, 'ready');
    includes(P.state.updateMessage, 'v1.2.4');
  });
  test('ready state shows Install update now', () => {
    reset();
    go('updates');
    P.beginUpdateCheck();
    P.finishUpdateCheck();
    includes(page().textContent, 'Install update now');
  });
  test('finishUpdateCheck returns false when not checking', () => {
    reset();
    eq(P.finishUpdateCheck(), false);
  });
  test('Install update now enters installing state', () => {
    reset();
    go('updates');
    P.beginUpdateCheck();
    P.finishUpdateCheck();
    click('[data-action="install-now"]');
    eq(P.state.updateState, 'installing');
    includes(page().textContent, 'Installing update');
  });
  test('finishUpdateInstall switches version to 1.2.4', () => {
    reset();
    go('updates');
    P.beginUpdateCheck();
    P.finishUpdateCheck();
    P.beginUpdateInstall();
    eq(P.finishUpdateInstall(), true);
    eq(P.state.updateState, 'done');
    eq(P.state.version, '1.2.4');
    includes(page().textContent, 'Update complete');
  });
  test('finishUpdateInstall returns false when nothing is staged', () => {
    reset();
    eq(P.finishUpdateInstall(), false);
  });
  test('Auto-update switch toggles autoUpdate', () => {
    reset();
    go('updates');
    click('#update-switch');
    eq(P.state.autoUpdate, false);
  });
  test('Update timing choice changes updateMode', () => {
    reset();
    go('updates');
    click('[data-mode="immediate"]');
    eq(P.state.updateMode, 'immediate');
  });
  test('Four update timing choices exist', () => {
    reset();
    go('updates');
    eq(document.querySelectorAll('[data-mode]').length, 4);
  });
  test('Uninstalling auto-update disables check and mode buttons', () => {
    reset();
    uninstall('auto-update');
    go('updates');
    assert(document.querySelector('[data-action="check"]').disabled);
    assert(Array.from(document.querySelectorAll('[data-mode]')).every((b) => b.disabled));
  });
  test('update=ready query param shows staged update', () => {
    reset('?update=ready');
    go('updates');
    eq(P.state.updateState, 'ready');
    includes(page().textContent, 'Install update now');
  });
  test('Default update message names current version', () => {
    reset();
    go('updates');
    includes(page().textContent, 'running v1.2.3');
  });
  test('Updates page shows last checked time', () => {
    reset();
    go('updates');
    includes(page().textContent, 'Last checked:');
  });

  /* ================================================================
   * 8. Recommendations
   * ================================================================ */
  group('Recommendations');

  test('Default recommendations include calibration and offline-processing', () => {
    reset();
    const recs = P.recomputeRecommendations();
    const ids = recs.map((f) => f.id);
    assert(ids.includes('calibration'));
    assert(ids.includes('offline-processing'));
    eq(recs.length, 2);
  });
  test('Recommendations sort by unused days descending', () => {
    reset();
    const recs = P.recomputeRecommendations();
    eq(recs[0].id, 'calibration');
  });
  test('Lowering recDays adds debug-capture', () => {
    reset();
    P.state.recDays = 10;
    eq(P.recomputeRecommendations().length, 3);
  });
  test('Raising recDays above all ages empties recommendations', () => {
    reset();
    P.state.recDays = 365;
    eq(P.recomputeRecommendations().length, 0);
  });
  test('Turning recommendations off returns an empty list', () => {
    reset();
    P.state.recEnabled = false;
    eq(P.recomputeRecommendations().length, 0);
  });
  test('recNever excludes a feature', () => {
    reset();
    P.state.recNever = { calibration: true };
    eq(P.recomputeRecommendations().map((f) => f.id).join(','), 'offline-processing');
  });
  test('Recommendations page lists unused feature cards', () => {
    reset();
    go('recommendations');
    includes(page().textContent, 'Uninstall unused feature: Guided calibration?');
    includes(page().textContent, 'Not used for 61 days.');
  });
  test('Never-recommend checkbox updates state', () => {
    reset();
    go('recommendations');
    const box = document.querySelector('[data-never="calibration"]');
    box.checked = true;
    box.dispatchEvent(new Event('change', { bubbles: true }));
    eq(P.state.recNever.calibration, true);
  });
  test('Rec days input clamps to at least 1', () => {
    reset();
    go('recommendations');
    fireChange(document.querySelector('[data-rec-days]'), '0');
    eq(P.state.recDays, 1);
  });
  test('Rec days input updates state to parsed value', () => {
    reset();
    go('recommendations');
    fireChange(document.querySelector('[data-rec-days]'), '45');
    eq(P.state.recDays, 45);
  });
  test('Turn off recommendations button disables the list', () => {
    reset();
    go('recommendations');
    click('[data-action="rec-off"]');
    eq(P.state.recEnabled, false);
    includes(page().textContent, 'Recommendations are turned off');
  });
  test('Recommendations switch toggles back on', () => {
    reset();
    P.state.recEnabled = false;
    go('recommendations');
    click('#rec-switch');
    eq(P.state.recEnabled, true);
  });

  /* ================================================================
   * 9. Settings, themes, accent, icon, language
   * ================================================================ */
  group('Settings and appearance');

  test('Settings shows five theme cards', () => {
    reset();
    go('settings');
    eq(document.querySelectorAll('.theme-card').length, 5);
  });
  test('Dark theme card sets data-theme dark', () => {
    reset();
    go('settings');
    click('[data-theme-pick="dark"]');
    eq(P.state.themePref, 'dark');
    eq(document.documentElement.dataset.theme, 'dark');
  });
  test('Light theme card sets data-theme light', () => {
    reset();
    go('settings');
    click('[data-theme-pick="light"]');
    eq(document.documentElement.dataset.theme, 'light');
  });
  test('Monochrome theme uses grayscale accent', () => {
    reset();
    go('settings');
    click('[data-theme-pick="monochrome"]');
    eq(P.state.themePref, 'monochrome');
    const accent = document.documentElement.style.getPropertyValue('--accent').trim();
    const rgb = P.hexRgb(accent);
    assert(rgb[0] === rgb[1] && rgb[1] === rgb[2], `accent ${accent}`);
  });
  test('Custom theme shows custom color card', () => {
    reset();
    go('settings');
    click('[data-theme-pick="custom"]');
    includes(page().textContent, 'Custom theme colors');
  });
  test('Dark custom background switches theme to dark', () => {
    reset();
    go('settings');
    click('[data-theme-pick="custom"]');
    fireChange(document.querySelector('[data-hex="customBg"]'), '#101820');
    eq(P.state.customBg, '#101820');
    eq(document.documentElement.dataset.theme, 'dark');
  });
  test('Custom card color updates state', () => {
    reset();
    go('settings');
    P.state.themePref = 'custom';
    P.render();
    fireChange(document.querySelector('[data-hex="customCard"]'), '#223344');
    eq(P.state.customCard, '#223344');
  });
  test('Accent swatch changes the accent', () => {
    reset();
    go('settings');
    click('[data-accent="#0d9488"]');
    eq(P.state.accent, '#0d9488');
  });
  test('Windows accent button sets accent to windows', () => {
    reset();
    go('settings');
    click('.btn[data-accent="windows"]');
    eq(P.state.accent, 'windows');
    includes(P.state.toast, 'Windows accent');
  });
  test('Windows accent swatch uses the Windows accent color', () => {
    reset();
    go('settings');
    const sw = document.querySelector('.swatch[data-accent="windows"]');
    assert(sw);
    includes(sw.getAttribute('style'), P.state.windowsAccent);
  });
  test('Custom accent hex input updates accent', () => {
    reset();
    go('settings');
    fireChange(document.querySelector('[data-hex="accent"]'), '#112233');
    eq(P.state.accent, '#112233');
  });
  test('Invalid custom accent hex is ignored', () => {
    reset();
    go('settings');
    const before = P.state.accent;
    fireChange(document.querySelector('[data-hex="accent"]'), 'nope');
    eq(P.state.accent, before);
  });
  test('Typing the resolved Windows accent keeps following Windows', () => {
    reset();
    go('settings');
    click('.btn[data-accent="windows"]');
    fireChange(document.querySelector('[data-hex="accent"]'), P.state.windowsAccent);
    eq(P.state.accent, 'windows');
  });
  test('Color box change updates accent', () => {
    reset();
    go('settings');
    fireChange(document.querySelector('[data-color="accent"]'), '#445566');
    eq(P.state.accent, '#445566');
  });
  test('Icon color button sets iconAccent monochrome', () => {
    reset();
    go('settings');
    click('[data-icon-accent="monochrome"]');
    eq(P.state.iconAccent, 'monochrome');
    includes(P.state.toast, 'Black and white');
  });
  test('Icon color button sets iconAccent windows', () => {
    reset();
    go('settings');
    click('[data-icon-accent="windows"]');
    eq(P.resolveIconColor(), P.state.windowsAccent);
  });
  test('Custom icon hex updates iconAccent', () => {
    reset();
    go('settings');
    fireChange(document.querySelector('[data-hex="iconAccent"]'), '#334455');
    eq(P.state.iconAccent, '#334455');
  });
  test('Icon color readout shows resolved color', () => {
    reset();
    go('settings');
    click('[data-icon-accent="monochrome"]');
    includes(page().textContent, 'Icon color: #111111');
  });
  test('Icon preview SVG uses resolved color', () => {
    reset();
    go('settings');
    click('[data-icon-accent="monochrome"]');
    const svg = document.querySelector('.settings-icon');
    includes(svg.innerHTML, '#111111');
  });
  test('Pick from screen without EyeDropper shows a toast', () => {
    reset();
    go('settings');
    const saved = window.EyeDropper;
    try {
      delete window.EyeDropper;
      click('[data-pick="accent"]');
      includes(P.state.toast, 'Chromium');
    } finally {
      if (saved) window.EyeDropper = saved;
    }
  });
  test('Spanish language changes navigation labels', () => {
    reset();
    go('settings');
    click('[data-lang="es"]');
    eq(P.state.language, 'es');
    includes(document.querySelector('[data-tab="home"]').textContent, 'Inicio');
    includes(document.querySelector('[data-tab="isolation"]').textContent, 'Laboratorio de aislamiento');
  });
  test('German language changes navigation labels', () => {
    reset();
    go('settings');
    click('[data-lang="de"]');
    includes(document.querySelector('[data-tab="home"]').textContent, 'Start');
    includes(document.querySelector('[data-tab="diagnostics"]').textContent, 'Diagnose');
  });
  test('English language restores navigation labels', () => {
    reset();
    go('settings');
    click('[data-lang="de"]');
    P.render();
    click('[data-lang="en"]');
    includes(document.querySelector('[data-tab="home"]').textContent, 'Home');
  });
  test('Tray switch toggles closeToTray', () => {
    reset();
    go('settings');
    click('#tray-switch');
    eq(P.state.closeToTray, false);
  });
  test('Tray switch is disabled without tray-ui', () => {
    reset();
    uninstall('tray-ui');
    go('settings');
    const el = document.getElementById('tray-switch');
    assert(el.classList.contains('disabled'));
    eq(el.getAttribute('aria-disabled'), 'true');
  });
  test('Startup tray card selects tray and installs autostart', () => {
    reset();
    uninstall('autostart');
    go('settings');
    click('[data-startup="tray"]');
    eq(P.state.startup, 'tray');
    eq(P.state.features.find((f) => f.id === 'autostart').installed, true);
  });
  test('Startup off card selects off', () => {
    reset();
    go('settings');
    click('[data-startup="core"]');
    click('[data-startup="off"]');
    eq(P.state.startup, 'off');
  });
  test('Clicking the active startup card keeps state', () => {
    reset();
    go('settings');
    click('[data-startup="core"]');
    click('[data-startup="core"]');
    eq(P.state.startup, 'core');
  });
  test('About card shows v1.2.3', () => {
    reset();
    go('settings');
    includes(page().textContent, 'Microphone Utilities v1.2.3');
  });
  test('About shortcuts mention Ctrl+1..8', () => {
    reset();
    go('settings');
    includes(page().textContent, 'Ctrl+1..8 switch pages');
  });
  test('About mentions schema v3 profiles', () => {
    reset();
    go('settings');
    includes(page().textContent, 'Schema v3 voice profiles');
  });
  test('Settings has two Pick from screen buttons by default', () => {
    reset();
    go('settings');
    eq(document.querySelectorAll('[data-pick]').length, 2);
  });

  /* ================================================================
   * 10. Listening test and banners
   * ================================================================ */
  group('Listening test and banners');

  test('Test microphone button starts listening test', () => {
    reset();
    click('#test-btn');
    eq(P.state.testMode, true);
    eq(document.getElementById('test-btn').textContent, 'Stop test');
  });
  test('Test microphone button stops listening test', () => {
    reset();
    click('#test-btn');
    P.render();
    click('#test-btn');
    eq(P.state.testMode, false);
    eq(document.getElementById('test-btn').textContent, 'Test microphone');
  });
  test('Running listening test shows stream error control', () => {
    reset();
    click('#test-btn');
    includes(page().textContent, 'Simulate stream error');
  });
  test('Simulate stream error shows red error banner', () => {
    reset();
    click('#test-btn');
    click('[data-action="test-error"]');
    eq(P.state.testError, true);
    assert(page().querySelector('.notice.error'));
    includes(page().textContent, 'Listening test failed');
  });
  test('Dismiss hides the listening test error', () => {
    reset();
    click('#test-btn');
    click('[data-action="test-error"]');
    click('[data-action="dismiss-test-error"]');
    eq(P.state.testError, false);
    eq(page().querySelector('.notice.error'), null);
  });
  test('Toast dismiss button clears the toast', () => {
    reset();
    P.setToast('temporary');
    P.render();
    click('[data-dismiss]');
    eq(P.state.toast, '');
  });
  test('testerror=1 query param shows error banner on load', () => {
    reset('?testerror=1');
    assert(P.state.testError);
    eq(P.state.testMode, false);
    includes(page().textContent, 'Listening test failed');
  });

  /* ================================================================
   * 11. Isolation Lab simulation (pure functions)
   * ================================================================ */
  group('Isolation Lab simulation');

  test('MUSim simulation library is exposed', () => assert(S && typeof S.runScenario === 'function'));
  test('simulation has 64 log-spaced bands', () => {
    eq(S.BINS, 64);
    eq(S.CENTERS.length, 64);
    assert(S.CENTERS[0] > 60 && S.CENTERS[0] < S.FMIN * 1.2);
    assert(S.CENTERS[63] < S.FMAX);
  });
  test('computeFeatures returns 64 finite numbers', () => {
    const f = S.computeFeatures(S.generateFrames('own', 'A')[5].bands);
    eq(f.length, 64);
    assert(f.every((v) => Number.isFinite(v)));
  });
  test('computeFeatures active bands are z-normalized', () => {
    const bands = S.generateFrames('own', 'A')[5].bands;
    const f = S.computeFeatures(bands);
    const active = f.filter((v, i) => bands[i] >= Math.max(...bands) * Math.pow(10, -25 / 10));
    assert(active.length >= 4);
    const m = active.reduce((a, b) => a + b, 0) / active.length;
    near(m, 0, 1e-6);
  });
  test('computeFeatures pins inactive bands to -1.5', () => {
    const bands = new Array(64).fill(1e-9);
    for (let b = 20; b < 26; b += 1) bands[b] = 1 + b * 0.05;
    const f = S.computeFeatures(bands);
    eq(f[0], -1.5);
    eq(f[63], -1.5);
  });
  test('computeFeatures with one active band falls back to full normalization', () => {
    const bands = new Array(64).fill(0);
    bands[10] = 1;
    const f = S.computeFeatures(bands);
    assert(f.every((v) => Number.isFinite(v)));
  });
  test('different synthetic voices produce different features', () => {
    const a = S.computeFeatures(S.generateFrames('own', 'A')[6].bands);
    const b = S.computeFeatures(S.generateFrames('other', 'A')[6].bands);
    assert(S.rmsDistance(a, b) > 0.2);
  });
  test('enrollProfile(A) trains on 64 frames', () => {
    const p = labProfileA();
    eq(p.meCount, 64);
    eq(S.isTrained(p), true);
  });
  test('enrollProfile match_ready threshold is met', () => {
    eq(S.matchReady(labProfileA()), true);
    eq(S.matchReady(S.emptyProfile('A')), false);
  });
  test('enrollProfile pitch mean is near 110 Hz', () => near(labProfileA().pitchMean, 110, 8));
  test('profile A pitch range contains 110 Hz', () => {
    const [lo, hi] = S.pitchRange(labProfileA());
    assert(lo <= 110 && hi >= 110, `${lo}-${hi}`);
  });
  test('profile A pitch range excludes 185 Hz', () => {
    const [lo, hi] = S.pitchRange(labProfileA());
    assert(185 < lo || 185 > hi, `${lo}-${hi}`);
  });
  test('profile B pitch range contains 185 Hz and excludes 110 Hz', () => {
    const [lo, hi] = S.pitchRange(labProfileB());
    assert(lo <= 185 && hi >= 185, `${lo}-${hi}`);
    assert(110 < lo || 110 > hi, `${lo}-${hi}`);
  });
  test('varianceSigma sits in the clamped range', () => {
    const s = S.varianceSigma(labProfileA().meVar);
    assert(s >= 0.3 && s <= 1.25, `sigma ${s}`);
  });
  test('varianceSigma clamps tiny variance to 0.30', () => {
    eq(S.varianceSigma(new Array(64).fill(0.0001)), 0.3);
  });
  test('varianceSigma clamps huge variance to 1.25', () => {
    eq(S.varianceSigma(new Array(64).fill(9)), 1.25);
  });
  test('untrained profile scores 0.5 and passes audio', () => {
    const p = S.emptyProfile('A');
    const bd = S.scoreFrame(p, new Array(64).fill(0), 110);
    eq(bd.ready, false);
    eq(bd.score, 0.5);
    const r = S.runScenario('own', p);
    near(r.summary.targetGainDb, 0, 0.6);
  });
  test('own voice frame scores above 0.6', () => {
    const p = labProfileA();
    const frames = S.runScenario('own', p).frames.filter((f) => f.voiceActive);
    const avg = frames.reduce((s, f) => s + f.score, 0) / frames.length;
    assert(avg > 0.6, `own mean ${avg}`);
  });
  test('other voice scores far below own voice', () => {
    const p = labProfileA();
    const own = S.runScenario('own', p).frames.filter((f) => f.voiceActive);
    const oth = S.runScenario('other', p).frames.filter((f) => f.voiceActive);
    const avg = (a, k) => a.reduce((s, x) => s + x[k], 0) / a.length;
    assert(avg(own, 'score') - avg(oth, 'score') > 0.3, `own=${avg(own, 'score')} other=${avg(oth, 'score')}`);
  });
  test('in-range pitch factor is 1', () => {
    const p = labProfileA();
    const bd = S.scoreFrame(p, p.meMean.slice(), 110);
    eq(bd.pitchFactor, 1);
  });
  test('out-of-range pitch factor is tiny', () => {
    const p = labProfileA();
    const bd = S.scoreFrame(p, p.meMean.slice(), 400);
    assert(bd.pitchFactor < 0.2, `factor ${bd.pitchFactor}`);
  });
  test('unknown pitch factor is 0.8 with pitch metadata', () => {
    const p = labProfileA();
    const bd = S.scoreFrame(p, p.meMean.slice(), null);
    near(bd.pitchFactor, 0.8, 1e-6);
    near(bd.score, 0.8, 0.01);
  });
  test('sigmoid midpoint and smoothstep bounds', () => {
    near(S.sigmoid(0), 0.5, 1e-9);
    eq(S.smoothstep(0.15, 0.42, 0.1), 0);
    eq(S.smoothstep(0.15, 0.42, 0.9), 1);
    near(S.smoothstep(0.15, 0.42, 0.285), 0.5, 1e-6);
  });
  test('scenario list has six scenarios', () => {
    eq(S.SCENARIOS.length, 6);
    eq(S.SCENARIOS.map((x) => x.id).join(','), 'own,other,room,tv,own-room,own-tv');
  });
  test('scenario generation is deterministic', () => {
    const a = S.generateFrames('own-room', 'A');
    const b = S.generateFrames('own-room', 'A');
    eq(a.length, 120);
    assert(a[10].bands.every((v, i) => v === b[10].bands[i]) && a[10].pitch === b[10].pitch);
  });
  test('own voice passes at about 0 dB', () => {
    const r = S.runScenario('own', labProfileA());
    assert(r.summary.targetGainDb > -6 && r.summary.targetGainDb < 1, `own gain ${r.summary.targetGainDb}`);
  });
  test('other voice is attenuated by at least 8 dB more than own', () => {
    const p = labProfileA();
    const own = S.runScenario('own', p).summary.targetGainDb;
    const other = S.runScenario('other', p).summary.targetGainDb;
    assert(own - other > 8, `own=${own} other=${other}`);
  });
  test('room noise is attenuated by at least 8 dB more than own', () => {
    const p = labProfileA();
    const own = S.runScenario('own', p).summary.targetGainDb;
    const room = S.runScenario('room', p).summary.targetGainDb;
    assert(own - room > 8, `own=${own} room=${room}`);
    assert(room < -15, `room=${room}`);
  });
  test('TV noise is cut much more by profile B than profile A', () => {
    const a = S.runScenario('tv', labProfileA()).summary.targetGainDb;
    const b = S.runScenario('tv', labProfileB()).summary.targetGainDb;
    assert(a > b + 5, `A=${a} B=${b}`);
    assert(b < -15, `B=${b}`);
  });
  test('TV noise leaks with profile A more than other voice does', () => {
    const p = labProfileA();
    const tv = S.runScenario('tv', p).summary.targetGainDb;
    const other = S.runScenario('other', p).summary.targetGainDb;
    assert(tv > other + 5, `tv=${tv} other=${other}`);
  });
  test('own voice plus room noise keeps own voice above -8 dB', () => {
    const r = S.runScenario('own-room', labProfileA());
    assert(r.summary.voiceGainDb > -8, `voice gain ${r.summary.voiceGainDb}`);
    assert(r.summary.meanScore > 0.25, `score ${r.summary.meanScore}`);
  });
  test('own voice plus room noise quiet frames are below own voice', () => {
    const r = S.runScenario('own-room', labProfileA());
    assert(r.summary.noiseGainDb < r.summary.voiceGainDb, `noise=${r.summary.noiseGainDb} voice=${r.summary.voiceGainDb}`);
    assert(r.summary.separationDb > 0, `sep=${r.summary.separationDb}`);
  });
  test('own voice plus TV noise keeps own voice above -8 dB', () => {
    const r = S.runScenario('own-tv', labProfileB());
    assert(r.summary.voiceGainDb > -8, `voice gain ${r.summary.voiceGainDb}`);
  });
  test('runMatrix covers all six scenarios', () => {
    const m = S.runMatrix(labProfileA());
    eq(Object.keys(m).length, 6);
    assert(m.own && m.other && m.room && m.tv && m['own-room'] && m['own-tv']);
  });
  test('runScenario is deterministic', () => {
    const p = labProfileA();
    const a = S.runScenario('own-room', p).summary;
    const b = S.runScenario('own-room', p).summary;
    eq(a.targetGainDb, b.targetGainDb);
    eq(a.meanScore, b.meanScore);
  });
  test('pitch hold carries the last pitch through short unvoiced gaps', () => {
    const frames = S.runScenario('own-room', labProfileA()).frames;
    const held = frames.filter((f) => f.pitch == null && f.pitchFactor > 0.5 && f.voiceActive);
    assert(held.length > 0, 'expected some held-pitch frames');
  });
  test('voice evidence stops the noise floor learning from own speech', () => {
    const frames = S.runScenario('own-room', labProfileA()).frames.filter((f) => f.voiceActive);
    const meanSnr = frames.reduce((s, f) => s + f.snrDb, 0) / frames.length;
    assert(meanSnr > 2, `mean snr ${meanSnr}`);
  });
  test('highlightFrame picks a voiced frame with the best score', () => {
    const r = S.runScenario('own-room', labProfileA());
    const hi = S.highlightFrame(r);
    assert(hi.voiceActive);
    const maxScore = Math.max(...r.frames.filter((f) => f.voiceActive).map((f) => f.score));
    eq(hi.score, maxScore);
  });
  test('spectralFlatness is between 0 and 1', () => {
    const f = S.spectralFlatness(S.generateFrames('room', 'A')[0].bands);
    assert(f > 0 && f <= 1, `flatness ${f}`);
  });
  test('Room noise is flatter than clean voiced speech', () => {
    const room = S.spectralFlatness(S.generateFrames('room', 'A')[0].bands);
    const speech = S.generateFrames('own', 'A').find((f) => f.voiceActive && f.pitch != null);
    const flat = S.spectralFlatness(speech.bands);
    assert(room > flat, `room=${room} speech=${flat}`);
  });

  /* ================================================================
   * 12. Isolation Lab UI
   * ================================================================ */
  group('Isolation Lab UI');

  test('Isolation Lab renders the simulation notice', () => {
    reset('?tab=isolation');
    includes(page().textContent, 'Browser simulation');
  });
  test('Isolation Lab has six scenario buttons', () => {
    reset('?tab=isolation');
    eq(document.querySelectorAll('[data-lab-scenario]').length, 6);
  });
  test('Isolation Lab has two profile buttons', () => {
    reset('?tab=isolation');
    eq(document.querySelectorAll('[data-lab-profile]').length, 2);
  });
  test('Untrained lab shows Enroll button and no comparison table', () => {
    reset('?tab=isolation');
    eq(P.state.labTrained, false);
    assert(document.querySelector('[data-action="lab-enroll"]'));
    eq(document.querySelector('[data-lab-table]'), null);
  });
  test('Enroll button trains the lab profile', () => {
    reset('?tab=isolation');
    click('[data-action="lab-enroll"]');
    eq(P.state.labTrained, true);
    includes(P.state.toast, 'Enrolled synthetic profile A');
  });
  test('Trained lab shows six comparison rows', () => {
    reset('?tab=isolation');
    click('[data-action="lab-enroll"]');
    eq(document.querySelectorAll('[data-lab-row]').length, 6);
    includes(page().textContent, 'Trained · 64 frames');
  });
  test('Scenario button selects the scenario', () => {
    reset('?tab=isolation&enroll=1');
    click('[data-lab-scenario="own-tv"]');
    eq(P.state.labScenario, 'own-tv');
    assert(document.querySelector('[data-lab-scenario="own-tv"]').classList.contains('primary'));
  });
  test('Other voice target gain is far below own voice in the UI', () => {
    reset('?tab=isolation&enroll=1');
    const own = parseFloat(document.querySelector('[data-lab-target-gain]').textContent);
    click('[data-lab-scenario="other"]');
    const other = parseFloat(document.querySelector('[data-lab-target-gain]').textContent);
    assert(own - other > 8, `own=${own} other=${other}`);
  });
  test('Room noise target gain is below -15 dB in the UI', () => {
    reset('?tab=isolation&enroll=1&lab=room');
    const room = parseFloat(document.querySelector('[data-lab-target-gain]').textContent);
    assert(room < -15, `room=${room}`);
  });
  test('Lab shows 64 band bars', () => {
    reset('?tab=isolation&enroll=1');
    eq(document.querySelectorAll('.lab-band').length, 64);
  });
  test('Band bars carry frequency tooltips', () => {
    reset('?tab=isolation&enroll=1');
    includes(document.querySelector('.lab-band').getAttribute('title'), 'Hz');
  });
  test('Lab sparkline has polyline points', () => {
    reset('?tab=isolation&enroll=1');
    const poly = document.querySelector('.lab-spark polyline');
    assert(poly && poly.getAttribute('points').split(' ').length >= 10);
  });
  test('Lab shows four live meters', () => {
    reset('?tab=isolation&enroll=1');
    assert(document.querySelectorAll('.lab-card .meter-row').length >= 4);
  });
  test('Lab stats grid shows six stats', () => {
    reset('?tab=isolation&enroll=1');
    eq(document.querySelectorAll('.lab-stats .stat').length, 6);
  });
  test('Lab explanation lists six v1.2.0 changes', () => {
    reset('?tab=isolation');
    eq(document.querySelectorAll('.lab-notes li').length, 6);
    const text = page().textContent;
    for (const phrase of ['Relative log-band features', 'Variance-aware scoring', 'Pitch gate', 'dB-SNR VAD', 'Soft gate', 'Per-band profile mask']) includes(text, phrase);
  });
  test('Switching lab profile resets training and shows enroll', () => {
    reset('?tab=isolation&enroll=1');
    click('[data-lab-profile="B"]');
    eq(P.state.labProfile, 'B');
    eq(P.state.labTrained, false);
    assert(document.querySelector('[data-action="lab-enroll"]'));
  });
  test('Profile B lab shows its own pitch range when trained', () => {
    reset('?tab=isolation&enroll=1');
    click('[data-lab-profile="B"]');
    click('[data-action="lab-enroll"]');
    includes(page().textContent, 'Profile B');
    const [lo, hi] = S.pitchRange(labProfileB());
    includes(page().textContent, `pitch ${lo.toFixed(0)}–${hi.toFixed(0)} Hz`);
  });
  test('Reset lab profile returns to untrained state', () => {
    reset('?tab=isolation&enroll=1');
    click('[data-action="lab-reset"]');
    eq(P.state.labTrained, false);
    includes(P.state.toast, 'Lab profile reset');
  });
  test('lab= and profile= query params initialize the lab', () => {
    reset('?tab=isolation&lab=own-tv&profile=B&enroll=1');
    eq(P.state.labScenario, 'own-tv');
    eq(P.state.labProfile, 'B');
    eq(P.state.labTrained, true);
    includes(document.querySelector('.page-head h1').textContent, 'Isolation Lab');
  });

  /* ================================================================
   * 13. Diagnostics
   * ================================================================ */
  group('Diagnostics');

  test('Diagnostics page lists all checks', () => {
    reset('?tab=diagnostics');
    eq(document.querySelectorAll('[data-diag-check]').length, P.computeDiagnostics().length);
  });
  test('Diagnostics checks include required ids', () => {
    reset();
    const ids = P.computeDiagnostics().map((c) => c.id);
    for (const id of ['version', 'settings', 'profile', 'features', 'models', 'devices', 'marker', 'debug', 'update']) assert(ids.includes(id), `missing ${id}`);
  });
  test('Profile check reports schema v3', () => {
    reset();
    const c = P.computeDiagnostics().find((x) => x.id === 'profile');
    includes(c.detail, 'schema v3');
    eq(c.status, 'pass');
  });
  test('Portable install marker is a warning', () => {
    reset();
    const c = P.computeDiagnostics().find((x) => x.id === 'marker');
    eq(c.status, 'warn');
    includes(c.detail, 'portable');
  });
  test('Update check passes when up to date', () => {
    reset();
    const c = P.computeDiagnostics().find((x) => x.id === 'update');
    eq(c.status, 'pass');
    includes(c.detail, 'up to date');
  });
  test('Update check warns when an update is staged', () => {
    reset('?update=ready');
    const c = P.computeDiagnostics().find((x) => x.id === 'update');
    eq(c.status, 'warn');
    includes(c.detail, 'staged');
  });
  test('Removing auto-update warns about updates', () => {
    reset();
    P.state.features.find((f) => f.id === 'auto-update').installed = false;
    const c = P.computeDiagnostics().find((x) => x.id === 'update');
    eq(c.status, 'warn');
  });
  test('Removing voice-isolation warns about the profile', () => {
    reset();
    P.state.features.find((f) => f.id === 'voice-isolation').installed = false;
    const c = P.computeDiagnostics().find((x) => x.id === 'profile');
    eq(c.status, 'warn');
  });
  test('Listening-test failure adds a fail check', () => {
    reset('?testerror=1');
    const c = P.computeDiagnostics().find((x) => x.id === 'stream');
    assert(c && c.status === 'fail');
  });
  test('diagnosticsSummary counts add up', () => {
    reset();
    const checks = P.computeDiagnostics();
    const s = P.diagnosticsSummary(checks);
    eq(s.total, checks.length);
    eq(s.pass + s.warn + s.fail, s.total);
    assert(s.pass >= 5 && s.warn >= 1);
  });
  test('Every diagnostics status is pass, warn, or fail', () => {
    reset('?testerror=1&update=ready');
    assert(P.computeDiagnostics().every((c) => ['pass', 'warn', 'fail'].includes(c.status)));
  });
  test('Run checks button starts the diagnostics run', () => {
    reset('?tab=diagnostics');
    click('[data-action="diag-run"]');
    eq(P.state.diagnosticsRunning, true);
    includes(page().textContent, 'Running checks');
    assert(document.querySelector('[data-action="diag-run"]').disabled);
  });
  test('finishDiagnostics stores the result and timestamp', () => {
    reset('?tab=diagnostics');
    click('[data-action="diag-run"]');
    const checks = P.finishDiagnostics();
    eq(P.state.diagnosticsRunning, false);
    eq(P.state.diagnosticsRanAt, 'just now');
    eq(checks.length, P.state.diagnosticsResult.length);
  });
  test('Diagnostics page shows pass/warn/fail summary badges', () => {
    reset('?tab=diagnostics');
    P.finishDiagnostics();
    const text = page().textContent;
    includes(text, 'pass');
    includes(text, 'warn');
    includes(text, 'fail');
    includes(text, 'checks');
  });
  test('startDiagnostics finishes asynchronously', async () => {
    reset('?tab=diagnostics');
    P.startDiagnostics();
    eq(P.state.diagnosticsRunning, true);
    await sleep(430);
    eq(P.state.diagnosticsRunning, false);
    eq(P.state.diagnosticsRanAt, 'just now');
  });
  test('Diagnostics page mentions doctor and profile score commands', () => {
    reset('?tab=diagnostics');
    const text = page().textContent;
    includes(text, 'microphone-utilities doctor');
    includes(text, 'profile score');
  });
  test('Diagnostics shows profile scoring details card', () => {
    reset('?tab=diagnostics');
    includes(page().textContent, 'Profile scoring details');
  });

  /* ================================================================
   * 14. Query parameters
   * ================================================================ */
  group('Query parameters');

  test('tab param selects tab', () => {
    reset('?tab=settings');
    eq(P.state.tab, 'settings');
  });
  test('theme=dark param', () => {
    reset('?theme=dark');
    eq(P.state.themePref, 'dark');
  });
  test('theme=monochrome param', () => {
    reset('?theme=monochrome');
    eq(P.state.themePref, 'monochrome');
  });
  test('accent hex param', () => {
    reset('?accent=%230d9488');
    eq(P.state.accent, '#0d9488');
  });
  test('accent=windows param', () => {
    reset('?accent=windows');
    eq(P.state.accent, 'windows');
  });
  test('invalid accent param is ignored', () => {
    reset('?accent=notacolor');
    eq(P.state.accent, '#4f46e5');
  });
  test('icon=monochrome param', () => {
    reset('?icon=monochrome');
    eq(P.state.iconAccent, 'monochrome');
  });
  test('icon hex param', () => {
    reset('?icon=%23ff0000');
    eq(P.state.iconAccent, '#ff0000');
  });
  test('icon=windows param', () => {
    reset('?icon=windows');
    eq(P.state.iconAccent, 'windows');
  });
  test('lang=de param', () => {
    reset('?lang=de');
    eq(P.state.language, 'de');
  });
  test('bg and card params set custom colors', () => {
    reset('?theme=custom&bg=%23101118&card=%23202228');
    eq(P.state.customBg, '#101118');
    eq(P.state.customCard, '#202228');
  });
  test('running=1 param starts running state', () => {
    reset('?running=1');
    eq(P.state.running, true);
    assert(!document.querySelector('[data-action="stop"]').disabled);
  });
  test('startup=tray param selects tray startup', () => {
    reset('?startup=tray');
    eq(P.state.startup, 'tray');
    go('settings');
    const el = document.querySelector('[data-startup="tray"]');
    assert(el && el.classList.contains('selected'));
  });
  test('update=ready param stages v1.2.4', () => {
    reset('?update=ready');
    eq(P.state.updateState, 'ready');
    includes(P.state.updateMessage, 'v1.2.4');
  });
  test('testerror=1 disables testMode and sets testError', () => {
    reset('?testerror=1');
    eq(P.state.testError, true);
    eq(P.state.testMode, false);
  });
  test('applyParams returns a URLSearchParams object', () => {
    reset();
    const out = P.applyParams('?tab=features&running=1');
    assert(out instanceof URLSearchParams);
    eq(P.state.tab, 'features');
  });
  test('unknown tab param falls back to Home view', () => {
    reset('?tab=mystery');
    eq(P.state.tab, 'mystery');
    eq(document.querySelector('.page-head h1').textContent, 'Voice processing');
  });

  /* ================================================================
   * 15. State management and misc
   * ================================================================ */
  group('State and misc');

  test('createInitialState returns fresh defaults', () => {
    const a = P.createInitialState();
    const b = P.createInitialState();
    assert(a !== b);
    eq(a.tab, 'home');
    eq(a.version, '1.2.3');
    eq(a.running, false);
  });
  test('createInitialState features are copied per instance', () => {
    const a = P.createInitialState();
    a.features[1].installed = false;
    assert(P.createInitialState().features[1].installed === true);
  });
  test('resetPreviewState clears mutated state', () => {
    reset();
    P.state.running = true;
    P.state.gain = 30;
    P.state.tab = 'updates';
    P.resetPreviewState('');
    eq(P.state.running, false);
    eq(P.state.gain, 0);
    eq(P.state.tab, 'home');
  });
  test('resetPreviewState cancels a running enrollment timer', async () => {
    reset();
    click('[data-action="enroll"]');
    eq(P.state.enroll, true);
    P.resetPreviewState('');
    eq(P.state.enroll, false);
    await sleep(30);
    eq(P.state.enroll, false);
  });
  test('featureInstalled reports true for installed and false for unknown', () => {
    reset();
    eq(P.featureInstalled('voice-isolation'), true);
    eq(P.featureInstalled('nope'), false);
  });
  test('SWITCH_FEATURES maps four controls to feature ids', () => {
    eq(Object.keys(P.SWITCH_FEATURES).length, 4);
    eq(P.SWITCH_FEATURES.mlEnabled, 'neural-isolation');
    eq(P.SWITCH_FEATURES.loopback, 'loopback-reference');
  });
  test('preview has no remote resources in index.html', () => {
    const html = document.documentElement.outerHTML;
    const scripts = Array.from(document.querySelectorAll('script[src]'))
      .map((s) => s.getAttribute('src'))
      // The hosted preview proxy injects its own analytics beacon at serve time;
      // it is not in the source file and is not a resource the preview depends on.
      .filter((src) => !/^https:\/\/static\.cloudflareinsights\.com\//i.test(src));
    assert(scripts.every((src) => !/^https?:/i.test(src)), scripts.join(','));
    assert(!/fonts\.googleapis|cdn\./i.test(html));
  });
  test('TABS navigation includes every view renderer', () => {
    reset();
    for (const t of P.TABS) {
      go(t.id);
      assert(document.querySelector('.page-head h1'), `no heading for ${t.id}`);
    }
  });
  test('Diagnostics finish does not throw outside diagnostics tab', () => {
    reset();
    go('home');
    const out = P.finishDiagnostics();
    assert(Array.isArray(out) && out.length > 0);
  });
  test('Isolation lab render function is exported', () => {
    eq(typeof P.renderIsolationLab, 'function');
    eq(typeof P.renderDiagnostics, 'function');
  });
  test('Scenario comparison highlights the active scenario', () => {
    reset('?tab=isolation&enroll=1&lab=other');
    const row = document.querySelector('[data-lab-row="other"]');
    assert(row && row.classList.contains('active'));
  });

  /* ================================================================
   * Runner and UI
   * ================================================================ */
  async function runAll(onProgress) {
    assertCount = 0;
    const results = [];
    for (let i = 0; i < tests.length; i += 1) {
      const t = tests[i];
      try {
        reset('');
        await t.fn();
        results.push({ group: t.group, name: t.name, ok: true });
      } catch (err) {
        results.push({ group: t.group, name: t.name, ok: false, error: err && err.message ? err.message : String(err) });
      }
      if (onProgress) onProgress(i + 1, tests.length, results[results.length - 1]);
      if (i % 25 === 0) await new Promise((resolve) => setTimeout(resolve, 0));
    }
    reset('');
    const passed = results.filter((r) => r.ok).length;
    const failed = results.length - passed;
    return { total: results.length, passed, failed, assertions: assertCount, results };
  }

  function renderResults(run) {
    const summary = document.getElementById('selftest-summary');
    const groupsEl = document.getElementById('selftest-groups');
    if (!summary || !groupsEl) return;
    summary.innerHTML = `<span class="st-badge ${run.failed === 0 ? 'ok' : 'bad'}">${run.failed === 0 ? 'ALL PASS' : 'FAILURES'}</span>
      <strong>${run.passed}/${run.total}</strong> tests passed · <strong>${run.assertions}</strong> assertions · <strong>${run.failed}</strong> failed`;
    const groups = [];
    for (const r of run.results) {
      let g = groups.find((x) => x.name === r.group);
      if (!g) {
        g = { name: r.group, rows: [] };
        groups.push(g);
      }
      g.rows.push(r);
    }
    groupsEl.innerHTML = groups
      .map((g) => {
        const bad = g.rows.filter((r) => !r.ok);
        return `<section class="st-group">
          <h3>${P.esc(g.name)} <span class="st-count ${bad.length ? 'bad' : 'ok'}">${g.rows.length - bad.length}/${g.rows.length}</span></h3>
          <ul>
            ${g.rows.map((r) => `<li class="${r.ok ? 'ok' : 'bad'}"><span>${r.ok ? 'PASS' : 'FAIL'}</span> ${P.esc(r.name)}${r.ok ? '' : `<div class="st-error">${P.esc(r.error || '')}</div>`}</li>`).join('')}
          </ul>
        </section>`;
      })
      .join('');
  }

  function reportText(run) {
    const lines = [`Microphone Utilities preview self-test v${P.APP_VERSION}`, `${run.passed}/${run.total} tests passed, ${run.assertions} assertions, ${run.failed} failed`, ''];
    for (const r of run.results) lines.push(`${r.ok ? 'PASS' : 'FAIL'} [${r.group}] ${r.name}${r.ok ? '' : ` — ${r.error}`}`);
    return lines.join('\n');
  }

  async function runAndRender() {
    const btn = document.getElementById('selftest-run');
    if (btn) btn.disabled = true;
    const summary = document.getElementById('selftest-summary');
    if (summary) summary.textContent = 'Running ' + tests.length + ' tests...';
    const run = await runAll();
    renderResults(run);
    if (btn) btn.disabled = false;
    window.MUSelfTest.lastRun = run;
    return run;
  }

  window.MUSelfTest = {
    tests,
    runAll,
    runAndRender,
    reportText,
    renderResults,
    lastRun: null,
    assertionCount: () => assertCount,
  };

  function init() {
    const runBtn = document.getElementById('selftest-run');
    const copyBtn = document.getElementById('selftest-copy');
    if (runBtn) runBtn.addEventListener('click', runAndRender);
    if (copyBtn) {
      copyBtn.addEventListener('click', async () => {
        const run = window.MUSelfTest.lastRun || (await runAndRender());
        const text = reportText(run);
        try {
          await navigator.clipboard.writeText(text);
          copyBtn.textContent = 'Copied';
        } catch (_) {
          copyBtn.textContent = 'Copy failed';
        }
        setTimeout(() => { copyBtn.textContent = 'Copy report'; }, 1200);
      });
    }
    readSourceCount();
    const params = new URLSearchParams(location.search);
    if (params.get('autorun') === '1') runAndRender();
  }

  function readSourceCount() {
    const el = document.getElementById('selftest-count');
    if (el) el.textContent = `${tests.length} tests`;
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();
})();

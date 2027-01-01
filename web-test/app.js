/*
 * Test-only visual prototype for the native Microphone Utilities GUI (v1.2.3 demo; v1.2.0 design baseline).
 * This file is NOT shipped in the app or installers. It mirrors the native
 * layout, colors, typography, themes, icons, scrollbar, tooltips, Settings,
 * Updates, Features, Recommendations, Calibration, Windows accent, profiles,
 * language, AI toggles, and middle-click autoscroll for browser tests.
 *
 * v1.2.0 adds the Isolation Lab (an honest in-browser simulation of the new
 * 64-band profile scoring, pitch gate and VAD/gain path) and Diagnostics
 * (mirrors the `doctor` command). Pure helpers and the simulation are exposed
 * on `window.MUPreview` (and `module.exports` under Node) for selftest.js.
 */

const ICONS = {
  home: '<svg viewBox="0 0 24 24"><path d="M3.5 10.5 12 3.8l8.5 6.7"/><path d="M5.5 9.6V20h13V9.6"/><path d="M9.8 20v-5.6h4.4V20"/></svg>',
  features: '<svg viewBox="0 0 24 24"><rect x="3.5" y="3.5" width="7" height="7" rx="1.7"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.7"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.7"/><rect x="13.5" y="13.5" width="7" height="7" rx="1.7"/></svg>',
  updates: '<svg viewBox="0 0 24 24"><g transform="translate(-1 -0.5) scale(0.95)"><polyline points="23 4 23 10 17 10"/><path d="M20.49 15a9 9 0 1 1-2.12-9.36L23 10"/></g></svg>',
  recommendations: '<svg viewBox="0 0 24 24"><path d="m12 3.6 2.4 5.1 5.6.8-4 3.9.9 5.5-4.9-2.6-4.9 2.6.9-5.5-4-3.9 5.6-.8L12 3.6Z"/></svg>',
  calibration: '<svg viewBox="0 0 24 24"><path d="M4 9v6M8 5v14M12 8v8M16 4v16M20 9v6"/></svg>',
  isolation: '<svg viewBox="0 0 24 24"><path d="M3 17c2-6 3.5-9 5-9s2 7 3.5 7S14 5 16 5s2.5 8 5 12"/><path d="M3 20.5h18"/></svg>',
  diagnostics: '<svg viewBox="0 0 24 24"><path d="M3 12h4l2.5-6 4 12L16 10l2 2h3"/></svg>',
  settings: '<svg viewBox="0 0 24 24"><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/></svg>',
  check: '<svg viewBox="0 0 12 12"><path d="m2 6.2 2.6 2.6L10 3.4"/></svg>',
  chevron: '<svg viewBox="0 0 14 14"><path d="m3.5 5.2 3.5 3.6 3.5-3.6"/></svg>',
};

const TIP_TEXT =
  'Pick a virtual audio cable input (for example VB-CABLE) as the output so apps can use the cleaned microphone.';

const APP_VERSION = '1.2.3';
const NEXT_VERSION = '1.2.4';

const TABS = [
  { id: 'home', label: 'Home', icon: 'home', group: 'workspace' },
  { id: 'calibration', label: 'Calibration', icon: 'calibration', group: 'workspace' },
  { id: 'features', label: 'Features', icon: 'features', group: 'workspace' },
  { id: 'updates', label: 'Updates', icon: 'updates', group: 'workspace' },
  { id: 'recommendations', label: 'Recommendations', icon: 'recommendations', group: 'workspace' },
  { id: 'settings', label: 'Settings', icon: 'settings', group: 'system' },
  { id: 'isolation', label: 'Isolation Lab', icon: 'isolation', group: 'workspace' },
  { id: 'diagnostics', label: 'Diagnostics', icon: 'diagnostics', group: 'system' },
];

const NAV_LABELS = {
  en: {},
  es: { home: 'Inicio', calibration: 'Calibración', features: 'Funciones', updates: 'Actualizaciones', recommendations: 'Recomendaciones', settings: 'Configuración', isolation: 'Laboratorio de aislamiento', diagnostics: 'Diagnóstico' },
  de: { home: 'Start', calibration: 'Kalibrierung', features: 'Funktionen', updates: 'Updates', recommendations: 'Empfehlungen', settings: 'Einstellungen', isolation: 'Isolationslabor', diagnostics: 'Diagnose' },
};

const FEATURES = [
  { id: 'voice-isolation', name: 'Voice isolation', desc: 'Schema v3 voice profile (64 relative log bands, pitch range, variance), calibrated match score, soft isolation gate, and adaptive 24-band noise floor.', installed: true, core: true, age: 'used 2 minutes ago', unusedDays: 0 },
  { id: 'auto-level', name: 'Auto-level', desc: 'Keeps your speaking volume steady with a smooth automatic gain control.', installed: true, core: false, age: 'used 2 hours ago', unusedDays: 0 },
  { id: 'stereo-presence', name: 'Stereo presence', desc: 'Adds gentle width and clarity so the cleaned mic sounds natural, not flat.', installed: true, core: false, age: 'used yesterday', unusedDays: 1 },
  { id: 'calibration', name: 'Guided calibration', desc: 'Walks through microphone placement, gain, and a short voice check.', installed: true, core: false, age: 'used 61 days ago', unusedDays: 61 },
  { id: 'ipc-control', name: 'Live IPC control', desc: 'Local control channel for live status, Start/Stop, and quick toggle commands.', installed: true, core: false, age: 'used 5 minutes ago', unusedDays: 0 },
  { id: 'offline-processing', name: 'Offline WAV processing', desc: 'Clean existing recordings or a whole folder of WAV files in one pass.', installed: true, core: false, age: 'used 43 days ago', unusedDays: 43 },
  { id: 'tray-ui', name: 'System tray controls', desc: 'A lightweight tray helper for Open, Start/Stop, Bypass, and quick gain changes.', installed: true, core: false, age: 'used 3 minutes ago', unusedDays: 0 },
  { id: 'autostart', name: 'Logon auto-start', desc: 'Starts the background processor quietly when you sign in to Windows.', installed: true, core: false, age: 'used 3 days ago', unusedDays: 3 },
  { id: 'auto-update', name: 'Automatic updates', desc: 'Checks GitHub Releases, verifies the SHA-256 checksum, and stages new versions.', installed: true, core: false, age: 'used 3 minutes ago', unusedDays: 0 },
  { id: 'neural-isolation', name: 'Neural speaker isolation', desc: 'Compact quantized neural speaker-mask model blended with the DSP pipeline.', installed: true, core: false, age: 'used 2 minutes ago', unusedDays: 0 },
  { id: 'neural-vad', name: 'Neural voice detection', desc: 'Compact neural VAD probability blended with the DSP voice detector.', installed: true, core: false, age: 'used 2 minutes ago', unusedDays: 0 },
  { id: 'echo-cancellation', name: 'Echo cancellation', desc: 'NLMS adaptive echo canceller using the Windows loopback reference.', installed: true, core: false, age: 'used 4 minutes ago', unusedDays: 0 },
  { id: 'loopback-reference', name: 'WASAPI loopback reference', desc: 'Captures system audio on Windows, feeds AEC, and learns it as not-me.', installed: true, core: false, age: 'used 4 minutes ago', unusedDays: 0 },
  { id: 'debug-capture', name: 'Debug capture', desc: 'Opt-in, privacy-bounded raw/processed WAV snippets for troubleshooting.', installed: true, core: false, age: 'used 20 days ago', unusedDays: 20 },
];

function createInitialState() {
  return {
  tab: 'home',
  theme: 'light',
  themePref: 'system',
  accent: '#4f46e5',
  windowsAccent: '#0078d4',
  iconAccent: 'app',
  language: 'en',
  mlEnabled: true,
  neuralVad: true,
  aec: false,
  loopback: false,
  profileNameDraft: '',
  activeProfile: 'default',
  profiles: [
    { name: 'default', me: 42, notMe: 18 },
    { name: 'office', me: 42, notMe: 18 },
    { name: 'home-desk', me: 36, notMe: 25 },
  ],
  customBg: '#f5f6fa',
  customCard: '#ffffff',
  running: false,
  bypass: false,
  autoLevel: true,
  presence: true,
  gain: 0.0,
  isolation: 0.55,
  presenceStrength: 0.70,
  closeToTray: true,
  startup: 'off',
  enroll: false,
  enrollRemaining: 12,
  autoUpdate: true,
  updateMode: 'next-launch',
  version: APP_VERSION,
  updateState: 'idle',
  lastChecked: '3 minutes ago',
  updateMessage: `You are running v${APP_VERSION}, the latest release.`,
  testMode: false,
  testError: false,
  recEnabled: true,
  recDays: 30,
  recNever: {},
  recSaved: false,
  toast: '',
  features: FEATURES.map((f) => ({ ...f })),
  // v1.2.0: Isolation Lab and Diagnostics state.
  labProfile: 'A',
  labTrained: false,
  labScenario: 'own',
  labRunCount: 0,
  diagnosticsRun: false,
  diagnosticsRunning: false,
  diagnosticsRanAt: '',
  diagnosticsResult: null,
  };
}

const state = createInitialState();

let enrollTimer = null;
let updateTimer = null;
let diagTimer = null;

function otherVoiceKey(key) {
  return key === 'B' ? 'A' : 'B';
}

/** Apply preview query parameters (shared by page load and selftests). */
function applyParams(search) {
  const params = new URLSearchParams(search || '');
  if (params.get('tab')) state.tab = params.get('tab');
  if (params.get('theme')) {
    state.themePref = params.get('theme');
    state.theme = params.get('theme') === 'dark' ? 'dark' : 'light';
  }
  if (params.get('accent') === 'windows') state.accent = 'windows';
  else if (params.get('accent')) state.accent = normHex(params.get('accent')) || state.accent;
  const iconParam = params.get('icon');
  if (iconParam === 'app' || iconParam === 'windows' || iconParam === 'monochrome') state.iconAccent = iconParam;
  else if (iconParam) state.iconAccent = normHex(iconParam) || state.iconAccent;
  if (params.get('lang')) state.language = params.get('lang');
  if (params.get('bg')) state.customBg = normHex(params.get('bg')) || state.customBg;
  if (params.get('card')) state.customCard = normHex(params.get('card')) || state.customCard;
  if (params.get('running') === '1') state.running = true;
  if (params.get('startup')) state.startup = params.get('startup');
  if (params.get('testerror') === '1') {
    state.testMode = false;
    state.testError = true;
  }
  if (params.get('update') === 'ready') {
    state.updateState = 'ready';
    state.updateMessage = `Update v${NEXT_VERSION} is available and staged for install.`;
  }
  if (params.get('lab')) state.labScenario = params.get('lab');
  if (params.get('profile')) state.labProfile = params.get('profile') === 'B' ? 'B' : 'A';
  if (params.get('enroll') === '1') state.labTrained = true;
  return params;
}

applyParams(typeof location !== 'undefined' ? location.search : '');

const ACCENT_PRESETS = [
  ['Indigo', '#4f46e5'],
  ['Blue', '#2563eb'],
  ['Teal', '#0d9488'],
  ['Green', '#16a34a'],
  ['Amber', '#d97706'],
  ['Orange', '#ea580c'],
  ['Rose', '#e11d48'],
  ['Violet', '#7c3aed'],
  ['Monochrome', '#64748b'],
];

function esc(text) {
  return String(text).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

/* Color math mirrors the native palette: accents and selection backgrounds are
   adjusted so text stays readable on any custom color. */
function normHex(value) {
  let t = String(value).trim().replace(/^#/, '');
  if (/^[0-9a-f]{3}$/i.test(t)) t = t.split('').map((c) => c + c).join('');
  if (!/^[0-9a-f]{6}$/i.test(t)) return null;
  return '#' + t.toLowerCase();
}

function hexRgb(hex) {
  const h = normHex(hex) || '#000000';
  return [parseInt(h.slice(1, 3), 16), parseInt(h.slice(3, 5), 16), parseInt(h.slice(5, 7), 16)];
}

function rgbHex(r, g, b) {
  return '#' + [r, g, b].map((v) => Math.max(0, Math.min(255, Math.round(v))).toString(16).padStart(2, '0')).join('');
}

function mixHex(a, b, t) {
  const ca = hexRgb(a);
  const cb = hexRgb(b);
  const k = Math.max(0, Math.min(1, t));
  return rgbHex(ca[0] * (1 - k) + cb[0] * k, ca[1] * (1 - k) + cb[1] * k, ca[2] * (1 - k) + cb[2] * k);
}

function rgba(hex, alpha) {
  const [r, g, b] = hexRgb(hex);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

function relLum(hex) {
  const [r, g, b] = hexRgb(hex).map((v) => {
    const c = v / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a, b) {
  const la = relLum(a);
  const lb = relLum(b);
  const hi = Math.max(la, lb);
  const lo = Math.min(la, lb);
  return (hi + 0.05) / (lo + 0.05);
}

function ensureContrast(color, bg, minRatio) {
  if (contrast(color, bg) >= minRatio) return color;
  const target = contrast('#ffffff', bg) >= contrast('#000000', bg) ? '#ffffff' : '#000000';
  for (let i = 1; i <= 100; i += 1) {
    const candidate = mixHex(color, target, i / 100);
    if (contrast(candidate, bg) >= minRatio) return candidate;
  }
  return target;
}

function ensureContrastAll(color, surfaces, minRatio) {
  if (surfaces.every((s) => contrast(color, s) >= minRatio)) return color;
  for (const target of ['#ffffff', '#000000']) {
    for (let i = 1; i <= 100; i += 1) {
      const candidate = mixHex(color, target, i / 100);
      if (surfaces.every((s) => contrast(candidate, s) >= minRatio)) return candidate;
    }
  }
  const worst = (endpoint) => Math.min(...surfaces.map((s) => contrast(endpoint, s)));
  return worst('#ffffff') >= worst('#000000') ? '#ffffff' : '#000000';
}

function constrainSurface(color, dark) {
  const target = dark ? '#000000' : '#ffffff';
  const limit = dark ? 0.16 : 0.20;
  if ((dark && relLum(color) <= limit) || (!dark && relLum(color) >= limit)) return color;
  for (let i = 1; i <= 100; i += 1) {
    const candidate = mixHex(color, target, i / 100);
    if ((dark && relLum(candidate) <= limit) || (!dark && relLum(candidate) >= limit)) return candidate;
  }
  return target;
}

function bestOn(color) {
  return contrast('#ffffff', color) >= contrast('#000000', color) ? '#ffffff' : '#000000';
}

function accentVars(requested, bg, card, dark, panel) {
  const input = mixHex(card, dark ? '#f1f5f9' : '#0f172a', dark ? 0.06 : 0.035);
  const surfaces = [bg, card, input];
  const softFrac = dark ? 44 / 255 : 26 / 255;
  const accent = ensureContrastAll(requested, surfaces, 4.5);
  const onAccent = bestOn(accent);
  const softCard = mixHex(card, accent, softFrac);
  const softPanel = mixHex(panel, accent, softFrac);
  const nav = dark
    ? ensureContrastAll(mixHex(accent, '#ffffff', 0.55), [softPanel, softCard], 4.5)
    : ensureContrastAll(accent, [softPanel, softCard], 4.5);
  return {
    '--accent': accent,
    '--accent-hover': mixHex(accent, dark ? '#ffffff' : '#000000', 0.12),
    '--accent-soft': `rgba(${hexRgb(accent).join(', ')}, ${softFrac})`,
    '--accent-softer': rgba(accent, dark ? 0.08 : 0.06),
    '--on-accent': onAccent,
    '--nav-active-fg': nav,
    '--selection-bg': dark ? mixHex(bg, accent, 0.30) : mixHex(card, accent, 0.24),
  };
}

function monochromeVars(dark) {
  if (dark) {
    return {
      '--bg': '#0c0c0c',
      '--panel': '#141414',
      '--card': '#191919',
      '--border': '#2e2e2e',
      '--border-strong': '#464646',
      '--titlebar': '#101010',
      '--accent': '#d6d6d6',
      '--accent-hover': '#e8e8e8',
      '--accent-soft': 'rgba(214, 214, 214, 0.18)',
      '--accent-softer': 'rgba(214, 214, 214, 0.08)',
      '--on-accent': '#111111',
      '--nav-active-fg': '#f2f2f2',
      '--selection-bg': '#3d3d3d',
      '--text': '#f1f1f1',
      '--heading': '#d2d2d2',
      '--muted': '#bcbcbc',
      '--faint': '#8c8c8c',
      '--input': '#212121',
      '--hover': '#2b2b2b',
      '--active': '#383838',
      '--success': '#d6d6d6',
      '--success-bg': 'rgba(214, 214, 214, 0.13)',
      '--warning': '#e6e6e6',
      '--error': '#e6e6e6',
      '--error-bg': 'rgba(214, 214, 214, 0.13)',
    };
  }
  return {
    '--bg': '#f4f4f4',
    '--panel': '#ffffff',
    '--card': '#ffffff',
    '--border': '#e2e2e2',
    '--border-strong': '#c8c8c8',
    '--titlebar': '#ffffff',
    '--accent': '#3f3f3f',
    '--accent-hover': '#272727',
    '--accent-soft': 'rgba(63, 63, 63, 0.10)',
    '--accent-softer': 'rgba(63, 63, 63, 0.06)',
    '--on-accent': '#ffffff',
    '--nav-active-fg': '#272727',
    '--selection-bg': '#c6c6c6',
    '--text': '#171717',
    '--heading': '#2d2d2d',
    '--muted': '#525252',
    '--faint': '#717171',
    '--input': '#f6f6f6',
    '--hover': '#efefef',
    '--active': '#e6e6e6',
    '--success': '#3f3f3f',
    '--success-bg': 'rgba(63, 63, 63, 0.10)',
    '--warning': '#3f3f3f',
    '--error': '#3f3f3f',
    '--error-bg': 'rgba(63, 63, 63, 0.09)',
  };
}

function resolveIconColor() {
  const accentOn = state.accent === 'windows' ? state.windowsAccent : state.accent;
  if (state.iconAccent === 'app') return accentOn;
  if (state.iconAccent === 'windows') return state.windowsAccent;
  if (state.iconAccent === 'monochrome') return '#111111';
  return normHex(state.iconAccent) || accentOn;
}

function micIconSvg(color, cls) {
  return `<svg class="${cls}" viewBox="0 0 64 64" aria-hidden="true">
    <rect width="64" height="64" rx="16" fill="${esc(color)}" />
    <g fill="#ffffff">
      <rect x="26" y="13" width="12" height="25" rx="6" />
      <path d="M19 31a13 13 0 0 0 26 0h-3a10 10 0 0 1-20 0z" />
      <rect x="30.5" y="44" width="3" height="7" />
      <rect x="23" y="50" width="18" height="3" rx="1.5" />
    </g>
  </svg>`;
}

function applyTheme() {
  const root = document.documentElement;
  const systemDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
  if (state.themePref === 'dark') state.theme = 'dark';
  else if (state.themePref === 'light') state.theme = 'light';
  else if (state.themePref === 'custom') state.theme = relLum(state.customBg) < 0.45 ? 'dark' : 'light';
  else state.theme = systemDark ? 'dark' : 'light';
  root.dataset.theme = state.theme;
  root.removeAttribute('style');
  const dark = state.theme === 'dark';
  const accent = state.accent === 'windows' ? state.windowsAccent : state.accent;
  let vars;
  if (state.themePref === 'monochrome') {
    vars = monochromeVars(dark);
  } else if (state.themePref === 'custom') {
    const bg = constrainSurface(state.customBg, dark);
    let card = state.customCard;
    if (dark && relLum(card) >= 0.45) card = mixHex(bg, '#ffffff', 0.12);
    else if (!dark && relLum(card) < 0.45) card = mixHex(bg, '#ffffff', 0.7);
    card = constrainSurface(card, dark);
    const panel = constrainSurface(mixHex(bg, card, 0.55), dark);
    const baseText = dark ? '#f1f5f9' : '#0f172a';
    let text = ensureContrastAll(baseText, [bg, panel, card], 7);
    let input = constrainSurface(mixHex(card, text, dark ? 0.06 : 0.035), dark);
    const surfaces = [bg, panel, card, input];
    text = ensureContrastAll(text, surfaces, 7);
    input = constrainSurface(mixHex(card, text, dark ? 0.06 : 0.035), dark);
    const finalSurfaces = [bg, panel, card, input];
    const heading = ensureContrastAll(mixHex(text, bg, 0.12), finalSurfaces, 7);
    const muted = ensureContrastAll(mixHex(text, bg, 0.22), finalSurfaces, 4.5);
    const faint = ensureContrastAll(mixHex(text, bg, 0.38), finalSurfaces, 3);
    const success = ensureContrastAll(dark ? '#4edba4' : '#12805c', finalSurfaces, 4.5);
    const warning = ensureContrastAll(dark ? '#f2c36b' : '#9a6400', finalSurfaces, 4.5);
    const error = ensureContrastAll(dark ? '#ff7b72' : '#be3434', finalSurfaces, 4.5);
    vars = {
      '--bg': bg,
      '--panel': panel,
      '--card': card,
      '--border': mixHex(card, text, dark ? 0.14 : 0.12),
      '--border-strong': mixHex(card, text, dark ? 0.26 : 0.22),
      '--titlebar': mixHex(bg, card, 0.40),
      '--text': text,
      '--heading': heading,
      '--muted': muted,
      '--faint': faint,
      '--input': input,
      '--hover': mixHex(card, text, dark ? 0.11 : 0.07),
      '--active': mixHex(card, text, dark ? 0.17 : 0.11),
      '--success': success,
      '--success-bg': `rgba(${hexRgb(success).join(', ')}, 0.12)`,
      '--warning': warning,
      '--error': error,
      '--error-bg': `rgba(${hexRgb(error).join(', ')}, 0.10)`,
      ...accentVars(accent, bg, card, dark, panel),
    };
  } else {
    const bg = dark ? '#0b0e15' : '#f5f6fa';
    const card = dark ? '#151a26' : '#ffffff';
    const panel = dark ? '#111520' : '#ffffff';
    vars = accentVars(accent, bg, card, dark, panel);
  }
  Object.entries(vars).forEach(([key, value]) => root.style.setProperty(key, value));
  root.style.setProperty('--icon-color', resolveIconColor());
  state.theme = dark ? 'dark' : 'light';
}

function icon(name) {
  return ICONS[name] || '';
}

function setToast(message) {
  state.toast = message;
}

function featureInstalled(id) {
  const f = state.features.find((x) => x.id === id);
  return !!(f && f.installed);
}

const SWITCH_FEATURES = {
  mlEnabled: 'neural-isolation',
  neuralVad: 'neural-vad',
  aec: 'echo-cancellation',
  loopback: 'loopback-reference',
};

function recomputeRecommendations() {
  const enabled = state.recEnabled;
  return state.features
    .filter(
      (f) =>
        enabled &&
        f.installed &&
        !f.core &&
        (f.unusedDays || 0) >= state.recDays &&
        !state.recNever[f.id]
    )
    .sort((a, b) => (b.unusedDays || 0) - (a.unusedDays || 0));
}

function renderNav() {
  for (const group of ['workspace', 'system']) {
    const el = document.getElementById(`nav-${group}`);
    el.innerHTML = TABS.filter((t) => t.group === group)
      .map(
        (t) => `
        <button class="nav-item ${state.tab === t.id ? 'active' : ''}" type="button" data-tab="${t.id}"
          aria-current="${state.tab === t.id ? 'page' : 'false'}">
          ${icon(t.icon)}<span>${(NAV_LABELS[state.language] && NAV_LABELS[state.language][t.id]) || t.label}</span>
        </button>`
      )
      .join('');
  }
  document.querySelectorAll('[data-tab]').forEach((btn) => {
    btn.addEventListener('click', () => {
      state.tab = btn.dataset.tab;
      state.toast = '';
      render();
      document.getElementById('scroll-area').scrollTop = 0;
      updateScrollbar();
    });
  });
}

function pageHead(title, subtitle) {
  return `<div class="page-head"><h1>${title}</h1><p>${subtitle}</p></div>`;
}

function statusCard() {
  const running = state.running;
  const ipc = featureInstalled('ipc-control');
  const stats = running && ipc
    ? `
      <div class="stats-grid">
        ${[
          ['Voice probability', '86%'],
          ['Profile score', '0.91'],
          ['VAD', '92%'],
          ['Isolation gain', '-6.3 dB'],
          ['Input level', '-18.4 dBFS'],
          ['Output gain', '+4.2 dB'],
          ['Latency', '11 ms'],
          ['Buffer', '1920/96000'],
        ]
          .map(
            ([label, value]) => `
          <div class="stat">
            <div class="stat-label">${label}</div>
            <div class="stat-value">${value}</div>
          </div>`
          )
          .join('')}
      </div>
      <div class="meters">
        <div class="meter-row"><span class="meter-label">Voice probability</span><span class="meter-track"><span class="meter-fill" style="width:86%"></span></span><span class="meter-value">86%</span></div>
        <div class="meter-row"><span class="meter-label">Input level</span><span class="meter-track"><span class="meter-fill ok" style="width:69%"></span></span><span class="meter-value">-18.4 dBFS</span></div>
      </div>
      <div class="chips">
        <span class="chip on">Neural mask ON</span>
        <span class="chip on">Neural VAD ON</span>
        <span class="chip">AEC off</span>
        <span class="chip accent">Pitch 142 Hz</span>
        <span class="chip accent">Profile 0.91</span>
        <span class="chip accent">VAD 92%</span>
        <span class="chip accent">Isolation -6.3 dB</span>
      </div>
      <div class="live-toggles">
        <button class="btn secondary small" type="button" data-toggle="bypass">Bypass: ${state.bypass ? 'ON' : 'off'}</button>
        <button class="btn secondary small" type="button" data-toggle="autoLevel" ${featureInstalled('auto-level') ? '' : 'disabled'}>Auto-level: ${state.autoLevel ? 'ON' : 'off'}</button>
        <button class="btn secondary small" type="button" data-toggle="presence" ${featureInstalled('stereo-presence') ? '' : 'disabled'}>Stereo presence: ${state.presence ? 'ON' : 'off'}</button>
        <button class="btn secondary small" type="button" data-action="label-me" ${featureInstalled('voice-isolation') ? '' : 'disabled'}>This is me</button>
        <button class="btn secondary small" type="button" data-action="label-not-me" ${featureInstalled('voice-isolation') ? '' : 'disabled'}>Not me</button>
      </div>`
    : '';
  return `
    <div class="card">
      <div class="hero">
        <div class="hero-left">
          <span class="status-dot ${running ? 'on' : ''}"></span>
          <div>
            <div class="hero-title">${running ? 'Processor is running' : 'Processor is stopped'}</div>
            <div class="hero-sub">${
              running
                ? 'Voice cleanup is active in the background.'
                : 'Pick your devices below, then click Start.'
            }</div>
          </div>
        </div>
        <div class="hero-actions">
          <button class="btn primary" type="button" data-action="start" ${running || !ipc || state.enroll ? 'disabled' : ''}>Start</button>
          <button class="btn secondary" type="button" data-action="stop" ${running && ipc ? '' : 'disabled'}>Stop</button>
        </div>
      </div>
      ${!ipc ? '<div class="notice warn" style="margin-top: 14px">Install \'Live IPC control\' in Features to start and stop voice processing from this app.</div>' : ''}
      ${ipc && running ? '<div class="tip" style="margin-top: 14px">You can minimize or close this window to the tray at any time. The processor keeps running in the background.</div>' : ''}
      ${stats}
    </div>`;
}

function renderHome() {
  const voiceOk = featureInstalled('voice-isolation');
  const autoOk = featureInstalled('auto-level');
  const presenceOk = featureInstalled('stereo-presence');
  return `
    ${pageHead('Voice processing', 'Control your microphone cleanup and see live status.')}
    ${statusCard()}
    <div class="section-title">Devices and sound</div>
    <div class="card">
      <div class="form-row">
        <div class="field-label">Input microphone</div>
        <div class="select">
          <select aria-label="Input microphone">
            <option>System default</option>
            <option>Steam Streaming Microphone</option>
            <option>USB Studio Microphone</option>
          </select>
          ${icon('chevron')}
        </div>
      </div>
      <div class="form-row">
        <div class="field-label">Output (virtual cable)</div>
        <div class="select">
          <select aria-label="Output device">
            <option>System default</option>
            <option>CABLE Input (VB-Audio Virtual Cable)</option>
            <option>Voicemod Virtual Audio Device</option>
          </select>
          ${icon('chevron')}
        </div>
      </div>
      <div class="tip-row">
        <button class="btn secondary small" type="button" data-action="refresh">Refresh device list</button>
        <span class="tip-bubble" tabindex="0" role="note" aria-label="Tip: ${esc(TIP_TEXT)}">
          <span class="info-dot" aria-hidden="true">i</span><span>Tip</span>
          <span class="tip-pop" role="tooltip">${TIP_TEXT}</span>
        </span>
      </div>
      <div class="divider"></div>
      <div class="control-row gain-row">
        <span class="control-label">Voice gain</span>
        <input class="num-box compact" type="text" data-gain value="${state.gain.toFixed(1)} dB" aria-label="Voice gain" />
      </div>
      <div class="control-row">
        <span class="control-label">Isolation</span>
        <input class="range" type="range" min="0" max="100" value="${Math.round(state.isolation * 100)}" data-range="isolation" aria-label="Isolation" ${voiceOk ? '' : 'disabled'} />
        <input class="num-box" type="text" value="${state.isolation.toFixed(2)}" data-value-for="isolation" readonly aria-label="Isolation value" />
      </div>
      <div class="control-row">
        <span class="control-label">Presence strength</span>
        <input class="range" type="range" min="0" max="100" value="${Math.round(state.presenceStrength * 100)}" data-range="presenceStrength" aria-label="Presence strength" ${presenceOk ? '' : 'disabled'} />
        <input class="num-box" type="text" value="${state.presenceStrength.toFixed(2)}" data-value-for="presenceStrength" readonly aria-label="Presence value" />
      </div>
      <div class="check-row">
        <label class="check ${autoOk ? '' : 'disabled'}"><input type="checkbox" data-check="autoLevel" ${state.autoLevel ? 'checked' : ''} ${autoOk ? '' : 'disabled'} /> Auto-level (AGC)</label>
        <label class="check ${presenceOk ? '' : 'disabled'}"><input type="checkbox" data-check="presence" ${state.presence ? 'checked' : ''} ${presenceOk ? '' : 'disabled'} /> Stereo presence</label>
      </div>
      ${voiceOk && autoOk && presenceOk ? '' : '<div class="tip" style="margin-top: 10px">Some controls are disabled because their feature modules are not installed.</div>'}
      <div class="inline-actions" style="margin-top: 0">
        <button class="btn primary" type="button" data-action="save">Save and apply</button>
      </div>
    </div>
    <div class="section-title">Voice profile</div>
    <div class="card">
      ${
        state.enroll
          ? `
        <div class="card-title">Recording your voice... keep talking normally.</div>
        <div class="progress"><span style="width:${Math.round(((12 - (state.enrollRemaining ?? 12)) / 12) * 100)}%"></span></div>
        <div class="tip">About ${state.enrollRemaining ?? 12} seconds remaining.</div>
        <div class="inline-actions">
          <button class="btn secondary" type="button" data-action="enroll-cancel">Cancel enrollment</button>
        </div>`
          : `
        <div class="stack-actions">
          <span class="field-label" style="width: auto; flex-basis: auto">Sample length</span>
          <input class="num-box compact" type="text" value="20 s" aria-label="Sample length" readonly />
          <button class="btn primary" type="button" data-action="enroll" ${state.running || !voiceOk ? 'disabled' : ''}>Enroll my voice</button>
        </div>
        <div class="tip" style="margin-top: 10px">${
          state.running
            ? 'Stop the processor before enrolling.'
            : !voiceOk
              ? 'Voice isolation is not installed.'
              : 'Speak naturally for the chosen time. This builds your pitch and voice profile for better isolation.'
        }</div>`
      }
      <div class="divider"></div>
      <div>
        <span class="pill-note ${state.enroll ? 'info' : 'ok'}">${state.enroll ? 'Listening...' : 'Voice profile is trained.'}</span>
      </div>
      <div class="tip mono" style="margin-top: 10px">Schema v3 · 64 bands · per-band variance · checksum valid · pitch 88–135 Hz<br />Voice profile: profile.toml</div>
    </div>`;
}

function renderCalibration() {
  const running = state.running && featureInstalled('ipc-control');
  const profiles = state.profiles
    .map(
      (p) => `
      <div class="profile-row">
        <span class="badge ${state.activeProfile === p.name ? 'accent' : ''}">${esc(p.name)}</span>
        <span class="profile-meta">me ${p.me} / not-me ${p.notMe}</span>
        ${state.activeProfile === p.name
          ? '<span class="badge success">Active</span>'
          : `<button class="btn secondary small" type="button" data-profile-use="${esc(p.name)}">Use profile</button>`}
      </div>`
    )
    .join('');
  return `
    ${pageHead('Calibration', 'Check live meters and label frames to improve your voice profile.')}
    <div class="card">
      <div class="card-title">Live calibration</div>
      <div class="card-sub">Live meters help you set gain and confirm the processor hears your voice.</div>
      ${running
        ? `
      <div class="meters">
        <div class="meter-row"><span class="meter-label">Voice probability</span><span class="meter-track"><span class="meter-fill" style="width:86%"></span></span><span class="meter-value">86%</span></div>
        <div class="meter-row"><span class="meter-label">Input level</span><span class="meter-track"><span class="meter-fill ok" style="width:69%"></span></span><span class="meter-value">-18.4 dBFS</span></div>
      </div>
      <div class="stats-grid">
        <div class="stat"><div class="stat-label">Voice probability</div><div class="stat-value">86%</div></div>
        <div class="stat"><div class="stat-label">Input level</div><div class="stat-value">-18.4 dBFS</div></div>
        <div class="stat"><div class="stat-label">Pitch</div><div class="stat-value">142 Hz</div></div>
        <div class="stat"><div class="stat-label">Profile</div><div class="stat-value">${esc(state.activeProfile)}</div></div>
      </div>
      <div class="profile-row"><span class="badge success">Pitch matches profile range</span><span class="profile-meta">Profile pitch range: 88 - 135 Hz</span></div>
      <div class="inline-actions">
        <button class="btn primary" type="button" data-action="label-me">ME</button>
        <button class="btn secondary" type="button" data-action="label-not-me">NOT ME</button>
        <span class="tip">Labels the most recent voiced frame and saves the profile.</span>
      </div>`
        : '<div class="tip">Start the processor on Home to see live voice probability, level, and pitch here. Live meters need the Live IPC control feature.</div>'}
    </div>
    <div class="card">
      <div class="card-title">Named voice profiles</div>
      <div class="card-sub">Save a separate voice profile for each microphone, room, or setup. Switching profiles applies live while the processor is running.</div>
      <div class="stack-actions">
        <input class="num-box wide" id="profile-name" type="text" maxlength="32" placeholder="Profile name (for example office)" value="${esc(state.profileNameDraft)}" aria-label="Profile name" />
        <button class="btn primary" type="button" data-action="profile-save">Save current as profile</button>
      </div>
      ${profiles || '<div class="tip">No named profiles saved yet. Type a name above and click Save.</div>'}
    </div>`;
}

function themePreview(c) {
  return `
    <div class="theme-preview" style="background:${c.bg}">
      <div class="tp-side" style="background:${c.panel}; border-color:${c.border}">
        <span class="tp-dot" style="background:${c.accent}"></span>
        <span class="tp-line" style="background:${c.accent}; width: 82%"></span>
        <span class="tp-line" style="background:${c.line}; width: 70%"></span>
        <span class="tp-line" style="background:${c.line}; width: 76%"></span>
      </div>
      <div class="tp-main">
        <span class="tp-line" style="background:${c.line}; width: 44%; height: 6px; opacity: 0.9"></span>
        <div class="tp-card" style="background:${c.panel}; border-color:${c.border}"></div>
        <div class="tp-card" style="background:${c.panel}; border-color:${c.border}; flex: .55"></div>
      </div>
    </div>`;
}

function colorRow(label, key, value, pickKey) {
  return `
    <div class="color-row">
      <span class="color-label">${label}</span>
      <input class="hex-input" type="text" maxlength="7" value="${esc(value)}" data-hex="${key}" aria-label="${label} hex color" />
      <input class="color-pick" type="color" value="${esc(value)}" data-color="${key}" aria-label="${label} color picker" />
      <button class="btn secondary small" type="button" data-pick="${pickKey}">Pick from screen</button>
    </div>`;
}

function renderSettings() {
  const accentOn = state.accent === 'windows' ? state.windowsAccent : state.accent;
  const trayOk = featureInstalled('tray-ui');
  const darkAccent = ensureContrast(accentOn, '#0b0e15', 4.5);
  const lightAccent = ensureContrast(ensureContrast(accentOn, '#ffffff', 4.5), '#f5f6fa', 4.5);
  const darkPrev = { bg: '#0b0e15', panel: '#151a26', border: '#283044', accent: darkAccent, line: '#3a455e' };
  const lightPrev = { bg: '#f5f6fa', panel: '#ffffff', border: '#e2e6ef', accent: lightAccent, line: '#cbd5e1' };
  const monoDark = { bg: '#0c0c0c', panel: '#191919', border: '#2e2e2e', accent: '#d6d6d6', line: '#464646' };
  const monoLight = { bg: '#f4f4f4', panel: '#ffffff', border: '#e2e2e2', accent: '#3f3f3f', line: '#c8c8c8' };
  const customDark = relLum(state.customBg) < 0.45;
  const customInk = customDark ? '#f1f5f9' : '#0f172a';
  let customCard = state.customCard;
  if (customDark && relLum(customCard) >= 0.45) customCard = mixHex(state.customBg, '#ffffff', 0.12);
  else if (!customDark && relLum(customCard) < 0.45) customCard = mixHex(state.customBg, '#ffffff', 0.7);
  const customPrev = {
    bg: state.customBg,
    panel: customCard,
    border: mixHex(customCard, customInk, 0.2),
    accent: accentOn,
    line: mixHex(customCard, customInk, 0.3),
  };
  const systemDark = window.matchMedia('(prefers-color-scheme: dark)').matches;
  const systemPrev = systemDark ? darkPrev : lightPrev;
  const monoPrev = state.theme === 'dark' ? monoDark : monoLight;
  const themes = [
    ['system', 'System', 'Follow Windows', systemPrev],
    ['light', 'Light', 'Bright surfaces', lightPrev],
    ['dark', 'Dark', 'Low light', darkPrev],
    ['monochrome', 'Monochrome', 'Grayscale only', monoPrev],
    ['custom', 'Custom', 'Your own colors', customPrev],
  ];
  const startupOptions = [
    ['off', 'Off', 'Do not start anything at sign-in.'],
    ['core', 'Core only - no tray icon', 'Runs the audio processor in the background. No window and no tray icon.'],
    ['tray', 'Core with tray icon', 'Runs the audio processor and shows a lightweight tray icon for quick controls.'],
  ];
  return `
    ${pageHead('Settings', 'Appearance, startup, and background behavior.')}
    <div class="card">
      <div class="card-title">Theme</div>
      <div class="card-sub">Choose how the app looks. System follows your Windows app theme. Monochrome removes all color.</div>
      <div class="theme-grid">
        ${themes
          .map(
            ([id, title, desc, preview]) => `
          <button class="theme-card ${state.themePref === id ? 'selected' : ''}" type="button" data-theme-pick="${id}">
            ${themePreview(preview)}
            <div class="theme-meta">
              <div>
                <div class="theme-name">${title}</div>
                <div class="theme-desc">${desc}</div>
              </div>
              <span class="theme-check">${icon('check')}</span>
            </div>
          </button>`
          )
          .join('')}
      </div>
    </div>
    <div class="card">
      <div class="card-title">Accent color</div>
      <div class="card-sub">Pick a highlight color for buttons, links, sliders, and selected items.</div>
      <div class="accent-swatches">
        <button class="swatch ${state.accent === 'windows' ? 'selected' : ''}" type="button" data-accent="windows" title="Windows accent (${state.windowsAccent})" aria-label="Windows accent" style="background:${state.windowsAccent}; color:${bestOn(state.windowsAccent)}">
          ${state.accent === 'windows' ? icon('check') : ''}
        </button>
        <button class="btn ${state.accent === 'windows' ? 'primary' : 'secondary'} small" type="button" data-accent="windows">Windows accent (${state.windowsAccent})</button>
        ${ACCENT_PRESETS.map(
          ([name, hex]) => `
          <button class="swatch ${state.accent === hex ? 'selected' : ''}" type="button" data-accent="${hex}" title="${name}" aria-label="${name} accent" style="background:${hex}; color:${bestOn(hex)}">
            ${state.accent === hex ? icon('check') : ''}
          </button>`
        ).join('')}
      </div>
      ${colorRow('Custom color', 'accent', state.accent === 'windows' ? state.windowsAccent : state.accent, 'accent')}
      <div class="tip" style="margin-top:10px">Pick from screen samples any pixel on your desktop. Left-click to pick a color; right-click or Esc cancels.</div>
      ${state.themePref === 'monochrome' ? '<div class="mono-note">The Monochrome theme ignores the accent color and uses grays only.</div>' : ''}
    </div>
    <div class="card">
      <div class="card-title">App icon color</div>
      <div class="card-sub">Choose the color of the app icon in the title bar, taskbar, tray, and shortcuts. It can be different from the accent color.</div>
      <div class="icon-row">
        ${micIconSvg(resolveIconColor(), 'settings-icon')}
        <span class="tip mono" style="margin-top:0">Icon color: ${esc(resolveIconColor())}</span>
      </div>
      <div class="inline-actions" style="margin-top:10px">
        ${[['app', 'App accent'], ['windows', 'Windows accent'], ['monochrome', 'Black and white']]
          .map(([id, label]) => `<button class="btn ${state.iconAccent === id ? 'primary' : 'secondary'} small" type="button" data-icon-accent="${id}">${label}</button>`)
          .join('')}
      </div>
      ${colorRow(
        'Custom icon color',
        'iconAccent',
        state.iconAccent === 'app' || state.iconAccent === 'windows' || state.iconAccent === 'monochrome'
          ? resolveIconColor()
          : state.iconAccent,
        'iconAccent'
      )}
      <div class="tip" style="margin-top:10px">Black and white uses neutral grays. A custom color changes only the icon, not the rest of the app.</div>
    </div>
    <div class="card">
      <div class="card-title">Language</div>
      <div class="card-sub">Language for navigation, tray labels, and key status messages. Other text stays in English.</div>
      <div class="inline-actions">
        ${[['en', 'English'], ['es', 'Español'], ['de', 'Deutsch']]
          .map(([code, label]) => `<button class="btn ${state.language === code ? 'primary' : 'secondary'} small" type="button" data-lang="${code}">${label}</button>`)
          .join('')}
      </div>
    </div>
    ${state.themePref === 'custom'
      ? `<div class="card">
      <div class="card-title">Custom theme colors</div>
      <div class="card-sub">Choose the window background and card color. Text, borders, and hover colors adjust automatically from the background.</div>
      ${colorRow('Background', 'customBg', state.customBg, 'customBg')}
      ${colorRow('Card and panel', 'customCard', state.customCard, 'customCard')}
    </div>`
      : ''}
    <div class="card">
      <div class="card-title">Window and tray</div>
      <div class="card-sub">Control what happens when you minimize or close the app window.</div>
      <div class="switch-row ${trayOk ? '' : 'disabled'}" id="tray-switch" role="switch" tabindex="${trayOk ? '0' : '-1'}" aria-checked="${state.closeToTray}" aria-disabled="${trayOk ? 'false' : 'true'}">
        <div class="switch-text">
          <strong>Minimize to tray when I minimize or close the window</strong>
          <span>The app window closes to free UI memory, while the tray icon and audio processor stay available. Turn this off to use the taskbar and close the window normally.</span>
        </div>
        <span class="switch ${state.closeToTray ? 'on' : ''}"></span>
      </div>
      ${trayOk ? '' : '<div class="mono-note">Install \'System tray controls\' on the Features page to use tray mode.</div>'}
    </div>
    <div class="card">
      <div class="card-title">Start with Windows</div>
      <div class="card-sub">Choose what runs when you sign in. No app window opens at sign-in.</div>
      <div class="choice-list">
        ${startupOptions
          .map(
            ([id, title, desc]) => `
          <button class="choice-card ${state.startup === id ? 'selected' : ''}" type="button" data-startup="${id}">
            <span class="radio-dot"></span>
            <span>
              <span class="choice-title">${title}</span>
              <span class="choice-desc" style="display:block">${desc}</span>
            </span>
          </button>`
          )
          .join('')}
      </div>
    </div>
    <div class="card">
      <div class="card-title">About</div>
      <div class="card-sub">Microphone Utilities v${state.version}. Schema v3 voice profiles, calibrated isolation score, neural AI, echo cancellation, auto-leveling, and stereo presence.</div>
      <div class="about-folder mono">Profile and settings folder: C:\\Users\\you\\AppData\\Roaming\\Microphone Utilities\\Microphone Utilities\\config</div>
      <div class="tip" style="margin-top:10px">Built with Rust, egui/eframe, and WiX Toolset. Credits and licenses are in the README (Credits) and docs/THIRD_PARTY.md.</div>
      <div class="tip" style="margin-top:6px">Shortcuts: Ctrl+1..8 switch pages, F5 refreshes, Esc cancels color picking or autoscroll. Middle-click the page to start autoscroll; click again to stop.</div>
    </div>
    <div class="footer-space"></div>`;
}

function featureAiControls(f) {
  const installed = featureInstalled(f.id);
  const rows = {
    'neural-isolation': ['mlEnabled', 'Neural speaker isolation', 'Blends a compact quantized neural mask with the DSP pipeline.'],
    'neural-vad': ['neuralVad', 'Neural voice activity detection', 'Blends a compact neural VAD probability with the DSP voice detector.'],
    'echo-cancellation': ['aec', 'Echo cancellation (AEC)', 'NLMS adaptive echo canceller using the Windows loopback reference.'],
    'loopback-reference': ['loopback', 'WASAPI loopback reference', 'Learns system audio as not-me so speaker playback is rejected.'],
  };
  const row = rows[f.id];
  if (!row || !installed) return '';
  const [key, title, desc] = row;
  return `
          <div class="feature-controls">
            <div class="switch-row" data-switch="${key}" role="switch" tabindex="0" aria-checked="${state[key]}" aria-disabled="false">
              <div class="switch-text"><strong>${title}</strong><span>${desc}</span></div>
              <span class="switch ${state[key] ? 'on' : ''}"></span>
            </div>
          </div>`;
}

function renderFeatures() {
  return `
    ${pageHead('Features', 'Install or uninstall feature modules. The running processor picks up changes within about a second.')}
    ${state.features
      .map((f) => {
        const badges = [
          f.core ? '<span class="badge">Core</span>' : '',
          f.installed ? '<span class="badge success">Installed</span>' : '',
          !f.installed ? '<span class="badge">Not installed</span>' : '',
        ]
          .filter(Boolean)
          .join('');
        return `
        <div class="card feature-card">
          <div class="feature-head">
            <span class="feature-name">${f.name}</span>
            <span class="feature-id">(${f.id})</span>
          </div>
          <div class="feature-badges">${badges}</div>
          <div class="feature-desc">${f.desc}</div>
          ${featureAiControls(f)}
          <div class="feature-divider"></div>
          <div class="feature-foot">
            <span class="feature-age">${f.installed ? `${f.age}.` : 'Not installed yet.'}</span>
            <button class="btn ${f.installed ? 'secondary' : 'primary'} small" type="button" data-feature="${f.id}">
              ${f.installed ? 'Uninstall' : 'Install'}
            </button>
          </div>
        </div>`;
      })
      .join('')}`;
}

function renderUpdates() {
  const updateOk = featureInstalled('auto-update');
  const busy = state.updateState === 'checking' || state.updateState === 'installing';
  const canCheck = updateOk && !busy;
  let extra = '';
  if (state.updateState === 'ready') {
    extra = `
      <div class="notice info" style="margin-top: 12px">
        Update v${NEXT_VERSION} is downloaded and staged. It installs using the timing below.
        <button class="btn primary small" type="button" data-action="install-now" ${updateOk ? '' : 'disabled'}>Install update now</button>
      </div>`;
  } else if (state.updateState === 'installing') {
    extra = `
      <div class="notice warn" style="margin-top: 12px">
        Installing update... Windows Installer is updating Microphone Utilities and shows its progress popup. The app restarts when it finishes.
      </div>`;
  } else if (state.updateState === 'done') {
    extra = `
      <div class="notice info" style="margin-top: 12px">
        Update complete. Version v${NEXT_VERSION} is installed.
      </div>`;
  }
  const checkLabel = state.updateState === 'checking' ? 'Checking...' : 'Check for updates';
  return `
    ${pageHead('Updates', 'Keep Microphone Utilities up to date from GitHub Releases.')}
    <div class="card">
      <div class="card-title">Update status</div>
      <div class="card-sub">${esc(state.updateMessage)}</div>
      <div class="tip" style="margin-top: 6px">Last checked: ${esc(state.lastChecked)}.</div>
      ${updateOk ? '' : '<div class="notice warn" style="margin-top: 10px">Install the \'Automatic updates\' feature on the Features page to check for updates and change update settings.</div>'}
      ${extra}
      <div class="inline-actions">
        <button class="btn primary" type="button" data-action="check" ${canCheck ? '' : 'disabled'}>${checkLabel}</button>
      </div>
    </div>
    <div class="section-title">Update preferences</div>
    <div class="card">
      <div class="switch-row ${updateOk ? '' : 'disabled'}" id="update-switch" role="switch" tabindex="${updateOk ? '0' : '-1'}" aria-checked="${state.autoUpdate}" aria-disabled="${updateOk ? 'false' : 'true'}">
        <div class="switch-text">
          <strong>Check for updates automatically</strong>
          <span>Look at GitHub Releases for new versions while the app is open.</span>
        </div>
        <span class="switch ${state.autoUpdate ? 'on' : ''}"></span>
      </div>
      <div class="tip" style="margin-top: 16px; font-weight: 600; color: var(--text)">When to install an update:</div>
      <div class="choice-list">
        ${[
          ['immediate', 'Immediately', 'Stops the live processor (needs Live IPC control), installs the update, and restarts right away.'],
          ['background', 'In the background', 'Installs when the app exits and reopens the new version.'],
          ['on-exit', 'On exit', 'Installs when the app is closed; it does not reopen automatically.'],
          ['next-launch', 'On next launch', 'Stages the update and installs it the next time the app starts.'],
        ]
          .map(
            ([id, title, desc]) => `
          <button class="choice-card ${state.updateMode === id ? 'selected' : ''} ${updateOk ? '' : 'disabled'}" type="button" data-mode="${id}" ${updateOk ? '' : 'disabled'}>
            <span class="radio-dot"></span>
            <span>
              <span class="choice-title">${title}</span>
              <span class="choice-desc" style="display:block">${desc}</span>
            </span>
          </button>`
          )
          .join('')}
      </div>
    </div>`;
}

function renderRecommendations() {
  const recs = recomputeRecommendations();
  const neverCandidates = state.features.filter((f) => f.installed && !f.core);
  const recCards = recs
    .map(
      (f) => `
      <div class="card">
        <div class="card-title">Uninstall unused feature: ${f.name}?</div>
        <div class="card-sub">Not used for ${f.unusedDays} days.</div>
        <div class="inline-actions">
          <button class="btn secondary" type="button" data-feature="${f.id}">Uninstall</button>
        </div>
      </div>`
    )
    .join('');

  return `
    ${pageHead('Uninstall recommendations', 'Uninstalling removes a feature module and turns off its related settings.')}
    ${
      state.recEnabled
        ? recCards || '<div class="notice info">No unused feature modules right now. Recommendations appear when an installed feature has not been used for the selected number of days.</div>'
        : '<div class="notice warn">Recommendations are turned off. Turn them back on below to see unused feature modules.</div>'
    }
    <div class="card">
      <div class="card-title">Recommendation settings</div>
      <div class="card-sub">Choose when the app suggests removing unused modules.
        <span class="saved-note ${state.recSaved ? 'saved' : ''}">${state.recSaved ? 'Saved' : 'Auto-save on'}</span>
      </div>
      <div class="switch-row ${state.recEnabled ? '' : ''}" id="rec-switch" role="switch" tabindex="0" aria-checked="${state.recEnabled}">
        <div class="switch-text">
          <strong>Recommend uninstalling unused features</strong>
          <span>Suggest feature modules that were not used for a long time.</span>
        </div>
        <span class="switch ${state.recEnabled ? 'on' : ''}"></span>
      </div>
      <div class="days-row">
        <span class="control-label">Unused after</span>
        <input class="num-box compact" type="number" min="1" max="3650" value="${state.recDays}" data-rec-days aria-label="Days without use" ${state.recEnabled ? '' : 'disabled'} />
        <span class="tip" style="margin-top: 0">days without use</span>
      </div>
      <div class="divider"></div>
      <div class="tip" style="margin-top: 0; font-weight: 600; color: var(--text)">Never recommend uninstalling:</div>
      <div class="never-list">
        ${neverCandidates
          .map(
            (f) => `
          <label class="check ${state.recEnabled ? '' : 'disabled'}">
            <input type="checkbox" data-never="${f.id}" ${state.recNever[f.id] ? 'checked' : ''} ${state.recEnabled ? '' : 'disabled'} /> ${f.name}
          </label>`
          )
          .join('')}
      </div>
      <div class="inline-actions">
        <button class="btn secondary" type="button" data-action="rec-off" ${state.recEnabled ? '' : 'disabled'}>Turn off recommendations</button>
      </div>
    </div>`;
}

function renderVersion() {
  const version = `v${state.version}`;
  const pill = document.querySelector('.version-pill');
  if (pill) pill.textContent = version;
  document.title = `Microphone Utilities · UI test preview (${version})`;
}

/* Update flow helpers (also callable from selftest.js). */
function finishUpdateCheck() {
  if (updateTimer) {
    clearTimeout(updateTimer);
    updateTimer = null;
  }
  if (state.updateState !== 'checking') return false;
  state.updateState = 'ready';
  state.lastChecked = 'just now';
  state.updateMessage = `Update v${NEXT_VERSION} is available and staged for install.`;
  if (typeof document !== 'undefined' && document.getElementById('page')) render();
  return true;
}

function beginUpdateCheck() {
  if (!featureInstalled('auto-update') || state.updateState === 'checking' || state.updateState === 'installing') return false;
  state.updateState = 'checking';
  state.updateMessage = 'Checking GitHub Releases...';
  if (typeof document !== 'undefined' && document.getElementById('page')) render();
  if (updateTimer) clearTimeout(updateTimer);
  updateTimer = setTimeout(() => {
    updateTimer = null;
    finishUpdateCheck();
  }, 800);
  return true;
}

function finishUpdateInstall() {
  if (updateTimer) {
    clearTimeout(updateTimer);
    updateTimer = null;
  }
  if (state.updateState !== 'installing') return false;
  state.updateState = 'done';
  state.version = NEXT_VERSION;
  state.lastChecked = 'just now';
  state.updateMessage = `Update complete. You are running v${NEXT_VERSION}.`;
  if (typeof document !== 'undefined' && document.getElementById('page')) render();
  return true;
}

function beginUpdateInstall() {
  if (!featureInstalled('auto-update') || state.updateState !== 'ready') return false;
  state.updateState = 'installing';
  state.updateMessage = 'Installing update...';
  if (typeof document !== 'undefined' && document.getElementById('page')) render();
  if (updateTimer) clearTimeout(updateTimer);
  updateTimer = setTimeout(() => {
    updateTimer = null;
    finishUpdateInstall();
  }, 1400);
  return true;
}

/** Reset preview state and timers (used by selftest.js). */
function resetPreviewState(search) {
  if (enrollTimer) { clearInterval(enrollTimer); enrollTimer = null; }
  if (updateTimer) { clearTimeout(updateTimer); updateTimer = null; }
  if (typeof diagTimer !== 'undefined' && diagTimer) { clearTimeout(diagTimer); diagTimer = null; }
  Object.keys(state).forEach((k) => delete state[k]);
  Object.assign(state, createInitialState());
  if (search) applyParams(search);
  if (typeof document !== 'undefined' && document.getElementById('page')) render();
  return state;
}

function render() {
  applyTheme();
  renderVersion();
  renderNav();
  document.getElementById('side-dot').classList.toggle('on', state.running);
  document.getElementById('proc-card').classList.toggle('on', state.running);
  document.getElementById('side-proc').textContent = state.running ? 'Processor running' : 'Processor stopped';
  document.getElementById('profile-name-line').textContent = state.activeProfile || 'profile.toml';
  const testBtn = document.getElementById('test-btn');
  testBtn.classList.toggle('on', state.testMode);
  testBtn.textContent = state.testMode ? 'Stop test' : 'Test microphone';

  const page = document.getElementById('page');
  const views = {
    home: renderHome,
    calibration: renderCalibration,
    features: renderFeatures,
    updates: renderUpdates,
    recommendations: renderRecommendations,
    settings: renderSettings,
    isolation: renderIsolationLab,
    diagnostics: renderDiagnostics,
  };
  const toast = state.toast
    ? `<div class="toast" role="status"><span>${esc(state.toast)}</span><button type="button" data-dismiss aria-label="Dismiss">×</button></div>`
    : '';
  const testBanner = state.testError
    ? `<div class="notice error" role="alert"><strong>Listening test failed.</strong> Audio stream unavailable: the output device could not be opened. <button class="btn secondary small" type="button" data-action="dismiss-test-error">Dismiss</button></div>`
    : state.testMode
      ? `<div class="notice info" role="status">Listening test is running. You should hear your processed microphone. <button class="btn secondary small" type="button" data-action="test-error">Simulate stream error</button></div>`
      : '';
  page.innerHTML = toast + testBanner + (views[state.tab] || renderHome)();
  bindPage();
  updateScrollbar();
}

function bindSwitch(id, onChange) {
  const el = document.getElementById(id);
  if (!el) return;
  const toggle = () => onChange();
  el.addEventListener('click', toggle);
  el.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' || e.key === ' ') {
      e.preventDefault();
      toggle();
    }
  });
}

function bindPage() {
  document.querySelectorAll('[data-dismiss]').forEach((el) => {
    el.addEventListener('click', () => {
      state.toast = '';
      render();
    });
  });

  document.querySelectorAll('#page [data-action]').forEach((el) => {
    el.addEventListener('click', () => {
      const a = el.dataset.action;
      if (a === 'start') {
        if (!featureInstalled('ipc-control') || state.enroll) return;
        state.running = true;
        state.toast = '';
        render();
      } else if (a === 'stop') {
        if (!featureInstalled('ipc-control')) return;
        state.running = false;
        state.toast = '';
        render();
      } else if (a === 'enroll') {
        if (!featureInstalled('voice-isolation') || state.running || state.enroll) return;
        state.enroll = true;
        state.enrollRemaining = 12;
        state.toast = '';
        if (enrollTimer) clearInterval(enrollTimer);
        enrollTimer = setInterval(() => {
          if (!state.enroll) {
            clearInterval(enrollTimer);
            enrollTimer = null;
            return;
          }
          state.enrollRemaining -= 1;
          if (state.enrollRemaining <= 0) {
            clearInterval(enrollTimer);
            enrollTimer = null;
            state.enroll = false;
            const profile = state.profiles.find((p) => p.name === state.activeProfile);
            if (profile) profile.me += 1;
            setToast('Voice profile saved (1 voiced frame).');
          }
          render();
        }, 1000);
        render();
      } else if (a === 'enroll-cancel') {
        if (enrollTimer) clearInterval(enrollTimer);
        enrollTimer = null;
        state.enroll = false;
        state.enrollRemaining = 12;
        setToast('Enrollment cancelled.');
        render();
      } else if (a === 'refresh') {
        setToast('Device list refreshed.');
        render();
      } else if (a === 'save') {
        setToast('Settings saved and applied.');
        render();
      } else if (a === 'check') {
        beginUpdateCheck();
      } else if (a === 'install-now') {
        beginUpdateInstall();
      } else if (a === 'lab-enroll') {
        if (!MUSim) return;
        state.labTrained = true;
        state.labRunCount += 1;
        setToast(`Enrolled synthetic profile ${labProfileKey()} (64 frames, schema v3 lab profile).`);
        render();
      } else if (a === 'lab-reset') {
        state.labTrained = false;
        setToast('Lab profile reset. Untrained profiles pass audio through.');
        render();
      } else if (a === 'diag-run') {
        startDiagnostics();
      } else if (a === 'test-error') {
        state.testMode = false;
        state.testError = true;
        state.toast = '';
        render();
      } else if (a === 'dismiss-test-error') {
        state.testError = false;
        render();
      } else if (a === 'label-me') {
        if (!featureInstalled('voice-isolation')) return;
        const active = state.profiles.find((p) => p.name === state.activeProfile);
        if (active) active.me += 1;
        setToast('Labeled recent audio as ME and updated profile.');
        render();
      } else if (a === 'label-not-me') {
        if (!featureInstalled('voice-isolation')) return;
        const active = state.profiles.find((p) => p.name === state.activeProfile);
        if (active) active.notMe += 1;
        setToast('Labeled recent audio as NOT ME and updated profile.');
        render();
      } else if (a === 'profile-save') {
        const input = document.getElementById('profile-name');
        const name = input ? input.value.trim() : '';
        if (!/^[A-Za-z0-9_-]{1,32}$/.test(name)) {
          setToast('Profile names use letters, digits, - or _ (up to 32 characters).');
        } else {
          const source = state.profiles.find((p) => p.name === state.activeProfile);
          const existing = state.profiles.find((p) => p.name === name);
          if (existing) {
            existing.me = source ? source.me : existing.me;
            existing.notMe = source ? source.notMe : existing.notMe;
          } else {
            state.profiles.push({ name, me: source ? source.me : 1, notMe: source ? source.notMe : 0 });
          }
          state.activeProfile = name;
          state.profileNameDraft = '';
          setToast(`Saved active profile as '${name}' and set it active.`);
        }
        render();
      } else if (a === 'rec-off') {
        state.recEnabled = false;
        state.recSaved = true;
        setToast('Recommendations turned off.');
        render();
      }
    });
  });

  document.querySelectorAll('[data-toggle]').forEach((el) => {
    el.addEventListener('click', () => {
      const key = el.dataset.toggle;
      if (key === 'autoLevel' && !featureInstalled('auto-level')) return;
      if (key === 'presence' && !featureInstalled('stereo-presence')) return;
      state[key] = !state[key];
      render();
    });
  });

  document.querySelectorAll('[data-theme-pick]').forEach((el) => {
    el.addEventListener('click', () => {
      state.themePref = el.dataset.themePick;
      render();
    });
  });

  document.querySelectorAll('[data-accent]').forEach((el) => {
    el.addEventListener('click', () => {
      state.accent = el.dataset.accent;
      if (state.accent === 'windows') setToast(`Accent now follows the Windows accent color (${state.windowsAccent}).`);
      render();
    });
  });

  document.querySelectorAll('[data-icon-accent]').forEach((el) => {
    el.addEventListener('click', () => {
      state.iconAccent = el.dataset.iconAccent;
      const labels = { app: 'App accent', windows: 'Windows accent', monochrome: 'Black and white' };
      setToast(`App icon color set to ${labels[state.iconAccent] || state.iconAccent}.`);
      render();
    });
  });

  document.querySelectorAll('[data-lang]').forEach((el) => {
    el.addEventListener('click', () => {
      state.language = el.dataset.lang;
      setToast('Language updated.');
      render();
    });
  });

  document.querySelectorAll('[data-profile-use]').forEach((el) => {
    el.addEventListener('click', () => {
      state.activeProfile = el.dataset.profileUse;
      setToast(`Switched to profile '${state.activeProfile}'.`);
      render();
    });
  });

  document.querySelectorAll('[data-switch]').forEach((el) => {
    const toggle = () => {
      const key = el.dataset.switch;
      const required = SWITCH_FEATURES[key];
      if (required && !featureInstalled(required)) return;
      state[key] = !state[key];
      const labels = {
        mlEnabled: 'Neural speaker isolation',
        neuralVad: 'Neural voice activity detection',
        aec: 'Echo cancellation',
        loopback: 'WASAPI loopback reference',
      };
      setToast(`${labels[key] || key} ${state[key] ? 'on' : 'off'}.`);
      render();
    };
    el.addEventListener('click', toggle);
    el.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); toggle(); }
    });
  });

  const saveColor = (key, raw) => {
    const value = normHex(raw);
    if (!value) return;
    // Typing the resolved Windows accent into the hex field must not silently
    // stop following the Windows accent color.
    if (
      key === 'accent' &&
      state.accent === 'windows' &&
      value === normHex(state.windowsAccent)
    ) {
      render();
      return;
    }
    state[key] = value;
    render();
  };

  // Hex text fields save a valid color immediately; invalid text reverts on blur.
  document.querySelectorAll('[data-hex]').forEach((el) => {
    el.addEventListener('change', () => saveColor(el.dataset.hex, el.value));
  });

  // Commit the native color box on change so re-rendering does not close the
  // browser color dialog while the user is still picking.
  document.querySelectorAll('[data-color]').forEach((el) => {
    el.addEventListener('change', () => saveColor(el.dataset.color, el.value));
  });

  // Eyedropper: uses the browser EyeDropper API when available (Chromium).
  document.querySelectorAll('[data-pick]').forEach((el) => {
    el.addEventListener('click', async () => {
      const key = el.dataset.pick;
      if (window.EyeDropper) {
        try {
          const result = await new window.EyeDropper().open();
          const picked = result && normHex(result.sRGBHex);
          if (picked) {
            state[key] = picked;
            render();
          }
        } catch (_) {
          /* User cancelled the eyedropper. */
        }
      } else {
        setToast(
          'Screen color picking works in Chromium browsers in this preview. Use the color box to choose a custom color.'
        );
        render();
      }
    });
  });

  bindSwitch('tray-switch', () => {
    if (!featureInstalled('tray-ui')) return;
    state.closeToTray = !state.closeToTray;
    render();
  });

  bindSwitch('update-switch', () => {
    if (!featureInstalled('auto-update')) return;
    state.autoUpdate = !state.autoUpdate;
    render();
  });

  bindSwitch('rec-switch', () => {
    state.recEnabled = !state.recEnabled;
    state.recSaved = true;
    setToast(state.recEnabled ? 'Recommendations turned on.' : 'Recommendations turned off.');
    render();
  });

  document.querySelectorAll('[data-startup]').forEach((el) => {
    el.addEventListener('click', () => {
      if (state.startup === el.dataset.startup) return;
      state.startup = el.dataset.startup;
      if (state.startup !== 'off') {
        const autostart = state.features.find((f) => f.id === 'autostart');
        if (autostart) autostart.installed = true;
      }
      render();
    });
  });

  document.querySelectorAll('[data-feature]').forEach((el) => {
    el.addEventListener('click', () => {
      const f = state.features.find((x) => x.id === el.dataset.feature);
      if (!f) return;
      f.installed = !f.installed;
      if (!f.installed) {
        delete state.recNever[f.id];
        if (f.id === 'auto-level') state.autoLevel = false;
        if (f.id === 'stereo-presence') state.presence = false;
        if (f.id === 'voice-isolation') state.isolation = 0;
        if (f.id === 'neural-isolation') state.mlEnabled = false;
        if (f.id === 'neural-vad') state.neuralVad = false;
        if (f.id === 'echo-cancellation') state.aec = false;
        if (f.id === 'loopback-reference') state.loopback = false;
        if (f.id === 'autostart') state.startup = 'off';
        if (f.id === 'tray-ui') state.closeToTray = false;
        if (f.id === 'auto-update') {
          state.updateState = 'idle';
          state.updateMessage = `You are running v${state.version}, the latest release.`;
        }
        if (f.id === 'ipc-control' && state.running) {
          state.running = false;
          setToast(`${f.name} uninstalled. The processor was stopped.`);
          render();
          return;
        }
      }
      setToast(f.installed ? `${f.name} installed.` : `${f.name} uninstalled.`);
      render();
    });
  });

  document.querySelectorAll('[data-lab-scenario]').forEach((el) => {
    el.addEventListener('click', () => {
      state.labScenario = el.dataset.labScenario;
      state.labRunCount += 1;
      render();
    });
  });

  document.querySelectorAll('[data-lab-profile]').forEach((el) => {
    el.addEventListener('click', () => {
      const next = el.dataset.labProfile === 'B' ? 'B' : 'A';
      if (next !== state.labProfile) {
        state.labProfile = next;
        state.labTrained = false;
        setToast(`Switched to voice ${next}. Enroll to train its lab profile.`);
      }
      render();
    });
  });

  document.querySelectorAll('[data-mode]').forEach((el) => {
    el.addEventListener('click', () => {
      if (!featureInstalled('auto-update')) return;
      state.updateMode = el.dataset.mode;
      render();
    });
  });

  document.querySelectorAll('[data-range]').forEach((el) => {
    el.addEventListener('input', () => {
      const key = el.dataset.range;
      const value = Number(el.value) / 100;
      state[key] = value;
      const box = document.querySelector(`[data-value-for="${key}"]`);
      if (box) box.value = value.toFixed(2);
    });
  });

  const gainBox = document.querySelector('[data-gain]');
  if (gainBox) {
    gainBox.addEventListener('change', () => {
      const parsed = parseFloat(gainBox.value.replace(/[^0-9+\-.]/g, ''));
      state.gain = Number.isFinite(parsed) ? Math.max(-120, Math.min(120, parsed)) : 0;
      gainBox.value = `${state.gain.toFixed(1)} dB`;
    });
  }

  document.querySelectorAll('[data-check]').forEach((el) => {
    el.addEventListener('change', () => {
      const key = el.dataset.check;
      if (key === 'autoLevel' && !featureInstalled('auto-level')) {
        el.checked = state.autoLevel;
        return;
      }
      if (key === 'presence' && !featureInstalled('stereo-presence')) {
        el.checked = state.presence;
        return;
      }
      state[key] = el.checked;
      render();
    });
  });

  const profileName = document.getElementById('profile-name');
  if (profileName) {
    profileName.addEventListener('input', () => {
      state.profileNameDraft = profileName.value;
    });
    profileName.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        e.preventDefault();
        const save = document.querySelector('[data-action="profile-save"]');
        if (save) save.click();
      }
    });
  }

  const recDays = document.querySelector('[data-rec-days]');
  if (recDays) {
    recDays.addEventListener('change', () => {
      if (!state.recEnabled) return;
      const parsed = parseInt(recDays.value, 10);
      state.recDays = Number.isFinite(parsed) ? Math.max(1, Math.min(3650, parsed)) : 30;
      state.recSaved = true;
      render();
    });
  }

  document.querySelectorAll('[data-never]').forEach((el) => {
    el.addEventListener('change', () => {
      state.recNever[el.dataset.never] = el.checked;
      state.recSaved = true;
      render();
    });
  });
}

/* DOM wiring only runs in a browser page that has the preview skeleton. */
if (typeof document !== 'undefined' && document.getElementById('scroll-area')) {
/* Custom scrollbar mirroring the native floating bar: thin strip at rest,
   slightly wider on hover, draggable, and still (no transitions). */
const scrollArea = document.getElementById('scroll-area');
const rail = document.getElementById('scroll-rail');
const thumb = document.getElementById('scroll-thumb');
let dragging = false;
let dragOffset = 0;

function updateScrollbar() {
  const view = scrollArea.clientHeight;
  const total = scrollArea.scrollHeight;
  const trackH = rail.clientHeight;
  if (total <= view + 1) {
    rail.style.display = 'none';
    return;
  }
  rail.style.display = '';
  const thumbH = Math.max(36, Math.round((view / total) * trackH));
  const maxTop = trackH - thumbH;
  const top = Math.round((scrollArea.scrollTop / (total - view)) * maxTop);
  thumb.style.height = `${thumbH}px`;
  thumb.style.top = `${top}px`;
}

scrollArea.addEventListener('scroll', updateScrollbar);
window.addEventListener('resize', updateScrollbar);
new ResizeObserver(updateScrollbar).observe(document.getElementById('page'));

/* Slightly faster wheel scrolling: 1.25x the normal notch distance. */
scrollArea.addEventListener(
  'wheel',
  (e) => {
    if (e.ctrlKey) return;
    e.preventDefault();
    let dy = e.deltaY;
    if (e.deltaMode === 1) dy *= 20;
    else if (e.deltaMode === 2) dy *= scrollArea.clientHeight;
    scrollArea.scrollTop += dy * 1.25;
    updateScrollbar();
  },
  { passive: false }
);

thumb.addEventListener('pointerdown', (e) => {
  dragging = true;
  dragOffset = e.clientY - thumb.getBoundingClientRect().top;
  rail.classList.add('dragging');
  thumb.setPointerCapture(e.pointerId);
  e.preventDefault();
});
thumb.addEventListener('pointermove', (e) => {
  if (!dragging) return;
  const trackRect = rail.getBoundingClientRect();
  const thumbH = thumb.getBoundingClientRect().height;
  const maxTop = trackRect.height - thumbH;
  const nextTop = Math.min(Math.max(e.clientY - trackRect.top - dragOffset, 0), maxTop);
  const ratio = maxTop > 0 ? nextTop / maxTop : 0;
  scrollArea.scrollTop = ratio * (scrollArea.scrollHeight - scrollArea.clientHeight);
  updateScrollbar();
});
function endDrag() {
  dragging = false;
  rail.classList.remove('dragging');
}
thumb.addEventListener('pointerup', endDrag);
thumb.addEventListener('pointercancel', endDrag);

rail.addEventListener('pointerdown', (e) => {
  if (e.target === thumb) return;
  const rect = rail.getBoundingClientRect();
  const ratio = Math.min(Math.max((e.clientY - rect.top) / rect.height, 0), 1);
  scrollArea.scrollTop = ratio * (scrollArea.scrollHeight - scrollArea.clientHeight);
  updateScrollbar();
});

/* Middle-click autoscroll mirroring the native app: middle click sets an
   anchor, moving the pointer away scrolls proportionally, any click or Esc
   stops it. */
let autoScroll = null;
let autoRaf = 0;
let autoGuard = null;
function removeAutoGuard() {
  if (autoGuard) { autoGuard.remove(); autoGuard = null; }
}
function stopAutoScroll(keepGuard = false) {
  if (!autoScroll) {
    if (!keepGuard) removeAutoGuard();
    return;
  }
  autoScroll.ring.remove();
  if (!keepGuard) removeAutoGuard();
  autoScroll = null;
  cancelAnimationFrame(autoRaf);
  document.removeEventListener('pointermove', onAutoMove, true);
  document.removeEventListener('keydown', onAutoKey, true);
}
function onAutoMove(e) {
  if (autoScroll) autoScroll.pointer = { x: e.clientX, y: e.clientY };
}
function onAutoStop(e) {
  if (e) { e.preventDefault(); e.stopPropagation(); }
  if (!autoScroll) return;
  // Keep the full-window guard through pointerup/click so the stopping click
  // lands on the guard, never on the control underneath. It is removed just
  // after the click event, so the next click works normally.
  const guard = autoGuard;
  stopAutoScroll(true);
  document.addEventListener('pointerup', () => {
    setTimeout(() => { if (autoGuard === guard) removeAutoGuard(); }, 0);
  }, { once: true, capture: true });
}
function onAutoKey(e) { if (e.key === 'Escape') stopAutoScroll(); }
function autoStep(now) {
  if (!autoScroll) return;
  const dt = Math.min(Math.max((now - autoScroll.last) / 1000, 0), 0.05);
  autoScroll.last = now;
  const dy = autoScroll.pointer.y - autoScroll.y;
  const mag = Math.abs(dy);
  let dir = '';
  if (mag > 10) {
    const speed = Math.sign(dy) * Math.min((mag - 10) * 34, 6400);
    scrollArea.scrollTop += speed * dt;
    updateScrollbar();
    dir = dy > 0 ? 'down' : 'up';
  }
  autoScroll.ring.dataset.dir = dir;
  autoRaf = requestAnimationFrame(autoStep);
}
scrollArea.addEventListener('pointerdown', (e) => {
  if (e.button !== 1) return;
  e.preventDefault();
  stopAutoScroll();
  const host = document.querySelector('.window').getBoundingClientRect();
  const ring = document.createElement('div');
  ring.className = 'autoscroll-ring';
  ring.style.left = `${e.clientX - host.left - 17}px`;
  ring.style.top = `${e.clientY - host.top - 17}px`;
  document.querySelector('.window').appendChild(ring);
  autoGuard = document.createElement('div');
  autoGuard.className = 'autoscroll-guard';
  document.querySelector('.window').appendChild(autoGuard);
  autoGuard.addEventListener('pointerdown', (e) => {
    if (autoGuard) {
      try { autoGuard.setPointerCapture(e.pointerId); } catch (_) { /* ignore */ }
    }
    onAutoStop(e);
  }, true);
  autoScroll = { x: e.clientX, y: e.clientY, pointer: { x: e.clientX, y: e.clientY }, ring, last: performance.now() };
  document.addEventListener('pointermove', onAutoMove, true);
  document.addEventListener('keydown', onAutoKey, true);
  autoRaf = requestAnimationFrame(autoStep);
});
scrollArea.addEventListener('auxclick', (e) => { if (e.button === 1) e.preventDefault(); });

document.querySelectorAll('.caption[data-action="caption"]').forEach((el) => {
  el.addEventListener('click', () => {
    setToast(`${el.getAttribute('aria-label')} is handled by the native window in the desktop app.`);
    render();
  });
});

document.getElementById('test-btn').addEventListener('click', () => {
  state.testMode = !state.testMode;
  if (state.testMode) state.testError = false;
  setToast(state.testMode ? 'Listening test started (preview only).' : 'Listening test stopped.');
  render();
});

/* Keyboard shortcuts matching the native app: Ctrl+1..8 switch tabs, F5
   refreshes. Esc autoscroll handling lives in the capture listener above. */
document.addEventListener('keydown', (e) => {
  const target = e.target;
  const tag = target && target.tagName ? target.tagName : '';
  const editing = tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || (target && target.isContentEditable);
  if ((e.ctrlKey || e.metaKey) && !e.altKey && !editing && /^[1-8]$/.test(e.key)) {
    const next = TABS[Number(e.key) - 1];
    if (next) {
      e.preventDefault();
      state.tab = next.id;
      state.toast = '';
      render();
      document.getElementById('scroll-area').scrollTop = 0;
      updateScrollbar();
    }
    return;
  }
  if (e.key === 'F5') {
    e.preventDefault();
    if (state.tab === 'updates') setToast(`Update status refreshed. You are running v${state.version}.`);
    else setToast('Refreshed.');
    render();
  }
});

render();
} // end DOM wiring

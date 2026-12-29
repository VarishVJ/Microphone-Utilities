/*
 * Test-only visual prototype for the native Microphone Utilities GUI.
 * This file is NOT shipped in the app or installers. It exists so the layout,
 * colors, typography, themes, scrollbar hover and Settings interactions can be
 * reviewed and screenshot-tested in a browser.
 */

const ICONS = {
  home: '<svg viewBox="0 0 24 24"><path d="M3.5 10.5 12 3.8l8.5 6.7"/><path d="M5.5 9.6V20h13V9.6"/><path d="M9.8 20v-5.6h4.4V20"/></svg>',
  features: '<svg viewBox="0 0 24 24"><rect x="3.5" y="3.5" width="7" height="7" rx="1.7"/><rect x="13.5" y="3.5" width="7" height="7" rx="1.7"/><rect x="3.5" y="13.5" width="7" height="7" rx="1.7"/><rect x="13.5" y="13.5" width="7" height="7" rx="1.7"/></svg>',
  updates: '<svg viewBox="0 0 24 24"><path d="M20 11.5A8 8 0 1 0 18 17"/><path d="M20 5.5v6h-6"/></svg>',
  recommendations: '<svg viewBox="0 0 24 24"><path d="m12 3.6 2.4 5.1 5.6.8-4 3.9.9 5.5-4.9-2.6-4.9 2.6.9-5.5-4-3.9 5.6-.8L12 3.6Z"/></svg>',
  settings: '<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="3.1"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.9l.1.1a2 2 0 1 1-2.9 2.9l-.1-.1a1.7 1.7 0 0 0-1.9-.3 1.7 1.7 0 0 0-1 1.6V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.6 1.7 1.7 0 0 0-1.9.3l-.1.1a2 2 0 1 1-2.9-2.9l.1-.1a1.7 1.7 0 0 0 .3-1.9 1.7 1.7 0 0 0-1.6-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.6-1.1 1.7 1.7 0 0 0-.3-1.9l-.1-.1a2 2 0 1 1 2.9-2.9l.1.1a1.7 1.7 0 0 0 1.9.3h.1a1.7 1.7 0 0 0 1-1.6V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.6 1.7 1.7 0 0 0 1.9-.3l.1-.1a2 2 0 1 1 2.9 2.9l-.1.1a1.7 1.7 0 0 0-.3 1.9v.1a1.7 1.7 0 0 0 1.6 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1Z"/></svg>',
  check: '<svg viewBox="0 0 12 12"><path d="m2 6.2 2.6 2.6L10 3.4"/></svg>',
  chevron: '<svg viewBox="0 0 14 14"><path d="m3.5 5.2 3.5 3.6 3.5-3.6"/></svg>',
};

const TABS = [
  { id: 'home', label: 'Home', icon: 'home', group: 'workspace' },
  { id: 'features', label: 'Features', icon: 'features', group: 'workspace' },
  { id: 'updates', label: 'Updates', icon: 'updates', group: 'workspace' },
  { id: 'recommendations', label: 'Recommendations', icon: 'recommendations', group: 'workspace' },
  { id: 'settings', label: 'Settings', icon: 'settings', group: 'system' },
];

const FEATURES = [
  { id: 'voice-isolation', name: 'Voice isolation', desc: 'Learned voice profile, adaptive noise gate, and transient protection for cleaner speech.', installed: true, core: true, age: 'used 2 minutes ago' },
  { id: 'auto-level', name: 'Auto-level', desc: 'Keeps your speaking volume steady with a smooth automatic gain control.', installed: true, core: false, age: 'used 2 hours ago' },
  { id: 'stereo-presence', name: 'Stereo presence', desc: 'Adds gentle width and clarity so the cleaned mic sounds natural, not flat.', installed: true, core: false, age: 'used yesterday' },
  { id: 'calibration', name: 'Guided calibration', desc: 'Walks through microphone placement, gain, and a short voice check.', installed: false, core: false, age: '' },
  { id: 'ipc-control', name: 'Live IPC control', desc: 'Local control channel for live status, Start/Stop, and quick toggle commands.', installed: true, core: false, age: 'used 5 minutes ago' },
  { id: 'offline-processing', name: 'Offline WAV processing', desc: 'Clean existing recordings or a whole folder of WAV files in one pass.', installed: true, core: false, age: 'used 12 days ago' },
  { id: 'tray-ui', name: 'System tray controls', desc: 'A lightweight tray helper for Open, Start/Stop, Bypass, and quick gain changes.', installed: true, core: false, age: 'used 3 minutes ago' },
  { id: 'autostart', name: 'Logon auto-start', desc: 'Starts the background processor quietly when you sign in to Windows.', installed: true, core: false, age: 'used 3 days ago' },
  { id: 'auto-update', name: 'Automatic updates', desc: 'Checks GitHub Releases, verifies the SHA-256 checksum, and stages new versions.', installed: true, core: false, age: 'used 3 minutes ago' },
];

const state = {
  tab: 'home',
  theme: 'light',
  themePref: 'system',
  running: false,
  bypass: false,
  autoLevel: true,
  presence: true,
  closeToTray: true,
  startup: 'off',
  enroll: false,
  features: FEATURES.map((f) => ({ ...f })),
};

const params = new URLSearchParams(location.search);
if (params.get('tab')) state.tab = params.get('tab');
if (params.get('theme')) {
  state.themePref = params.get('theme');
  state.theme = params.get('theme') === 'dark' ? 'dark' : 'light';
}
if (params.get('running') === '1') state.running = true;
if (params.get('startup')) state.startup = params.get('startup');
applyTheme();

function applyTheme() {
  document.documentElement.dataset.theme = state.theme;
}

function icon(name) {
  return ICONS[name] || '';
}

function renderNav() {
  for (const group of ['workspace', 'system']) {
    const el = document.getElementById(`nav-${group}`);
    el.innerHTML = TABS.filter((t) => t.group === group)
      .map(
        (t) => `
        <button class="nav-item ${state.tab === t.id ? 'active' : ''}" type="button" data-tab="${t.id}"
          aria-current="${state.tab === t.id ? 'page' : 'false'}">
          ${icon(t.icon)}<span>${t.label}</span>
        </button>`
      )
      .join('');
  }
  document.querySelectorAll('[data-tab]').forEach((btn) => {
    btn.addEventListener('click', () => {
      state.tab = btn.dataset.tab;
      render();
      document.getElementById('scroll-area').scrollTop = 0;
    });
  });
}

function pageHead(title, subtitle) {
  return `<div class="page-head"><h1>${title}</h1><p>${subtitle}</p></div>`;
}

function statusCard() {
  const running = state.running;
  const stats = running
    ? `
      <div class="stats-grid">
        ${[
          ['Voice probability', '86%'],
          ['Input level', '-18.4 dBFS'],
          ['Output gain', '+4.2 dB'],
          ['Latency', '11 ms'],
          ['DSP time', '38.6 us'],
          ['Buffer', '1920/96000'],
          ['Peak buffer', '2400'],
          ['Underruns', '0'],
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
      <div class="live-toggles">
        <button class="btn secondary small" type="button" data-toggle="bypass">Bypass: ${state.bypass ? 'ON' : 'off'}</button>
        <button class="btn secondary small" type="button" data-toggle="autoLevel">Auto-level: ${state.autoLevel ? 'ON' : 'off'}</button>
        <button class="btn secondary small" type="button" data-toggle="presence">Stereo presence: ${state.presence ? 'ON' : 'off'}</button>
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
          <button class="btn primary" type="button" data-action="start" ${running ? 'disabled' : ''}>Start</button>
          <button class="btn secondary" type="button" data-action="stop" ${running ? '' : 'disabled'}>Stop</button>
        </div>
      </div>
      ${running ? '' : '<div class="tip" style="margin-top: 12px">You can minimize or close this window to the tray at any time. The processor keeps running in the background.</div>'}
      ${stats}
    </div>`;
}

function renderHome() {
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
      <div class="inline-actions" style="margin-top: 10px">
        <button class="btn secondary small" type="button" data-action="refresh">Refresh device list</button>
        <span class="tip">Tip: pick a virtual audio cable input (for example VB-CABLE) as the output so apps can use the cleaned microphone.</span>
      </div>
      <div class="divider"></div>
      <div class="slider-row">
        <span class="slider-label">Voice gain</span>
        <input class="num-box" type="text" value="0.0 dB" aria-label="Voice gain" />
        <span class="slider-label" style="width: auto; flex-basis: auto; margin-left: 10px">Isolation</span>
        <input class="range" type="range" min="0" max="100" value="55" aria-label="Isolation" />
        <input class="num-box" type="text" value="0.55" aria-label="Isolation value" />
      </div>
      <div class="slider-row" style="margin-bottom: 13px">
        <span class="slider-label">Presence strength</span>
        <input class="range" type="range" min="0" max="100" value="70" aria-label="Presence strength" />
        <input class="num-box" type="text" value="0.70" aria-label="Presence value" />
        <label class="check"><input type="checkbox" checked /> Auto-level (AGC)</label>
        <label class="check"><input type="checkbox" checked /> Stereo presence</label>
      </div>
      <div class="inline-actions" style="margin-top: 14px">
        <button class="btn primary" type="button" data-action="save">Save and apply</button>
      </div>
    </div>
    <div class="section-title">Voice profile</div>
    <div class="card">
      ${
        state.enroll
          ? `
        <div class="card-title" style="font-size: 14.5px">Recording your voice... keep talking normally.</div>
        <div class="progress"><span></span></div>
        <div class="tip">About 12 seconds remaining.</div>`
          : `
        <div class="inline-actions" style="margin-top: 0">
          <span class="field-label" style="width: auto; flex-basis: auto">Sample length</span>
          <input class="num-box" type="text" value="20 s" aria-label="Sample length" />
          <button class="btn primary" type="button" data-action="enroll" ${state.running ? 'disabled' : ''}>Enroll my voice</button>
          <span class="tip">${state.running ? 'Stop the processor before enrolling.' : 'Speak naturally for the chosen time. This builds your pitch and voice profile for better isolation.'}</span>
        </div>`
      }
      <div class="divider"></div>
      <div>
        <span class="pill-note ${state.enroll ? 'info' : 'ok'}">${state.enroll ? 'Listening...' : 'Voice profile is trained.'}</span>
      </div>
      <div class="tip mono" style="margin-top: 9px">Schema v2 · 64 bands · checksum valid · pitch 118–236 Hz<br />Voice profile: profile.toml</div>
    </div>`;
}

function themePreview(kind) {
  const colors = {
    light: { bg: '#f5f6fa', panel: '#ffffff', border: '#e5e8f0', accent: '#4f46e5', line: '#d3d9e6' },
    dark: { bg: '#0b0e15', panel: '#151a26', border: '#232a3a', accent: '#7c83ff', line: '#313a4f' },
  };
  const c = colors[kind];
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

function renderSettings() {
  const themes = [
    ['system', 'System', 'Follow Windows', state.theme === 'dark' ? 'dark' : 'light'],
    ['light', 'Light', 'Bright surfaces', 'light'],
    ['dark', 'Dark', 'Low light', 'dark'],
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
      <div class="card-sub">Choose how the app looks. System follows your Windows app theme.</div>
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
      <div class="card-title">Window and tray</div>
      <div class="card-sub">Control what happens when you minimize or close the app window.</div>
      <div class="switch-row" id="tray-switch" role="switch" tabindex="0" aria-checked="${state.closeToTray}">
        <div class="switch-text">
          <strong>Minimize to tray when I minimize or close the window</strong>
          <span>The app window closes to free UI memory, while the tray icon and audio processor stay available. Turn this off to use the taskbar and close the window normally.</span>
        </div>
        <span class="switch ${state.closeToTray ? 'on' : ''}"></span>
      </div>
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
      <div class="card-sub">Microphone Utilities v0.9.3. Background voice isolation, auto-leveling, and stereo presence.</div>
      <div class="about-folder mono">Profile and settings folder: C:\\Users\\you\\AppData\\Roaming\\Microphone Utilities\\Microphone Utilities\\config</div>
    </div>
    <div class="footer-space"></div>`;
}

function renderFeatures() {
  return `
    ${pageHead('Features', 'Install only the modules you need. Core voice isolation is always on.')}
    ${state.features
      .map((f) => {
        const badges = [
          f.core ? '<span class="badge">core</span>' : '',
          f.installed ? '<span class="badge success">installed</span>' : '',
        ].join('');
        return `
        <div class="card feature-card">
          <div class="feature-head">
            <span class="feature-name">${f.name}</span>
            <span class="feature-id">${f.id}</span>
            ${badges}
          </div>
          <div class="feature-desc">${f.desc}</div>
          <div class="feature-foot">
            <span class="feature-age">${f.installed ? `Last used ${f.age}.` : 'Not installed.'}</span>
            <button class="btn ${f.installed ? 'secondary' : 'primary'} small" type="button" data-feature="${f.id}">
              ${f.installed ? 'Uninstall' : 'Install'}
            </button>
          </div>
        </div>`;
      })
      .join('')}`;
}

function renderUpdates() {
  return `
    ${pageHead('Updates', 'Keep Microphone Utilities up to date from GitHub Releases.')}
    <div class="card">
      <div class="card-title">Update status</div>
      <div class="card-sub" style="margin-top: 8px">You are running v0.9.3, the latest release.</div>
      <div class="tip" style="margin-top: 5px">Last checked: 3 minutes ago.</div>
      <div class="inline-actions" style="margin-top: 14px">
        <button class="btn primary" type="button" data-action="check">Check for updates</button>
      </div>
    </div>
    <div class="section-title">Update preferences</div>
    <div class="card">
      <label class="check"><input type="checkbox" checked /> Check for updates automatically</label>
      <div class="tip" style="margin-top: 12px; font-weight: 500; color: var(--text)">When to install an update:</div>
      <div class="choice-list">
        ${[
          ['next-launch', 'On next launch', 'Stages the update, then installs and restarts the next time you open the app.'],
          ['immediate', 'Immediately', 'Stops the processor, installs the update, and restarts right away.'],
          ['on-exit', 'On exit', 'Installs the update when you quit, without reopening the app.'],
          ['background', 'In the background', 'Installs and restarts while you are not using the app.'],
        ]
          .map(
            ([id, title, desc], i) => `
          <button class="choice-card ${i === 0 ? 'selected' : ''}" type="button" data-mode="${id}">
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
  return `
    ${pageHead('Uninstall recommendations', 'Uninstalling removes a feature module and turns off its related settings.')}
    <div class="notice info">Recommendations are based on features you have not used recently. You can turn them off at any time.</div>
    <div class="card">
      <div class="card-title" style="font-size: 15px">Offline WAV processing</div>
      <div class="card-sub">Not used for 12 days.</div>
      <div class="inline-actions" style="margin-top: 12px">
        <button class="btn secondary" type="button" data-feature="offline-processing">Uninstall</button>
      </div>
    </div>
    <div class="card">
      <div class="card-title" style="font-size: 15px">Guided calibration</div>
      <div class="card-sub">Not used for 43 days.</div>
      <div class="inline-actions" style="margin-top: 12px">
        <button class="btn secondary" type="button" data-feature="calibration">Uninstall</button>
      </div>
    </div>`;
}

function render() {
  applyTheme();
  renderNav();
  document.getElementById('side-dot').classList.toggle('on', state.running);
  document.getElementById('proc-card').classList.toggle('on', state.running);
  document.getElementById('side-proc').textContent = state.running ? 'Processor running' : 'Processor stopped';

  const page = document.getElementById('page');
  const views = {
    home: renderHome,
    features: renderFeatures,
    updates: renderUpdates,
    recommendations: renderRecommendations,
    settings: renderSettings,
  };
  page.innerHTML = (views[state.tab] || renderHome)();
  bindPage();
  requestAnimationFrame(updateScrollbar);
}

function bindPage() {
  document.querySelectorAll('[data-action]').forEach((el) => {
    if (el.dataset.bound) return;
    el.dataset.bound = '1';
    el.addEventListener('click', () => {
      const a = el.dataset.action;
      if (a === 'start') {
        state.running = true;
        render();
      } else if (a === 'stop') {
        state.running = false;
        render();
      } else if (a === 'enroll') {
        state.enroll = !state.enroll;
        render();
      }
    });
  });
  document.querySelectorAll('[data-toggle]').forEach((el) => {
    el.addEventListener('click', () => {
      state[el.dataset.toggle] = !state[el.dataset.toggle];
      render();
    });
  });
  document.querySelectorAll('[data-theme-pick]').forEach((el) => {
    el.addEventListener('click', () => {
      state.themePref = el.dataset.themePick;
      if (state.themePref === 'dark') state.theme = 'dark';
      else if (state.themePref === 'light') state.theme = 'light';
      else state.theme = window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light';
      render();
    });
  });
  const traySwitch = document.getElementById('tray-switch');
  if (traySwitch) {
    const toggle = () => {
      state.closeToTray = !state.closeToTray;
      render();
    };
    traySwitch.addEventListener('click', toggle);
    traySwitch.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        toggle();
      }
    });
  }
  document.querySelectorAll('[data-startup]').forEach((el) => {
    el.addEventListener('click', () => {
      state.startup = el.dataset.startup;
      render();
    });
  });
  document.querySelectorAll('[data-feature]').forEach((el) => {
    el.addEventListener('click', () => {
      const f = state.features.find((x) => x.id === el.dataset.feature);
      if (f) f.installed = !f.installed;
      render();
    });
  });
  document.querySelectorAll('[data-mode]').forEach((el) => {
    el.addEventListener('click', () => {
      document.querySelectorAll('[data-mode]').forEach((x) => x.classList.remove('selected'));
      el.classList.add('selected');
    });
  });
}

/* Custom scrollbar mirroring the egui floating bar: visible thin handle, widens on rail hover, draggable. */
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
});

render();

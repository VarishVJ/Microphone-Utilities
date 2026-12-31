/*
 * Microphone Utilities v1.2.0 preview views: Isolation Lab and Diagnostics.
 * Loaded after isolation-sim.js and before app.js. Functions use the globals
 * defined in app.js (state, render, setToast, pageHead, esc, featureInstalled)
 * at call time; nothing runs at load time.
 */

function labProfileKey() {
  return state.labProfile === 'B' ? 'B' : 'A';
}

function labEnrolledProfile() {
  if (!state.labTrained) return MUSim.emptyProfile(labProfileKey());
  return MUSim.enrollProfile(labProfileKey());
}

function labScenarioLabel(id) {
  const s = MUSim.SCENARIOS.find((x) => x.id === id);
  return s ? s.label : id;
}

function labMeter(label, value, pct, cls) {
  const width = Math.max(0, Math.min(100, Math.round(pct)));
  return `<div class="meter-row"><span class="meter-label">${label}</span><span class="meter-track"><span class="meter-fill ${cls || ''}" style="width:${width}%"></span></span><span class="meter-value">${value}</span></div>`;
}

function renderIsolationLab() {
  const key = labProfileKey();
  const trained = state.labTrained;
  const profile = labEnrolledProfile();
  const scenario = MUSim.SCENARIOS.some((s) => s.id === state.labScenario) ? state.labScenario : 'own';
  const result = MUSim.runScenario(scenario, profile);
  const s = result.summary;
  const hi = MUSim.highlightFrame(result);
  const history = result.frames.slice(-48);
  const isNoise = s.pureNoise;
  const targetLabel = isNoise
    ? scenario === 'room'
      ? 'Room noise'
      : 'TV noise'
    : state.labScenario === 'other'
      ? 'Other voice'
      : 'Your voice';
  const gainText = `${s.targetGainDb >= 0 ? '+' : ''}${s.targetGainDb.toFixed(1)} dB`;
  const pitchText = !hi || hi.pitch == null
    ? 'none'
    : `${hi.pitch.toFixed(0)} Hz · ${hi.inPitchRange === false ? 'out of range' : 'in range'}`;
  const pitchBadge = !hi || hi.pitch == null ? 'warn' : hi.inPitchRange === false ? 'warn' : 'success';
  const scorePct = Math.round((hi ? hi.score : 0) * 100);
  const vadPct = Math.round((hi ? hi.vad : 0) * 100);
  const gatePct = Math.round((hi ? hi.gateP : 0) * 100);
  const gainFloor = MUSim.dbToLin(s.targetGainDb);
  const gainPct = Math.max(0, Math.min(100, Math.round(gainFloor * 100)));

  // Sparkline of the last 48 frame scores (SVG polyline, no animation).
  const sparkW = 260;
  const sparkH = 56;
  const points = history
    .map((r, i) => {
      const x = history.length <= 1 ? 0 : (i / (history.length - 1)) * sparkW;
      const y = sparkH - Math.max(0, Math.min(1, r.score)) * (sparkH - 4) - 2;
      return `${x.toFixed(1)},${y.toFixed(1)}`;
    })
    .join(' ');

  const bands = (hi ? hi.features : []).map((v, i) => {
    const h = Math.round(Math.max(0.04, Math.min(1, (v + 2.2) / 4.4)) * 100);
    const positive = v >= 0;
    return `<span class="lab-band ${positive ? 'pos' : 'neg'}" style="height:${h}%" title="Band ${i + 1}: ${MUSim.CENTERS[i].toFixed(0)} Hz · z ${v.toFixed(2)}"></span>`;
  }).join('');

  const matrix = trained ? MUSim.runMatrix(profile) : null;
  const matrixRows = matrix
    ? MUSim.SCENARIOS.map((sc) => {
        const m = matrix[sc.id];
        const active = sc.id === scenario ? ' active' : '';
        const target = `${m.targetGainDb >= 0 ? '+' : ''}${m.targetGainDb.toFixed(1)} dB`;
        const noise = m.pureNoise ? '—' : `${m.noiseGainDb.toFixed(1)} dB`;
        return `<tr class="lab-row${active}" data-lab-row="${sc.id}">
          <td>${sc.label}</td>
          <td class="mono">${target}</td>
          <td class="mono">${noise}</td>
          <td class="mono">${m.meanScore.toFixed(2)}</td>
        </tr>`;
      }).join('')
    : '';

  return `
    ${pageHead('Isolation Lab', 'See how the v1.2.0 voice isolation scores your voice, another voice, and noise.')}
    <div class="notice info" role="note"><strong>Browser simulation — not the Rust DSP output.</strong> Synthetic band-power frames are scored with a JavaScript port of the v1.2.0 profile score and gate. Use <span class="mono">bench</span> on real fixtures for the Rust numbers.</div>
    <div class="card">
      <div class="card-title">Synthetic voice profile</div>
      <div class="card-sub">Enroll "your voice" from synthetic frames (voice A: f0 110 Hz, formants 700 / 1220 / 2600 Hz) or profile B (f0 185 Hz, formants 500 / 1800 / 2900 Hz). Enrollment stores 64 log-band means, per-band variance, and the pitch range.</div>
      <div class="inline-actions">
        <button class="btn ${key === 'A' ? 'primary' : 'secondary'} small" type="button" data-lab-profile="A">Profile A · voice A</button>
        <button class="btn ${key === 'B' ? 'primary' : 'secondary'} small" type="button" data-lab-profile="B">Profile B · voice B</button>
        ${trained
          ? '<button class="btn secondary small" type="button" data-action="lab-reset">Reset lab profile</button>'
          : '<button class="btn primary small" type="button" data-action="lab-enroll">Enroll synthetic voice</button>'}
      </div>
      <div class="inline-actions">
        <span class="badge ${trained ? 'success' : 'warn'}">${trained ? `Trained · ${profile.meCount} frames · pitch ${s.pitchLo.toFixed(0)}–${s.pitchHi.toFixed(0)} Hz` : 'Not enrolled · untrained profile passes audio through'}</span>
        <span class="badge">Schema v3 · 64 bands · variance stored</span>
      </div>
    </div>
    <div class="section-title">Scenario</div>
    <div class="card">
      <div class="card-sub">${MUSim.SCENARIOS.find((x) => x.id === scenario).hint}</div>
      <div class="inline-actions">
        ${MUSim.SCENARIOS.map(
          (sc) => `<button class="btn ${sc.id === scenario ? 'primary' : 'secondary'} small" type="button" data-lab-scenario="${sc.id}">${sc.label}</button>`
        ).join('')}
      </div>
    </div>
    <div class="stats-grid lab-stats">
      <div class="stat"><div class="stat-label">${targetLabel} gain</div><div class="stat-value" data-lab-target-gain>${gainText}</div></div>
      <div class="stat"><div class="stat-label">Profile score</div><div class="stat-value">${s.meanScore.toFixed(2)}</div></div>
      <div class="stat"><div class="stat-label">VAD</div><div class="stat-value">${Math.round(s.meanVad * 100)}%</div></div>
      <div class="stat"><div class="stat-label">Noise floor</div><div class="stat-value">${s.meanNoiseDb.toFixed(1)} dBFS</div></div>
      <div class="stat"><div class="stat-label">Spectral match</div><div class="stat-value">${(hi ? hi.spectral : 0).toFixed(2)}</div></div>
      <div class="stat"><div class="stat-label">Pitch factor</div><div class="stat-value">${(hi ? hi.pitchFactor : 0).toFixed(2)}</div></div>
    </div>
    <div class="card lab-card">
      <div class="card-title">Live simulation meters</div>
      <div class="card-sub">Representative frame: <span class="badge ${pitchBadge}">${pitchText}</span>${s.pureNoise ? ' · noise-only scenario' : ` · ${s.voiceFrames} voiced frames`}</div>
      ${labMeter('Profile score', `${scorePct}%`, scorePct)}
      ${labMeter('VAD', `${vadPct}%`, vadPct, 'ok')}
      ${labMeter('Soft gate', `${gatePct}%`, gatePct)}
      ${labMeter('Isolation gain', gainText, gainPct, 'ok')}
      <div class="divider"></div>
      <div class="lab-cols">
        <div>
          <div class="card-sub" style="margin-top:0">64-band features of the highlighted frame (z-score vs the enrolled envelope)</div>
          <div class="lab-bands" data-lab-bands>${bands}</div>
        </div>
        <div class="lab-spark-wrap">
          <div class="card-sub" style="margin-top:0">Profile score over the last ${history.length} frames</div>
          <svg class="lab-spark" viewBox="0 0 ${sparkW} ${sparkH}" role="img" aria-label="Profile score history">
            <polyline points="${points}" fill="none" stroke="var(--accent)" stroke-width="2" />
          </svg>
          <div class="lab-legend"><span class="badge success">In range</span><span class="badge warn">Out of range / none</span></div>
        </div>
      </div>
    </div>
    ${trained
      ? `<div class="section-title">Scenario comparison · profile ${key}</div>
    <div class="card">
      <table class="lab-table" data-lab-table>
        <thead><tr><th>Scenario</th><th>Target gain</th><th>Pause / noise gain</th><th>Mean score</th></tr></thead>
        <tbody>${matrixRows}</tbody>
      </table>
      <div class="tip" style="margin-top:10px">Target gain is the energy-weighted gain for the voice (or for all frames in noise-only scenarios). Pause / noise gain is measured on the quiet frames between speech bursts. Own voice passes at about 0 dB; another voice drops by roughly 15–18 dB; steady room noise drops by about 25 dB. TV noise is cut far more with profile B than profile A because the TV babble pitch sits in voice A's range.</div>
    </div>`
      : '<div class="tip">Enroll a synthetic voice above to see the scenario comparison table and full-strength gates.</div>'}
    <div class="section-title">What changed in v1.2.0 isolation</div>
    <div class="card">
      <ul class="lab-notes">
        <li><strong>Relative log-band features:</strong> each of the 64 bands is floored 40 dB below the loudest band of the same frame, then normalized over the loudest 25 dB. The old absolute floor turned every sound into nearly the same one-hot vector.</li>
        <li><strong>Variance-aware scoring:</strong> enrollment stores per-band variance; the score is a calibrated sigmoid over the distance to your enrolled mean, about 1.5 sigma at the midpoint. No more raw cosine similarity.</li>
        <li><strong>Pitch gate:</strong> in-range pitch keeps the score, out-of-range pitch drops it sharply, unknown pitch stays permissive. A short hold bridges unvoiced consonants without letting noise inherit a pitch.</li>
        <li><strong>dB-SNR VAD:</strong> a minimum-statistics noise floor (quietest frame in a ~1.5 s window) replaces the old linear SNR curve that collapsed once noise was learned.</li>
        <li><strong>Soft gate:</strong> smoothstep between 0.15 and 0.42 with fast attack and moderate release. An untrained profile passes audio through unchanged.</li>
        <li><strong>Per-band profile mask:</strong> 64 bands whose shape does not match the enrolled voice (or that lean toward learned not-me audio) are ducked even when part of the frame matches.</li>
      </ul>
    </div>`;
}

/* ---------------- Diagnostics (mirrors `doctor`) ---------------- */

function computeDiagnostics() {
  const checks = [];
  checks.push({ id: 'version', label: 'Application version', detail: `v${state.version} · preview of the native diagnostics`, status: 'pass' });
  checks.push({ id: 'settings', label: 'Settings file', detail: 'settings.toml parsed · all DSP values in range · unknown keys preserved', status: 'pass' });
  if (featureInstalled('voice-isolation')) {
    checks.push({
      id: 'profile',
      label: 'Voice profile',
      detail: state.enroll
        ? 'schema v3 · 64 bands · variance stored · enrollment in progress'
        : 'schema v3 · 64 bands · per-band variance stored · checksum valid · pitch 88–135 Hz',
      status: state.enroll ? 'warn' : 'pass',
    });
  } else {
    checks.push({ id: 'profile', label: 'Voice profile', detail: 'voice-isolation feature is not installed', status: 'warn' });
  }
  const installed = state.features.filter((f) => f.installed).length;
  checks.push({ id: 'features', label: 'Feature state', detail: `${installed}/${state.features.length} features installed · state schema v2`, status: 'pass' });
  checks.push({
    id: 'models',
    label: 'Neural models',
    detail: state.mlEnabled || state.neuralVad ? 'embedded models present · CRC-32 valid · fallback ready' : 'disabled in settings · DSP path active',
    status: 'pass',
  });
  checks.push({ id: 'devices', label: 'Audio devices', detail: 'input: USB Studio Microphone · output: CABLE Input (VB-Audio Virtual Cable)', status: 'pass' });
  checks.push({ id: 'marker', label: 'Install marker', detail: '.mu-install not found · portable copy (updates swap the EXE)', status: 'warn' });
  checks.push({ id: 'debug', label: 'Debug capture', detail: 'off · --record-debug not set', status: 'pass' });
  if (!featureInstalled('auto-update')) {
    checks.push({ id: 'update', label: 'Update status', detail: 'auto-update feature is not installed', status: 'warn' });
  } else if (state.updateState === 'ready') {
    checks.push({ id: 'update', label: 'Update status', detail: `update v${NEXT_VERSION} staged · pending install`, status: 'warn' });
  } else {
    checks.push({ id: 'update', label: 'Update status', detail: `up to date (v${state.version})`, status: 'pass' });
  }
  if (state.testError) {
    checks.push({ id: 'stream', label: 'Listening test stream', detail: 'output device could not be opened · red error banner shown', status: 'fail' });
  }
  return checks;
}

function diagnosticsSummary(checks) {
  const pass = checks.filter((c) => c.status === 'pass').length;
  const warn = checks.filter((c) => c.status === 'warn').length;
  const fail = checks.filter((c) => c.status === 'fail').length;
  return { total: checks.length, pass, warn, fail };
}

function finishDiagnostics() {
  if (diagTimer) {
    clearTimeout(diagTimer);
    diagTimer = null;
  }
  state.diagnosticsResult = computeDiagnostics();
  state.diagnosticsRanAt = 'just now';
  state.diagnosticsRunning = false;
  state.diagnosticsRun = true;
  if (typeof document !== 'undefined' && document.getElementById('page') && state.tab === 'diagnostics') render();
  return state.diagnosticsResult;
}

function startDiagnostics() {
  state.diagnosticsRunning = true;
  state.diagnosticsRun = true;
  if (typeof document !== 'undefined' && document.getElementById('page')) render();
  if (diagTimer) clearTimeout(diagTimer);
  diagTimer = setTimeout(() => {
    diagTimer = null;
    finishDiagnostics();
  }, 350);
}

function renderDiagnostics() {
  const checks = state.diagnosticsResult || computeDiagnostics();
  const sum = diagnosticsSummary(checks);
  const badge = (st) => `<span class="badge diag-badge ${st === 'pass' ? 'success' : st === 'warn' ? 'warn' : 'fail'}">${st.toUpperCase()}</span>`;
  const rows = checks
    .map(
      (c) => `<div class="diag-row" data-diag-check="${c.id}">
        ${badge(c.status)}
        <div class="diag-text"><strong>${esc(c.label)}</strong><span>${esc(c.detail)}</span></div>
      </div>`
    )
    .join('');
  return `
    ${pageHead('Diagnostics', 'Run the same health checks as the doctor command.')}
    <div class="notice info" role="note"><strong>Preview mock.</strong> In the app, <span class="mono">microphone-utilities doctor</span> checks the real files, profile checksum, feature state, audio devices, models, install marker, and update status.</div>
    <div class="card">
      <div class="card-title">Health summary</div>
      <div class="card-sub">${state.diagnosticsRunning ? 'Running checks...' : state.diagnosticsRanAt ? `Last run: ${state.diagnosticsRanAt}.` : 'Not run yet in this preview. Showing the current default checks.'}</div>
      <div class="inline-actions">
        <button class="btn primary" type="button" data-action="diag-run" ${state.diagnosticsRunning ? 'disabled' : ''}>${state.diagnosticsRunning ? 'Running...' : 'Run checks'}</button>
        <span class="badge success">${sum.pass} pass</span>
        <span class="badge warn">${sum.warn} warn</span>
        <span class="badge ${sum.fail > 0 ? 'fail' : ''}">${sum.fail} fail</span>
        <span class="badge">${sum.total} checks</span>
      </div>
    </div>
    <div class="card diag-list" data-diag-list>
      ${rows}
    </div>
    <div class="card">
      <div class="card-title">Profile scoring details</div>
      <div class="card-sub">doctor also reports the active profile summary and the score distribution on a WAV file (<span class="mono">profile score voice.wav</span>): frame count, score percentiles, and how many frames fall in the pitch range.</div>
    </div>`;
}

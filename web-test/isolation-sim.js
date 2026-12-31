/*
 * Microphone Utilities v1.2.0 - Isolation Lab simulation.
 *
 * Test-only, browser-side approximation of the Rust voice-profile scoring and
 * isolation gate added in v1.2.0. It works on synthetic band-power frames
 * (not audio samples) and is deterministic. It is NOT the Rust DSP output;
 * it exists so the preview can visualize why isolation now works:
 *   - 64 log-spaced features relative to the loudest band (40 dB floor)
 *   - normalization over the active spectral envelope (loudest 25 dB)
 *   - distance-to-profile scoring calibrated with per-band variance
 *   - pitch range gate (in range / out of range / unknown)
 *   - VAD from a minimum-statistics noise floor
 *   - soft isolation gate with smooth attack/release
 *   - optional 24-band noise floor gate for the pause/noise-only case
 * Exposed as window.MUSim and module.exports (Node) for selftest.js.
 */
(function (root) {
  'use strict';

  const BINS = 64;
  const FMIN = 60;
  const FMAX = 8000;
  const FLOOR_DB = 40;
  const ACTIVE_DB = 25;
  const VPRIOR = 0.25;
  const MIN_TRAINED = 50;
  const MIN_READY = 20;
  const ISO_DEFAULT = 0.92;
  const PITCH_HOLD_FRAMES = 4;
  const WINDOW_FRAMES = 32;

  const CENTERS = [];
  for (let b = 0; b < BINS; b += 1) {
    CENTERS.push(FMIN * Math.pow(FMAX / FMIN, (b + 0.5) / BINS));
  }

  const VOICES = {
    A: {
      key: 'A',
      label: 'Voice A (you)',
      f0: 110,
      jitter: 0.08,
      formants: [
        [700, 130, 7.5],
        [1220, 170, 6.0],
        [2600, 240, 3.8],
      ],
      seed: 0xa11ce,
    },
    B: {
      key: 'B',
      label: 'Voice B (other person)',
      f0: 185,
      jitter: 0.062,
      formants: [
        [500, 120, 6.8],
        [1800, 200, 5.2],
        [2900, 260, 3.2],
      ],
      seed: 0xb0b,
    },
  };

  const SCENARIOS = [
    { id: 'own', label: 'Own voice', hint: 'Clean speech from the enrolled voice (voice A).' },
    { id: 'other', label: 'Other voice', hint: 'Clean speech from a different person (voice B).' },
    { id: 'room', label: 'Room noise', hint: 'Steady low-pass room/fan noise only.' },
    { id: 'tv', label: 'TV noise', hint: 'Babble + 220 Hz tone + 60 Hz hum only.' },
    { id: 'own-room', label: 'Own voice + room noise', hint: 'Your voice mixed with room noise at about 5 dB SNR.' },
    { id: 'own-tv', label: 'Own voice + TV noise', hint: 'Your voice mixed with TV babble at about 5 dB SNR.' },
  ];

  function otherKey(key) {
    return key === 'B' ? 'A' : 'B';
  }

  function mulberry32(seed) {
    let a = seed >>> 0;
    return function next() {
      a = (a + 0x6d2b79f5) | 0;
      let t = Math.imul(a ^ (a >>> 15), 1 | a);
      t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
      return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
    };
  }

  function gauss(rng) {
    let u = 0;
    let v = 0;
    while (u === 0) u = rng();
    while (v === 0) v = rng();
    return Math.sqrt(-2 * Math.log(u)) * Math.cos(2 * Math.PI * v);
  }

  function hashString(s) {
    let h = 2166136261;
    for (let i = 0; i < s.length; i += 1) {
      h ^= s.charCodeAt(i);
      h = Math.imul(h, 16777619);
    }
    return h >>> 0;
  }

  function mean(arr) {
    let s = 0;
    for (let i = 0; i < arr.length; i += 1) s += arr[i];
    return s / Math.max(1, arr.length);
  }

  function clamp(x, lo, hi) {
    return Math.max(lo, Math.min(hi, x));
  }

  function smoothstep(e0, e1, x) {
    const t = clamp((x - e0) / (e1 - e0), 0, 1);
    return t * t * (3 - 2 * t);
  }

  function sigmoid(x) {
    return 1 / (1 + Math.exp(-x));
  }

  function dbToLin(db) {
    return Math.pow(10, db / 20);
  }

  function linearToDb(x) {
    return 20 * Math.log10(Math.max(x, 1e-12));
  }

  function powerDb(x) {
    return 10 * Math.log10(Math.max(x, 1e-18));
  }

  function addAt(bands, freq, power) {
    const t = (Math.log(freq / FMIN) / Math.log(FMAX / FMIN)) * BINS - 0.5;
    const i0 = Math.floor(t);
    const frac = t - i0;
    if (i0 >= 0 && i0 < BINS) bands[i0] += power * (1 - frac);
    if (i0 + 1 >= 0 && i0 + 1 < BINS) bands[i0 + 1] += power * frac;
    if (i0 < 0) bands[0] += power;
    if (i0 >= BINS) bands[BINS - 1] += power;
  }

  function normalizeMean(bands, target) {
    const m = mean(bands);
    const k = target / (m > 1e-12 ? m : 1);
    for (let b = 0; b < BINS; b += 1) bands[b] *= k;
    return bands;
  }

  function formantGain(freq, formants) {
    let g = 1;
    for (let i = 0; i < formants.length; i += 1) {
      const [f, bw, amp] = formants[i];
      const d = (freq - f) / bw;
      g += amp * Math.exp(-0.5 * d * d);
    }
    return g;
  }

  function voiceSpectrum(voice, rng, voiced) {
    const bands = new Array(BINS).fill(0);
    if (voiced) {
      const formantShift = 1 + 0.09 * gauss(rng);
      const formants = voice.formants.map(([f, bw, a]) => [f * formantShift, bw, a]);
      for (let h = 1; h <= 70; h += 1) {
        const f = h * voice.f0 * (1 + 0.006 * gauss(rng));
        if (f >= FMAX) break;
        const amp2 = (1 / Math.pow(h, 0.95)) * formantGain(f, formants) * (1 + 0.12 * gauss(rng));
        addAt(bands, f, Math.max(amp2, 1e-6));
      }
      // Aspiration noise under the harmonics.
      for (let b = 0; b < BINS; b += 1) {
        bands[b] += 0.004 * Math.pow(CENTERS[b] / 1000, -0.4) * (0.4 + rng());
      }
      // Phrase-level spectral tilt and band-to-band microphone/room variation,
      // so consecutive frames differ the way real speech does.
      const tilt = 0.38 * gauss(rng);
      for (let b = 0; b < BINS; b += 1) {
        const jitter = Math.exp(0.38 * gauss(rng));
        bands[b] *= Math.pow(CENTERS[b] / 1000, tilt) * jitter;
      }
      const level = 0.032 * (0.7 + 0.5 * rng());
      return normalizeMean(bands, level);
    }
    // Unvoiced consonant: high-frequency noise-like envelope, no pitch.
    for (let b = 0; b < BINS; b += 1) {
      const d = (Math.log(CENTERS[b]) - Math.log(4200)) / 0.55;
      bands[b] = (Math.exp(-0.5 * d * d) + 0.12) * (0.4 + 0.9 * rng());
    }
    return normalizeMean(bands, 0.018 * (0.7 + 0.5 * rng()));
  }

  function voiceFrame(voiceKey, rng, corruptPitchProb) {
    const voice = VOICES[voiceKey];
    const voiced = rng() > 0.17;
    const bands = voiceSpectrum(voice, rng, voiced);
    let pitch = null;
    if (voiced) {
      const detected = rng() > 0.1;
      if (detected) {
        pitch = voice.f0 * (1 + voice.jitter * gauss(rng));
        pitch = clamp(pitch, 70, 480);
      }
    }
    if (pitch != null && corruptPitchProb && rng() < corruptPitchProb) {
      // A TV tone or babble voice steals the pitch detector on this frame.
      pitch = 320;
    }
    return { bands, pitch, voiced };
  }

  function roomNoiseFrame(rng) {
    const bands = new Array(BINS).fill(0);
    for (let b = 0; b < BINS; b += 1) {
      const fc = CENTERS[b];
      const tilt = fc <= 150 ? 1 : Math.pow(150 / fc, 0.85);
      bands[b] = tilt * (0.45 + 0.9 * rng());
    }
    return normalizeMean(bands, 0.0125 * (0.85 + 0.3 * rng()));
  }

  function tvNoiseFrame(rng) {
    const bands = new Array(BINS).fill(0);
    // Babble: three competing talkers with fixed voices and random formants.
    const talkers = [
      // A talker whose pitch and formants sit close to voice A: this is why the
      // Rust benchmark sees more TV leakage with profile A than profile B.
      { f0: 118, formants: [[700, 130, 7.0], [1220, 170, 5.5], [2600, 240, 3.5]], level: 0.0072 },
      { f0: 142, formants: [[560, 120, 4.2], [1750, 200, 3.2], [2500, 230, 2.0]], level: 0.0022 },
      { f0: 168, formants: [[480, 130, 3.6], [1900, 210, 3.0], [2850, 270, 2.4]], level: 0.0020 },
    ];
    for (let s = 0; s < talkers.length; s += 1) {
      const t = talkers[s];
      const local = new Array(BINS).fill(0);
      const f0 = t.f0 * (1 + 0.03 * gauss(rng));
      for (let h = 1; h <= 60; h += 1) {
        const f = h * f0;
        if (f >= FMAX) break;
        const amp2 = (1 / Math.pow(h, 1.05)) * formantGain(f, t.formants) * (0.7 + 0.5 * rng());
        addAt(local, f, Math.max(amp2, 1e-6));
      }
      normalizeMean(local, t.level * (0.45 + rng()));
      for (let b = 0; b < BINS; b += 1) bands[b] += local[b];
    }
    // 220 Hz TV tone and 60 Hz hum.
    const tone = new Array(BINS).fill(0);
    addAt(tone, 220, 1);
    normalizeMean(tone, 0.0036);
    for (let b = 0; b < BINS; b += 1) bands[b] += tone[b];
    const hum = new Array(BINS).fill(0);
    addAt(hum, 60, 1);
    normalizeMean(hum, 0.0014);
    for (let b = 0; b < BINS; b += 1) bands[b] += hum[b];
    // Broadband hiss + frame-to-frame burst variation.
    for (let b = 0; b < BINS; b += 1) bands[b] += 0.0016 * (0.4 + rng());
    return normalizeMean(bands, 0.0105 * (0.45 + 1.1 * rng()));
  }

  function tvPitch(rng) {
    const r = rng();
    // TV babble contains voices near 120 Hz (inside voice A's pitch range, below
    // voice B's), plus higher harmonics and the 220 Hz tone. This is why the
    // Rust benchmark sees more TV leakage for profile A than for profile B.
    if (r < 0.35) return 120;
    if (r < 0.65) return 320;
    if (r < 0.8) return 220;
    return null;
  }

  /**
   * Generate a deterministic frame sequence for a scenario.
   * Each frame: { bands: number[64], pitch: number|null, voiceActive: bool }.
   * Speech pattern: 12 active frames then 8 pause frames (repeats), 120 frames.
   */
  function generateFrames(scenario, profileKey) {
    const key = profileKey === 'B' ? 'B' : 'A';
    const own = key;
    const other = otherKey(key);
    const rng = mulberry32(0x51f0 + hashString(scenario) + (key === 'B' ? 977 : 0));
    const frames = [];
    const total = 120;
    const cycle = 20;
    for (let n = 0; n < total; n += 1) {
      const phase = n % cycle;
      const active = phase >= 4 && phase < 16;
      let bands;
      let pitch = null;
      let voiceActive = false;
      if (scenario === 'own' || scenario === 'other') {
        if (active) {
          const vk = scenario === 'own' ? own : other;
          const vf = voiceFrame(vk, rng, 0);
          bands = vf.bands;
          pitch = vf.pitch;
          voiceActive = true;
        } else {
          bands = new Array(BINS).fill(1e-6);
        }
      } else if (scenario === 'room' || scenario === 'tv') {
        bands = scenario === 'room' ? roomNoiseFrame(rng) : tvNoiseFrame(rng);
        pitch = scenario === 'tv' ? tvPitch(rng) : null;
      } else if (scenario === 'own-room' || scenario === 'own-tv' || scenario === 'other-room' || scenario === 'other-tv') {
        const isOther = scenario.indexOf('other') === 0;
        const isTv = scenario.slice(-2) === 'tv';
        const vk = isOther ? other : own;
        const noise = isTv ? tvNoiseFrame(rng) : roomNoiseFrame(rng);
        bands = noise.slice();
        if (active) {
          const vf = voiceFrame(vk, rng, isTv ? 0.12 : 0);
          for (let b = 0; b < BINS; b += 1) bands[b] += vf.bands[b];
          pitch = vf.pitch;
          voiceActive = true;
        } else {
          pitch = isTv ? tvPitch(rng) : null;
        }
      } else {
        bands = new Array(BINS).fill(1e-6);
      }
      frames.push({ bands, pitch, voiceActive });
    }
    return frames;
  }

  /** v1.2.0 feature extractor: 64 relative log bands, active-envelope z-score. */
  function computeFeatures(bands) {
    const out = new Array(BINS).fill(0);
    let peak = 0;
    for (let b = 0; b < bands.length && b < BINS; b += 1) {
      if (bands[b] > peak) peak = bands[b];
    }
    const floorLin = Math.max(peak * Math.pow(10, -FLOOR_DB / 10), 1e-14);
    for (let b = 0; b < BINS; b += 1) {
      const e = b < bands.length && bands[b] > 0 ? bands[b] : 0;
      out[b] = Math.log(Math.max(e, floorLin));
    }
    const activeLin = peak * Math.pow(10, -ACTIVE_DB / 10);
    let sum = 0;
    let count = 0;
    for (let b = 0; b < BINS; b += 1) {
      if (bands[b] >= activeLin && peak > 0) {
        sum += out[b];
        count += 1;
      }
    }
    if (count >= 4) {
      const m = sum / count;
      let variance = 0;
      for (let b = 0; b < BINS; b += 1) {
        if (bands[b] >= activeLin) {
          const d = out[b] - m;
          variance += d * d;
        }
      }
      const std = Math.max(Math.sqrt(variance / count), 0.15);
      for (let b = 0; b < BINS; b += 1) {
        out[b] = bands[b] >= activeLin ? (out[b] - m) / std : -1.5;
      }
    } else {
      const m = mean(out);
      let variance = 0;
      for (let b = 0; b < BINS; b += 1) {
        out[b] -= m;
        variance += out[b] * out[b];
      }
      const std = Math.max(Math.sqrt(variance / BINS), 1e-6);
      for (let b = 0; b < BINS; b += 1) out[b] /= std;
    }
    return out;
  }

  function rmsDistance(a, b) {
    let sum = 0;
    const n = Math.min(a.length, b.length);
    for (let i = 0; i < n; i += 1) {
      const d = a[i] - b[i];
      sum += d * d;
    }
    return Math.sqrt(sum / Math.max(1, n));
  }

  function meanVariance(varArr) {
    return mean(varArr);
  }

  function varianceSigma(varArr) {
    return clamp(Math.sqrt(meanVariance(varArr)), 0.3, 1.25);
  }

  function emptyProfile(voiceKey) {
    return {
      voiceKey: voiceKey === 'B' ? 'B' : 'A',
      meCount: 0,
      meMean: new Array(BINS).fill(0),
      meVar: new Array(BINS).fill(VPRIOR),
      pitchN: 0,
      pitchMean: 0,
      pitchM2: 0,
      pitchMin: 60,
      pitchMax: 500,
      notMeCount: 0,
      notMeMean: new Array(BINS).fill(0),
      notMeVar: new Array(BINS).fill(VPRIOR),
    };
  }

  function accumulate(profile, features, pitch, isMe) {
    const countKey = isMe ? 'meCount' : 'notMeCount';
    const meanKey = isMe ? 'meMean' : 'notMeMean';
    const varKey = isMe ? 'meVar' : 'notMeVar';
    profile[countKey] += 1;
    const n = profile[countKey];
    // Same incremental mean/variance rule as VoiceProfile::update in profile.rs:
    // running mean with alpha = 1/n until n=200, and a decaying variance with
    // prior 0.25 clamped to [0.01, 4.0].
    const alpha = n < 200 ? 1 / n : 0.005;
    for (let b = 0; b < BINS; b += 1) {
      const old = profile[meanKey][b];
      const dev = features[b] - old;
      profile[meanKey][b] = old + alpha * dev;
      profile[varKey][b] = clamp((1 - alpha) * profile[varKey][b] + alpha * dev * dev, 0.01, 4.0);
    }
    if (isMe && pitch != null && Number.isFinite(pitch)) {
      profile.pitchN += 1;
      const d = pitch - profile.pitchMean;
      profile.pitchMean += d / profile.pitchN;
      profile.pitchM2 += d * (pitch - profile.pitchMean);
      if (pitch < profile.pitchMin) profile.pitchMin = pitch;
      if (pitch > profile.pitchMax) profile.pitchMax = pitch;
    }
  }

  /** Enroll a synthetic voice profile from clean speech frames of voice A or B. */
  function enrollProfile(voiceKey, opts) {
    const key = voiceKey === 'B' ? 'B' : 'A';
    const voice = VOICES[key];
    const rng = mulberry32(voice.seed + (opts && opts.seedOffset ? opts.seedOffset : 0));
    const profile = emptyProfile(key);
    const frames = (opts && opts.frames) || 64;
    for (let i = 0; i < frames; i += 1) {
      const vf = voiceFrame(key, rng, 0);
      const features = computeFeatures(vf.bands);
      accumulate(profile, features, vf.pitch, true);
    }
    return profile;
  }

  function isTrained(profile) {
    return !!profile && profile.meCount >= MIN_TRAINED;
  }

  function matchReady(profile) {
    return !!profile && profile.meCount >= MIN_READY;
  }

  function pitchRange(profile) {
    if (!profile || profile.pitchN < 10) {
      return [profile ? profile.pitchMin : 60, profile ? profile.pitchMax : 500];
    }
    const variance = profile.pitchN > 1 ? profile.pitchM2 / (profile.pitchN - 1) : 0;
    const std = Math.sqrt(Math.max(0, variance));
    let min = Math.max(profile.pitchMean - 2.5 * std, 60);
    let max = Math.min(profile.pitchMean + 2.5 * std, 500);
    min = Math.min(min, max - 20);
    return [min, max];
  }

  /** v1.2.0 calibrated match score (distance + variance + pitch gate). */
  function scoreFrame(profile, features, pitch) {
    if (!features || features.length !== BINS || features.some((v) => !Number.isFinite(v))) {
      return { score: 0, spectral: 0, pitchFactor: 1, distanceMe: Infinity, xMe: Infinity, ready: false };
    }
    if (!matchReady(profile)) {
      return { score: 0.5, spectral: 0.5, pitchFactor: 1, distanceMe: 0, xMe: 0, ready: false };
    }
    const dMe = rmsDistance(features, profile.meMean);
    const sigma = varianceSigma(profile.meVar);
    const xMe = dMe / sigma;
    const notReady = profile.notMeCount >= 10;
    let spectral;
    if (notReady) {
      const dNot = rmsDistance(features, profile.notMeMean);
      const xNot = dNot / varianceSigma(profile.notMeVar);
      spectral = sigmoid((xNot - xMe - 0.25) * 3.0);
    } else {
      spectral = sigmoid((1.5 - xMe) / 0.24);
    }
    spectral = clamp(spectral, 0, 1);
    let pitchFactor = 1;
    if (pitch != null && Number.isFinite(pitch) && pitch > 50 && pitch < 500 && profile.pitchN >= 10) {
      const [lo, hi] = pitchRange(profile);
      if (pitch >= lo && pitch <= hi) {
        pitchFactor = 1;
      } else {
        const dist = pitch < lo ? lo - pitch : pitch - hi;
        pitchFactor = 0.06 + 0.94 * Math.exp(-dist / 22);
      }
    } else if (pitch != null && Number.isFinite(pitch) && pitch > 50 && pitch < 500) {
      pitchFactor = 1;
    } else if (profile.pitchN >= 10) {
      pitchFactor = 0.8;
    }
    return {
      score: clamp(spectral * pitchFactor, 0, 1),
      spectral,
      pitchFactor,
      distanceMe: dMe,
      xMe,
      ready: true,
    };
  }

  function spectralFlatness(bands) {
    let sumP = 0;
    let sumLog = 0;
    for (let b = 0; b < BINS; b += 1) {
      const p = Math.max(bands[b] || 0, 1e-12);
      sumP += p;
      sumLog += Math.log(p);
    }
    if (sumP <= 0) return 0;
    return Math.exp(sumLog / BINS) / (sumP / BINS);
  }

  function frameRms(bands) {
    return Math.sqrt(Math.max(mean(bands), 1e-12));
  }

  /**
   * Run the simulated v1.2.0 processing path over a scenario.
   * Returns per-frame records plus energy-weighted gain summaries in dB.
   */
  function runScenario(scenario, profile, opts) {
    const options = opts || {};
    const iso = options.isolation == null ? ISO_DEFAULT : options.isolation;
    const key = profile && profile.voiceKey ? profile.voiceKey : 'A';
    const frames = generateFrames(scenario, key);
    const trained = isTrained(profile);
    const ready = matchReady(profile);
    const [pLo, pHi] = profile ? pitchRange(profile) : [60, 500];
    const hasPitchMeta = !!profile && profile.pitchN >= 10;
    const records = [];
    const windowArr = [];
    let noiseEma = 1e-8;
    let pitchHold = null;
    let holdFrames = 0;
    let smoothedGain = 0;
    for (let i = 0; i < frames.length; i += 1) {
      const f = frames[i];
      const rms = frameRms(f.bands);
      const features = computeFeatures(f.bands);
      let pitchForScore;
      if (f.pitch != null) {
        pitchHold = f.pitch;
        holdFrames = 0;
        pitchForScore = f.pitch;
      } else if (pitchHold != null && holdFrames < PITCH_HOLD_FRAMES) {
        holdFrames += 1;
        pitchForScore = pitchHold;
      } else {
        pitchHold = null;
        pitchForScore = null;
      }
      const bd = scoreFrame(profile, features, pitchForScore);
      windowArr.push(rms);
      if (windowArr.length > WINDOW_FRAMES) windowArr.shift();
      let windowMin = Infinity;
      for (let w = 0; w < windowArr.length; w += 1) {
        if (windowArr[w] < windowMin) windowMin = windowArr[w];
      }
      const statNoise = Math.max(windowMin * 1.15, 1e-7);
      const preSnrDb = linearToDb(rms / Math.max(noiseEma, statNoise, 1e-7));
      const explicitInRange =
        f.pitch != null && Number.isFinite(f.pitch) && (!hasPitchMeta || (f.pitch >= pLo && f.pitch <= pHi));
      const voiceEvidence = explicitInRange && rms > 0.04;
      if (!voiceEvidence) {
        noiseEma += 0.02 * (statNoise - noiseEma);
      }
      const effectiveNoise = Math.max(noiseEma, statNoise, 1e-7);
      const snrDb = linearToDb(rms / effectiveNoise);
      let vad = clamp((snrDb + 1) / 3, 0, 1);
      const flatness = spectralFlatness(f.bands);
      if (rms > 0.02 && flatness < 0.45 && f.pitch != null) {
        vad = Math.max(vad, 0.9);
      }
      const noisePenalty = clamp((flatness - 0.45) / 0.35, 0, 1) * 0.35 * (1 - 0.7 * bd.score);
      const vadSoft = 0.1 + 0.9 * vad;
      const voiced = clamp(bd.score * vadSoft * (1 - noisePenalty), 0, 1);
      const gateP = smoothstep(0.15, 0.42, voiced);
      const noiseGate = clamp((snrDb + 6) / 12, 0, 1);
      const isoActive = ready && iso > 0;
      // 24-band noise floor gate on non-matching frames (simplified: a fixed
      // noise-only attenuation of up to ~8 dB when the frame gate is closed).
      const noiseFloorGate = isoActive
        ? 1 - iso * 0.6 * (1 - gateP) * clamp((8 - (snrDb + 6)) / 8, 0, 1)
        : 1;
      const targetGain = isoActive ? ((1 - iso) + iso * gateP) * (0.6 + 0.4 * noiseGate) * noiseFloorGate : 1;
      const ga = targetGain > smoothedGain ? 0.5 : 0.12;
      smoothedGain += ga * (targetGain - smoothedGain);
      const gain = Math.max(smoothedGain, 1e-4);
      records.push({
        index: i,
        bands: f.bands,
        features,
        pitch: f.pitch,
        voiceActive: f.voiceActive,
        rms,
        inputPower: mean(f.bands),
        score: bd.score,
        spectral: bd.spectral,
        pitchFactor: bd.pitchFactor,
        distanceMe: bd.distanceMe,
        xMe: bd.xMe,
        rawScore: bd.score,
        flatness,
        vad,
        snrDb,
        noiseDb: linearToDb(effectiveNoise),
        voiced,
        gateP,
        noiseGate,
        gain,
        gainDb: linearToDb(gain),
        inPitchRange:
          f.pitch == null ? null : hasPitchMeta ? f.pitch >= pLo && f.pitch <= pHi : null,
        ready,
      });
    }
    const energyGainDb = (list) => {
      let out = 0;
      let inp = 0;
      for (let i = 0; i < list.length; i += 1) {
        const r = list[i];
        const pw = Math.max(r.inputPower, 1e-12);
        inp += pw;
        out += pw * r.gain * r.gain;
      }
      return inp > 0 ? 10 * Math.log10(Math.max(out / inp, 1e-12)) : -120;
    };
    const voiceRecs = records.filter((r) => r.voiceActive);
    const quietRecs = records.filter((r) => !r.voiceActive);
    const hasVoice = voiceRecs.length > 0;
    const pureNoise = !hasVoice;
    const voiceGainDb = hasVoice ? energyGainDb(voiceRecs) : null;
    const noiseGainDb = pureNoise ? energyGainDb(records) : energyGainDb(quietRecs);
    const targetGainDb = hasVoice ? voiceGainDb : noiseGainDb;
    const meanOf = (list, field) => (list.length ? list.reduce((s, r) => s + r[field], 0) / list.length : 0);
    const focus = hasVoice ? voiceRecs : records;
    const pitched = focus.filter((r) => r.pitch != null);
    const inRange = pitched.filter((r) => r.inPitchRange === true).length;
    const outRange = pitched.filter((r) => r.inPitchRange === false).length;
    const summary = {
      scenario,
      profileKey: key,
      trained,
      ready,
      pureNoise,
      frames: records.length,
      voiceFrames: voiceRecs.length,
      targetGainDb,
      voiceGainDb,
      noiseGainDb,
      separationDb: hasVoice ? voiceGainDb - noiseGainDb : 0,
      meanScore: meanOf(focus, 'score'),
      meanSpectral: meanOf(focus, 'spectral'),
      meanPitchFactor: meanOf(focus, 'pitchFactor'),
      meanVad: meanOf(focus, 'vad'),
      meanGate: meanOf(focus, 'gateP'),
      meanGainDb: meanOf(focus, 'gainDb'),
      meanNoiseDb: meanOf(focus, 'noiseDb'),
      pitchedFrames: pitched.length,
      inRangeFrames: inRange,
      outRangeFrames: outRange,
      unknownPitchFrames: focus.length - pitched.length,
      pitchLo: pLo,
      pitchHi: pHi,
    };
    return { frames: records, summary, profile };
  }

  /** Run all six scenarios for the chosen profile (A/B). */
  function runMatrix(profile) {
    const out = {};
    for (let i = 0; i < SCENARIOS.length; i += 1) {
      const id = SCENARIOS[i].id;
      const res = runScenario(id, profile);
      out[id] = res.summary;
    }
    return out;
  }

  /** Latest representative frame for the UI band graph (best voiced frame). */
  function highlightFrame(result) {
    if (!result || !result.frames.length) return null;
    let best = null;
    for (let i = 0; i < result.frames.length; i += 1) {
      const r = result.frames[i];
      if (!r.voiceActive && result.summary.voiceFrames > 0) continue;
      if (!best || r.score > best.score) best = r;
    }
    return best || result.frames[0];
  }

  const api = {
    BINS,
    FMIN,
    FMAX,
    FLOOR_DB,
    ACTIVE_DB,
    ISO_DEFAULT,
    MIN_TRAINED,
    MIN_READY,
    CENTERS,
    VOICES,
    SCENARIOS,
    otherKey,
    mulberry32,
    clamp,
    smoothstep,
    sigmoid,
    dbToLin,
    linearToDb,
    powerDb,
    generateFrames,
    computeFeatures,
    rmsDistance,
    varianceSigma,
    emptyProfile,
    enrollProfile,
    isTrained,
    matchReady,
    pitchRange,
    scoreFrame,
    spectralFlatness,
    runScenario,
    runMatrix,
    highlightFrame,
  };

  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  if (root) root.MUSim = api;
})(typeof window !== 'undefined' ? window : typeof globalThis !== 'undefined' ? globalThis : this);

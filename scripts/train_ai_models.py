#!/usr/bin/env python3
"""Train the tiny quantized neural voice models shipped with Microphone Utilities.

The models are deliberately small and self-contained (Python standard library
only, deterministic):

  * ``speaker_mask.muml`` - 30 spectral/context features -> 24 per-band gains
    + 1 voice probability (default 32 hidden ReLU units, 25 sigmoid outputs).
  * ``vad.muml``          - the same 30 features -> 1 voice probability
    (default 24 hidden ReLU units, 1 sigmoid output).

Training data is built from the redistributable WAV fixtures in ``fixtures/``
plus deterministic synthetic white/pink noise.  The feature extractor is an
exact replica of the live DSP path (``src/dsp.rs`` + ``src/ml.rs``): 1024-point
FFT with a Hann window, 256-sample hop, 24 log-spaced band energies (40 Hz to
8 kHz), per-frame RMS, spectral flatness, positive spectral flux, autocorrelation
pitch detection every 4th frame, and the transient-suppression flag.

Methodology
-----------
* Speech references: ``speech-a-room-clean.wav`` and ``speech-b-tv-clean.wav``.
* Noise sources: ``noise-room.wav``, ``noise-tv.wav``, synthetic white noise and
  synthetic pink (one-pole low-pass) noise.
* Mixtures are calibrated to 12, 8 and 4 dB SNR relative to the clean global
  RMS.  Non-voice noise is also presented alone at 0.5x/1.0x/1.5x, and the
  TV-like babble alone at 0.5x/1.0x.
* Frame labels: speech is active when the clean reference frame RMS is above
  -45 dBFS.  TV babble contains voice-like energy, so TV mixtures and TV-only
  clips are labelled voice-active and left to the enrolled speaker profile for
  rejection; room/white/pink noise and pauses are labelled non-voice.
* Mask targets: for active frames, keep the prominent bands of the observed
  (mixed) frame: ``clamp((10*log10(band/peak) + 40) / 20, 0.05, 1.0)``; for
  inactive frames every band targets ``0.06`` (attenuate noise).
* Training: two-layer MLP (ReLU hidden, sigmoid output), mini-batch Adam with
  weighted mean-squared error, int8 per-layer weight quantization, float32
  biases clamped to +/-8, IEEE CRC-32 over the payload (``MUML1`` format,
  loaded by ``src/ml.rs``).

Usage
-----
    python3 scripts/train_ai_models.py                  # train + write assets/models
    python3 scripts/train_ai_models.py --out-dir /tmp/models
    python3 scripts/train_ai_models.py --check          # evaluate existing models
    python3 scripts/train_ai_models.py --only vad --epochs 80

A full run takes roughly one minute on a laptop CPU.  ``--check`` prints
per-fixture metrics and exits non-zero if a quality target fails.
"""

import argparse
import cmath
import math
import os
import random
import struct
import sys
import time
import wave
import zlib

try:  # Python 3.12+
    from math import sumprod as _dot
except ImportError:  # pragma: no cover - slower fallback for older Pythons

    def _dot(a, b):
        return sum(x * y for x, y in zip(a, b))


SAMPLE_RATE = 16000
FFT_LEN = 1024
HOP = 256
BANDS = 24
INPUTS = 30  # 24 band levels + rms + flatness + flux + pitched + pitch/500 + transient
N_BINS = FFT_LEN // 2 + 1
SEED = 20261230
LOW_MASK = 0.06
SILENCE_DB = -45.0

MAGIC = b"MUML1\x00\x00\x00"
ACT_RELU = 1
ACT_SIGMOID = 2

# ---------------------------------------------------------------------------
# Feature extraction (exact replica of src/dsp.rs + src/ml.rs)
# ---------------------------------------------------------------------------

WINDOW = [
    0.5 * (1.0 - math.cos(2.0 * math.pi * i / (FFT_LEN - 1)))
    for i in range(FFT_LEN)
]


def _build_bin_band():
    """Bin -> 24 log-band map matching Processor's 40 Hz..8 kHz band map."""
    nyquist = SAMPLE_RATE / 2.0
    fmin = 40.0
    fmax = min(8000.0, nyquist)
    span = math.log(fmax / fmin)
    out = []
    for i in range(N_BINS):
        hz = i * nyquist / (N_BINS - 1)
        if hz <= fmin:
            t = 0.0
        else:
            t = max(0.0, min(0.9999, math.log(hz / fmin) / span))
        out.append(min(BANDS - 1, int(t * BANDS)))
    return out


BIN_BAND = _build_bin_band()

_BITREV = None
_TWIDDLES = None


def _prepare_fft(n):
    global _BITREV, _TWIDDLES
    if _BITREV is not None and len(_BITREV) == n:
        return
    bits = n.bit_length() - 1
    _BITREV = [int(format(i, "0%db" % bits)[::-1], 2) for i in range(n)]
    stages = []
    length = 2
    while length <= n:
        half = length // 2
        ang = -2.0 * math.pi / length
        stages.append(
            (length, half, [cmath.exp(1j * ang * k) for k in range(half)])
        )
        length <<= 1
    _TWIDDLES = stages


def fft_real(windowed):
    """First N/2+1 bins of the complex FFT of a real, windowed frame."""
    n = FFT_LEN
    _prepare_fft(n)
    a = [complex(windowed[_BITREV[i]], 0.0) for i in range(n)]
    for length, half, twiddles in _TWIDDLES:
        for start in range(0, n, length):
            for k in range(half):
                u = a[start + k]
                v = a[start + k + half] * twiddles[k]
                a[start + k] = u + v
                a[start + k + half] = u - v
    return a[:N_BINS]


def read_wav(path):
    """Read a mono/multi-channel PCM WAV into mono float samples."""
    with wave.open(path, "rb") as w:
        channels = w.getnchannels()
        width = w.getsampwidth()
        rate = w.getframerate()
        raw = w.readframes(w.getnframes())
    if width == 2:
        vals = struct.unpack("<%dh" % (len(raw) // 2), raw)
        sig = [v / 32768.0 for v in vals]
    elif width == 1:
        sig = [(b - 128) / 128.0 for b in raw]
    elif width == 4:
        vals = struct.unpack("<%di" % (len(raw) // 4), raw)
        sig = [v / 2147483648.0 for v in vals]
    else:
        raise ValueError("unsupported WAV sample width %d in %s" % (width, path))
    if channels > 1:
        sig = [
            sum(sig[i:i + channels]) / channels
            for i in range(0, len(sig), channels)
        ]
    if rate != SAMPLE_RATE:
        raise ValueError(
            "%s is %d Hz; the models are trained on %d Hz fixtures"
            % (path, rate, SAMPLE_RATE)
        )
    return sig, rate


def detect_pitch(frame, sample_rate=SAMPLE_RATE):
    """Autocorrelation pitch detector matching src/profile.rs."""
    n = len(frame)
    if n < 256:
        return None
    mean = sum(frame) / n
    buf = [s - mean for s in frame]
    energy = _dot(buf, buf)
    if energy < 1e-6:
        return None
    min_lag = int(sample_rate / 500.0)
    max_lag = min(int(sample_rate / 60.0), n - 2)
    if min_lag >= max_lag:
        return None
    corr = [0.0] * (max_lag + 1)
    total = energy
    e0 = total - _dot(buf[n - min_lag:], buf[n - min_lag:])
    prefix = _dot(buf[:min_lag], buf[:min_lag])
    for lag in range(min_lag, max_lag + 1):
        c = _dot(buf[:n - lag], buf[lag:])
        e1 = max(total - prefix, 0.0)
        corr[lag] = c / math.sqrt(max(e0, 1e-12) * max(e1, 1e-12))
        if lag < max_lag:
            leaving = buf[n - lag - 1]
            e0 -= leaving * leaving
            prefix += buf[lag] * buf[lag]
    best_lag = 0
    best_corr = 0.0
    for lag in range(min_lag, max_lag + 1):
        c = corr[lag]
        if c > best_corr:
            best_corr = c
            best_lag = lag
    if best_corr < 0.35 or best_lag == 0:
        return None
    threshold = best_corr * 0.9
    for lag in range(min_lag, best_lag + 1):
        c = corr[lag]
        left = corr[lag - 1] if lag > min_lag else float("-inf")
        right = corr[lag + 1] if lag < max_lag else float("-inf")
        if c >= threshold and c >= left and c >= right:
            best_lag = lag
            break
    if min_lag < best_lag < max_lag:
        y0 = corr[best_lag - 1]
        y1 = corr[best_lag]
        y2 = corr[best_lag + 1]
        denom = y0 - 2.0 * y1 + y2
        if abs(denom) > 1e-9:
            delta = max(-0.5, min(0.5, 0.5 * (y0 - y2) / denom))
            refined = best_lag + delta
        else:
            refined = float(best_lag)
    else:
        refined = float(best_lag)
    return sample_rate / refined


def frame_rms_db(frame):
    rms = math.sqrt(max(_dot(frame, frame) / len(frame), 0.0))
    return 20.0 * math.log10(max(rms, 1e-7))


def spectral_flatness(mags):
    if len(mags) < 2:
        return 0.0
    log_sum = 0.0
    total = 0.0
    for m in mags:
        log_sum += math.log(max(m, 1e-9))
        total += m
    if total <= 1e-12:
        return 0.0
    geo = math.exp(log_sum / len(mags))
    return max(0.0, min(1.0, geo / max(total / len(mags), 1e-9)))


def band_energy_of(mags):
    be = [0.0] * BANDS
    for i, m in enumerate(mags):
        be[BIN_BAND[i]] += m * m
    return be


def build_features(mags, rms_db, flux, pitch, transient_gain):
    """Match src/ml.rs::build_features (30 inputs)."""
    be = band_energy_of(mags)
    logs = [math.log(max(e, 0.0) + 1e-12) for e in be]
    peak = max(logs)
    bands = [max(-1.0, min(1.0, (v - peak) / 5.0)) for v in logs]
    return bands + [
        max(-1.0, min(1.0, (rms_db + 60.0) / 60.0)),
        spectral_flatness(mags),
        max(0.0, min(1.0, flux)),
        1.0 if pitch is not None else 0.0,
        max(0.0, min(500.0, pitch if pitch is not None else 0.0)) / 500.0,
        1.0 if transient_gain < 0.9 else 0.0,
    ]


def featurize_signal(sig, sample_rate=SAMPLE_RATE):
    """Return ``[(features, band_energy, rms_db), ...]`` per frame."""
    out = []
    prev = [0.0] * N_BINS
    transient_gain = 1.0
    last_pitch = None
    n_frames = max(0, (len(sig) - FFT_LEN) // HOP + 1)
    for k in range(n_frames):
        frame = sig[k * HOP:k * HOP + FFT_LEN]
        rms_db = frame_rms_db(frame)
        windowed = [frame[i] * WINDOW[i] for i in range(FFT_LEN)]
        spec = fft_real(windowed)
        mags = [math.hypot(c.real, c.imag) for c in spec]
        positive = 0.0
        mag_sum = 0.0
        for i in range(N_BINS):
            diff = mags[i] - prev[i]
            if diff > 0.0:
                positive += diff
            mag_sum += mags[i]
            prev[i] = mags[i]
        flux = positive / mag_sum if mag_sum > 1e-7 else 0.0
        target = 0.10 if (k > 0 and flux > 0.6) else 1.0
        if target < transient_gain:
            transient_gain = target
        else:
            transient_gain += 0.18 * (target - transient_gain)
        if k % 4 == 0:
            last_pitch = detect_pitch(frame, sample_rate)
        feat = build_features(mags, rms_db, flux, last_pitch, transient_gain)
        be = band_energy_of(mags)
        out.append((feat, be, rms_db))
    return out


# ---------------------------------------------------------------------------
# Training dataset (built from fixtures + deterministic synthetic noise)
# ---------------------------------------------------------------------------

def signal_rms(sig):
    if not sig:
        return 0.0
    return math.sqrt(_dot(sig, sig) / len(sig))


def mix_at_snr(clean, noise, snr_db):
    n = len(clean)
    reps = (n + len(noise) - 1) // len(noise)
    repeated = (noise * reps)[:n]
    gain = signal_rms(clean) / max(signal_rms(repeated), 1e-9) * 10.0 ** (-snr_db / 20.0)
    return [c + gain * b for c, b in zip(clean, repeated)]


def white_noise(n, amp, seed):
    rng = random.Random(seed)
    return [(rng.random() - 0.5) * 2.0 * amp for _ in range(n)]


def pink_noise(n, amp, seed):
    """Pink-ish noise via one-pole smoothing of uniform white noise."""
    rng = random.Random(seed)
    state = 0.0
    out = []
    for _ in range(n):
        state += 0.25 * (rng.uniform(-1.0, 1.0) - state)
        out.append(state)
    rms = signal_rms(out) or 1.0
    return [v / rms * amp for v in out]


def mask_target(band_energy):
    """Prominent observed bands -> 1.0, bands 40 dB down -> 0.05."""
    peak = max(max(band_energy), 1e-20)
    return [
        min(1.0, max(0.05, (10.0 * math.log10(max(v / peak, 1e-12)) + 40.0) / 20.0))
        for v in band_energy
    ]


def clean_frame_rms_db(clean):
    out = []
    n = max(0, (len(clean) - FFT_LEN) // HOP + 1)
    for k in range(n):
        fr = clean[k * HOP:k * HOP + FFT_LEN]
        out.append(frame_rms_db(fr))
    return out


REQUIRED_FIXTURES = [
    "speech-a-room-clean.wav",
    "speech-b-tv-clean.wav",
    "noise-room.wav",
    "noise-tv.wav",
]


def build_dataset(fixtures_dir, log=print):
    def load(name):
        path = os.path.join(fixtures_dir, name)
        if not os.path.isfile(path):
            raise FileNotFoundError(
                "missing fixture %s; run `python3 scripts/generate_fixtures.py` first"
                % path
            )
        return read_wav(path)[0]

    missing = [
        n for n in REQUIRED_FIXTURES
        if not os.path.isfile(os.path.join(fixtures_dir, n))
    ]
    if missing:
        raise FileNotFoundError(
            "missing fixtures: %s; run `python3 scripts/generate_fixtures.py` first"
            % ", ".join(missing)
        )
    speech = [
        ("speech-a", load("speech-a-room-clean.wav")),
        ("speech-b", load("speech-b-tv-clean.wav")),
    ]
    n = len(speech[0][1])
    noise = {
        "room": load("noise-room.wav"),
        "tv": load("noise-tv.wav"),
        "white": white_noise(n, 0.06, 11),
        "pink": pink_noise(n, 0.10, 12),
    }
    low = [LOW_MASK] * BANDS
    X, Y, W = [], [], []

    def add(feat, target_mask, target_prob, weight):
        X.append(feat)
        Y.append(target_mask + [target_prob])
        W.append(weight)

    # Non-voice noise alone (room tone, white, pink) at several levels.
    for name in ("room", "white", "pink"):
        for gain in (0.5, 1.0, 1.5):
            sig = [v * gain for v in noise[name]]
            for feat, _be, _rms in featurize_signal(sig):
                add(feat, low, 0.0, 1.5)
    # TV-like babble alone: voice-like energy, kept open (profile isolates it).
    for gain in (0.5, 1.0):
        sig = [v * gain for v in noise["tv"]]
        for feat, be, _rms in featurize_signal(sig):
            add(feat, mask_target(be), 1.0, 1.0)
    # Speech clean + calibrated SNR mixtures.
    for _name, clean in speech:
        clean_db = clean_frame_rms_db(clean)
        for k, (feat, be, _rms) in enumerate(featurize_signal(clean)):
            active = clean_db[k] > SILENCE_DB
            add(feat, mask_target(be) if active else low, 1.0 if active else 0.0, 1.0)
        for noise_name, noise_sig in noise.items():
            for snr in (12.0, 8.0, 4.0):
                mixed = mix_at_snr(clean, noise_sig, snr)
                for k, (feat, be, _rms) in enumerate(featurize_signal(mixed)):
                    if noise_name == "tv":
                        active = True
                    else:
                        active = clean_db[k] > SILENCE_DB
                    add(
                        feat,
                        mask_target(be) if active else low,
                        1.0 if active else 0.0,
                        1.0 if active else 1.2,
                    )
    log(
        "dataset: %d frames (%.1f%% voice-active)"
        % (len(X), 100.0 * sum(1 for y in Y if y[BANDS] > 0.5) / len(Y))
    )
    return X, Y, W


# ---------------------------------------------------------------------------
# Model training (pure Python, mini-batch Adam)
# ---------------------------------------------------------------------------

def _sigmoid(x):
    if x < -30.0:
        return 0.0
    if x > 30.0:
        return 1.0
    return 1.0 / (1.0 + math.exp(-x))


def train_model(X, Y, W, hidden, epochs, lr, seed, label, batch=256, weight_decay=1e-4,
                log_every=10, log=print):
    """Train a 2-layer ReLU/sigmoid MLP with mini-batch Adam on weighted MSE."""
    n_samples = len(X)
    n_inputs = len(X[0])
    n_outputs = len(Y[0])
    rng = random.Random(seed)
    W1 = [[rng.gauss(0.0, math.sqrt(2.0 / n_inputs)) for _ in range(n_inputs)]
          for _ in range(hidden)]
    b1 = [0.0] * hidden
    W2 = [[rng.gauss(0.0, math.sqrt(2.0 / hidden)) for _ in range(hidden)]
          for _ in range(n_outputs)]
    b2 = [0.0] * n_outputs
    params = [W1, b1, W2, b2]
    ms = [
        [[0.0] * len(r) for r in p] if isinstance(p[0], list) else [0.0] * len(p)
        for p in params
    ]
    vs = [
        [[0.0] * len(r) for r in p] if isinstance(p[0], list) else [0.0] * len(p)
        for p in params
    ]
    beta1, beta2, eps = 0.9, 0.999, 1e-8
    order = list(range(n_samples))
    step = 0
    for epoch in range(1, epochs + 1):
        t0 = time.time()
        rng.shuffle(order)
        loss = 0.0
        for start in range(0, n_samples, batch):
            idx = order[start:start + batch]
            nb = len(idx)
            Xb = [X[s] for s in idx]
            Yb = [Y[s] for s in idx]
            Wb = [W[s] for s in idx]
            # Forward: hidden (ReLU) then output (sigmoid).
            H = []
            for x in Xb:
                H.append([max(0.0, _dot(w, x) + b) for w, b in zip(W1, b1)])
            O = []
            for h in H:
                O.append([_sigmoid(_dot(w, h) + b) for w, b in zip(W2, b2)])
            # Output pre-activation gradients (weighted MSE).
            gO = []
            for s in range(nb):
                o = O[s]
                y = Yb[s]
                wt = Wb[s] / nb
                row = [0.0] * n_outputs
                for k in range(n_outputs):
                    d = o[k] - y[k]
                    loss += d * d * Wb[s]
                    row[k] = d * o[k] * (1.0 - o[k]) * wt
                gO.append(row)
            gOcol = [[gO[s][k] for s in range(nb)] for k in range(n_outputs)]
            Hcol = [[H[s][j] for s in range(nb)] for j in range(hidden)]
            gW2 = [[_dot(gOcol[k], Hcol[j]) for j in range(hidden)]
                   for k in range(n_outputs)]
            gb2 = [sum(gOcol[k]) for k in range(n_outputs)]
            W2col = [[W2[k][j] for k in range(n_outputs)] for j in range(hidden)]
            dH = [[0.0] * nb for _ in range(hidden)]
            for s in range(nb):
                hs = H[s]
                go = gO[s]
                for j in range(hidden):
                    if hs[j] > 0.0:
                        dH[j][s] = _dot(W2col[j], go)
            Xbcol = [[Xb[s][i] for s in range(nb)] for i in range(n_inputs)]
            gW1 = [[_dot(dH[j], Xbcol[i]) for i in range(n_inputs)]
                   for j in range(hidden)]
            gb1 = [sum(dH[j]) for j in range(hidden)]
            for j in range(hidden):
                row = gW1[j]
                wr = W1[j]
                for i in range(n_inputs):
                    row[i] += weight_decay * wr[i]
            for k in range(n_outputs):
                row = gW2[k]
                wr = W2[k]
                for j in range(hidden):
                    row[j] += weight_decay * wr[j]
            grads = [gW1, gb1, gW2, gb2]
            step += 1
            corr1 = 1.0 - beta1 ** step
            corr2 = 1.0 - beta2 ** step
            for pi in range(4):
                p = params[pi]
                g = grads[pi]
                m = ms[pi]
                v = vs[pi]
                if pi in (0, 2):
                    for r in range(len(p)):
                        pr = p[r]
                        gr = g[r]
                        mr = m[r]
                        vr = v[r]
                        for i in range(len(pr)):
                            gi = gr[i]
                            mr[i] = beta1 * mr[i] + (1 - beta1) * gi
                            vr[i] = beta2 * vr[i] + (1 - beta2) * gi * gi
                            pr[i] -= lr * (mr[i] / corr1) / (math.sqrt(vr[i] / corr2) + eps)
                else:
                    for i in range(len(p)):
                        gi = g[i]
                        m[i] = beta1 * m[i] + (1 - beta1) * gi
                        v[i] = beta2 * v[i] + (1 - beta2) * gi * gi
                        p[i] -= lr * (m[i] / corr1) / (math.sqrt(v[i] / corr2) + eps)
        if log_every and (epoch % log_every == 0 or epoch == epochs):
            log(
                "  %s epoch %d/%d: loss=%.4f (%.2fs/epoch)"
                % (label, epoch, epochs, loss / n_samples, time.time() - t0)
            )
    return W1, b1, W2, b2


# ---------------------------------------------------------------------------
# MUML1 model file I/O
# ---------------------------------------------------------------------------

def quantize(weights):
    flat = [v for row in weights for v in row]
    peak = max(abs(v) for v in flat) or 1.0
    scale = peak / 127.0
    q = [max(-127, min(127, int(round(v / scale)))) for v in flat]
    return q, scale


def write_model(path, W1, b1, W2, b2):
    q1, s1 = quantize(W1)
    q2, s2 = quantize(W2)
    out = bytearray()
    out += MAGIC
    out += struct.pack("<IIII", 2, len(W1[0]), len(W1), len(W2))
    out += bytes([ACT_RELU]) + bytes([ACT_SIGMOID])
    out += struct.pack("<f", s1) + struct.pack("<f", s2)
    out += struct.pack("<%db" % len(q1), *q1)
    out += struct.pack("<%df" % len(b1), *[max(-8.0, min(8.0, v)) for v in b1])
    out += struct.pack("<%db" % len(q2), *q2)
    out += struct.pack("<%df" % len(b2), *[max(-8.0, min(8.0, v)) for v in b2])
    out += struct.pack("<I", zlib.crc32(bytes(out)) & 0xFFFFFFFF)
    parent = os.path.dirname(os.path.abspath(path))
    os.makedirs(parent, exist_ok=True)
    with open(path, "wb") as f:
        f.write(out)
    return len(out)


def load_model(path):
    with open(path, "rb") as f:
        data = f.read()
    if len(data) < 16 or data[:8] != MAGIC:
        raise ValueError("%s is not a MUML model (bad magic)" % path)
    payload_len = len(data) - 4
    stored_crc = struct.unpack("<I", data[payload_len:])[0]
    if zlib.crc32(data[:payload_len]) & 0xFFFFFFFF != stored_crc:
        raise ValueError("%s: model checksum mismatch" % path)
    layer_count, input_dim, hidden_dim, output_dim = struct.unpack("<IIII", data[8:24])
    act_hidden = data[24]
    act_out = data[25]
    scale_hidden, scale_out = struct.unpack("<ff", data[26:34])
    at = 34
    layers = []
    prev = input_dim
    for i in range(layer_count):
        out_dim = hidden_dim if i + 1 < layer_count else output_dim
        count = prev * out_dim
        q = struct.unpack("<%db" % count, data[at:at + count])
        at += count
        bias = struct.unpack("<%df" % out_dim, data[at:at + 4 * out_dim])
        at += 4 * out_dim
        scale = scale_hidden if i + 1 < layer_count else scale_out
        rows = [
            [q[r * prev + c] * scale for c in range(prev)]
            for r in range(out_dim)
        ]
        layers.append((rows, bias, act_hidden if i + 1 < layer_count else act_out))
        prev = out_dim
    if at != payload_len:
        raise ValueError("%s: unexpected trailing bytes" % path)
    return layers


def forward_model(layers, x):
    for rows, bias, act in layers:
        z = [_dot(row, x) + b for row, b in zip(rows, bias)]
        if act == ACT_RELU:
            x = [v if v > 0.0 else 0.0 for v in z]
        elif act == ACT_SIGMOID:
            x = [_sigmoid(v) for v in z]
        elif act == 3:
            x = [math.tanh(v) for v in z]
        else:
            x = z
    return x


# ---------------------------------------------------------------------------
# Evaluation / --check
# ---------------------------------------------------------------------------

def _median(values):
    if not values:
        return 0.0
    s = sorted(values)
    return s[len(s) // 2]


def _p10(values):
    if not values:
        return 0.0
    s = sorted(values)
    return s[len(s) // 10]


def evaluate_models(models_dir, fixtures_dir, log=print):
    """Print per-fixture metrics and return (passed, results)."""
    speaker_path = os.path.join(models_dir, "speaker_mask.muml")
    vad_path = os.path.join(models_dir, "vad.muml")
    speaker = load_model(speaker_path)
    vad = load_model(vad_path)
    names = [
        "speech-a-room-clean.wav",
        "speech-a-room-noisy.wav",
        "speech-a-white-clean.wav",
        "speech-a-white-noisy.wav",
        "speech-b-tv-clean.wav",
        "speech-b-tv-noisy.wav",
        "noise-room.wav",
        "noise-tv.wav",
    ]
    results = {}
    for name in names:
        path = os.path.join(fixtures_dir, name)
        if not os.path.isfile(path):
            raise FileNotFoundError(
                "missing fixture %s; run `python3 scripts/generate_fixtures.py` first"
                % path
            )
        sig, _ = read_wav(path)
        rows = featurize_signal(sig)
        outs = [forward_model(speaker, feat) for feat, _be, _rms in rows]
        vads = [forward_model(vad, feat)[0] for feat, _be, _rms in rows]
        probs = [o[BANDS] for o in outs]
        masks = [sum(o[:BANDS]) / BANDS for o in outs]
        entry = {
            "prob_mean": sum(probs) / len(probs),
            "vad_mean": sum(vads) / len(vads),
            "mask_mean": sum(masks) / len(masks),
        }
        if name.startswith("speech"):
            clean_name = name.replace("-noisy.wav", "-clean.wav")
            clean, _ = read_wav(os.path.join(fixtures_dir, clean_name))
            clean_db = clean_frame_rms_db(clean)
            active = [k for k in range(len(rows)) if clean_db[k] > SILENCE_DB]
            pause = [k for k in range(len(rows)) if clean_db[k] <= SILENCE_DB]
            entry.update(
                {
                    "prob_active_med": _median([probs[k] for k in active]),
                    "prob_active_p10": _p10([probs[k] for k in active]),
                    "prob_pause_med": _median([probs[k] for k in pause]),
                    "vad_active_med": _median([vads[k] for k in active]),
                    "vad_active_p10": _p10([vads[k] for k in active]),
                    "vad_pause_med": _median([vads[k] for k in pause]),
                    "mask_active": sum(masks[k] for k in active) / max(1, len(active)),
                }
            )
            log(
                "  %-27s speech=%.2f p10=%.2f pause=%.2f mask=%.2f | VAD speech=%.2f p10=%.2f pause=%.2f"
                % (
                    name,
                    entry["prob_active_med"],
                    entry["prob_active_p10"],
                    entry["prob_pause_med"],
                    entry["mask_active"],
                    entry["vad_active_med"],
                    entry["vad_active_p10"],
                    entry["vad_pause_med"],
                )
            )
        else:
            log(
                "  %-27s speech mean=%.2f | VAD mean=%.2f | mask=%.2f"
                % (name, entry["prob_mean"], entry["vad_mean"], entry["mask_mean"])
            )
        results[name] = entry

    failures = []

    def require(cond, message):
        if not cond:
            failures.append(message)

    room = results["noise-room.wav"]
    require(room["prob_mean"] < 0.20, "noise-room speaker prob mean %.3f >= 0.20" % room["prob_mean"])
    require(room["vad_mean"] < 0.20, "noise-room VAD mean %.3f >= 0.20" % room["vad_mean"])
    for name in (
        "speech-a-room-clean.wav",
        "speech-a-white-clean.wav",
        "speech-b-tv-clean.wav",
    ):
        r = results[name]
        require(r["prob_active_med"] > 0.85, "%s speech median %.3f <= 0.85" % (name, r["prob_active_med"]))
        require(r["vad_active_med"] > 0.85, "%s VAD median %.3f <= 0.85" % (name, r["vad_active_med"]))
        require(r["prob_pause_med"] < 0.20, "%s pause speech median %.3f >= 0.20" % (name, r["prob_pause_med"]))
        require(r["vad_pause_med"] < 0.20, "%s pause VAD median %.3f >= 0.20" % (name, r["vad_pause_med"]))
    for name in ("speech-a-room-noisy.wav", "speech-a-white-noisy.wav"):
        r = results[name]
        require(r["prob_active_med"] > 0.70, "%s speech median %.3f <= 0.70" % (name, r["prob_active_med"]))
        require(r["vad_active_med"] > 0.70, "%s VAD median %.3f <= 0.70" % (name, r["vad_active_med"]))
    r = results["speech-b-tv-noisy.wav"]
    require(r["prob_active_med"] > 0.85, "speech-b-tv-noisy speech median %.3f <= 0.85" % r["prob_active_med"])
    require(r["vad_active_med"] > 0.85, "speech-b-tv-noisy VAD median %.3f <= 0.85" % r["vad_active_med"])

    if failures:
        log("check FAILED:")
        for f in failures:
            log("  - %s" % f)
        return False, results
    log("check passed: all fixture targets met")
    return True, results


# ---------------------------------------------------------------------------
# CLI
# ---------------------------------------------------------------------------

def _default_dirs():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    return os.path.join(root, "assets", "models"), os.path.join(root, "fixtures")


def main(argv=None):
    default_out, default_fixtures = _default_dirs()
    parser = argparse.ArgumentParser(
        description="Train/evaluate the tiny quantized neural voice models (MUML1)."
    )
    parser.add_argument("--out-dir", default=default_out, help="where model files are read/written")
    parser.add_argument("--fixtures", default=default_fixtures, help="fixture directory")
    parser.add_argument("--only", choices=("speaker", "vad", "all"), default="all")
    parser.add_argument("--epochs", type=int, default=60, help="training epochs (default 60)")
    parser.add_argument("--hidden-speaker", type=int, default=32)
    parser.add_argument("--hidden-vad", type=int, default=24)
    parser.add_argument("--lr", type=float, default=0.006)
    parser.add_argument("--batch", type=int, default=256)
    parser.add_argument("--seed", type=int, default=SEED)
    parser.add_argument("--check", action="store_true", help="only evaluate existing models")
    args = parser.parse_args(argv)

    if args.check:
        try:
            ok, _ = evaluate_models(args.out_dir, args.fixtures)
        except (OSError, ValueError) as e:
            print("check error: %s" % e, file=sys.stderr)
            return 2
        return 0 if ok else 1

    t_start = time.time()
    try:
        X, Y, W = build_dataset(args.fixtures)
    except (OSError, ValueError) as e:
        print("error: %s" % e, file=sys.stderr)
        return 2
    only = args.only
    if only in ("speaker", "all"):
        print("Training speaker mask model (30 -> %d -> %d)..." % (args.hidden_speaker, BANDS + 1))
        t0 = time.time()
        model = train_model(
            X, Y, W, hidden=args.hidden_speaker, epochs=args.epochs, lr=args.lr,
            seed=args.seed + 3, label="speaker", batch=args.batch,
        )
        path = os.path.join(args.out_dir, "speaker_mask.muml")
        size = write_model(path, *model)
        print("wrote %s (%d bytes, %.1fs)" % (path, size, time.time() - t0))
    if only in ("vad", "all"):
        print("Training VAD model (30 -> %d -> 1)..." % args.hidden_vad)
        t0 = time.time()
        Yv = [[row[BANDS]] for row in Y]
        model = train_model(
            X, Yv, W, hidden=args.hidden_vad, epochs=args.epochs, lr=args.lr,
            seed=args.seed + 7, label="vad", batch=args.batch,
        )
        path = os.path.join(args.out_dir, "vad.muml")
        size = write_model(path, *model)
        print("wrote %s (%d bytes, %.1fs)" % (path, size, time.time() - t0))

    print("Evaluating %s:" % args.out_dir)
    try:
        ok, _ = evaluate_models(args.out_dir, args.fixtures)
    except (OSError, ValueError) as e:
        print("evaluation error: %s" % e, file=sys.stderr)
        return 2
    print("total time: %.1fs" % (time.time() - t_start))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())

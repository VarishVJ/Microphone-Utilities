#!/usr/bin/env python3
"""Train the tiny quantized neural voice models shipped with Microphone Utilities.

The models are deliberately small and self-contained:
  * `speaker_mask.muml`  - 28 spectral context features -> 24 voice-band gains + voice probability
  * `vad.muml`           - 28 spectral context features -> speech probability

They are trained on deterministic synthetic speech-like (harmonic + formant) and
noise-like (flat, pink, hum, tonal) frames so no external dataset license is
needed. The output is a compact quantized binary (`MUML1`) loaded by `src/ml.rs`.
"""
import math
import os
import random
import struct

SEED = 20261230
BANDS = 24
INPUTS = 30  # 24 band levels + rms + flatness + flux + pitched + pitch/500 + transient
BAND_MIN_HZ = 40.0
BAND_MAX_HZ = 8000.0


def band_edges():
    return [
        BAND_MIN_HZ * (BAND_MAX_HZ / BAND_MIN_HZ) ** (i / BANDS)
        for i in range(BANDS + 1)
    ]


EDGES = band_edges()


def speech_band_powers(rng):
    """Synthesize a speech-like band-power profile (harmonic source + 3 formants)."""
    f0 = rng.uniform(85.0, 320.0)
    formants = [
        (rng.uniform(300.0, 900.0), rng.uniform(80.0, 160.0), rng.uniform(0.7, 1.0)),
        (rng.uniform(900.0, 2500.0), rng.uniform(100.0, 220.0), rng.uniform(0.4, 0.9)),
        (rng.uniform(2500.0, 3600.0), rng.uniform(140.0, 280.0), rng.uniform(0.2, 0.6)),
    ]
    level = 10 ** rng.uniform(-3.2, -0.4)
    tilt = rng.uniform(0.6, 1.4)
    powers = []
    for b in range(BANDS):
        lo, hi = EDGES[b], EDGES[b + 1]
        centers = [lo + (hi - lo) * (k + 0.5) / 8.0 for k in range(8)]
        p = 0.0
        for h in range(1, 60):
            hz = f0 * h
            if hz < 40.0 or hz > 9000.0:
                continue
            if not (lo * 0.85 <= hz <= hi * 1.15):
                continue
            src = 1.0 / (h ** tilt)
            env = 0.04
            for fc, bw, gain in formants:
                env += gain * math.exp(-0.5 * ((hz - fc) / bw) ** 2)
            p += src * env * level
        # Unvoiced/fricative energy lives mostly at high bands.
        if hi > 2200.0:
            p += level * 0.05 * rng.uniform(0.0, 1.0)
        powers.append(max(p, 1e-12))
    return powers, f0, True


def noise_band_powers(rng):
    """Synthesize noise-like profiles: white, pink, hum, or a single tone."""
    kind = rng.randrange(4)
    level = 10 ** rng.uniform(-3.6, -1.2)
    powers = []
    tone_hz = rng.uniform(50.0, 6000.0)
    tone_bw = rng.uniform(25.0, 140.0)
    for b in range(BANDS):
        lo, hi = EDGES[b], EDGES[b + 1]
        mid = (lo + hi) * 0.5
        if kind == 0:
            p = level * rng.uniform(0.6, 1.4)
        elif kind == 1:
            p = level * (100.0 / max(lo, 40.0)) ** 0.7 * rng.uniform(0.6, 1.4)
        elif kind == 2:
            p = level * 0.15
            for hum in (50.0, 100.0, 150.0, 200.0):
                if lo * 0.8 <= hum <= hi * 1.2:
                    p += level * 2.5
        else:
            dist = 0.0 if lo <= tone_hz < hi else min(abs(tone_hz - lo), abs(tone_hz - hi))
            p = level * 0.1 + level * 2.0 * math.exp(-0.5 * (dist / tone_bw) ** 2)
        powers.append(max(p, 1e-12))
    return powers, None, False


def features_from(powers, rng):
    """Match src/ml.rs feature extraction: 24 normalized band levels + context."""
    logs = [math.log(p + 1e-12) for p in powers]
    peak = max(logs)
    bands = [max(-1.0, min(1.0, (v - peak) / 5.0)) for v in logs]
    total = sum(powers)
    arith = total / BANDS
    geo = math.exp(sum(math.log(max(p, 1e-12)) for p in powers) / BANDS)
    flatness = max(0.0, min(1.0, geo / max(arith, 1e-12)))
    rms_db = 10.0 * math.log10(max(total, 1e-12)) - rng.uniform(12.0, 26.0)
    rms_norm = max(-1.0, min(1.0, (rms_db + 60.0) / 60.0))
    flux = rng.uniform(0.0, 0.2) if flatness > 0.35 else rng.uniform(0.05, 0.6)
    pitched = 1.0 if (rng.random() < (0.75 if flatness < 0.5 else 0.08)) else 0.0
    pitch_norm = rng.uniform(0.17, 0.64) if pitched else 0.0
    transient = 1.0 if rng.random() < 0.06 else 0.0
    return bands + [rms_norm, flatness, flux, pitched, pitch_norm, transient]


def speech_targets(powers, f0):
    peak = max(powers)
    mask = []
    for p in powers:
        rel = p / max(peak, 1e-12)
        # Keep bands that carry meaningful voice energy.
        mask.append(max(0.05, min(1.0, (rel * 4.0) ** 0.35)))
    return mask, 1.0


def noise_targets(powers):
    total = sum(powers)
    arith = total / BANDS
    geo = math.exp(sum(math.log(max(p, 1e-12)) for p in powers) / BANDS)
    flatness = geo / max(arith, 1e-12)
    # Tonal hum: keep a tiny gate rather than fully muting to avoid musical noise.
    floor = 0.08 if flatness > 0.3 else 0.18
    return [floor] * BANDS, 0.02


def make_dataset(n, target):
    rng = random.Random(SEED + (0 if target == "mask" else 1))
    data = []
    for i in range(n):
        is_speech = (i % 2 == 0)
        if is_speech:
            powers, f0, _ = speech_band_powers(rng)
            if target == "vad":
                y = [1.0]
            else:
                m, p = speech_targets(powers, f0)
                y = m + [p]
        else:
            powers, _, _ = noise_band_powers(rng)
            if target == "vad":
                y = [0.0]
            else:
                m, p = noise_targets(powers)
                y = m + [p]
        data.append((features_from(powers, rng), y))
    return data


def train(data, hidden, epochs, lr):
    rng = random.Random(SEED + len(data))
    nin = len(data[0][0])
    nout = len(data[0][1])
    w1 = [[rng.uniform(-0.25, 0.25) for _ in range(nin)] for _ in range(hidden)]
    b1 = [0.0] * hidden
    w2 = [[rng.uniform(-0.25, 0.25) for _ in range(hidden)] for _ in range(nout)]
    b2 = [0.0] * nout
    order = list(range(len(data)))

    def sigmoid(x):
        if x < -30:
            return 0.0
        if x > 30:
            return 1.0
        return 1.0 / (1.0 + math.exp(-x))

    for epoch in range(epochs):
        rng.shuffle(order)
        total_loss = 0.0
        for idx in order:
            x, y = data[idx]
            h = [max(0.0, b1[j] + sum(w1[j][i] * x[i] for i in range(nin))) for j in range(hidden)]
            out = [sigmoid(b2[k] + sum(w2[k][j] * h[j] for j in range(hidden))) for k in range(nout)]
            d_out = [(out[k] - y[k]) for k in range(nout)]
            total_loss += sum(d * d for d in d_out)
            # Backprop into hidden layer.
            d_h = [0.0] * hidden
            for j in range(hidden):
                if h[j] <= 0.0:
                    continue
                s = 0.0
                for k in range(nout):
                    s += w2[k][j] * d_out[k]
                    w2[k][j] -= lr * d_out[k] * h[j]
                d_h[j] = s
            for k in range(nout):
                b2[k] -= lr * d_out[k]
            for j in range(hidden):
                if d_h[j] == 0.0:
                    continue
                gh = d_h[j]
                for i in range(nin):
                    w1[j][i] -= lr * gh * x[i]
                b1[j] -= lr * gh
        if epoch % 5 == 0 or epoch == epochs - 1:
            print(f"  epoch {epoch+1:2d}/{epochs}: loss={total_loss/len(data):.4f}")
    # Final metrics.
    correct = 0.0
    for x, y in data:
        h = [max(0.0, b1[j] + sum(w1[j][i] * x[i] for i in range(nin))) for j in range(hidden)]
        out = [sigmoid(b2[k] + sum(w2[k][j] * h[j] for j in range(hidden))) for k in range(nout)]
        if (out[-1] >= 0.5) == (y[-1] >= 0.5):
            correct += 1.0
    print(f"  accuracy: {correct/len(data)*100:.1f}%")
    return w1, b1, w2, b2


def write_model(path, w1, b1, w2, b2):
    def quantize(w):
        flat = [v for row in w for v in row]
        peak = max(abs(v) for v in flat) or 1.0
        scale = peak / 127.0
        q = [max(-127, min(127, int(round(v / scale)))) for v in flat]
        return q, scale

    q1, s1 = quantize(w1)
    q2, s2 = quantize(w2)
    out = bytearray()
    out += b"MUML1\x00\x00\x00"
    out += struct.pack("<IIII", 2, len(w1[0]), len(w1), len(w2))
    out += bytes([1]) + bytes([2])  # ReLU hidden, sigmoid output
    out += struct.pack("<f", s1) + struct.pack("<f", s2)
    out += struct.pack("<%db" % len(q1), *q1)
    out += struct.pack("<%df" % len(b1), *[max(-8.0, min(8.0, v)) for v in b1])
    out += struct.pack("<%db" % len(q2), *q2)
    out += struct.pack("<%df" % len(b2), *[max(-8.0, min(8.0, v)) for v in b2])
    import zlib
    # IEEE CRC-32 (matches crc32fast in src/ml.rs).
    crc = zlib.crc32(bytes(out)) & 0xFFFFFFFF
    out += struct.pack("<I", crc)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "wb") as f:
        f.write(out)
    print(f"wrote {path}: {len(out)} bytes")


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    out_dir = os.path.join(root, "assets", "models")
    print("Training speaker mask model...")
    speaker = make_dataset(700, "mask")
    w = train(speaker, hidden=18, epochs=20, lr=0.09)
    write_model(os.path.join(out_dir, "speaker_mask.muml"), *w)
    print("Training VAD model...")
    vad = make_dataset(600, "vad")
    w = train(vad, hidden=12, epochs=18, lr=0.1)
    write_model(os.path.join(out_dir, "vad.muml"), *w)


if __name__ == "__main__":
    main()

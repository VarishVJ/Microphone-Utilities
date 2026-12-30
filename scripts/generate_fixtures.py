#!/usr/bin/env python3
"""Generate the small redistributable synthetic speech/noise fixture set.

All fixtures are synthesized from deterministic math (no recordings, no
personal data) and released under CC0-1.0. They exist to make latency, CPU and
objective quality measurements reproducible in CI and by contributors.

Usage: python3 scripts/generate_fixtures.py [output_dir]
"""
import math
import os
import random
import struct
import sys
import wave

RATE = 16000
SECONDS = 3.0
N = int(RATE * SECONDS)


def write_wav(path, samples):
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        frames = bytearray()
        for s in samples:
            v = int(round(max(-1.0, min(1.0, s)) * 32767.0))
            frames += struct.pack("<h", v)
        w.writeframes(bytes(frames))


def lowpass_noise(rng, alpha):
    """Pink-ish noise via one-pole smoothing of white noise."""
    state = 0.0
    out = []
    for _ in range(N):
        white = rng.uniform(-1.0, 1.0)
        state += alpha * (white - state)
        out.append(state)
    return out


def speech(name_variant, seed):
    rng = random.Random(seed)
    base_pitch = 110.0 if name_variant == "a" else 185.0
    formants = (
        [(700.0, 0.9, 90.0), (1220.0, 0.7, 110.0), (2600.0, 0.35, 160.0)]
        if name_variant == "a"
        else [(500.0, 0.9, 80.0), (1800.0, 0.6, 120.0), (2900.0, 0.3, 180.0)]
    )
    samples = []
    phase = 0.0
    # Three resonant filters as simple two-pole IIR resonators.
    states = [[0.0, 0.0] for _ in formants]
    for i in range(N):
        t = i / RATE
        # Pitch contour + slow vibrato.
        f0 = base_pitch + 18.0 * math.sin(2 * math.pi * 0.6 * t) + 4.0 * math.sin(2 * math.pi * 5.1 * t)
        phase += 2 * math.pi * f0 / RATE
        # Glottal pulse.
        frac = (phase / (2 * math.pi)) % 1.0
        glottal = (math.exp(-((frac * 9.0) ** 2)) - 0.15) if frac < 0.6 else 0.0
        # Syllable envelope (speech on/off with pauses).
        syllable = max(0.0, math.sin(2 * math.pi * 1.7 * t + 0.3)) ** 0.6
        gate = 1.0 if (int(t * 3.1) % 4) != 3 else 0.05
        voiced = glottal * syllable * gate
        s = 0.035 * voiced  # direct path
        for k, (fc, gain, bw) in enumerate(formants):
            r = math.exp(-math.pi * bw / RATE)
            w = 2 * math.pi * fc / RATE
            a1 = 2 * r * math.cos(w)
            a2 = -r * r
            y = (1 - r) * voiced + a1 * states[k][0] + a2 * states[k][1]
            states[k][1] = states[k][0]
            states[k][0] = y
            s += gain * 0.12 * y
        # A little fricative noise in voiced bursts.
        if gate > 0.5 and (int(t * 7.0) % 3) == 0:
            s += 0.015 * rng.uniform(-1, 1)
        samples.append(s)
    peak = max(abs(s) for s in samples) or 1.0
    return [s / peak * 0.55 for s in samples]


def add_noise(clean, seed, kind):
    rng = random.Random(seed)
    if kind == "room":
        noise = lowpass_noise(rng, 0.25)
    elif kind == "tv":
        noise = []
        # TV-like: band-limited babble + music tones + hum.
        state = 0.0
        for i in range(N):
            t = i / RATE
            white = rng.uniform(-1, 1)
            state += 0.15 * (white - state)
            babble = state * (0.6 + 0.4 * math.sin(2 * math.pi * 3.5 * t + 1.0))
            tone = 0.25 * math.sin(2 * math.pi * 220 * t) * max(0.0, math.sin(2 * math.pi * 0.8 * t))
            noise.append(babble * 0.9 + tone + 0.15 * math.sin(2 * math.pi * 60 * t))
    else:
        noise = [rng.uniform(-1, 1) for _ in range(N)]
    # Scale noise to a fixed SNR relative to clean RMS (~4 dB for speech
    # fixtures). For noise-only references (silent clean input), normalize the
    # noise itself to a useful -20 dBFS RMS instead of scaling it to silence.
    c_rms = math.sqrt(sum(s * s for s in clean) / len(clean)) if clean else 0.0
    n_rms = math.sqrt(sum(s * s for s in noise) / len(noise)) if noise else 0.0
    if n_rms <= 1e-12:
        return [0.0] * len(clean)
    if c_rms <= 1e-9:
        scale = 0.1 / n_rms
    else:
        target_snr_db = 4.0 if kind != "white" else 6.0
        scale = (c_rms / n_rms) * (10 ** (-target_snr_db / 20.0))
    noisy = [c + scale * n for c, n in zip(clean, noise)]
    peak = max(abs(s) for s in noisy) or 1.0
    if peak > 0.95:
        noisy = [s / peak * 0.95 for s in noisy]
    return noisy


def main():
    root = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
    out_dir = sys.argv[1] if len(sys.argv) > 1 else os.path.join(root, "fixtures")
    os.makedirs(out_dir, exist_ok=True)
    a = speech("a", 101)
    b = speech("b", 202)
    fixtures = {
        "speech-a-room-clean.wav": a,
        "speech-a-room-noisy.wav": add_noise(a, 301, "room"),
        "speech-b-tv-clean.wav": b,
        "speech-b-tv-noisy.wav": add_noise(b, 302, "tv"),
        "speech-a-white-clean.wav": a,
        "speech-a-white-noisy.wav": add_noise(a, 303, "white"),
    }
    for name, samples in fixtures.items():
        path = os.path.join(out_dir, name)
        write_wav(path, samples)
        print(f"wrote {path} ({len(samples)} samples, {RATE} Hz)")
    write_wav(
        os.path.join(out_dir, "noise-room.wav"),
        add_noise([0.0] * N, 401, "room"),
    )
    write_wav(
        os.path.join(out_dir, "noise-tv.wav"),
        add_noise([0.0] * N, 402, "tv"),
    )
    readme = os.path.join(out_dir, "README.md")
    with open(readme, "w", encoding="utf-8") as f:
        f.write(
            "# Synthetic audio fixtures\n\n"
            "These WAV files are synthesized deterministically by `scripts/generate_fixtures.py`.\n"
            "No recordings or personal data are included. License: CC0-1.0 (public domain dedication).\n\n"
            "- `speech-*-clean.wav`: synthetic vowel/formant speech (two voices).\n"
            "- `speech-*-noisy.wav`: the same speech mixed with room, TV-like babble/music/hum, or white noise.\n"
            "- `noise-*.wav`: noise-only references.\n\n"
            "Run `microphone-utilities bench --dir fixtures` for SI-SDR, SNR, segmented SNR, STOI, and DSP timing.\n"
        )
    print("done")


if __name__ == "__main__":
    main()

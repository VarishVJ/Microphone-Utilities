# Synthetic audio fixtures

These WAV files are synthesized deterministically by `scripts/generate_fixtures.py`.
No recordings or personal data are included. License: CC0-1.0 (public domain dedication).

- `speech-*-clean.wav`: synthetic vowel/formant speech (two voices).
- `speech-*-noisy.wav`: the same speech mixed with room, TV-like babble/music/hum, or white noise.
- `noise-*.wav`: noise-only references.

Run `microphone-utilities bench --dir fixtures` for SI-SDR, SNR, segmented SNR, STOI, and DSP timing.

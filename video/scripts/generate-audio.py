#!/usr/bin/env python3
"""
Procedural studio audio & SFX synthesizer for the 48.0s (2880-frame) Locus Launch Film (v7).

Generates TWO clean, 100% original, independently swappable 48 kHz 16-bit stereo WAV stems:
  1. video/public/audio/music-stem.wav — Warm, calming minimalist ambient felt-piano & Rhodes pad
     in D major 9th (continuous seamless pad envelope, hushes before criteria verdicts & "0 bytes",
     blooms for verified quotes & Light->Dark wipe, resolves richly on Dmaj9 at f2724).
  2. video/public/audio/sfx-stem.wav   — Frame-locked tactile cues strictly synced to all 7 beats
     of v7, preserving the signature ascending criteria-verdict chimes (D4 -> A4 -> B4 -> D5 -> E5+A5)
     and pentatonic provider arc.
"""

import math
import os
import wave
import numpy as np

SR = 48000
FPS = 60
TOTAL_FRAMES = 2880
DURATION = TOTAL_FRAMES / FPS
N = int(SR * DURATION)

OUT_DIR = os.path.join(os.path.dirname(__file__), "..", "public", "audio")
os.makedirs(OUT_DIR, exist_ok=True)

rng = np.random.default_rng(108)


def f_to_idx(frame: float) -> int:
    return int(round((frame / FPS) * SR))


def add_stereo(buf: np.ndarray, start_frame: float, mono: np.ndarray, gain_db: float = 0.0, pan: float = 0.0):
    idx = f_to_idx(start_frame)
    if idx >= N or idx < 0:
        return
    g = 10.0 ** (gain_db / 20.0)
    end = min(N, idx + len(mono))
    src = mono[: end - idx] * g
    angle = (pan + 1.0) * math.pi / 4.0
    buf[idx:end, 0] += src * math.cos(angle)
    buf[idx:end, 1] += src * math.sin(angle)


def add_stereo_pair(buf: np.ndarray, start_frame: float, stereo: np.ndarray, gain_db: float = 0.0):
    idx = f_to_idx(start_frame)
    if idx >= N or idx < 0:
        return
    g = 10.0 ** (gain_db / 20.0)
    end = min(N, idx + len(stereo))
    buf[idx:end] += stereo[: end - idx] * g


def lowpass(x: np.ndarray, cutoff_hz: float) -> np.ndarray:
    freqs = np.fft.rfftfreq(len(x), 1.0 / SR)
    X = np.fft.rfft(x)
    H = 1.0 / np.sqrt(1.0 + (freqs / max(20.0, cutoff_hz)) ** 4)
    return np.fft.irfft(X * H, n=len(x))


def bandpass(x: np.ndarray, low_hz: float, high_hz: float) -> np.ndarray:
    freqs = np.fft.rfftfreq(len(x), 1.0 / SR)
    X = np.fft.rfft(x)
    hp = 1.0 / np.sqrt(1.0 + (low_hz / np.maximum(freqs, 1.0)) ** 4)
    lp = 1.0 / np.sqrt(1.0 + (freqs / high_hz) ** 4)
    return np.fft.irfft(X * hp * lp, n=len(x))


def felt_piano(freq: float, dur: float, velocity: float = 0.65) -> np.ndarray:
    """Warm, intimate felt-piano note with soft attack and gentle overtone bloom."""
    n = int(SR * dur)
    t = np.arange(n) / SR
    attack = np.minimum(1.0, t / 0.018)
    decay = np.exp(-t * (1.8 if freq > 320 else 1.05))
    sig = (
        1.00 * np.sin(2 * math.pi * freq * t)
        + 0.24 * np.sin(2 * math.pi * freq * 2.0008 * t) * np.exp(-t * 3.0)
        + 0.06 * np.sin(2 * math.pi * freq * 3.0015 * t) * np.exp(-t * 5.2)
    ) * attack * decay
    h_len = min(n, int(SR * 0.022))
    hammer = lowpass(rng.standard_normal(h_len), 680.0) * np.exp(-np.arange(h_len) / (SR * 0.006)) * 0.09
    sig[:h_len] += hammer
    return sig * velocity * 0.34


def warm_bell(freq: float, dur: float = 0.65, brightness: float = 0.24) -> np.ndarray:
    """Tactile kalimba/marimba-glass hybrid — crisp ascending pitch cue for verdicts & tiles."""
    n = int(SR * dur)
    t = np.arange(n) / SR
    att = np.minimum(1.0, t / 0.004)
    sig = (
        0.82 * np.sin(2 * math.pi * freq * t) * np.exp(-t * 4.5)
        + brightness * np.sin(2 * math.pi * freq * 2.0 * t) * np.exp(-t * 7.5)
        + 0.08 * np.sin(2 * math.pi * freq * 3.98 * t) * np.exp(-t * 14.0)
    ) * att
    return sig * 0.38


def glass_chime(freqs: list[float], dur: float = 1.8) -> np.ndarray:
    """Signature Locus verified-quote chime — crystalline pure fifths."""
    n = int(SR * dur)
    t = np.arange(n) / SR
    sig = np.zeros(n)
    for i, f in enumerate(freqs):
        att = np.minimum(1.0, t / 0.010)
        dec = np.exp(-t * (1.7 + i * 0.35))
        sig += (
            0.72 * np.sin(2 * math.pi * f * t)
            + 0.18 * np.sin(2 * math.pi * f * 2.0 * t) * np.exp(-t * 4.2)
            + 0.06 * np.sin(2 * math.pi * f * 3.0 * t) * np.exp(-t * 7.0)
        ) * att * dec
    return sig * 0.25


def soft_thump(freq_start: float = 115.0, freq_end: float = 48.0, dur: float = 0.28) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    freq = freq_end + (freq_start - freq_end) * np.exp(-t / 0.032)
    phase = 2 * math.pi * np.cumsum(freq) / SR
    env = np.minimum(1.0, t / 0.006) * np.exp(-t / 0.10)
    return np.sin(phase) * env * 0.45


def wooden_click(pitch: float = 1150.0, body: float = 190.0, dur: float = 0.085) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    click = np.sin(2 * math.pi * pitch * t) * np.exp(-t / 0.0055)
    thump = np.sin(2 * math.pi * body * t) * np.exp(-t / 0.020)
    noise = bandpass(rng.standard_normal(n), 800.0, 2900.0) * np.exp(-t / 0.007)
    return (click * 0.50 + thump * 0.48 + noise * 0.22) * 0.40


def mech_key(loud: bool = False) -> np.ndarray:
    n = int(SR * 0.10)
    t = np.arange(n) / SR
    snap = bandpass(rng.standard_normal(n), 1300.0, 4800.0) * np.exp(-t / 0.0055)
    body = np.sin(2 * math.pi * (145.0 if loud else 185.0) * t) * np.exp(-t / 0.020)
    clack = np.sin(2 * math.pi * 2250.0 * t) * np.exp(-t / 0.0032)
    return (snap * 0.65 + body * (0.78 if loud else 0.44) + clack * 0.28) * (0.60 if loud else 0.36)


def paper_brush(dur: float = 0.26, center_hz: float = 1750.0) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    filt = bandpass(rng.standard_normal(n), center_hz * 0.5, center_hz * 1.8)
    env = np.sin(math.pi * (t / dur)) ** 1.5
    return filt * env * 0.24


def soft_whoosh(dur: float = 0.50, rise: bool = True) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    u = t / dur
    env = (u ** 1.6) * ((1 - u) ** 1.1) * 4.2 if rise else ((1 - u) ** 1.5) * (u ** 0.6) * 3.1
    noise = rng.standard_normal(n)
    low = bandpass(noise, 160.0, 820.0)
    hi = bandpass(noise, 820.0, 2200.0)
    mix = low * (1.0 - 0.45 * u) + hi * (0.55 * u if rise else 0.55 * (1 - u))
    return mix * env * 0.28


def studio_reverb(buf: np.ndarray, wet: float = 0.24) -> np.ndarray:
    out = buf.copy()
    taps_l = [(int(0.037 * SR), 0.34), (int(0.071 * SR), 0.24), (int(0.119 * SR), 0.16), (int(0.181 * SR), 0.10)]
    taps_r = [(int(0.043 * SR), 0.32), (int(0.079 * SR), 0.23), (int(0.131 * SR), 0.15), (int(0.197 * SR), 0.09)]
    rev = np.zeros_like(buf)
    for d, g in taps_l:
        rev[d:, 0] += buf[:-d, 0] * g
    for d, g in taps_r:
        rev[d:, 1] += buf[:-d, 1] * g
    rev[:, 0] = lowpass(rev[:, 0], 2800.0)
    rev[:, 1] = lowpass(rev[:, 1], 2800.0)
    return out * (1.0 - wet * 0.25) + rev * wet


def build_music_stem() -> np.ndarray:
    """Warm, calming minimalist ambient felt-piano + continuous Dmaj9 harmonic bed (48.0s)."""
    buf = np.zeros((N, 2), dtype=np.float64)
    t = np.arange(N) / SR

    pad_freqs = [146.83, 220.00, 293.66, 329.63, 369.99]
    pad_l = np.zeros(N)
    pad_r = np.zeros(N)
    for i, f in enumerate(pad_freqs):
        det = 1.0 + (i - 2) * 0.0012
        lfo = 1.0 + 0.07 * np.sin(2 * math.pi * (0.13 + i * 0.035) * t)
        w = 0.19 if i < 2 else 0.10
        pad_l += np.sin(2 * math.pi * f * t + i * 0.6) * lfo * w
        pad_r += np.sin(2 * math.pi * f * det * t + i * 1.1) * lfo * w
    pad_l = lowpass(pad_l, 960.0)
    pad_r = lowpass(pad_r, 960.0)

    # Strictly continuous piecewise-linear pad envelope (every segment joins with ZERO step!)
    knots = [
        (0, 0.24),
        (300, 0.50),
        (1040, 0.60),
        (1130, 0.10),
        (1150, 0.08),
        (1310, 0.54),
        (1716, 0.84),
        (1736, 0.70),
        (2112, 0.56),
        (2388, 0.50),
        (2412, 0.22),
        (2448, 0.28),
        (2520, 0.80),
        (2540, 0.70),
        (2700, 0.52),
        (2724, 0.66),
        (2860, 0.05),
        (2880, 0.00),
    ]
    env = np.zeros(N)
    for (f0, v0), (f1, v1) in zip(knots[:-1], knots[1:]):
        a, b = f_to_idx(f0), min(N, f_to_idx(f1))
        if b > a:
            env[a:b] = np.linspace(v0, v1, b - a)

    buf[:, 0] += pad_l * env * 0.52
    buf[:, 1] += pad_r * env * 0.52

    # Felt-piano chords per STORYBOARD_V7.md Section 4 (no chords between f1060 and f1302)
    chords = [
        (6,    [146.83, 293.66, 369.99, 440.00], 3.0, -4.0),         # B1 opening Dmaj9
        (112,  [73.42, 146.83, 220.00, 329.63, 369.99], 3.4, -3.5),  # B1 highlight lands
        (306,  [146.83, 293.66, 369.99, 587.33], 2.8, -5.0),         # B2 deck fans
        (440,  [196.00, 293.66, 369.99, 493.88], 2.8, -5.2),         # B2 folder opens
        (560,  [123.47, 246.94, 369.99, 440.00], 2.6, -5.0),         # B2 names settled
        (668,  [110.00, 220.00, 329.63, 493.88], 2.6, -5.2),         # B2 lift to B3
        (756,  [146.83, 293.66, 369.99, 440.00], 2.8, -4.8),         # B3 explode
        (900,  [196.00, 293.66, 369.99, 493.88], 2.6, -5.2),         # B3 hold
        (1024, [110.00, 220.00, 329.63, 440.00], 2.2, -5.8),         # B3 fold open (before hush)
        # Quiet breath for ascending chimes f1060..1302
        (1312, [146.83, 220.00, 329.63, 369.99, 440.00], 3.4, -4.0), # B4 suggestion settle
        (1450, [146.83, 293.66, 369.99, 440.00, 659.25], 3.6, -3.8), # B4 quote 1
        (1596, [110.00, 220.00, 329.63, 440.00, 587.33], 3.6, -3.8), # B4 quote 2
        (1762, [146.83, 220.00, 369.99], 2.8, -5.2),                 # B5 page turn
        (1890, [196.00, 293.66, 369.99, 493.88], 2.6, -5.0),         # B5 blind reveal
        (1984, [123.47, 246.94, 329.63, 440.00], 2.8, -5.0),         # B5 two AIs
        (2120, [146.83, 293.66, 329.63, 440.00], 2.8, -5.0),         # B6 provider arc
        (2256, [110.00, 220.00, 369.99], 2.6, -5.5),                 # B6 local models
        (2458, [146.83, 220.00, 329.63, 369.99], 2.8, -4.5),         # B6 dark wipe
        (2540, [146.83, 220.00, 369.99, 587.33], 2.8, -4.5),         # B7 export fan
        (2650, [110.00, 220.00, 329.63, 440.00], 2.4, -4.8),         # B7 tuck begin
        (2724, [73.42, 146.83, 220.00, 329.63, 369.99, 587.33], 3.2, -2.2),  # B7 rich Dmaj9 resolution
    ]
    for start_f, notes, dur, db in chords:
        for i, nf in enumerate(notes):
            pan = (i - (len(notes) - 1) / 2.0) * 0.16
            add_stereo(buf, start_f + i * 3, felt_piano(nf, dur, 0.58), gain_db=db, pan=pan)

    # Sparse gentle felt-piano upper melody notes in B2 and B4
    melody = [
        (370, 659.25), (412, 587.33), (500, 739.99), (604, 587.33),
        (1490, 739.99), (1540, 659.25), (1650, 587.33), (1690, 659.25),
    ]
    for fr, nf in melody:
        add_stereo(buf, fr, felt_piano(nf, 1.4, 0.38), gain_db=-8.5, pan=0.14)

    buf = studio_reverb(buf, wet=0.28)
    fa, fb = f_to_idx(2848), f_to_idx(2876)
    buf[fa:fb] *= np.linspace(1.0, 0.0, fb - fa)[:, None]
    buf[fb:] = 0.0
    return buf


def build_sfx_stem() -> np.ndarray:
    """Frame-locked tactile cues strictly matching STORYBOARD_V7.md."""
    buf = np.zeros((N, 2), dtype=np.float64)

    # B1 · Intro (f0..300)
    add_stereo(buf, 66, paper_brush(0.30, 1900.0), gain_db=-10.0)
    add_stereo(buf, 112, soft_thump(105.0, 48.0, 0.28), gain_db=-6.0)
    add_stereo(buf, 204, wooden_click(1250.0, 210.0, 0.06), gain_db=-9.0)

    # B2 · Import (f300..732)
    for fr, hz, pan in [
        (330, 369.99, -0.35),
        (336, 440.00, -0.12),
        (342, 493.88, 0.12),
        (348, 587.33, 0.35),
    ]:
        add_stereo(buf, fr, warm_bell(hz, 0.28, 0.18), gain_db=-11.0, pan=pan)
    for fr, hz, pan in [
        (440, 1650.0, -0.30),
        (448, 1850.0, -0.10),
        (456, 2050.0, 0.10),
        (464, 2250.0, 0.30),
    ]:
        add_stereo(buf, fr, paper_brush(0.18, hz), gain_db=-8.5, pan=pan)
    for fr, pan in [(504, -0.30), (512, -0.10), (520, 0.10), (528, 0.30)]:
        add_stereo(buf, fr, wooden_click(1450.0, 210.0, 0.055), gain_db=-10.5, pan=pan)
    add_stereo(buf, 664, soft_whoosh(0.45, rise=True), gain_db=-9.0)

    # B3 · Explode & Fold Open (f732..1036)
    add_stereo(buf, 744, soft_whoosh(0.55, rise=True), gain_db=-12.0)
    add_stereo(buf, 852, warm_bell(440.00, 0.24, 0.18), gain_db=-13.0, pan=0.10)
    add_stereo(buf, 864, warm_bell(587.33, 0.24, 0.18), gain_db=-13.0, pan=0.15)
    add_stereo(buf, 944, paper_brush(0.32, 1700.0), gain_db=-8.0)
    add_stereo(buf, 1022, soft_thump(105.0, 48.0, 0.28), gain_db=-6.0)

    # B4 · Verify (f1036..1716) — PROTECTED ASCENDING CHIMES!
    add_stereo(buf, 1120, wooden_click(1550.0, 230.0, 0.065), gain_db=-2.5, pan=0.15)  # Analyze paper
    add_stereo(buf, 1152, soft_thump(120.0, 56.0, 0.26), gain_db=-2.5, pan=0.18)
    add_stereo(buf, 1152, warm_bell(293.66, 0.45, 0.16), gain_db=-5.5, pan=0.18)       # D4  Not met
    add_stereo(buf, 1188, warm_bell(440.00, 0.48, 0.26), gain_db=-4.0, pan=0.22)       # A4  Met
    add_stereo(buf, 1224, warm_bell(493.88, 0.50, 0.28), gain_db=-3.5, pan=0.22)       # B4  Met
    add_stereo(buf, 1260, warm_bell(587.33, 0.56, 0.30), gain_db=-3.0, pan=0.22)       # D5  Met
    add_stereo(buf, 1302, glass_chime([659.25, 880.00], 1.1), gain_db=-5.5, pan=0.20)  # E5+A5 Suggestion
    add_stereo(buf, 1368, wooden_click(1650.0, 240.0, 0.065), gain_db=-1.5, pan=-0.10) # p. 1
    add_stereo(buf, 1440, paper_brush(0.38, 1650.0), gain_db=-8.0)                     # quote 1 highlight
    add_stereo(buf, 1464, glass_chime([587.33, 880.00], 1.6), gain_db=-2.5)            # quote, p. 1
    add_stereo(buf, 1524, soft_whoosh(0.42, rise=True), gain_db=-9.5)                  # scroll to p. 2
    add_stereo(buf, 1584, paper_brush(0.40, 1850.0), gain_db=-8.0)                     # quote 2 highlight
    add_stereo(buf, 1626, glass_chime([783.99, 1174.66], 1.7), gain_db=-2.0)           # quote, p. 2

    # B5 · Judge (f1716..2112)
    add_stereo(buf, 1754, paper_brush(0.32, 1800.0), gain_db=-7.5, pan=-0.15)
    add_stereo(buf, 1872, mech_key(loud=True), gain_db=-1.0)                           # U press
    add_stereo(buf, 1880, warm_bell(329.63, 0.42, 0.18), gain_db=-6.5)                 # E4 reveal bell
    add_stereo(buf, 1956, paper_brush(0.28, 2000.0), gain_db=-8.0)                     # card turn
    add_stereo(buf, 2004, warm_bell(440.00, 0.40, 0.18), gain_db=-7.5, pan=-0.22)      # A4 AI 1
    add_stereo(buf, 2016, warm_bell(466.16, 0.40, 0.18), gain_db=-7.5, pan=0.22)       # Bb4 AI 2 tension
    add_stereo(buf, 2040, warm_bell(587.33, 0.45, 0.22), gain_db=-7.5, pan=0.0)        # D5 Differs resolve

    # B6 · Your AI & Dark Wipe (f2112..2520)
    for fr, hz, pan in [
        (2136, 440.00, -0.40),
        (2142, 493.88, -0.20),
        (2148, 587.33, 0.00),
        (2154, 659.25, 0.20),
        (2160, 739.99, 0.40),
    ]:
        add_stereo(buf, fr, warm_bell(hz, 0.34, 0.22), gain_db=-7.0, pan=pan)
    add_stereo(buf, 2240, wooden_click(1600.0, 220.0, 0.065), gain_db=-2.0)            # Local click
    for fr, hz in [(2292, 440.0), (2304, 493.88), (2316, 587.33), (2328, 659.25)]:
        add_stereo(buf, fr, warm_bell(hz, 0.18, 0.15), gain_db=-10.0)
    # "0 bytes" deep resonant anchor (f2412)
    add_stereo(buf, 2412, soft_thump(95.0, 46.0, 0.38), gain_db=-4.0)
    add_stereo(buf, 2412, felt_piano(146.83, 1.4, 0.65), gain_db=-5.5)
    # Panned light->dark swell (f2448) + D4+A4+D5 chime (f2478)
    swell_dur = 1.1
    swell_n = int(SR * swell_dur)
    u = (np.arange(swell_n) / SR) / swell_dur
    raw_swell = bandpass(rng.standard_normal(swell_n), 200.0, 1400.0) * (np.sin(math.pi * u) ** 1.35) * 0.22
    pan_sweep = -0.85 + 1.70 * u
    ang = (pan_sweep + 1.0) * math.pi / 4.0
    add_stereo_pair(buf, 2448, np.column_stack([raw_swell * np.cos(ang), raw_swell * np.sin(ang)]), gain_db=-3.5)
    add_stereo(buf, 2478, glass_chime([293.66, 440.00, 587.33], 1.6), gain_db=-4.5)

    # B7 · Export, Tuck & End (f2520..2880)
    for i, hz in enumerate([440.00, 493.88, 587.33, 659.25, 739.99]):
        add_stereo(buf, 2536 + i * 6, warm_bell(hz, 0.22, 0.18), gain_db=-9.0, pan=(i - 2) * 0.20)
    for fr, hz in [(2676, 1650.0), (2684, 1850.0), (2692, 2050.0), (2700, 2250.0)]:
        add_stereo(buf, fr, paper_brush(0.16, hz), gain_db=-8.5)
    add_stereo(buf, 2720, wooden_click(1100.0, 165.0, 0.12), gain_db=-3.0)             # Page seats into L pocket

    buf = studio_reverb(buf, wet=0.16)
    return buf


def normalize_and_write(path: str, stereo: np.ndarray, target_rms_db: float, ceiling_db: float = -2.8):
    rms = float(np.sqrt(np.mean(stereo ** 2)) + 1e-12)
    target_rms = 10.0 ** (target_rms_db / 20.0)
    scaled = stereo * (target_rms / rms)
    ceiling = 10.0 ** (ceiling_db / 20.0)
    peak = float(np.max(np.abs(scaled)) + 1e-12)
    if peak > ceiling:
        scaled = np.tanh(scaled / ceiling) * ceiling
    pcm = np.clip(scaled * 32767.0, -32768, 32767).astype(np.int16)
    with wave.open(path, "wb") as wf:
        wf.setnchannels(2)
        wf.setsampwidth(2)
        wf.setframerate(SR)
        wf.writeframes(pcm.tobytes())
    final_rms = 20.0 * math.log10(float(np.sqrt(np.mean((pcm / 32767.0) ** 2)) + 1e-12))
    final_peak = 20.0 * math.log10(float(np.max(np.abs(pcm / 32767.0)) + 1e-12))
    print(f"Wrote {path}: {DURATION:.1f}s stereo 48kHz | RMS {final_rms:.1f} dBFS | Peak {final_peak:.1f} dBFS")


if __name__ == "__main__":
    music = build_music_stem()
    sfx = build_sfx_stem()
    normalize_and_write(os.path.join(OUT_DIR, "music-stem.wav"), music, target_rms_db=-17.5, ceiling_db=-2.8)
    normalize_and_write(os.path.join(OUT_DIR, "sfx-stem.wav"), sfx, target_rms_db=-22.5, ceiling_db=-2.8)

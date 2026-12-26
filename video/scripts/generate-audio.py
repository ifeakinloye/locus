#!/usr/bin/env python3
"""
Procedural studio audio & SFX synthesizer for the 56.0s (3360-frame) Locus Launch Film (v3).

Generates TWO clean, 100% original, independently swappable 48 kHz 16-bit stereo WAV stems:
  1. video/public/audio/music-stem.wav — Warm, calming minimalist ambient felt-piano & Rhodes pad
     in D major 9th (serene, tactile, zero harsh drums; hushes before criteria verdicts & "0 bytes",
     blooms wide for verified quotes & Light->Dark wipe, resolves gently on Dmaj9).
  2. video/public/audio/sfx-stem.wav   — Frame-locked tactile sound cues tightly choreographed
     to all 8 acts of v3, featuring the signature ascending musical progression across the
     criteria verdicts (Act 3) and pentatonic provider arc (Act 6).
"""

import math
import os
import wave
import numpy as np

SR = 48000
FPS = 60
TOTAL_FRAMES = 3360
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
    # Soft felt hammer thump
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
    """Warm, calming minimalist ambient felt-piano + lush Dmaj9 harmonic bed."""
    buf = np.zeros((N, 2), dtype=np.float64)
    t = np.arange(N) / SR

    # Continuous lush warm Rhodes/string pad in Dmaj9 (D3, A3, D4, E4, F#4)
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

    # Smooth calming dynamic arc across the 8 acts (hushes before Act 3 verdicts & Act 6 "0 bytes")
    env = np.zeros(N)
    def ramp(f0: int, f1: int, v0: float, v1: float):
        a, b = f_to_idx(f0), min(N, f_to_idx(f1))
        if b > a:
            env[a:b] = np.linspace(v0, v1, b - a)

    ramp(0, 170, 0.24, 0.34)       # Act 1a calm hook
    ramp(170, 200, 0.34, 0.62)     # Act 1b window bloom
    ramp(200, 930, 0.62, 0.56)     # Act 2 protocol & speed
    ramp(930, 956, 0.56, 0.10)     # Act 3 gentle hush before verdicts
    ramp(956, 988, 0.10, 0.08)     # Act 3 quiet breath
    ramp(988, 1010, 0.08, 0.52)    # Act 3 verdicts bloom
    ramp(1010, 1440, 0.52, 0.64)
    ramp(1440, 1920, 0.64, 0.84)   # Act 4 verified quotes — widest calming harmony
    ramp(1920, 2250, 0.72, 0.58)   # Act 5 human decision
    ramp(2250, 2548, 0.58, 0.52)   # Act 6 providers & local
    ramp(2548, 2568, 0.52, 0.24)   # Act 6 "0 bytes" serene stillness
    ramp(2568, 2670, 0.24, 0.30)
    ramp(2670, 3000, 0.54, 0.62)   # Act 7 rigor & PRISMA
    ramp(3000, 3180, 0.58, 0.86)   # Act 8 Light->Dark luminous swell
    ramp(3180, 3224, 0.86, 0.48)   # Act 8 collapse into icon
    ramp(3224, 3330, 0.64, 0.06)   # Act 8 graceful Dmaj9 decay
    ramp(3330, 3360, 0.06, 0.0)

    buf[:, 0] += pad_l * env * 0.52
    buf[:, 1] += pad_r * env * 0.52

    # Gentle, unhurried felt-piano chord voicings (every ~2–3s, breathing calmly!)
    chords = [
        # Act 1: Dmaj9 open fifths -> warm bloom on window reveal
        (8,    [146.83, 293.66, 369.99, 440.00], 3.2, -4.0),
        (182,  [73.42, 146.83, 220.00, 329.63, 369.99], 3.8, -3.5),
        # Act 2: light warm cycling arpeggio under Protocol + Flips (D -> Gmaj7 -> Bm7 -> Aadd9)
        (420,  [146.83, 293.66, 369.99, 587.33], 2.8, -5.0),
        (540,  [196.00, 293.66, 369.99, 493.88], 2.8, -5.5),
        (660,  [123.47, 246.94, 369.99, 440.00], 2.6, -5.0),
        (780,  [110.00, 220.00, 329.63, 493.88], 2.6, -5.5),
        # Act 3: quiet anchor after verdicts finish (f1155)
        (1155, [146.83, 220.00, 329.63, 369.99, 440.00], 3.6, -4.0),
        # Act 4: lush calming wide chords for verified quotes
        (1445, [146.83, 293.66, 369.99, 440.00, 659.25], 3.8, -4.0),
        (1685, [110.00, 220.00, 329.63, 440.00, 587.33], 3.8, -4.0),
        # Act 5: calm focus under Decision Island -> warm lift on settle
        (1926, [146.83, 220.00, 369.99], 2.6, -5.5),
        (2145, [196.00, 293.66, 369.99, 493.88], 2.5, -5.0),
        # Act 6: airy lift on providers -> quiet bass under local
        (2256, [146.83, 293.66, 329.63, 440.00], 3.0, -5.0),
        (2445, [110.00, 220.00, 369.99], 2.4, -5.5),
        # Act 7: warm grounded chords for Two-AI + PRISMA
        (2676, [123.47, 246.94, 329.63, 440.00], 2.8, -5.0),
        (2838, [146.83, 220.00, 369.99, 587.33], 2.8, -4.5),
        # Act 8: serene breath -> Light/Dark midpoint resonance -> rich sustained Dmaj9 tonic resolution
        (3005, [146.83, 220.00, 369.99], 2.8, -4.5),
        (3095, [110.00, 220.00, 329.63, 440.00], 2.6, -4.5),
        (3222, [73.42, 146.83, 220.00, 329.63, 369.99, 587.33], 3.4, -2.0),
        (3258, [146.83, 293.66, 369.99, 440.00], 2.8, -4.5),
    ]
    for start_f, notes, dur, db in chords:
        for i, nf in enumerate(notes):
            pan = (i - (len(notes) - 1) / 2.0) * 0.16
            add_stereo(buf, start_f + i * 3, felt_piano(nf, dur, 0.58), gain_db=db, pan=pan)

    # Gentle sparse high felt-piano melody notes in Acts 2 & 4 (calming, unobtrusive)
    melody = [
        (465, 659.25), (510, 587.33), (585, 739.99), (630, 587.33),
        (715, 659.25), (825, 587.33),
        (1545, 739.99), (1605, 659.25), (1780, 587.33), (1840, 659.25),
    ]
    for fr, nf in melody:
        add_stereo(buf, fr, felt_piano(nf, 1.5, 0.40), gain_db=-8.5, pan=0.14)

    buf = studio_reverb(buf, wet=0.28)
    fa, fb = f_to_idx(3325), f_to_idx(3356)
    buf[fa:fb] *= np.linspace(1.0, 0.0, fb - fa)[:, None]
    buf[fb:] = 0.0
    return buf


def build_sfx_stem() -> np.ndarray:
    """Crisp, musical tactile cues locked frame-for-frame to all 8 acts of v3."""
    buf = np.zeros((N, 2), dtype=np.float64)

    # Act 1 (0..420): subtle amber shimmer + warm window landing bloom
    add_stereo(buf, 30, paper_brush(0.32, 1900.0), gain_db=-10.0)
    add_stereo(buf, 174, soft_whoosh(0.45, rise=True), gain_db=-10.0)
    add_stereo(buf, 184, soft_thump(105.0, 48.0, 0.30), gain_db=-4.5)

    # Act 2 (420..930): Protocol criteria gentle ticks + 3 PDF fan card brushes + 3 unhurried J/K flips
    for i, hz in enumerate([369.99, 440.00, 493.88, 587.33]):
        add_stereo(buf, 438 + i * 7, warm_bell(hz, 0.25, 0.18), gain_db=-11.0, pan=-0.28)
    for fr, hz, pan in [(430, 1650, 0.05), (438, 1900, 0.22), (446, 2150, 0.38)]:
        add_stereo(buf, fr, paper_brush(0.18, hz), gain_db=-8.5, pan=pan)
    add_stereo(buf, 658, soft_whoosh(0.38, rise=False), gain_db=-10.5)
    # 3 unhurried J / J / K instant paper flips (bf=84, 142, 198 -> global f740, f798, f854)
    for fr, hz in [(740, 440.0), (798, 493.88), (854, 587.33)]:
        add_stereo(buf, fr, mech_key(loud=False), gain_db=-5.5, pan=-0.10)
        add_stereo(buf, fr + 1, paper_brush(0.11, 2400.0), gain_db=-11.5, pan=0.10)
        add_stereo(buf, fr + 2, warm_bell(hz, 0.22, 0.14), gain_db=-12.0, pan=0.15)

    # Act 3 (930..1440): SIGNATURE ASCENDING VERDICT PROGRESSION! (User's #1 favorite moment!)
    # Global frames: f990 (Not met), f1029 (Met A4), f1068 (Met B4), f1107 (Met D5), f1155 (Suggestion E5+A5!)
    add_stereo(buf, 990, soft_thump(120.0, 56.0, 0.26), gain_db=-2.5, pan=0.18)
    add_stereo(buf, 990, warm_bell(293.66, 0.45, 0.16), gain_db=-5.5, pan=0.18)   # D4 warm low anchor
    add_stereo(buf, 1029, warm_bell(440.00, 0.48, 0.26), gain_db=-4.0, pan=0.22)  # A4 crisp ascending!
    add_stereo(buf, 1068, warm_bell(493.88, 0.50, 0.28), gain_db=-3.5, pan=0.22)  # B4 higher!
    add_stereo(buf, 1107, warm_bell(587.33, 0.56, 0.30), gain_db=-3.0, pan=0.22)  # D5 brighter!
    add_stereo(buf, 1155, glass_chime([659.25, 880.00], 1.1), gain_db=-5.5, pan=0.20)  # E5+A5 resolve on Suggestion!
    # Poised cursor click on p. 1 (Act 3 starts f918, click at local f446 = global f1364)
    add_stereo(buf, 1364, wooden_click(1650.0, 240.0, 0.065), gain_db=-1.5, pan=0.15)

    # Act 4 (1440..1920): Verified Quotes Peak — marker sweeps + crystalline quote chimes!
    add_stereo(buf, 1458, paper_brush(0.40, 1650.0), gain_db=-7.5)
    add_stereo(buf, 1482, glass_chime([587.33, 880.00], 1.6), gain_db=-2.5)       # p. 1 chime (D5+A5)
    add_stereo(buf, 1658, soft_whoosh(0.42, rise=True), gain_db=-8.5)
    add_stereo(buf, 1692, paper_brush(0.42, 1850.0), gain_db=-7.5)
    add_stereo(buf, 1722, glass_chime([783.99, 1174.66], 1.7), gain_db=-2.0)      # p. 2 chime (G5+D6, up a fourth!)

    # Act 5 (1908..2250): Island lift -> crisp tactile mechanical Exclude E strike -> paper settles!
    add_stereo(buf, 1916, soft_whoosh(0.32, rise=True), gain_db=-10.0)
    add_stereo(buf, 2050, mech_key(loud=True), gain_db=0.5)                       # Crisp tactile Exclude E tap!
    add_stereo(buf, 2052, warm_bell(329.63, 0.35, 0.15), gain_db=-7.5)
    add_stereo(buf, 2080, paper_brush(0.28, 1950.0), gain_db=-6.5)
    add_stereo(buf, 2142, wooden_click(960.0, 170.0), gain_db=-7.0)

    # Act 6 (2250..2670): 5-note ascending pentatonic provider arc -> local model ticks -> "0 bytes" deep anchor
    for fr, hz, pan in [
        (2250, 440.00, -0.40),
        (2256, 493.88, -0.20),
        (2262, 587.33, 0.00),
        (2268, 659.25, 0.20),
        (2274, 739.99, 0.40),
    ]:
        add_stereo(buf, fr, warm_bell(hz, 0.34, 0.22), gain_db=-7.0, pan=pan)
    add_stereo(buf, 2296, wooden_click(820.0, 150.0), gain_db=-10.0)
    # Local model chooser steps (bf=36, 56, 76 -> global f2474, f2494, f2514)
    for fr, hz in [(2474, 440.0), (2494, 493.88), (2514, 587.33)]:
        add_stereo(buf, fr, warm_bell(hz, 0.18, 0.15), gain_db=-10.0)
    # "0 bytes" calm deep resonant anchor (f2565)
    add_stereo(buf, 2565, soft_thump(95.0, 46.0, 0.38), gain_db=-4.0)
    add_stereo(buf, 2565, felt_piano(146.83, 1.4, 0.65), gain_db=-5.5)

    # Act 7 (2670..3000): Two-AI subtle tension interval -> PRISMA & 5 ascending soft-tray ticks
    add_stereo(buf, 2688, warm_bell(440.00, 0.40, 0.18), gain_db=-7.5, pan=0.15)
    add_stereo(buf, 2710, warm_bell(466.16, 0.40, 0.18), gain_db=-7.5, pan=0.22)  # gentle semitone tension
    add_stereo(buf, 2732, warm_bell(587.33, 0.45, 0.22), gain_db=-7.5, pan=0.18)  # resolves cleanly!
    # 5 ascending ticks on PRISMA export bundle items (bf=20..44 -> global f2852..2876)
    for i, hz in enumerate([440.00, 493.88, 587.33, 659.25, 739.99]):
        add_stereo(buf, 2852 + i * 6, warm_bell(hz, 0.22, 0.18), gain_db=-9.5, pan=0.25)

    # Act 8 (3000..3360): Panned Light->Dark airy swell + midpoint chime + icon snap + soft pill tap
    swell_dur = 2.5
    swell_n = int(SR * swell_dur)
    u = (np.arange(swell_n) / SR) / swell_dur
    raw_swell = bandpass(rng.standard_normal(swell_n), 200.0, 1400.0) * (np.sin(math.pi * u) ** 1.35) * 0.22
    pan_sweep = -0.85 + 1.70 * u
    ang = (pan_sweep + 1.0) * math.pi / 4.0
    add_stereo_pair(buf, 3030, np.column_stack([raw_swell * np.cos(ang), raw_swell * np.sin(ang)]), gain_db=-3.0)
    add_stereo(buf, 3095, glass_chime([293.66, 440.00, 587.33], 1.8), gain_db=-4.5)
    add_stereo(buf, 3216, wooden_click(960.0, 150.0, 0.14), gain_db=-5.0)
    add_stereo(buf, 3246, warm_bell(880.00, 0.55, 0.20), gain_db=-9.0)

    buf = studio_reverb(buf, wet=0.16)
    return buf


def normalize_and_write(path: str, stereo: np.ndarray, target_rms_db: float, ceiling_db: float = -1.5):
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

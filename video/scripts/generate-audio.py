#!/usr/bin/env python3
"""
Procedural studio music & natural tactile SFX engine for Locus Launch Film (v8 — 48.0s / 2880f).

Completely new musical identity (distinct from Sheet and v6/v7):
  - Key: F# minor 9 / A major 9 (110 BPM — modern, warm, forward-moving design-studio groove)
  - Instruments: Warm vintage Rhodes electric piano, organic plucked nylon ostinato, soft muted
    organic sub-pulse + subtle varied wood-rim accents, blooming into lush warm analog Juno pads
    during the verified-quote emotional peak and Light -> Dark wipe, resolving on a rich Amaj9 chord.
  - SFX Overhaul (v8):
      * ZERO harsh/noisy paper-shuffling sounds anywhere.
      * Every single click/tick/glide has unique natural pitch, body resonance, and stereo placement
        so no two hits ever sound repetitively reused.
      * Every ascending indicator & criteria-verdict chime is harmonically locked to A major / F#m9
        with long, natural 1.6s-2.6s reverberant decay tails — ZERO abrupt high-pitched cutoffs!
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

rng = np.random.default_rng(2026)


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


def warm_hall_reverb(buf: np.ndarray, wet: float = 0.30, lpf_hz: float = 3400.0) -> np.ndarray:
    """Lush stereo multi-tap hall reverb so every melodic cue rings out organically."""
    taps_l = [
        (int(0.029 * SR), 0.36),
        (int(0.067 * SR), 0.28),
        (int(0.113 * SR), 0.21),
        (int(0.173 * SR), 0.15),
        (int(0.241 * SR), 0.10),
        (int(0.331 * SR), 0.06),
    ]
    taps_r = [
        (int(0.037 * SR), 0.35),
        (int(0.073 * SR), 0.27),
        (int(0.127 * SR), 0.20),
        (int(0.191 * SR), 0.14),
        (int(0.263 * SR), 0.09),
        (int(0.359 * SR), 0.05),
    ]
    rev = np.zeros_like(buf)
    for d, g in taps_l:
        rev[d:, 0] += buf[:-d, 0] * g
    for d, g in taps_r:
        rev[d:, 1] += buf[:-d, 1] * g
    rev[:, 0] = lowpass(rev[:, 0], lpf_hz)
    rev[:, 1] = lowpass(rev[:, 1], lpf_hz)
    return buf * (1.0 - wet * 0.20) + rev * wet


# ---------------------------------------------------------------------------
# Musical instruments (F#m9 / Amaj9 warm kinetic Rhodes + nylon + Juno bloom)
# ---------------------------------------------------------------------------

def rhodes_note(freq: float, dur: float, vel: float = 0.65) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    att = np.minimum(1.0, t / 0.014)
    tine = 0.16 * np.sin(2 * math.pi * freq * 7.0 * t) * np.exp(-t * 16.0)
    body = (
        0.88 * np.sin(2 * math.pi * freq * t)
        + 0.25 * np.sin(2 * math.pi * freq * 2.0005 * t) * np.exp(-t * 2.4)
        + 0.07 * np.sin(2 * math.pi * freq * 3.001 * t) * np.exp(-t * 4.4)
    )
    trem = 1.0 + 0.055 * np.sin(2 * math.pi * 4.1 * t)
    tail_rel = np.minimum(1.0, np.maximum(0.0, (dur - t) / 0.22))
    return (body + tine) * att * np.exp(-t * 1.05) * trem * tail_rel * vel * 0.30


def nylon_pluck(freq: float, dur: float = 1.45, vel: float = 0.60) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    att = np.minimum(1.0, t / 0.005)
    sig = (
        0.80 * np.sin(2 * math.pi * freq * t) * np.exp(-t * 2.2)
        + 0.32 * np.sin(2 * math.pi * freq * 2.0 * t) * np.exp(-t * 4.4)
        + 0.12 * np.sin(2 * math.pi * freq * 3.0 * t) * np.exp(-t * 7.2)
        + 0.04 * np.sin(2 * math.pi * freq * 4.0 * t) * np.exp(-t * 10.5)
    )
    tail_rel = np.minimum(1.0, np.maximum(0.0, (dur - t) / 0.18))
    return sig * att * tail_rel * vel * 0.30


def warm_sub_bass(freq: float, dur: float) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    att = np.minimum(1.0, t / 0.045)
    rel = np.minimum(1.0, np.maximum(0.0, (dur - t) / 0.22))
    sig = 0.86 * np.sin(2 * math.pi * freq * t) + 0.16 * np.sin(2 * math.pi * freq * 2.0 * t)
    return sig * att * rel * 0.30


def organic_kick(f0: float = 92.0, f1: float = 42.0, vel: float = 0.42) -> np.ndarray:
    n = int(SR * 0.25)
    t = np.arange(n) / SR
    f = f1 + (f0 - f1) * np.exp(-t / 0.024)
    ph = 2 * math.pi * np.cumsum(f) / SR
    return np.sin(ph) * np.minimum(1.0, t / 0.005) * np.exp(-t / 0.088) * vel


def organic_rim(pitch: float = 860.0, vel: float = 0.20) -> np.ndarray:
    n = int(SR * 0.08)
    t = np.arange(n) / SR
    s = (
        0.72 * np.sin(2 * math.pi * pitch * t) * np.exp(-t / 0.008)
        + 0.38 * np.sin(2 * math.pi * pitch * 1.58 * t) * np.exp(-t / 0.005)
        + 0.18 * np.sin(2 * math.pi * (pitch * 0.32) * t) * np.exp(-t / 0.014)
    )
    return s * np.minimum(1.0, t / 0.002) * vel


def juno_bloom_pad(freqs: list[float], dur: float) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    env = np.minimum(1.0, t / 0.60) * np.minimum(1.0, np.maximum(0.0, (dur - t) / 0.85))
    L = np.zeros(n)
    R = np.zeros(n)
    for i, f in enumerate(freqs):
        det = 1.0 + (i - 1.5) * 0.0017
        lfo = 1.0 + 0.05 * np.sin(2 * math.pi * (0.16 + i * 0.03) * t)
        s_l = sum(np.sin(2 * math.pi * f * k * t + i * 0.4) / (k ** 1.5) for k in range(1, 5))
        s_r = sum(np.sin(2 * math.pi * f * det * k * t + 0.9 + i * 0.5) / (k ** 1.5) for k in range(1, 5))
        L += s_l * lfo
        R += s_r * lfo
    return np.column_stack([lowpass(L, 1080.0) * env * 0.095, lowpass(R, 1080.0) * env * 0.095])


# ---------------------------------------------------------------------------
# Natural, non-repetitive tactile SFX (ZERO paper-shuffle noise, LONG smooth decays!)
# ---------------------------------------------------------------------------

def resonant_bell(freq: float, dur: float = 1.85, warmth: float = 0.22) -> np.ndarray:
    """Natural warm bell/celesta indicator with a long graceful decay — NEVER cuts off abruptly!"""
    n = int(SR * dur)
    t = np.arange(n) / SR
    att = np.minimum(1.0, t / 0.006)
    rel = np.minimum(1.0, np.maximum(0.0, (dur - t) / 0.35))
    sig = (
        0.84 * np.sin(2 * math.pi * freq * t) * np.exp(-t * 1.9)
        + warmth * np.sin(2 * math.pi * freq * 2.0006 * t) * np.exp(-t * 3.8)
        + 0.06 * np.sin(2 * math.pi * freq * 3.0012 * t) * np.exp(-t * 6.5)
    ) * att * rel
    return sig * 0.32


def crystal_harmonic(freqs: list[float], dur: float = 2.4) -> np.ndarray:
    """Silky resonant fifth/ninth harmonic bloom for verified quotes & milestones."""
    n = int(SR * dur)
    t = np.arange(n) / SR
    sig = np.zeros(n)
    rel = np.minimum(1.0, np.maximum(0.0, (dur - t) / 0.45))
    for i, f in enumerate(freqs):
        att = np.minimum(1.0, t / 0.014)
        dec = np.exp(-t * (1.25 + i * 0.22))
        sig += (
            0.76 * np.sin(2 * math.pi * f * t)
            + 0.16 * np.sin(2 * math.pi * f * 2.0 * t) * np.exp(-t * 3.2)
            + 0.04 * np.sin(2 * math.pi * f * 3.0 * t) * np.exp(-t * 5.4)
        ) * att * dec
    return sig * rel * 0.24


def natural_click(variant: int = 0, weight: float = 1.0) -> np.ndarray:
    """Unique natural tactile click (macOS trackpad / aluminum / muted switch) — every variant distinct."""
    pitches = [1480.0, 1690.0, 1320.0, 1840.0, 1560.0, 1210.0, 1750.0]
    bodies = [205.0, 178.0, 232.0, 162.0, 194.0, 220.0, 185.0]
    p = pitches[variant % len(pitches)]
    b = bodies[variant % len(bodies)]
    n = int(SR * 0.095)
    t = np.arange(n) / SR
    att = np.minimum(1.0, t / 0.0015)
    tap = np.sin(2 * math.pi * p * t) * np.exp(-t / 0.0042) * 0.42
    body = np.sin(2 * math.pi * b * t) * np.exp(-t / 0.017) * 0.56
    sub = np.sin(2 * math.pi * (b * 0.52) * t) * np.exp(-t / 0.024) * 0.30
    return (tap + body + sub) * att * 0.42 * weight


def mech_key_natural(pitch_shift: float = 1.0) -> np.ndarray:
    """Crisp, natural mechanical keyswitch (U key press) — zero white-noise hiss."""
    n = int(SR * 0.12)
    t = np.arange(n) / SR
    att = np.minimum(1.0, t / 0.0012)
    top = np.sin(2 * math.pi * (2150.0 * pitch_shift) * t) * np.exp(-t / 0.0032) * 0.36
    mid = np.sin(2 * math.pi * (620.0 * pitch_shift) * t) * np.exp(-t / 0.009) * 0.48
    thock = np.sin(2 * math.pi * (152.0 * pitch_shift) * t) * np.exp(-t / 0.022) * 0.72
    return (top + mid + thock) * att * 0.46


def silky_glide_swell(dur: float = 0.65, base_hz: float = 110.0, rise: bool = True) -> np.ndarray:
    """Organic resonant harmonic air/sub glide — replaces ugly white-noise paper shuffles completely!"""
    n = int(SR * dur)
    t = np.arange(n) / SR
    u = t / dur
    env = (np.sin(math.pi * u) ** 1.8)
    # Gentle pitch glide of a soft filtered sine + octave harmonic (zero harsh hiss!)
    f_start = base_hz * (0.86 if rise else 1.14)
    f_end = base_hz * (1.14 if rise else 0.86)
    f_inst = f_start + (f_end - f_start) * (u * u * (3 - 2 * u))
    ph = 2 * math.pi * np.cumsum(f_inst) / SR
    tone = 0.70 * np.sin(ph) + 0.24 * np.sin(2 * ph) + 0.08 * np.sin(3 * ph)
    # Ultra-soft low-passed velvet breath (< 520 Hz only)
    breath = lowpass(rng.standard_normal(n), 460.0) * 0.20
    return (tone * 0.24 + breath * 0.14) * env


def soft_anchor_thump(f0: float = 98.0, f1: float = 46.0, dur: float = 0.38) -> np.ndarray:
    n = int(SR * dur)
    t = np.arange(n) / SR
    freq = f1 + (f0 - f1) * np.exp(-t / 0.030)
    ph = 2 * math.pi * np.cumsum(freq) / SR
    env = np.minimum(1.0, t / 0.008) * np.exp(-t / 0.12)
    return np.sin(ph) * env * 0.44


# ---------------------------------------------------------------------------
# Build v8 Music Stem (48.0s @ 110 BPM, F#m9 -> Dmaj9 -> Aadd9 -> E6)
# ---------------------------------------------------------------------------

def build_music_stem() -> np.ndarray:
    buf = np.zeros((N, 2), dtype=np.float64)
    beat_sec = 60.0 / 110.0
    beat_f = beat_sec * FPS  # ~32.727 frames per beat; 1 bar (4 beats) = 130.91 frames (~2.18s)

    # Progression in A major / F# minor (warm, intelligent, modern kinetic feel)
    cycle = [
        ([185.00, 220.00, 277.18, 329.63, 415.30], 92.50),   # F#m9
        ([146.83, 220.00, 277.18, 329.63, 369.99], 73.42),   # Dmaj9
        ([220.00, 277.18, 329.63, 493.88, 415.30], 110.00),  # Amaj9
        ([164.81, 246.94, 329.63, 415.30, 493.88], 82.41),   # E6/9
    ]

    # Dynamic energy curve across the 48.0s film (continuous knots — zero sudden drops!)
    knots = [
        (0, 0.45),     # B1 Intro: clean minimal Rhodes opening
        (112, 0.72),   # B1 Highlight lands: nylon pulse enters
        (300, 0.85),   # B2 Import: full kinetic groove
        (1036, 0.90),  # B3 Explode -> unfold: driving momentum
        (1080, 0.20),  # B4 Hush right before ascending criteria chimes!
        (1148, 0.16),
        (1306, 0.78),  # B4 Suggestion & quotes: warm lush bloom
        (1716, 0.94),  # B4 Peak warmth across quotes
        (1750, 0.78),  # B5 Judge: crisp rhythmic poise
        (2112, 0.88),  # B6 Provider fan & local models
        (2388, 0.24),  # B6 "0 bytes" serene hush
        (2446, 0.30),
        (2512, 0.94),  # B6->B7 Dark wipe bloom!
        (2716, 0.74),  # B7 Tuck into icon
        (2724, 0.85),  # Final Amaj9 resolution chord
        (2856, 0.04),
        (2880, 0.00),
    ]
    dyn = np.zeros(N)
    for (f0, v0), (f1, v1) in zip(knots[:-1], knots[1:]):
        a, b = f_to_idx(f0), min(N, f_to_idx(f1))
        if b > a:
            dyn[a:b] = np.linspace(v0, v1, b - a)

    # Render bars across 0..2716 (21 bars @ 110 BPM)
    num_bars = 21
    for bar in range(num_bars):
        bar_f = bar * 4 * beat_f
        if bar_f >= 2700:
            break
        ch, bass = cycle[bar % len(cycle)]
        in_hush = (1060 <= bar_f <= 1295) or (2375 <= bar_f <= 2450)
        in_peak = (1310 <= bar_f <= 1710) or (2450 <= bar_f <= 2650)

        # Warm sub bass on bar downbeat
        if not in_hush:
            add_stereo(buf, bar_f, warm_sub_bass(bass, 4.0 * beat_sec), gain_db=-4.2)

        # Rhodes chord voicing (softly rolled)
        if not in_hush:
            for k, f in enumerate(ch[:4]):
                add_stereo(
                    buf,
                    bar_f + k * 1.4,
                    rhodes_note(f, 3.85 * beat_sec, 0.62 if bar > 0 else 0.50),
                    gain_db=-5.6,
                    pan=(k - 1.5) * 0.18,
                )

        # Lush analog Juno pad bloom on quotes & dark climax
        if in_peak:
            add_stereo_pair(buf, bar_f, juno_bloom_pad(ch[:4], 4.4 * beat_sec), gain_db=-1.5)

        # Flowing nylon arpeggio pulse (starts gently at bar 1 = ~2.2s, drops out cleanly in hushes!)
        if bar >= 1 and not in_hush and bar_f < 2640:
            arp = [ch[0] * 2, ch[2] * 2, ch[1] * 2, ch[3] * 2, ch[2] * 2, ch[1] * 2, ch[3] * 2, ch[0] * 2]
            for s, f in enumerate(arp):
                step_f = bar_f + s * 0.5 * beat_f
                if 1070 <= step_f <= 1300 or 2380 <= step_f <= 2448 or step_f >= 2655:
                    continue
                vel = 0.52 if s % 2 == 0 else 0.34
                pan = -0.26 if s % 2 == 0 else 0.26
                add_stereo(buf, step_f, nylon_pluck(f, 1.35, vel), gain_db=-8.8, pan=pan)

        # Subtle organic kick + varied wood-rim groove (bar 2..19, pauses cleanly during hushes & quotes!)
        if bar >= 2 and not in_hush and not (1320 <= bar_f <= 1680) and bar_f < 2630:
            for kb, db in [(0.0, -5.8), (1.5, -10.5), (2.0, -6.4), (3.5, -11.0)]:
                kf = bar_f + kb * beat_f
                if 1055 <= kf <= 1305 or 2375 <= kf <= 2450 or kf >= 2640:
                    continue
                add_stereo(buf, kf, organic_kick(90.0 + (bar % 3) * 2.0, 42.0), gain_db=db)
            for idx_r, rb in enumerate([1.0, 3.0]):
                rf = bar_f + rb * beat_f
                if 1055 <= rf <= 1305 or 2375 <= rf <= 2450 or rf >= 2640:
                    continue
                rim_pitch = 830.0 + ((bar * 2 + idx_r) % 5) * 34.0
                add_stereo(buf, rf, organic_rim(rim_pitch), gain_db=-12.2, pan=0.14 if idx_r == 0 else -0.14)

    # Apply smooth dynamic envelope
    buf *= dyn[:, None]

    # Rich final sustained Amaj9 tonic resolution right as icon seats at f2724 (rings gracefully to silence!)
    final_notes = [110.00, 220.00, 277.18, 329.63, 415.30, 493.88, 659.25]
    for i, nf in enumerate(final_notes):
        pan = (i - 3.0) * 0.14
        add_stereo(buf, 2724 + i * 2.5, rhodes_note(nf, 2.7, 0.72), gain_db=-2.8, pan=pan)
    add_stereo_pair(buf, 2724, juno_bloom_pad([220.00, 277.18, 329.63, 415.30], 2.5), gain_db=-1.2)

    buf = warm_hall_reverb(buf, wet=0.32, lpf_hz=3300.0)
    fa, fb = f_to_idx(2842), f_to_idx(2876)
    buf[fa:fb] *= np.linspace(1.0, 0.0, fb - fa)[:, None]
    buf[fb:] = 0.0
    return buf


# ---------------------------------------------------------------------------
# Build v8 Natural Tactile SFX Stem (48.0s, ZERO paper-shuffle noise, LONG smooth decays!)
# ---------------------------------------------------------------------------

def build_sfx_stem() -> np.ndarray:
    buf = np.zeros((N, 2), dtype=np.float64)

    # B1 · Intro (f0..300)
    add_stereo(buf, 66, silky_glide_swell(0.55, 146.83, rise=True), gain_db=-7.5)
    add_stereo(buf, 112, soft_anchor_thump(98.0, 46.0, 0.32), gain_db=-6.5)
    add_stereo(buf, 204, natural_click(variant=0, weight=0.85), gain_db=-7.5)

    # B2 · Import & Auto-Match (f300..732)
    # 4 gentle ascending A-major bells with long natural tails as source cards fan & flip
    for i, (fr, hz, pan) in enumerate([
        (328, 329.63, -0.34),  # E4
        (334, 369.99, -0.12),  # F#4
        (340, 440.00, 0.12),   # A4
        (346, 493.88, 0.34),   # B4
    ]):
        add_stereo(buf, fr, resonant_bell(hz, 1.5, 0.18), gain_db=-10.5, pan=pan)

    # Folder opens smoothly (silky harmonic glide — NO ugly paper shuffle!)
    add_stereo(buf, 434, silky_glide_swell(0.68, 164.81, rise=True), gain_db=-8.0)

    # 4 natural varied record-match clicks + warm chime confirmation as each CSV/RIS chip snaps onto its PDF!
    match_notes = [440.00, 493.88, 554.37, 659.25]  # A4, B4, C#5, E5
    for i, hz in enumerate(match_notes):
        fr = 502 + i * 8
        pan = -0.30 + i * 0.20
        add_stereo(buf, fr, natural_click(variant=i + 1, weight=0.90), gain_db=-7.0, pan=pan)
        add_stereo(buf, fr + 1, resonant_bell(hz, 1.6, 0.16), gain_db=-11.0, pan=pan)

    # Lindholm lifts into hero page
    add_stereo(buf, 662, silky_glide_swell(0.62, 138.59, rise=True), gain_db=-7.5)

    # B3 · 3D Magnified Phrase Pop + App Fold Open (f732..1036)
    add_stereo(buf, 744, silky_glide_swell(0.75, 164.81, rise=True), gain_db=-8.5)
    # Two semantic criteria-to-phrase link pings (long natural decay!)
    add_stereo(buf, 842, resonant_bell(440.00, 1.6, 0.20), gain_db=-9.5, pan=-0.12)  # A4 red link
    add_stereo(buf, 858, resonant_bell(554.37, 1.7, 0.20), gain_db=-9.5, pan=0.14)   # C#5 green link
    # App physically unfolds around the paper
    add_stereo(buf, 940, silky_glide_swell(0.72, 110.00, rise=False), gain_db=-7.5)
    add_stereo(buf, 1022, soft_anchor_thump(96.0, 44.0, 0.30), gain_db=-6.5)

    # B4 · Verify (f1036..1716) — SIGNATURE ASCENDING VERDICT CHIMES IN A MAJOR / F#m9 (LONG LUSH TAILS!)
    add_stereo(buf, 1120, natural_click(variant=5, weight=1.05), gain_db=-2.5, pan=0.14)  # Click Analyze paper
    add_stereo(buf, 1152, soft_anchor_thump(112.0, 52.0, 0.28), gain_db=-3.5, pan=0.18)
    add_stereo(buf, 1152, resonant_bell(369.99, 1.85, 0.18), gain_db=-5.0, pan=0.18)      # F#4 Not met
    add_stereo(buf, 1188, resonant_bell(440.00, 1.95, 0.22), gain_db=-4.2, pan=0.20)      # A4  Met
    add_stereo(buf, 1224, resonant_bell(493.88, 2.05, 0.24), gain_db=-3.8, pan=0.22)      # B4  Met
    add_stereo(buf, 1260, resonant_bell(554.37, 2.20, 0.26), gain_db=-3.4, pan=0.22)      # C#5 Met
    add_stereo(buf, 1302, crystal_harmonic([659.25, 880.00], 2.3), gain_db=-4.8, pan=0.18)  # E5+A5 Suggestion!
    # Click p. 1 -> silky flyTo glide -> crystalline quote harmonics (NO abrupt cutoff!)
    add_stereo(buf, 1368, natural_click(variant=6, weight=1.10), gain_db=-2.0, pan=-0.08)
    add_stereo(buf, 1372, silky_glide_swell(0.68, 164.81, rise=True), gain_db=-8.5)
    add_stereo(buf, 1456, crystal_harmonic([554.37, 880.00], 2.4), gain_db=-3.0)          # Quote 1 (C#5+A5)
    add_stereo(buf, 1524, silky_glide_swell(0.58, 146.83, rise=False), gain_db=-9.0)      # Scroll to Page 2
    add_stereo(buf, 1618, crystal_harmonic([659.25, 987.77], 2.5), gain_db=-2.8)          # Quote 2 (E5+B5, warm lift!)

    # B5 · Judge — Deck Glide, Blinded U Key, Spatial Peel (f1716..2112)
    add_stereo(buf, 1756, silky_glide_swell(0.62, 138.59, rise=False), gain_db=-8.5)
    add_stereo(buf, 1872, mech_key_natural(1.0), gain_db=-1.5)                            # Crisp U key press!
    add_stereo(buf, 1878, resonant_bell(440.00, 1.9, 0.20), gain_db=-6.2)                 # Reveal warm bell
    add_stereo(buf, 1954, silky_glide_swell(0.58, 164.81, rise=True), gain_db=-8.5)       # Spatial split peel
    add_stereo(buf, 2004, resonant_bell(440.00, 1.8, 0.18), gain_db=-7.5, pan=-0.24)      # A4 AI 1
    add_stereo(buf, 2018, resonant_bell(493.88, 1.8, 0.18), gain_db=-7.5, pan=0.24)       # B4 AI 2
    add_stereo(buf, 2040, resonant_bell(554.37, 1.9, 0.22), gain_db=-7.2, pan=0.0)        # C#5 Differs

    # B6 · Playing-Card Provider Fan, Local Click, "0 bytes", Dark Wipe (f2112..2520)
    for i, (fr, hz, pan) in enumerate([
        (2136, 440.00, 0.00),   # A4 Local apex
        (2142, 493.88, -0.18),  # B4 Codex
        (2146, 554.37, 0.18),   # C#5 Antigravity
        (2152, 659.25, -0.36),  # E5 Claude
        (2156, 739.99, 0.36),   # F#5 OpenRouter
    ]):
        add_stereo(buf, fr, resonant_bell(hz, 1.7, 0.20), gain_db=-8.0, pan=pan)
    add_stereo(buf, 2240, natural_click(variant=2, weight=1.10), gain_db=-2.2)            # Click Local
    for i, (fr, hz) in enumerate([(2292, 440.00), (2304, 493.88), (2316, 554.37), (2328, 659.25)]):
        add_stereo(buf, fr, resonant_bell(hz, 1.5, 0.14), gain_db=-10.5)
    # "0 bytes" calm deep resonant anchor
    add_stereo(buf, 2412, soft_anchor_thump(92.0, 44.0, 0.42), gain_db=-4.2)
    add_stereo(buf, 2412, rhodes_note(110.00, 1.8, 0.68), gain_db=-5.5)
    # Silky panned harmonic swell across Light->Dark wipe (NO harsh white noise!)
    swell_dur = 1.15
    swell_n = int(SR * swell_dur)
    u = (np.arange(swell_n) / SR) / swell_dur
    base_swell = silky_glide_swell(swell_dur, 110.00, rise=True)
    pan_sweep = -0.82 + 1.64 * u
    ang = (pan_sweep + 1.0) * math.pi / 4.0
    add_stereo_pair(buf, 2446, np.column_stack([base_swell * np.cos(ang), base_swell * np.sin(ang)]), gain_db=-2.5)
    add_stereo(buf, 2478, crystal_harmonic([440.00, 659.25, 880.00], 2.2), gain_db=-4.5)

    # B7 · Export Center-Out Drift, L-Pocket Tuck & Seat Click (f2520..2880)
    for fr, hz, pan in [
        (2528, 440.00, 0.00),   # Center PRISMA
        (2533, 493.88, -0.18),  # evidence.csv
        (2538, 554.37, 0.18),   # Covidence note
        (2543, 659.25, -0.34),  # decisions.csv
        (2548, 739.99, 0.34),   # protocol.md / criteria.json
    ]:
        add_stereo(buf, fr, resonant_bell(hz, 1.75, 0.18), gain_db=-9.5, pan=pan)
    # Soft tactile tuck ticks (varied subtle woody clicks, ZERO paper-shuffle noise!)
    for i, fr in enumerate([2678, 2685, 2692, 2699]):
        add_stereo(buf, fr, natural_click(variant=i + 3, weight=0.62), gain_db=-9.5, pan=(i - 1.5) * 0.12)
    add_stereo(buf, 2720, natural_click(variant=0, weight=1.15), gain_db=-2.5)            # Blue page seats into L pocket!

    buf = warm_hall_reverb(buf, wet=0.28, lpf_hz=3600.0)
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
    normalize_and_write(os.path.join(OUT_DIR, "music-stem.wav"), music, target_rms_db=-17.2, ceiling_db=-2.8)
    normalize_and_write(os.path.join(OUT_DIR, "sfx-stem.wav"), sfx, target_rms_db=-22.2, ceiling_db=-2.8)
    # Also write a combined preview mix to scratch so we can listen to the full 48s score + SFX live!
    mix = music * 0.78 + sfx * 0.86
    normalize_and_write(
        "/Users/ifek/.t3/userdata/providers/antigravity/ac0a3dfd6dddb20962cecff6ee5fe65e19d3923be20e52c5ab52ff877f7e4c32/antigravity-acp/brain/e8c6e36d-936c-4400-b544-2af708af52b0/scratch/v8_full_audio_preview.wav",
        mix,
        target_rms_db=-16.8,
        ceiling_db=-1.8,
    )

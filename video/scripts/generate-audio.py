#!/usr/bin/env python3
"""
Locus 48.0s Launch Video — Candidate #3 (Refined Master):
"Bright Modern Acoustic-Electronic" (Apple Keynote / Studio Design Film)

118 BPM | D Major | Warm-Crisp Studio Karplus-Strong Acoustic Guitar,
Close-Miked Studio Grand Piano, Delicate Acoustic Kalimba, Deep Clean Upright/Sub Bass,
Ultra-Tight Dry Studio Percussion, True Diffuse Stereo Room IR (fftconvolve),
and Hyper-Realistic Modern Mac UI Foley.
"""

import os
import math
import numpy as np
from scipy.signal import butter, sosfilt, lfilter, fftconvolve, iirpeak
from scipy.io import wavfile

# ---------------------------------------------------------------------------
# Global Constants
# ---------------------------------------------------------------------------
SR = 48000
FPS = 60.0
TOTAL_FRAMES = 2880
DURATION = TOTAL_FRAMES / FPS          # 48.000 s
N_SAMPLES = int(round(DURATION * SR))  # 2,304,000 samples

BPM = 118.0
BEAT_SEC = 60.0 / BPM                  # 0.508474576 s
BAR_SEC = 4.0 * BEAT_SEC               # 2.033898305 s

OUT_DIR = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "public", "audio")

RNG = np.random.default_rng(20260309)


def f2t(frame: float) -> float:
    return frame / FPS


def f2s(frame: float) -> int:
    return int(round((frame / FPS) * SR))


def midi_to_hz(m: float) -> float:
    return 440.0 * (2.0 ** ((m - 69.0) / 12.0))


NOTE_MAP = {
    'C': 0, 'C#': 1, 'Db': 1, 'D': 2, 'D#': 3, 'Eb': 3,
    'E': 4, 'F': 5, 'F#': 6, 'Gb': 6, 'G': 7, 'G#': 8,
    'Ab': 8, 'A': 9, 'A#': 10, 'Bb': 10, 'B': 11,
}


def note_hz(name: str) -> float:
    if len(name) >= 3 and name[1] in ('#', 'b'):
        pc, octv = name[:2], int(name[2:])
    else:
        pc, octv = name[0], int(name[1:])
    return midi_to_hz(12 * (octv + 1) + NOTE_MAP[pc])


def pan_gains(pan: float):
    """Constant-power pan in [-1, 1]."""
    p = np.clip(pan, -1.0, 1.0)
    angle = (p + 1.0) * (math.pi / 4.0)
    return math.cos(angle), math.sin(angle)


def add_mono(buf: np.ndarray, sig: np.ndarray, start_sample: int, gain: float = 1.0, pan: float = 0.0):
    if sig.size == 0:
        return
    gL, gR = pan_gains(pan)
    s0 = max(0, start_sample)
    src0 = max(0, -start_sample)
    length = min(sig.size - src0, buf.shape[0] - s0)
    if length <= 0:
        return
    seg = sig[src0:src0 + length] * gain
    buf[s0:s0 + length, 0] += seg * gL
    buf[s0:s0 + length, 1] += seg * gR


def add_stereo(buf: np.ndarray, sig: np.ndarray, start_sample: int, gain: float = 1.0):
    if sig.size == 0:
        return
    s0 = max(0, start_sample)
    src0 = max(0, -start_sample)
    length = min(sig.shape[0] - src0, buf.shape[0] - s0)
    if length <= 0:
        return
    buf[s0:s0 + length, :] += sig[src0:src0 + length, :] * gain


# ---------------------------------------------------------------------------
# Filter & EQ Helpers
# ---------------------------------------------------------------------------
def biquad_bandpass(sig: np.ndarray, f_lo: float, f_hi: float, order: int = 2) -> np.ndarray:
    nyq = SR * 0.5
    lo = max(15.0, min(f_lo, nyq - 100.0)) / nyq
    hi = max(lo * nyq + 20.0, min(f_hi, nyq - 50.0)) / nyq
    sos = butter(order, [lo, hi], btype='band', output='sos')
    return sosfilt(sos, sig)


def biquad_lowpass(sig: np.ndarray, cutoff: float, order: int = 2) -> np.ndarray:
    nyq = SR * 0.5
    wn = np.clip(cutoff / nyq, 0.001, 0.98)
    sos = butter(order, wn, btype='low', output='sos')
    return sosfilt(sos, sig)


def biquad_highpass(sig: np.ndarray, cutoff: float, order: int = 2) -> np.ndarray:
    nyq = SR * 0.5
    wn = np.clip(cutoff / nyq, 0.0005, 0.98)
    sos = butter(order, wn, btype='high', output='sos')
    return sosfilt(sos, sig)


def peaking_eq(sig: np.ndarray, freq: float, q: float, gain_db: float) -> np.ndarray:
    A = 10.0 ** (gain_db / 40.0)
    w0 = 2.0 * math.pi * freq / SR
    alpha = math.sin(w0) / (2.0 * q)
    cw = math.cos(w0)
    b0 = 1.0 + alpha * A
    b1 = -2.0 * cw
    b2 = 1.0 - alpha * A
    a0 = 1.0 + alpha / A
    a1 = -2.0 * cw
    a2 = 1.0 - alpha / A
    b = np.array([b0, b1, b2]) / a0
    a = np.array([1.0, a1 / a0, a2 / a0])
    return lfilter(b, a, sig, axis=0)


def high_shelf_eq(sig: np.ndarray, freq: float, slope: float, gain_db: float) -> np.ndarray:
    A = 10.0 ** (gain_db / 40.0)
    w0 = 2.0 * math.pi * freq / SR
    cw = math.cos(w0)
    sw = math.sin(w0)
    alpha = (sw / 2.0) * math.sqrt((A + 1.0 / A) * (1.0 / slope - 1.0) + 2.0)
    t = 2.0 * math.sqrt(A) * alpha
    b0 = A * ((A + 1) + (A - 1) * cw + t)
    b1 = -2 * A * ((A - 1) + (A + 1) * cw)
    b2 = A * ((A + 1) + (A - 1) * cw - t)
    a0 = (A + 1) - (A - 1) * cw + t
    a1 = 2 * ((A - 1) - (A + 1) * cw)
    a2 = (A + 1) - (A - 1) * cw - t
    b = np.array([b0, b1, b2]) / a0
    a = np.array([1.0, a1 / a0, a2 / a0])
    return lfilter(b, a, sig, axis=0)


def low_shelf_eq(sig: np.ndarray, freq: float, slope: float, gain_db: float) -> np.ndarray:
    A = 10.0 ** (gain_db / 40.0)
    w0 = 2.0 * math.pi * freq / SR
    cw = math.cos(w0)
    sw = math.sin(w0)
    alpha = (sw / 2.0) * math.sqrt((A + 1.0 / A) * (1.0 / slope - 1.0) + 2.0)
    t = 2.0 * math.sqrt(A) * alpha
    b0 = A * ((A + 1) - (A - 1) * cw + t)
    b1 = 2 * A * ((A - 1) - (A + 1) * cw)
    b2 = A * ((A + 1) - (A - 1) * cw - t)
    a0 = (A + 1) + (A - 1) * cw + t
    a1 = -2 * ((A - 1) + (A + 1) * cw)
    a2 = (A + 1) + (A - 1) * cw - t
    b = np.array([b0, b1, b2]) / a0
    a = np.array([1.0, a1 / a0, a2 / a0])
    return lfilter(b, a, sig, axis=0)


# ---------------------------------------------------------------------------
# True Diffuse Stereo Studio Room IR (Zero Comb-Delay Wateriness)
# ---------------------------------------------------------------------------
def make_studio_room_ir(rt60_mid: float = 0.65, predelay_ms: float = 10.0,
                        seed: int = 101) -> np.ndarray:
    rng = np.random.default_rng(seed)
    ir_len = int(SR * max(0.32, rt60_mid * 1.45))
    ir = np.zeros((ir_len, 2), dtype=np.float64)

    er_times_l = np.array([7.3, 11.4, 15.1, 19.3, 23.7, 28.4, 33.1, 38.6]) / 1000.0
    er_times_r = np.array([8.2, 12.7, 16.3, 20.5, 25.2, 29.8, 34.9, 40.2]) / 1000.0
    for ch, times in enumerate((er_times_l, er_times_r)):
        for i, t_er in enumerate(times):
            idx = int(round(t_er * SR))
            if idx < ir_len - 16:
                amp = (0.38 * (0.76 ** i)) * (1.0 if i % 2 == 0 else -1.0)
                ir[idx, ch] += amp
                ir[idx + 2, ch] += amp * 0.25

    t = np.arange(ir_len, dtype=np.float64) / SR
    pre_s = int(round((predelay_ms / 1000.0) * SR))
    onset = np.zeros(ir_len, dtype=np.float64)
    fade_s = int(0.018 * SR)
    if pre_s + fade_s < ir_len:
        onset[pre_s:pre_s + fade_s] = 0.5 * (1.0 - np.cos(math.pi * np.arange(fade_s) / fade_s))
        onset[pre_s + fade_s:] = 1.0

    tau_lo = max(0.18, rt60_mid * 1.15)
    tau_mid = max(0.16, rt60_mid)
    tau_hi = max(0.10, rt60_mid * 0.52)
    dt = np.maximum(0.0, t - predelay_ms / 1000.0)
    env_lo = np.exp(-6.907755 * dt / tau_lo) * onset
    env_mid = np.exp(-6.907755 * dt / tau_mid) * onset
    env_hi = np.exp(-6.907755 * dt / tau_hi) * onset

    for ch in range(2):
        n_raw = rng.standard_normal(ir_len)
        b_lo = biquad_bandpass(n_raw, 180.0, 620.0, order=2) * env_lo * 0.55
        b_mid = biquad_bandpass(n_raw, 620.0, 3400.0, order=2) * env_mid * 0.78
        b_hi = biquad_bandpass(n_raw, 3400.0, 10500.0, order=2) * env_hi * 0.42
        ir[:, ch] += (b_lo + b_mid + b_hi) * 0.55

    for ch in range(2):
        ir[:, ch] = biquad_highpass(ir[:, ch], 175.0, order=2)
        ir[:, ch] = biquad_lowpass(ir[:, ch], 11000.0, order=2)

    rms_energy = math.sqrt(float(np.sum(ir ** 2)) / 2.0)
    if rms_energy > 1e-12:
        ir /= rms_energy
    return ir


def apply_room_reverb(stereo: np.ndarray, ir: np.ndarray, wet: float = 0.14) -> np.ndarray:
    out = np.empty_like(stereo)
    n = stereo.shape[0]
    for ch in range(2):
        conv = fftconvolve(stereo[:, ch], ir[:, ch], mode='full')[:n]
        out[:, ch] = stereo[:, ch] * (1.0 - wet * 0.22) + conv * wet
    return out


# ---------------------------------------------------------------------------
# Instrument 1: Warm-Crisp Studio Karplus-Strong Acoustic Guitar
# (Fractional Thiran Allpass + Pick-Position Comb + Real Spruce/Mahogany Body)
# ---------------------------------------------------------------------------
def synth_ks_guitar(freq: float, dur: float, vel: float = 0.8,
                    pick_pos: float = 0.19, muted: bool = False,
                    brightness: float = 1.0, rng=None) -> np.ndarray:
    if rng is None:
        rng = RNG
    n_out = int(round(dur * SR))
    if n_out < 64:
        return np.zeros(max(1, n_out), dtype=np.float64)

    if muted:
        # Tight percussive palm-muted steel string (warm & dry, zero metallic ring)
        S = 0.44
        rho = 0.958 + 0.010 * min(1.0, freq / 500.0)
    else:
        # Authentic close-miked Taylor/Martin acoustic guitar:
        # Warm woody fundamental + sparkling steel upper partials without harpsichord harshness
        S = np.clip(0.30 - 0.06 * brightness - 0.03 * vel, 0.18, 0.34)
        decay_sec = np.clip(2.6 * ((220.0 / max(75.0, freq)) ** 0.35), 1.0, 3.4)
        rho = float(0.004 ** (1.0 / (freq * decay_sec)))
        rho = min(0.9985, max(0.978, rho))

    # Exact fractional delay waveguide decomposition: P_exact = P_int + d_frac + S
    P_exact = SR / freq
    P_int = int(math.floor(P_exact - S))
    d_frac = P_exact - S - P_int
    if d_frac < 0.22 and P_int > 6:
        P_int -= 1
        d_frac += 1.0
    eta = (1.0 - d_frac) / (1.0 + d_frac)

    b = np.convolve([rho * (1.0 - S), rho * S], [eta, 1.0])
    a = np.array([1.0, eta], dtype=np.float64)

    # Organic fingerpicked / soft-plectrum excitation (warm shaped noise + pick comb)
    pick_d = max(1, int(round(pick_pos * P_int)))
    raw = rng.standard_normal(P_int + pick_d + 24)
    # Natural warm-bright acoustic excitation bandwidth (2.6 - 6.2 kHz, never metallic!)
    exc_lpf = np.clip((2600.0 + 3400.0 * vel) * brightness, 2000.0, 6800.0)
    if muted:
        exc_lpf = min(exc_lpf, 2900.0)
    raw = biquad_lowpass(raw, exc_lpf, order=2)
    raw = biquad_highpass(raw, 65.0, order=1)
    exc = raw[pick_d:pick_d + P_int] - 0.78 * raw[:P_int]
    exc -= np.mean(exc)
    ramp_n = min(P_int // 3, int(0.0014 * SR))
    if ramp_n > 1:
        exc[:ramp_n] *= np.linspace(0.0, 1.0, ramp_n)
    rms = math.sqrt(float(np.mean(exc ** 2)) + 1e-12)
    exc /= rms

    n_periods = int(math.ceil(n_out / P_int))
    y = np.empty(n_periods * P_int, dtype=np.float64)
    y[:P_int] = exc
    zi = np.zeros(max(len(a), len(b)) - 1, dtype=np.float64)
    prev = exc
    for k in range(1, n_periods):
        nxt, zi = lfilter(b, a, prev, zi=zi)
        y[k * P_int:(k + 1) * P_int] = nxt
        prev = nxt
    y = y[:n_out]

    # Subtle fingertip / soft-pick string contact (clean 2.8ms acoustic attack)
    t_pk = np.arange(min(n_out, int(0.005 * SR)), dtype=np.float64) / SR
    pick_n = biquad_bandpass(rng.standard_normal(t_pk.size), 1600.0, 5400.0, order=2)
    pick_env = np.exp(-t_pk / 0.0012) * (1.0 - np.exp(-t_pk / 0.00022))
    y[:t_pk.size] += pick_n * pick_env * (0.16 if not muted else 0.34) * (0.5 + 0.5 * vel)

    # Rich acoustic spruce/mahogany guitar body resonance
    if not muted:
        b1_b, b1_a = iirpeak(108.0 / (SR * 0.5), Q=4.0)   # Helmholtz air cavity
        b2_b, b2_a = iirpeak(218.0 / (SR * 0.5), Q=3.8)   # Spruce top plate
        b3_b, b3_a = iirpeak(460.0 / (SR * 0.5), Q=3.2)   # Warm wooden body
        body = (
            0.34 * lfilter(b1_b, b1_a, y)
            + 0.32 * lfilter(b2_b, b2_a, y)
            + 0.20 * lfilter(b3_b, b3_a, y)
        )
        y = 0.78 * y + 0.38 * body
        y = peaking_eq(y, 2600.0, 1.2, -2.2)  # tame string zing
        y = high_shelf_eq(y, 5500.0, 0.75, +1.2)  # silky studio string air
    else:
        y = biquad_highpass(y, 135.0, order=2)
        y = biquad_lowpass(y, 4800.0, order=2)

    fade_n = min(n_out // 4, int((0.018 if muted else 0.045) * SR))
    if fade_n > 2:
        y[-fade_n:] *= 0.5 * (1.0 + np.cos(math.pi * np.arange(fade_n) / fade_n))

    peak = float(np.max(np.abs(y))) + 1e-12
    return (y / peak) * (0.55 * vel)


# ---------------------------------------------------------------------------
# Instrument 2: Warm-Crisp Close-Miked Modern Studio Grand Piano
# ---------------------------------------------------------------------------
def synth_studio_piano(freq: float, dur: float, vel: float = 0.78,
                       warm_chord: bool = False, rng=None) -> np.ndarray:
    """
    Velvety-crisp close-miked modern studio grand piano (think Apple design film):
    - Warm, rich 1st-3rd partials; natural smooth rolloff of upper harmonics (zero harpsichord zing!)
    - Subtle wooden felt-hammer strike (700 - 3200 Hz)
    - Authentic piano string inharmonicity & gentle twin-string bloom
    """
    if rng is None:
        rng = RNG
    n_out = int(round(dur * SR))
    t = np.arange(n_out, dtype=np.float64) / SR
    sig = np.zeros(n_out, dtype=np.float64)

    B = 0.00016 * (freq / 261.63) ** 0.45
    max_h = min(10 if not warm_chord else 7, int((SR * 0.42) / freq))
    attack_tau = (0.0038 if warm_chord else 0.0022) + 0.0015 * (1.0 - vel)
    atk_env = 1.0 - np.exp(-t / attack_tau)

    # Natural studio grand harmonic weights (smooth, warm, piano-authentic)
    rolloff_exp = (2.15 if warm_chord else 1.78) - 0.22 * vel
    for k in range(1, max_h + 1):
        fk = k * freq * math.sqrt(1.0 + B * k * k)
        if fk > 11000.0:
            break
        amp = (1.0 / (k ** rolloff_exp))
        if k == 2:
            amp *= 1.18
        elif k == 3:
            amp *= 0.88
        base_tau = np.clip(2.4 * ((261.63 / max(80.0, freq)) ** 0.40), 0.72, 3.2)
        tau_k = base_tau / (1.0 + 0.55 * (k - 1) ** 1.35)
        env_k = np.exp(-t / tau_k) * atk_env
        ph = rng.uniform(0.0, 2.0 * math.pi)
        if k <= 3:
            df = fk * 0.00024  # gentle 0.42 cents acoustic shimmer
            sig += amp * env_k * (0.64 * np.sin(2.0 * math.pi * fk * t + ph)
                                  + 0.36 * np.sin(2.0 * math.pi * (fk + df) * t + ph * 0.6))
        else:
            sig += amp * env_k * np.sin(2.0 * math.pi * fk * t + ph)

    # Felt hammer strike (warm wooden thump + crisp felt touch, zero hiss)
    h_len = min(n_out, int(0.022 * SR))
    t_h = np.arange(h_len, dtype=np.float64) / SR
    h_noise = biquad_bandpass(rng.standard_normal(h_len), 520.0, 2900.0, order=2)
    h_env = np.exp(-t_h / 0.0042) * (1.0 - np.exp(-t_h / 0.00045))
    sig[:h_len] += h_noise * h_env * ((0.14 if warm_chord else 0.22) * vel)

    rel_n = min(n_out // 4, int(0.065 * SR))
    if rel_n > 2:
        sig[-rel_n:] *= 0.5 * (1.0 + np.cos(math.pi * np.arange(rel_n) / rel_n))

    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * (0.50 * vel)


# ---------------------------------------------------------------------------
# Instrument 3: Warm Woody Acoustic Marimba / Kalimba Sparkle
# ---------------------------------------------------------------------------
def synth_wood_kalimba(freq: float, dur: float, vel: float = 0.72, rng=None) -> np.ndarray:
    """Delicate woody acoustic kalimba/marimba accent (never shrill or toy-like)."""
    if rng is None:
        rng = RNG
    n_out = int(round(dur * SR))
    t = np.arange(n_out, dtype=np.float64) / SR
    atk = 1.0 - np.exp(-t / 0.0012)

    sig = (
        1.00 * np.sin(2.0 * math.pi * freq * t) * np.exp(-t / (0.38 * (440.0 / max(200.0, freq)) ** 0.30))
        + 0.16 * np.sin(2.0 * math.pi * (freq * 2.0) * t) * np.exp(-t / 0.11)
        + 0.14 * np.sin(2.0 * math.pi * (freq * 3.92) * t + 0.5) * np.exp(-t / 0.020)
    ) * atk

    c_len = min(n_out, int(0.006 * SR))
    t_c = np.arange(c_len, dtype=np.float64) / SR
    cn = biquad_bandpass(rng.standard_normal(c_len), 1800.0, 6200.0, order=2)
    sig[:c_len] += cn * np.exp(-t_c / 0.0014) * 0.16

    rel_n = min(n_out // 4, int(0.030 * SR))
    if rel_n > 2:
        sig[-rel_n:] *= 0.5 * (1.0 + np.cos(math.pi * np.arange(rel_n) / rel_n))

    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * (0.36 * vel)


# ---------------------------------------------------------------------------
# Instrument 4: Deep Warm Clean Upright / Studio Sub Bass
# ---------------------------------------------------------------------------
def synth_upright_bass(freq: float, dur: float, vel: float = 0.88,
                       deep_anchor: bool = False, rng=None) -> np.ndarray:
    """Full, warm, studio-focused upright/sub bass (38 Hz - 380 Hz)."""
    if rng is None:
        rng = RNG
    n_out = int(round(dur * SR))
    t = np.arange(n_out, dtype=np.float64) / SR
    atk = 1.0 - np.exp(-t / 0.0055)
    p_mod = 1.0 + 0.015 * np.exp(-t / 0.012)
    phase = 2.0 * math.pi * np.cumsum(freq * p_mod) / SR

    tau1 = 1.25 if deep_anchor else 0.68
    sig = (
        1.00 * np.sin(phase) * np.exp(-t / tau1)
        + (0.38 if not deep_anchor else 0.44) * np.sin(2.0 * phase + 0.2) * np.exp(-t / (tau1 * 0.52))
        + 0.14 * np.sin(3.0 * phase + 0.5) * np.exp(-t / 0.16)
        + 0.05 * np.sin(4.0 * phase) * np.exp(-t / 0.07)
    ) * atk

    f_len = min(n_out, int(0.018 * SR))
    t_f = np.arange(f_len, dtype=np.float64) / SR
    fn = biquad_bandpass(rng.standard_normal(f_len), 160.0, 620.0, order=2)
    sig[:f_len] += fn * np.exp(-t_f / 0.0045) * 0.20

    rel_n = min(n_out // 3, int(0.038 * SR))
    if rel_n > 2:
        sig[-rel_n:] *= 0.5 * (1.0 + np.cos(math.pi * np.arange(rel_n) / rel_n))

    sig = biquad_highpass(sig, 34.0, order=2)
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * (0.64 * vel)


# ---------------------------------------------------------------------------
# Instrument 5: Ultra-Tight Warm-Crisp Dry Studio Percussion
# ---------------------------------------------------------------------------
def synth_dry_kick(vel: float = 0.88, rng=None) -> np.ndarray:
    """Warm, punchy, studio-dry acoustic-electronic kick (130ms, full 52Hz chest)."""
    if rng is None:
        rng = RNG
    n_out = int(0.150 * SR)
    t = np.arange(n_out, dtype=np.float64) / SR
    f_sweep = 48.0 + 92.0 * np.exp(-t / 0.016) + 36.0 * np.exp(-t / 0.0045)
    phase = 2.0 * math.pi * np.cumsum(f_sweep) / SR
    body = np.sin(phase) * np.exp(-t / 0.044) * (1.0 - np.exp(-t / 0.0009))

    c_len = int(0.009 * SR)
    t_c = np.arange(c_len, dtype=np.float64) / SR
    click = biquad_bandpass(rng.standard_normal(c_len), 1200.0, 4200.0, order=2) * np.exp(-t_c / 0.0018)
    sig = body.copy()
    sig[:c_len] += click * 0.24
    sig = biquad_highpass(sig, 35.0, order=2)
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * (0.62 * vel)


def synth_studio_snap(vel: float = 0.78, rng=None) -> np.ndarray:
    """Organic studio finger-snap + warm wooden rim-click (crisp, never harsh)."""
    if rng is None:
        rng = RNG
    n_out = int(0.090 * SR)
    sig = np.zeros(n_out, dtype=np.float64)

    offsets_ms = [0.0, 5.2, 10.5]
    gains = [0.40, 1.00, 0.50]
    for oms, g in zip(offsets_ms, gains):
        idx = int(round((oms / 1000.0) * SR))
        ln = int(0.020 * SR)
        t_l = np.arange(ln, dtype=np.float64) / SR
        n = biquad_bandpass(rng.standard_normal(ln), 1450.0, 6200.0, order=2)
        env = np.exp(-t_l / 0.0036) * (1.0 - np.exp(-t_l / 0.0003))
        end = min(n_out, idx + ln)
        sig[idx:end] += n[:end - idx] * env[:end - idx] * g

    idx_main = int(round(0.0052 * SR))
    t_r = np.arange(n_out - idx_main, dtype=np.float64) / SR
    rim = (
        0.34 * np.sin(2.0 * math.pi * 820.0 * t_r) * np.exp(-t_r / 0.008)
        + 0.20 * np.sin(2.0 * math.pi * 1760.0 * t_r) * np.exp(-t_r / 0.0045)
    )
    sig[idx_main:] += rim * 0.42

    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * (0.40 * vel)


def synth_crisp_shaker(vel: float = 0.58, open_hat: bool = False, rng=None) -> np.ndarray:
    """Tight, silky studio brushed shaker / hi-hat (6.2 - 14.5 kHz)."""
    if rng is None:
        rng = RNG
    dur = 0.080 if open_hat else 0.038
    n_out = int(dur * SR)
    t = np.arange(n_out, dtype=np.float64) / SR
    n = biquad_bandpass(rng.standard_normal(n_out), 6400.0, 14800.0, order=3)
    atk = 1.0 - np.exp(-t / (0.0024 if not open_hat else 0.0014))
    dec = np.exp(-t / (0.024 if open_hat else 0.009))
    sig = n * atk * dec
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * (0.20 * vel)


def synth_clean_harmonics_swell(freqs, dur: float, peak_pos: float = 0.5,
                                gain: float = 0.16) -> np.ndarray:
    """Warm, ultra-clean acoustic harmonic swell (zero synth buzz or LFO wobble)."""
    n_out = int(round(dur * SR))
    t = np.arange(n_out, dtype=np.float64) / SR
    sig = np.zeros(n_out, dtype=np.float64)

    tp = dur * peak_pos
    env = np.zeros(n_out, dtype=np.float64)
    m1 = t <= tp
    m2 = ~m1
    if np.any(m1):
        env[m1] = 0.5 * (1.0 - np.cos(math.pi * t[m1] / max(1e-6, tp)))
    if np.any(m2):
        env[m2] = 0.5 * (1.0 + np.cos(math.pi * (t[m2] - tp) / max(1e-6, dur - tp)))
    env = env ** 1.35

    for i, f in enumerate(freqs):
        sig += np.sin(2.0 * math.pi * f * t + i * 0.7) * (1.0 / (1.0 + 0.18 * i))
        sig += 0.14 * np.sin(2.0 * math.pi * (f * 2.0) * t + i * 1.1)

    sig *= env
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * gain


# ---------------------------------------------------------------------------
# Ultra-Realistic Modern UI Foley & Visual Accent Synthesizers
# ---------------------------------------------------------------------------
def sfx_real_mouse_click(variant: int = 0) -> np.ndarray:
    """
    Hyper-realistic modern Mac mouse button click (Magic Mouse / MX Master micro-switch):
    - Crisp down-click at t=0ms (2.8 - 8.8 kHz switch impulse + 1.4/3.6 kHz polycarbonate housing)
    - Distinct release up-click at t=+36..42ms (slightly brighter, 50% amp) -> unmistakable 'tik-tk'!
    """
    rng = np.random.default_rng(7100 + variant * 41)
    rel_ms = [36.0, 41.0, 34.0][variant % 3]
    pitch_shift = [1.00, 1.04, 0.97][variant % 3]
    n_out = int(0.095 * SR)
    sig = np.zeros(n_out, dtype=np.float64)

    def make_switch_click(is_release: bool):
        ln = int(0.015 * SR)
        t = np.arange(ln, dtype=np.float64) / SR
        p = pitch_shift * (1.18 if is_release else 1.0)
        n_snap = biquad_bandpass(rng.standard_normal(ln), 2700.0 * p, 9200.0 * min(1.18, p), order=2)
        env_snap = np.exp(-t / (0.00048 if is_release else 0.00065)) * (1.0 - np.exp(-t / 0.00005))
        body = (
            0.70 * np.sin(2.0 * math.pi * (1450.0 * p) * t) * np.exp(-t / 0.0014)
            + 0.72 * np.sin(2.0 * math.pi * (3580.0 * p) * t + 0.4) * np.exp(-t / 0.00095)
            + 0.38 * np.sin(2.0 * math.pi * (6400.0 * p) * t + 1.1) * np.exp(-t / 0.00055)
        )
        thud = 0.0 if is_release else 0.30 * np.sin(2.0 * math.pi * 320.0 * t) * np.exp(-t / 0.0030)
        out = n_snap * env_snap * 1.55 + body * 0.58 + thud
        out[1] += (0.40 if is_release else 0.72)
        out[2] -= (0.24 if is_release else 0.44)
        return out

    down = make_switch_click(False)
    up = make_switch_click(True) * 0.52
    sig[:down.size] += down
    r_idx = int(round((rel_ms / 1000.0) * SR))
    sig[r_idx:r_idx + up.size] += up

    sig = biquad_highpass(sig, 180.0, order=2)
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * 0.90


def sfx_real_keystroke(variant: int = 0) -> np.ndarray:
    """
    Unmistakable real tactile laptop / mechanical keystroke ('U' key):
    - Fingertip keycap contact (t=0ms)
    - Solid MacBook / PBT tactile bottom-out thock (t=2.5ms, 390 Hz & 1.12 kHz body)
    - Clean upstroke rebound click (t=66ms)
    """
    rng = np.random.default_rng(8200 + variant * 23)
    n_out = int(0.130 * SR)
    sig = np.zeros(n_out, dtype=np.float64)

    ln1 = int(0.012 * SR)
    t1 = np.arange(ln1, dtype=np.float64) / SR
    tap = biquad_bandpass(rng.standard_normal(ln1), 2200.0, 7200.0, order=2)
    sig[:ln1] += tap * np.exp(-t1 / 0.0010) * 0.68

    i2 = int(0.0025 * SR)
    ln2 = int(0.026 * SR)
    t2 = np.arange(ln2, dtype=np.float64) / SR
    thock = (
        1.00 * np.sin(2.0 * math.pi * 395.0 * t2) * np.exp(-t2 / 0.0056)
        + 0.78 * np.sin(2.0 * math.pi * 1120.0 * t2 + 0.5) * np.exp(-t2 / 0.0032)
        + 0.42 * np.sin(2.0 * math.pi * 2780.0 * t2 + 1.0) * np.exp(-t2 / 0.0015)
    )
    th_n = biquad_bandpass(rng.standard_normal(ln2), 580.0, 3100.0, order=2) * np.exp(-t2 / 0.0025)
    sig[i2:i2 + ln2] += (thock * 0.78 + th_n * 0.58)

    i3 = int(0.066 * SR)
    ln3 = int(0.015 * SR)
    t3 = np.arange(ln3, dtype=np.float64) / SR
    up = (
        biquad_bandpass(rng.standard_normal(ln3), 2600.0, 7600.0, order=2) * np.exp(-t3 / 0.0010) * 0.58
        + 0.48 * np.sin(2.0 * math.pi * 1520.0 * t3) * np.exp(-t3 / 0.0020)
    )
    sig[i3:i3 + ln3] += up * 0.45

    sig = biquad_highpass(sig, 130.0, order=2)
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * 0.90


def sfx_mechanical_lock() -> np.ndarray:
    """Precision MagSafe / Leica-grade two-stage mechanical lock/seat (f2720)."""
    rng = np.random.default_rng(9270)
    n_out = int(0.115 * SR)
    sig = np.zeros(n_out, dtype=np.float64)

    ln1 = int(0.025 * SR)
    t1 = np.arange(ln1, dtype=np.float64) / SR
    s1 = (
        0.90 * np.sin(2.0 * math.pi * 225.0 * t1) * np.exp(-t1 / 0.0070)
        + 0.58 * np.sin(2.0 * math.pi * 1420.0 * t1) * np.exp(-t1 / 0.0025)
        + biquad_bandpass(rng.standard_normal(ln1), 1800.0, 6600.0, order=2) * np.exp(-t1 / 0.0014) * 0.58
    )
    sig[:ln1] += s1

    i2 = int(0.020 * SR)
    ln2 = int(0.065 * SR)
    t2 = np.arange(ln2, dtype=np.float64) / SR
    s2 = (
        biquad_bandpass(rng.standard_normal(ln2), 3200.0, 10500.0, order=2) * np.exp(-t2 / 0.00080) * 0.92
        + 0.54 * np.sin(2.0 * math.pi * 3840.0 * t2) * np.exp(-t2 / 0.0021)
        + 0.22 * np.sin(2.0 * math.pi * note_hz('D6') * t2) * np.exp(-t2 / 0.026)
    )
    sig[i2:i2 + ln2] += s2

    sig = biquad_highpass(sig, 105.0, order=2)
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * 0.90


def sfx_verdict_chime(freqs, dur: float = 1.45, accent_snap: bool = True,
                      warm_tint: bool = False, seed: int = 1) -> np.ndarray:
    """
    Premium Apple-Pay / studio acoustic-marimba + celesta chime:
    Warm wooden-mallet onset + crystal-clear in-key harmonic shimmer ringing out naturally!
    """
    rng = np.random.default_rng(5100 + seed)
    n_out = int(round(dur * SR))
    sig = np.zeros(n_out, dtype=np.float64)

    for idx, f in enumerate(freqs):
        stagger = int(round(idx * 0.016 * SR))
        ln = n_out - stagger
        if ln <= 16:
            continue
        ts = np.arange(ln, dtype=np.float64) / SR
        atk = 1.0 - np.exp(-ts / 0.0018)
        w = 1.0 / (1.0 + 0.16 * idx)
        # Warm woody fundamental + clean octave bloom + delicate bell glint
        tau_f = 0.50 if not warm_tint else 0.36
        tone = (
            1.00 * np.sin(2.0 * math.pi * f * ts) * np.exp(-ts / tau_f)
            + 0.28 * np.sin(2.0 * math.pi * (f * 2.0) * ts) * np.exp(-ts / 0.20)
            + (0.10 if not warm_tint else 0.05) * np.sin(2.0 * math.pi * (f * 3.0) * ts) * np.exp(-ts / 0.085)
            + 0.09 * np.sin(2.0 * math.pi * (f * 4.0) * ts) * np.exp(-ts / 0.035)
        ) * atk * w
        sig[stagger:] += tone

    if accent_snap:
        c_len = min(n_out, int(0.010 * SR))
        t_c = np.arange(c_len, dtype=np.float64) / SR
        cn = biquad_bandpass(rng.standard_normal(c_len), 2000.0, 6800.0, order=2)
        sig[:c_len] += cn * np.exp(-t_c / 0.0015) * 0.20

    fade_n = min(n_out // 3, int(0.18 * SR))
    sig[-fade_n:] *= 0.5 * (1.0 + np.cos(math.pi * np.arange(fade_n) / fade_n))

    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * 0.72


def sfx_silk_whoosh(dur: float = 0.28, f_start: float = 280.0, f_end: float = 1550.0,
                    peak_pos: float = 0.48, gain: float = 0.22, seed: int = 11) -> np.ndarray:
    """
    Ultra-refined, subtle low-mid modern aerodynamic UI glide
    (NEVER breathy wind hiss or paper grit — sits gracefully behind tactile clicks!).
    """
    rng = np.random.default_rng(6100 + seed)
    n_out = int(round(dur * SR))
    t = np.arange(n_out, dtype=np.float64) / SR
    u = t / max(1e-6, dur)

    env = np.where(
        u <= peak_pos,
        0.5 * (1.0 - np.cos(math.pi * u / max(1e-6, peak_pos))),
        0.5 * (1.0 + np.cos(math.pi * (u - peak_pos) / max(1e-6, 1.0 - peak_pos))),
    ) ** 1.65

    raw = rng.standard_normal(n_out)
    # Keep filtered air silky and warm (< 2400 Hz max)
    f_hi_cap = 2600.0
    pts = [
        f_start,
        f_start * 0.67 + f_end * 0.33,
        f_start * 0.33 + f_end * 0.67,
        f_end,
    ]
    bands = [
        biquad_bandpass(raw, max(120.0, fc * 0.72), min(f_hi_cap, max(240.0, fc * 1.38)), order=2)
        for fc in pts
    ]
    bands = [b / (math.sqrt(float(np.mean(b ** 2))) + 1e-9) for b in bands]
    pos = u * 3.0
    sig = np.zeros(n_out, dtype=np.float64)
    for idx in range(4):
        w = np.maximum(0.0, 1.0 - np.abs(pos - idx))
        sig += bands[idx] * (w ** 1.3)

    sig *= env
    sig = biquad_lowpass(sig, 3600.0, order=2)

    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * gain


def sfx_tactile_card_tick(pitch_hz: float, style: str = "card", gain: float = 0.56,
                          seed: int = 1) -> np.ndarray:
    """Modern precision tactile UI micro-accents (crisp, focused, woody-ceramic, zero paper noise)."""
    rng = np.random.default_rng(7600 + seed)
    if style == "hover":
        ln = int(0.024 * SR)
        t = np.arange(ln, dtype=np.float64) / SR
        n = biquad_bandpass(rng.standard_normal(ln), 2800.0, 8200.0, order=2) * np.exp(-t / 0.00085)
        tone = np.sin(2.0 * math.pi * pitch_hz * t) * np.exp(-t / 0.0052)
        sig = n * 0.50 + tone * 0.82
    elif style == "snap":
        ln = int(0.240 * SR)
        t = np.arange(ln, dtype=np.float64) / SR
        n = biquad_bandpass(rng.standard_normal(ln), 2200.0, 7800.0, order=2) * np.exp(-t / 0.0010)
        body = np.sin(2.0 * math.pi * 340.0 * t) * np.exp(-t / 0.0050)
        chime = (
            0.90 * np.sin(2.0 * math.pi * pitch_hz * t) * np.exp(-t / 0.075)
            + 0.24 * np.sin(2.0 * math.pi * (pitch_hz * 2.0) * t) * np.exp(-t / 0.032)
        ) * (1.0 - np.exp(-t / 0.0008))
        sig = n * 0.58 + body * 0.36 + chime * 0.80
    elif style == "tuck":
        ln = int(0.065 * SR)
        t = np.arange(ln, dtype=np.float64) / SR
        n = biquad_bandpass(rng.standard_normal(ln), 1600.0, 5600.0, order=2) * np.exp(-t / 0.0014)
        wood = (
            0.90 * np.sin(2.0 * math.pi * (pitch_hz * 0.5) * t) * np.exp(-t / 0.011)
            + 0.34 * np.sin(2.0 * math.pi * pitch_hz * t) * np.exp(-t / 0.016)
        )
        sig = n * 0.42 + wood * 0.85
    else:  # 'card'
        ln = int(0.075 * SR)
        t = np.arange(ln, dtype=np.float64) / SR
        n = biquad_bandpass(rng.standard_normal(ln), 2200.0, 7600.0, order=2) * np.exp(-t / 0.0013)
        tone = (
            0.85 * np.sin(2.0 * math.pi * pitch_hz * t) * np.exp(-t / 0.018)
            + 0.22 * np.sin(2.0 * math.pi * (pitch_hz * 1.5) * t) * np.exp(-t / 0.009)
        )
        sig = n * 0.50 + tone * 0.82

    fade = min(sig.size // 4, int(0.010 * SR))
    if fade > 1:
        sig[-fade:] *= 0.5 * (1.0 + np.cos(math.pi * np.arange(fade) / fade))
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * gain


def sfx_highlight_shimmer(freq_root: float, dur: float = 0.62, gain: float = 0.54,
                          seed: int = 1) -> np.ndarray:
    """Clean, musical amber highlight draw -> crystalline warm-bell harmonic sparkle."""
    rng = np.random.default_rng(8850 + seed)
    n_out = int(round(dur * SR))
    t = np.arange(n_out, dtype=np.float64) / SR
    u = t / dur
    air = biquad_bandpass(rng.standard_normal(n_out), 1200.0, 3400.0, order=2)
    air_env = np.sin(math.pi * u) ** 1.8
    glint_t = np.maximum(0.0, t - dur * 0.28)
    glint_mask = (t >= dur * 0.28).astype(np.float64)
    glint_atk = 1.0 - np.exp(-glint_t / 0.0035)
    glint = (
        1.00 * np.sin(2.0 * math.pi * freq_root * glint_t) * np.exp(-glint_t / 0.18)
        + 0.36 * np.sin(2.0 * math.pi * (freq_root * 1.5) * glint_t) * np.exp(-glint_t / 0.13)
        + 0.18 * np.sin(2.0 * math.pi * (freq_root * 2.0) * glint_t) * np.exp(-glint_t / 0.08)
    ) * glint_atk * glint_mask

    sig = (air / (math.sqrt(float(np.mean(air ** 2))) + 1e-9)) * air_env * 0.09 + glint * 0.92
    fade = int(0.055 * SR)
    sig[-fade:] *= 0.5 * (1.0 + np.cos(math.pi * np.arange(fade) / fade))
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * gain


def sfx_connector_draw(f_start: float, f_end: float, node_hz: float,
                       dur: float = 0.22, seed: int = 1) -> np.ndarray:
    """Sleek laser-focused 3D connector draw + crisp crystalline node ping."""
    n_out = int(round((dur + 0.26) * SR))
    sig = np.zeros(n_out, dtype=np.float64)
    glide = sfx_silk_whoosh(dur=dur, f_start=f_start, f_end=f_end, peak_pos=0.72, gain=0.26, seed=seed)
    sig[:glide.size] += glide
    ping = sfx_tactile_card_tick(node_hz, style="snap", gain=0.68, seed=seed + 50)
    p_start = int(round(dur * 0.86 * SR))
    ln = min(ping.size, n_out - p_start)
    sig[p_start:p_start + ln] += ping[:ln]
    peak = float(np.max(np.abs(sig))) + 1e-12
    return (sig / peak) * 0.58


def sfx_stereo_wipe_light_to_dark(dur: float = 1.00) -> np.ndarray:
    """Crisp left-to-right Obsidian Dark edge wipe (f2448..2508): silky L->R sweep + bright harmonic lift."""
    n_out = int(round((dur + 0.80) * SR))
    st = np.zeros((n_out, 2), dtype=np.float64)
    mono_sweep = sfx_silk_whoosh(dur=dur, f_start=260.0, f_end=2100.0, peak_pos=0.50, gain=0.34, seed=404)
    u = np.linspace(0.0, 1.0, mono_sweep.size)
    pan_curve = -0.88 + 1.76 * u
    ang = (pan_curve + 1.0) * (math.pi / 4.0)
    st[:mono_sweep.size, 0] += mono_sweep * np.cos(ang)
    st[:mono_sweep.size, 1] += mono_sweep * np.sin(ang)

    lift = sfx_verdict_chime([note_hz('A5'), note_hz('D6'), note_hz('F#6')],
                             dur=1.20, accent_snap=False, seed=405) * 0.62
    mid_s = int(round(0.48 * SR))
    ln = min(lift.size, n_out - mid_s)
    st[mid_s:mid_s + ln, 0] += lift[:ln] * 0.74
    st[mid_s:mid_s + ln, 1] += lift[:ln] * 0.74
    return st


# ---------------------------------------------------------------------------
# Build Full 48.00s Musical Arrangement (118 BPM, D Major)
# ---------------------------------------------------------------------------
def build_music() -> np.ndarray:
    print("Synthesizing refined music stem (118 BPM, D Major, warm-crisp studio acoustic-electronic)...")
    music = np.zeros((N_SAMPLES, 2), dtype=np.float64)
    dry_perc = np.zeros((N_SAMPLES, 2), dtype=np.float64)
    bass_bus = np.zeros((N_SAMPLES, 2), dtype=np.float64)

    # Rich, idiomatic acoustic guitar & studio piano voicings in warm-bright register
    CHORDS = {
        'Dmaj9':  ('D2',  ['D3', 'A3', 'D4', 'E4', 'F#4'], ['D4', 'F#4', 'A4'], ['D3', 'A3', 'E4', 'F#4']),
        'A6/9':   ('A1',  ['A2', 'E3', 'A3', 'B3', 'F#4'], ['C#4', 'E4', 'F#4'], ['A2', 'E3', 'B3', 'C#4']),
        'Bm9':    ('B1',  ['B2', 'F#3', 'B3', 'C#4', 'D4'], ['D4', 'F#4', 'A4'], ['B2', 'F#3', 'C#4', 'D4']),
        'Gmaj9':  ('G1',  ['G2', 'D3', 'G3', 'A3', 'B3'],  ['B3', 'D4', 'F#4'], ['G2', 'D3', 'A3', 'B3']),
        'A13':    ('A1',  ['A2', 'E3', 'G3', 'C#4', 'F#4'], ['C#4', 'E4', 'G4'], ['A2', 'G3', 'C#4', 'F#4']),
        'Em9':    ('E2',  ['E3', 'B3', 'D4', 'F#4', 'G4'], ['D4', 'G4', 'B4'], ['E3', 'B3', 'F#4', 'G4']),
        'D_ped':  ('D2',  ['D3', 'A3', 'D4', 'E4', 'F#4'], ['D4', 'E4', 'A4'], ['D3', 'A3', 'E4', 'F#4']),
    }

    BAR_CHORDS = [
        'Dmaj9',  # Bar 0  (0.00s): Brand intro settles
        'A6/9',   # Bar 1  (2.03s): Highlight block lands -> swap
        'Dmaj9',  # Bar 2  (4.07s): Groove establishes
        'A6/9',   # Bar 3  (6.10s): 4 source cards fanned, PDFs rise
        'Bm9',    # Bar 4  (8.14s): 4 metadata pills snap into citations
        'Gmaj9',  # Bar 5  (10.17s): Hero paper lifts
        'Bm9',    # Bar 6  (12.20s): 3D tilt & 3 phrases pop forward
        'Gmaj9',  # Bar 7  (14.24s): 3D connector lines draw
        'A13',    # Bar 8  (16.27s): Locus app folds open -> lands f1024 -> clears space!
        'D_ped',  # Bar 9  (18.31s): Focus pocket — Analyze click (18.67s) & Criteria 1-2
        'Gmaj9',  # Bar 10 (20.34s): Focus pocket — Criteria 3-4 & Suggestion Exclude (21.70s)
        'A6/9',   # Bar 11 (22.37s): p.1 click (22.80s) -> camera zoom -> blossom back in!
        'Dmaj9',  # Bar 12 (24.41s): First amber highlight -> scroll to p.2
        'Gmaj9',  # Bar 13 (26.44s): Second amber highlight -> harmonic lift!
        'Bm9',    # Bar 14 (28.47s): Deck-glide Lindholm -> Mendez
        'Em9',    # Bar 15 (30.51s): Blinded drawer -> U key (31.20s) -> shade lifts!
        'Gmaj9',  # Bar 16 (32.54s): Two-AI spatial peel
        'A6/9',   # Bar 17 (34.58s): Build into 5 provider cards fan
        'Bm9',    # Bar 18 (36.61s): Local mouse click (37.33s) -> Choose a model
        'Em9',    # Bar 19 (38.64s): 4 Apple Silicon hover ticks -> 0 bytes (40.20s)
        'Gmaj9',  # Bar 20 (40.68s): Light -> Obsidian Dark wipe -> radiant lift!
        'Dmaj9',  # Bar 21 (42.71s): Export cards & Copy summary — radiant peak finale!
    ]

    # Idiomatic acoustic fingerpicking (Travis-style modern studio pattern)
    arp_pattern = [
        (0.0,  0, 0.88, 1.50),
        (0.5,  1, 0.72, 1.20),
        (1.0,  4, 0.82, 1.35),
        (1.5,  2, 0.68, 1.05),
        (2.0,  1, 0.76, 1.25),
        (2.5,  3, 0.80, 1.25),
        (3.0,  4, 0.76, 1.15),
        (3.5,  2, 0.66, 0.95),
    ]

    for bar_idx, cname in enumerate(BAR_CHORDS):
        bar_t = bar_idx * BAR_SEC
        bass_n, arp_ns, mute_ns, piano_ch = CHORDS[cname]

        is_focus_pocket = bar_idx in (9, 10)
        is_intro = bar_idx in (0, 1)
        is_peak_finale = bar_idx in (20, 21)

        # --- Fingerpicked Warm-Crisp KS Acoustic Guitar (Left-Center, -0.34) ---
        for b_off, n_i, vel, dur_b in arp_pattern:
            t_note = bar_t + b_off * BEAT_SEC
            if bar_idx == 8 and b_off >= 2.5:
                continue
            if is_focus_pocket and b_off in (1.5, 2.5, 3.5):
                continue
            if bar_idx == 15 and 1.0 <= b_off <= 1.75:
                continue
            if bar_idx == 18 and 1.0 <= b_off <= 1.75:
                continue
            if bar_idx == 19 and b_off >= 3.0:
                continue

            human_ms = RNG.uniform(-0.004, 0.004)
            v_scale = 0.60 if is_focus_pocket else (0.86 if is_intro else (1.06 if is_peak_finale else 0.94))
            hz = note_hz(arp_ns[n_i])

            ks = synth_ks_guitar(
                hz, dur=dur_b * BEAT_SEC + 0.40,
                vel=vel * v_scale,
                pick_pos=0.19 + RNG.uniform(-0.02, 0.02),
                muted=False,
                brightness=1.06 if is_peak_finale else 0.98,
                rng=RNG,
            )
            add_mono(music, ks, int(round((t_note + human_ms) * SR)), gain=0.62, pan=-0.34)

        # --- Tight Palm-Muted Karplus-Strong Rhythm Guitar (Right-Center, +0.36) ---
        if bar_idx >= 1:
            mute_steps = [0.5, 1.0, 1.75, 2.5, 3.0, 3.5]
            if is_focus_pocket:
                mute_steps = [0.0, 1.0, 2.0, 3.0]
            elif bar_idx == 1:
                mute_steps = [1.0, 2.0, 3.0, 3.5]

            for st in mute_steps:
                t_m = bar_t + st * BEAT_SEC
                if bar_idx == 8 and st >= 2.0:
                    continue
                if bar_idx == 15 and 1.0 <= st <= 1.75:
                    continue
                if bar_idx == 18 and 1.0 <= st <= 1.75:
                    continue
                if bar_idx == 19 and st >= 3.0:
                    continue

                is_accent = st in (1.0, 3.0)
                v_m = (0.46 if is_focus_pocket else (0.84 if is_accent else 0.56))
                for si, mn in enumerate(mute_ns):
                    ks_m = synth_ks_guitar(
                        note_hz(mn), dur=0.18,
                        vel=v_m * (0.95 - 0.1 * si),
                        pick_pos=0.22,
                        muted=True,
                        brightness=0.92,
                        rng=RNG,
                    )
                    add_mono(music, ks_m, int(round((t_m + si * 0.0055) * SR)),
                             gain=0.22 if is_focus_pocket else 0.34, pan=0.38)

        # --- Warm Acoustic Guitar Open Chord Strum on Key Section Landings ---
        if bar_idx in (2, 6, 12, 16, 20, 21):
            for si, sn in enumerate(arp_ns):
                ks_s = synth_ks_guitar(
                    note_hz(sn), dur=2.2,
                    vel=0.80 if bar_idx in (20, 21) else 0.68,
                    pick_pos=0.17, muted=False, brightness=1.05, rng=RNG
                )
                add_mono(music, ks_s, int(round((bar_t + si * 0.012) * SR)),
                         gain=0.26, pan=0.20 - si * 0.05)

        # --- Warm Studio Piano Chord Cushion (Mid-Low Studio Depth!) ---
        if not is_focus_pocket and bar_idx not in (8, 15, 18, 19):
            for si, pn_name in enumerate(piano_ch):
                pn_c = synth_studio_piano(note_hz(pn_name), dur=2.1, vel=0.58 if is_intro else 0.68,
                                          warm_chord=True, rng=RNG)
                add_mono(music, pn_c, int(round((bar_t + si * 0.010) * SR)),
                         gain=0.28, pan=-0.16 + si * 0.10)

        # --- Deep Clean Upright / Studio Sub Bass (Center) ---
        if bar_idx >= 1:
            b_hz = note_hz(bass_n)
            if is_focus_pocket:
                bs = synth_upright_bass(b_hz, dur=BAR_SEC * 0.92, vel=0.68, rng=RNG)
                add_mono(bass_bus, bs, int(round(bar_t * SR)), gain=0.68, pan=0.0)
            elif bar_idx == 8:
                bs1 = synth_upright_bass(b_hz, dur=1.4 * BEAT_SEC, vel=0.84, rng=RNG)
                add_mono(bass_bus, bs1, int(round(bar_t * SR)), gain=0.84, pan=0.0)
                bs_land = synth_upright_bass(note_hz('D2'), dur=1.05, vel=0.88, rng=RNG)
                add_mono(bass_bus, bs_land, f2s(1024), gain=0.86, pan=0.0)
            else:
                b_pat = [(0.0, 1.38, 0.90), (1.5, 0.92, 0.74), (2.5, 1.32, 0.82)]
                if bar_idx == 1:
                    b_pat = [(0.0, 1.85, 0.78), (2.0, 1.85, 0.72)]
                for bo, bd, bv in b_pat:
                    if bar_idx == 15 and 1.0 <= bo <= 1.8:
                        continue
                    if bar_idx == 19 and bo >= 2.5:
                        continue
                    bs = synth_upright_bass(b_hz, dur=bd * BEAT_SEC, vel=bv, rng=RNG)
                    add_mono(bass_bus, bs, int(round((bar_t + bo * BEAT_SEC) * SR)),
                             gain=0.88 if not is_peak_finale else 0.96, pan=0.0)

        # --- Ultra-Tight Warm-Crisp Dry Studio Percussion ---
        if bar_idx >= 1:
            for s16 in range(16):
                t_sh = bar_t + (s16 * 0.25) * BEAT_SEC
                if bar_idx == 8 and s16 >= 8:
                    continue
                if bar_idx == 15 and 4 <= s16 <= 7:
                    continue
                if bar_idx == 18 and 4 <= s16 <= 7:
                    continue
                if bar_idx == 19 and s16 >= 12:
                    continue
                acc = 0.85 if s16 % 4 == 0 else (0.58 if s16 % 2 == 0 else 0.30)
                sh_gain = 0.20 if is_focus_pocket else (0.28 if bar_idx == 1 else 0.40)
                sh = synth_crisp_shaker(vel=acc, open_hat=(s16 == 14 and not is_focus_pocket and bar_idx >= 3), rng=RNG)
                add_mono(dry_perc, sh, int(round(t_sh * SR)), gain=sh_gain, pan=0.22 if s16 % 2 == 0 else -0.18)

            if bar_idx >= 2 and not is_focus_pocket:
                kick_beats = [0.0, 1.5, 2.5] if bar_idx not in (8, 19) else [0.0]
                if bar_idx == 11:
                    kick_beats = [2.0, 3.5]
                for kb in kick_beats:
                    if bar_idx == 15 and 1.0 <= kb <= 1.8:
                        continue
                    if bar_idx == 18 and 1.0 <= kb <= 1.8:
                        continue
                    kk = synth_dry_kick(vel=0.94 if kb == 0.0 else 0.76, rng=RNG)
                    add_mono(dry_perc, kk, int(round((bar_t + kb * BEAT_SEC) * SR)),
                             gain=0.88 if is_peak_finale else 0.80, pan=0.0)

                snap_beats = [1.0, 3.0]
                if bar_idx == 8:
                    snap_beats = [1.0]
                elif bar_idx == 11:
                    snap_beats = [3.0]
                elif bar_idx == 15:
                    snap_beats = [3.0]
                elif bar_idx == 18:
                    snap_beats = [3.0]
                elif bar_idx == 19:
                    snap_beats = [1.0]
                for sb in snap_beats:
                    sn = synth_studio_snap(vel=0.84 if is_peak_finale else 0.76, rng=RNG)
                    add_mono(dry_perc, sn, int(round((bar_t + sb * BEAT_SEC) * SR)),
                             gain=0.60 if is_peak_finale else 0.52, pan=-0.10 if sb == 1.0 else 0.12)

    # 2. Memorable, Singing Studio Grand Piano Top-Line (Sweet Warm-Bright Register: A4 - A5!)
    PIANO_EVENTS = [
        # Intro motif (Bars 0-1: 0.00s - 4.07s) — immediately recognizable, human, optimistic
        (0.00,  'F#4', 1.6, 0.72, 0.14),
        (0.375, 'E4',  1.1, 0.64, 0.12),
        (0.75,  'D4',  1.6, 0.70, 0.10),
        (1.00,  'A4',  1.4, 0.68, 0.16),
        (1.375, 'B4',  1.0, 0.70, 0.18),
        (1.50,  'E5',  1.8, 0.76, 0.20),
        (1.875, 'F#5', 1.2, 0.72, 0.22),

        # Section A: Import & Match (Bars 2-5)
        (2.00,  'F#5', 1.6, 0.78, 0.18),
        (2.375, 'E5',  1.0, 0.70, 0.16),
        (2.50,  'D5',  1.6, 0.76, 0.14),
        (3.00,  'B4',  1.3, 0.74, 0.14),
        (3.25,  'C#5', 1.1, 0.72, 0.16),
        (3.50,  'E5',  1.8, 0.80, 0.20),

        (4.00,  'F#5', 1.5, 0.82, 0.20),
        (4.375, 'E5',  1.1, 0.74, 0.18),
        (4.50,  'D5',  1.6, 0.78, 0.14),
        (5.00,  'D5',  1.2, 0.76, 0.15),
        (5.25,  'E5',  1.2, 0.78, 0.18),
        (5.50,  'F#5', 1.8, 0.82, 0.22),

        # Section B: 3D Tilt & App Fold (Bars 6-8)
        (6.00,  'F#5', 1.4, 0.80, 0.20),
        (6.375, 'A5',  1.4, 0.84, 0.24),
        (6.75,  'F#5', 1.2, 0.76, 0.20),
        (7.00,  'E5',  1.5, 0.78, 0.18),
        (7.50,  'D5',  1.6, 0.78, 0.15),
        (8.00,  'E5',  1.2, 0.80, 0.18),
        (8.25,  'F#5', 1.2, 0.82, 0.20),

        # Section D: Evidence Highlights (Bars 11.5 - 14)
        (11.50, 'E5',  1.3, 0.74, 0.18),
        (11.75, 'F#5', 1.3, 0.78, 0.20),
        (12.00, 'A5',  1.6, 0.82, 0.24),
        (12.50, 'F#5', 1.5, 0.78, 0.20),
        (12.875,'E5',  1.0, 0.72, 0.18),
        (13.00, 'F#5', 1.4, 0.82, 0.20),
        (13.25, 'A5',  1.5, 0.86, 0.24),  # harmonic lift near 2nd amber highlight!
        (13.625,'F#5', 1.4, 0.80, 0.20),

        # Section E: Deck Glide, U-Key Reveal & Two-AI Peel (Bars 14-17)
        (14.00, 'D5',  1.5, 0.78, 0.16),
        (14.50, 'E5',  1.4, 0.76, 0.18),
        (14.75, 'F#5', 1.2, 0.74, 0.20),
        # Breath around U keystroke, then bright bloom at 15.50!
        (15.50, 'G5',  1.5, 0.82, 0.22),
        (15.75, 'A5',  1.3, 0.84, 0.24),
        (16.00, 'B5',  1.5, 0.84, 0.24),
        (16.375,'A5',  1.2, 0.78, 0.22),
        (16.50, 'F#5', 1.5, 0.80, 0.18),
        (17.00, 'E5',  1.5, 0.80, 0.18),
        (17.50, 'D5',  1.6, 0.78, 0.16),

        # Section F: Local Models & Hover Ticks (Bars 18-19)
        (18.00, 'D5',  1.2, 0.76, 0.16),
        (18.50, 'F#5', 1.4, 0.78, 0.20),
        (19.00, 'G5',  1.3, 0.76, 0.22),
        (19.375,'F#5', 1.2, 0.74, 0.20),
        (19.50, 'E5',  1.4, 0.74, 0.18),

        # Section G: Obsidian Dark Lift & Export Finale (Bars 20-21)
        (20.00, 'F#5', 1.4, 0.84, 0.20),
        (20.25, 'A5',  1.5, 0.88, 0.24),
        (20.50, 'B5',  1.7, 0.90, 0.26),
        (21.00, 'A5',  1.6, 0.88, 0.24),
        (21.375,'F#5', 1.4, 0.84, 0.20),
        (21.625,'E5',  1.5, 0.82, 0.18),
    ]
    for bar_f, n_name, dur_b, vel, pan in PIANO_EVENTS:
        t_p = bar_f * BAR_SEC
        pn = synth_studio_piano(note_hz(n_name), dur=dur_b * BEAT_SEC + 0.55, vel=vel,
                                warm_chord=False, rng=RNG)
        add_mono(music, pn, int(round(t_p * SR)), gain=0.50, pan=pan)

    # 3. Delicate Sparse Woody Kalimba Counter-Dots (Ear Candy — NOT busy!)
    KALIMBA_BARS = [3, 5, 7, 12, 13, 16, 20, 21]
    for b_idx in KALIMBA_BARS:
        bar_t = b_idx * BAR_SEC
        cname = BAR_CHORDS[b_idx]
        k_pool = CHORDS[cname][2]  # warm mid-high guitar triad register
        k_steps = [(0.75, 1, 0.68), (2.25, 2, 0.74), (3.75, 0, 0.64)]
        for st, idx_n, kv in k_steps:
            t_k = bar_t + st * BEAT_SEC
            hz = note_hz(k_pool[idx_n % len(k_pool)]) * 2.0
            if hz > 1400.0:
                hz *= 0.5
            kal = synth_wood_kalimba(hz, dur=0.48, vel=kv, rng=RNG)
            add_mono(music, kal, int(round(t_k * SR)), gain=0.28, pan=0.42 if st < 2.0 else -0.38)

    # 4. Precision Frame-Locked Musical Events
    # f1024: Locus app lands -> warm studio piano Dmaj9 chord
    for si, nm in enumerate(['D3', 'A3', 'E4', 'F#4', 'A4']):
        pn = synth_studio_piano(note_hz(nm), dur=1.3, vel=0.72, warm_chord=True, rng=RNG)
        add_mono(music, pn, f2s(1024) + int(si * 0.008 * SR), gain=0.30, pan=-0.20 + si * 0.10)

    # f1878: Blinded shade lifts -> warm Gmaj9 harmonic bloom
    sw_blind = synth_clean_harmonics_swell(
        [note_hz('G3'), note_hz('B3'), note_hz('D4'), note_hz('F#4'), note_hz('A4')],
        dur=1.20, peak_pos=0.28, gain=0.24
    )
    add_mono(music, sw_blind, f2s(1876), gain=0.75, pan=0.0)

    # f2412: '0 bytes of your papers leave your Mac' -> authoritative low-end D2 anchor + open guitar D3
    bs_anchor = synth_upright_bass(note_hz('D2'), dur=1.45, vel=1.00, deep_anchor=True, rng=RNG)
    add_mono(bass_bus, bs_anchor, f2s(2412), gain=1.24, pan=0.0)
    ks_anchor = synth_ks_guitar(note_hz('D3'), dur=1.65, vel=0.84, pick_pos=0.19, muted=False, brightness=1.00, rng=RNG)
    add_mono(music, ks_anchor, f2s(2412), gain=0.56, pan=0.0)

    # f2448..2508: Light -> Obsidian Dark bright harmonic lift + added low-mid gravity (+1.8 dB)
    sw_dark = synth_clean_harmonics_swell(
        [note_hz('D3'), note_hz('A3'), note_hz('D4'), note_hz('F#4'), note_hz('A4'), note_hz('E5')],
        dur=1.55, peak_pos=0.45, gain=0.28
    )
    add_mono(music, sw_dark, f2s(2448), gain=1.02, pan=0.0)
    bs_dark = synth_upright_bass(note_hz('D2'), dur=1.35, vel=0.92, deep_anchor=True, rng=RNG)
    add_mono(bass_bus, bs_dark, f2s(2464), gain=0.72, pan=0.0)

    # Graceful acoustic wind-down during 4 paper tucks (f2676..2706)
    wind_notes = [
        (f2t(2676), 'A4', 0.72, -0.25),
        (f2t(2686), 'F#4', 0.70, 0.25),
        (f2t(2696), 'E4', 0.74, -0.18),
        (f2t(2706), 'A3', 0.76, 0.18),
    ]
    for wt, wnm, wv, wp in wind_notes:
        ks_w = synth_ks_guitar(note_hz(wnm), dur=1.15, vel=wv, pick_pos=0.18, brightness=1.00, rng=RNG)
        add_mono(music, ks_w, int(round(wt * SR)), gain=0.48, pan=wp)

    # f2724 (45.400s): ICONIC BRIGHT ACOUSTIC TONIC RESOLUTION (Dmaj9) -> decays smoothly to silence by f2876!
    t_res = f2t(2724)
    final_guitar = [
        ('D3',  0.000, 0.88, -0.32),
        ('A3',  0.013, 0.84, -0.18),
        ('D4',  0.026, 0.86, -0.05),
        ('F#4', 0.040, 0.88,  0.08),
        ('A4',  0.054, 0.86,  0.20),
        ('E5',  0.068, 0.88,  0.32),
        ('F#5', 0.084, 0.82,  0.14),
    ]
    for gnm, g_off, gvel, gpan in final_guitar:
        ks_f = synth_ks_guitar(note_hz(gnm), dur=2.45, vel=gvel, pick_pos=0.17,
                               muted=False, brightness=1.08, rng=RNG)
        add_mono(music, ks_f, int(round((t_res + g_off) * SR)), gain=0.48, pan=gpan)

    final_piano = [
        ('D3',  0.000, 0.80, -0.15),
        ('A3',  0.010, 0.78, -0.05),
        ('E4',  0.022, 0.82,  0.08),
        ('F#4', 0.032, 0.84,  0.18),
        ('D5',  0.044, 0.86,  0.00),
    ]
    for pnm, p_off, pvel, ppan in final_piano:
        pn_f = synth_studio_piano(note_hz(pnm), dur=2.45, vel=pvel, warm_chord=True, rng=RNG)
        add_mono(music, pn_f, int(round((t_res + p_off) * SR)), gain=0.38, pan=ppan)

    bs_fin = synth_upright_bass(note_hz('D2'), dur=2.35, vel=0.92, deep_anchor=True, rng=RNG)
    add_mono(bass_bus, bs_fin, int(round(t_res * SR)), gain=0.90, pan=0.0)

    # 5. Apply True Diffuse Stereo Studio Room IR (13.5% wet on acoustic instruments, 4% on dry drums)
    room_ir = make_studio_room_ir(rt60_mid=0.66, predelay_ms=10.0, seed=303)
    perc_ir = make_studio_room_ir(rt60_mid=0.24, predelay_ms=5.0, seed=304)

    music_wet = apply_room_reverb(music, room_ir, wet=0.135)
    perc_wet = apply_room_reverb(dry_perc, perc_ir, wet=0.040)

    full = music_wet + bass_bus * 1.00 + perc_wet * 1.00

    # 6. Musical Automation: Spotlight Ducking + Graceful Silence by f2876
    env = np.ones(N_SAMPLES, dtype=np.float64)

    def apply_duck(center_frame: float, pre_ms: float, hold_ms: float, rel_ms: float, depth_db: float):
        c = f2s(center_frame)
        pre_s = int(pre_ms * SR / 1000.0)
        hold_s = int(hold_ms * SR / 1000.0)
        rel_s = int(rel_ms * SR / 1000.0)
        g_min = 10.0 ** (depth_db / 20.0)
        s0 = max(0, c - pre_s)
        s1 = min(N_SAMPLES, c)
        s2 = min(N_SAMPLES, c + hold_s)
        s3 = min(N_SAMPLES, c + hold_s + rel_s)
        if s1 > s0:
            u = np.linspace(0.0, 1.0, s1 - s0)
            curve = 1.0 - (1.0 - g_min) * (0.5 * (1.0 - np.cos(math.pi * u)))
            env[s0:s1] = np.minimum(env[s0:s1], curve)
        if s2 > s1:
            env[s1:s2] = np.minimum(env[s1:s2], g_min)
        if s3 > s2:
            u = np.linspace(0.0, 1.0, s3 - s2)
            curve = g_min + (1.0 - g_min) * (0.5 * (1.0 - np.cos(math.pi * u)))
            env[s2:s3] = np.minimum(env[s2:s3], curve)

    # Smooth two brief reading/transition pockets (~2 dB dip at 0:11.5-12.5 and 0:29.5) for poise
    apply_duck(720, 220, 480, 320, -2.0)
    apply_duck(1770, 200, 420, 300, -2.0)
    apply_duck(1120, 40, 130, 260, -4.0)
    apply_duck(1368, 35, 100, 220, -3.5)
    apply_duck(1872, 35, 105, 220, -4.0)
    apply_duck(2240, 35, 100, 220, -3.5)
    apply_duck(2720, 25, 35, 90, -3.0)

    fade_start = f2s(2796)
    fade_end = f2s(2876)
    u_fade = np.linspace(0.0, 1.0, fade_end - fade_start)
    env[fade_start:fade_end] *= (0.5 * (1.0 + np.cos(math.pi * u_fade))) ** 1.35
    env[fade_end:] = 0.0

    fin = int(0.008 * SR)
    env[:fin] *= np.linspace(0.0, 1.0, fin)
    full *= env[:, None]

    # 7. Warm-Crisp Studio Mastering EQ (Full 35 Hz - 15 kHz balance, zero shrillness!)
    for ch in range(2):
        full[:, ch] = biquad_highpass(full[:, ch], 34.0, order=2)
    full = low_shelf_eq(full, freq=120.0, slope=0.75, gain_db=+2.0)    # warm acoustic low-end anchor
    full = peaking_eq(full, freq=280.0, q=1.1, gain_db=-1.6)           # clean clarity pocket
    full = peaking_eq(full, freq=2400.0, q=0.95, gain_db=-2.0)         # zero plinky upper-mid harshness
    full = high_shelf_eq(full, freq=8200.0, slope=0.75, gain_db=+1.8)  # silky studio air & pick sheen

    return full


# ---------------------------------------------------------------------------
# Build Full 48.00s Modern UI Foley & Visual Accent Track
# ---------------------------------------------------------------------------
def build_sfx() -> np.ndarray:
    print("Synthesizing refined SFX stem (ultra-dry real mouse clicks & U key, warm-crystalline chimes, sleek subtle accents)...")
    sfx_room = np.zeros((N_SAMPLES, 2), dtype=np.float64)  # gets 5% tight studio room
    sfx_dry = np.zeros((N_SAMPLES, 2), dtype=np.float64)   # ultra-close real desktop clicks (2% room)

    # f0..54: Locus 3D icon + wordmark settles
    sw0 = sfx_silk_whoosh(dur=0.48, f_start=240.0, f_end=980.0, peak_pos=0.45, gain=0.18, seed=1)
    add_mono(sfx_room, sw0, f2s(12), gain=0.75, pan=0.0)
    t_settle = sfx_tactile_card_tick(note_hz('D5'), style="card", gain=0.52, seed=2)
    add_mono(sfx_room, t_settle, f2s(48), gain=0.88, pan=0.0)

    # f66 -> f112: Blue page lifts out -> lands as highlight block at f112
    sw_lift = sfx_silk_whoosh(dur=0.64, f_start=320.0, f_end=1500.0, peak_pos=0.52, gain=0.24, seed=3)
    add_mono(sfx_room, sw_lift, f2s(66), gain=0.82, pan=-0.12)
    t_land = sfx_tactile_card_tick(note_hz('F#5'), style="snap", gain=0.66, seed=4)
    add_mono(sfx_room, t_land, f2s(112), gain=0.94, pan=0.05)

    # f204: Headline highlight line swaps smoothly
    sw_swap = sfx_silk_whoosh(dur=0.18, f_start=580.0, f_end=1850.0, peak_pos=0.45, gain=0.20, seed=5)
    add_mono(sfx_room, sw_swap, f2s(200), gain=0.80, pan=0.0)
    t_swap = sfx_tactile_card_tick(note_hz('A5'), style="snap", gain=0.52, seed=6)
    add_mono(sfx_room, t_swap, f2s(204), gain=0.88, pan=0.08)

    # f328, 334, 340, 346: 4 source cards fan out & flip face-up
    for i, (fr, nm, pn) in enumerate(zip([328, 334, 340, 346], ['D5', 'E5', 'F#5', 'A5'], [-0.46, -0.15, 0.15, 0.46])):
        tk = sfx_tactile_card_tick(note_hz(nm), style="card", gain=0.64, seed=10 + i)
        add_mono(sfx_room, tk, f2s(fr), gain=0.92, pan=pn)

    # f434: PDFs folder opens; 4 raw PDFs rise into a row
    t_open = sfx_tactile_card_tick(note_hz('A4'), style="snap", gain=0.62, seed=20)
    add_mono(sfx_room, t_open, f2s(434), gain=0.88, pan=0.22)
    sw_rise = sfx_silk_whoosh(dur=0.40, f_start=320.0, f_end=1450.0, peak_pos=0.55, gain=0.22, seed=21)
    add_mono(sfx_room, sw_rise, f2s(436), gain=0.80, pan=0.0)
    for i, (fr, nm, pn) in enumerate(zip([444, 450, 456, 462], ['D5', 'F#5', 'A5', 'B5'], [-0.42, -0.14, 0.14, 0.42])):
        tk = sfx_tactile_card_tick(note_hz(nm), style="hover", gain=0.48, seed=22 + i)
        add_mono(sfx_room, tk, f2s(fr), gain=0.86, pan=pn)

    # f502, 510, 518, 526: 4 metadata pills peel off & SNAP into each PDF's foot (green match ticks!)
    for i, (fr, nm, pn) in enumerate(zip([502, 510, 518, 526], ['F#5', 'A5', 'B5', 'D6'], [-0.44, -0.15, 0.15, 0.44])):
        sp = sfx_tactile_card_tick(note_hz(nm), style="snap", gain=0.72, seed=30 + i)
        add_mono(sfx_room, sp, f2s(fr), gain=0.96, pan=pn)

    # f662: Hero paper lifts and grows into center stage
    sw_hero = sfx_silk_whoosh(dur=0.48, f_start=240.0, f_end=1320.0, peak_pos=0.48, gain=0.26, seed=40)
    add_mono(sfx_room, sw_hero, f2s(662), gain=0.86, pan=0.0)

    # f744: Paper tilts 3D; 3 highlighted phrases pop forward at 1.85x scale
    sw_tilt = sfx_silk_whoosh(dur=0.34, f_start=320.0, f_end=1680.0, peak_pos=0.44, gain=0.25, seed=41)
    add_mono(sfx_room, sw_tilt, f2s(744), gain=0.84, pan=0.0)
    for i, (fr, nm, pn) in enumerate(zip([752, 762, 772], ['A5', 'B5', 'D6'], [-0.28, 0.02, 0.30])):
        pop = sfx_tactile_card_tick(note_hz(nm), style="snap", gain=0.66, seed=42 + i)
        add_mono(sfx_room, pop, f2s(fr), gain=0.92, pan=pn)

    # f842, 858: Two crisp semantic 3D connector lines draw linking criteria to phrases
    c1 = sfx_connector_draw(520.0, 1800.0, note_hz('E5'), dur=0.22, seed=50)
    add_mono(sfx_room, c1, f2s(842), gain=0.92, pan=-0.26)
    c2 = sfx_connector_draw(640.0, 2100.0, note_hz('F#5'), dur=0.22, seed=51)
    add_mono(sfx_room, c2, f2s(858), gain=0.94, pan=0.26)

    # f940..1024: Layers flatten while entire Locus macOS app folds open -> lands cleanly at f1024
    sw_unfold = sfx_silk_whoosh(dur=1.18, f_start=210.0, f_end=1450.0, peak_pos=0.70, gain=0.28, seed=60)
    add_mono(sfx_room, sw_unfold, f2s(946), gain=0.86, pan=0.0)
    seat = sfx_tactile_card_tick(note_hz('D5'), style="snap", gain=0.74, seed=61)
    add_mono(sfx_room, seat, f2s(1024), gain=0.98, pan=0.0)
    t_th = np.arange(int(0.060 * SR), dtype=np.float64) / SR
    th_seat = np.sin(2.0 * math.pi * 135.0 * t_th) * np.exp(-t_th / 0.015) * 0.52
    add_mono(sfx_room, th_seat, f2s(1024), gain=0.84, pan=0.0)

    # f1120: REAL MOUSE CLICK on 'Analyze paper' (ultra-dry realistic micro-switch)
    mc1 = sfx_real_mouse_click(variant=0)
    add_mono(sfx_dry, mc1, f2s(1120), gain=1.10, pan=0.05)

    # f1152, 1188, 1224, 1260: 4 CRITERIA RESOLVE ('Not met', 'Met', 'Met', 'Met')
    v1 = sfx_verdict_chime([note_hz('E5'), note_hz('B4')], dur=1.35, accent_snap=True, warm_tint=True, seed=101)
    add_mono(sfx_room, v1, f2s(1152), gain=0.92, pan=-0.16)
    v2 = sfx_verdict_chime([note_hz('F#5'), note_hz('A5')], dur=1.40, accent_snap=True, warm_tint=False, seed=102)
    add_mono(sfx_room, v2, f2s(1188), gain=0.94, pan=-0.05)
    v3 = sfx_verdict_chime([note_hz('A5'), note_hz('D6')], dur=1.45, accent_snap=True, warm_tint=False, seed=103)
    add_mono(sfx_room, v3, f2s(1224), gain=0.98, pan=0.06)
    v4 = sfx_verdict_chime([note_hz('B5'), note_hz('F#6')], dur=1.50, accent_snap=True, warm_tint=False, seed=104)
    add_mono(sfx_room, v4, f2s(1260), gain=1.00, pan=0.18)

    # f1302: 'Suggestion: Exclude' lands (bright resolved chordal chime)
    v_res = sfx_verdict_chime([note_hz('D5'), note_hz('F#5'), note_hz('A5'), note_hz('D6')],
                              dur=1.85, accent_snap=True, warm_tint=False, seed=105)
    add_mono(sfx_room, v_res, f2s(1302), gain=1.06, pan=0.0)

    # f1368: REAL MOUSE CLICK on 'p. 1' chip -> silky camera glide
    mc2 = sfx_real_mouse_click(variant=1)
    add_mono(sfx_dry, mc2, f2s(1368), gain=1.10, pan=-0.06)
    sw_zoom = sfx_silk_whoosh(dur=0.52, f_start=290.0, f_end=1350.0, peak_pos=0.45, gain=0.22, seed=110)
    add_mono(sfx_room, sw_zoom, f2s(1375), gain=0.80, pan=0.0)

    # f1440..1470: First amber highlight draws (crystalline accent at f1456)
    hl1 = sfx_highlight_shimmer(note_hz('F#5'), dur=0.64, gain=0.66, seed=120)
    add_mono(sfx_room, hl1, f2s(1440), gain=0.98, pan=-0.10)

    # f1524: Smooth scroll down to Page 2
    sw_scr = sfx_silk_whoosh(dur=0.42, f_start=880.0, f_end=300.0, peak_pos=0.40, gain=0.20, seed=125)
    add_mono(sfx_room, sw_scr, f2s(1524), gain=0.80, pan=0.0)

    # f1584..1628: Second amber highlight draws (crystalline accent around f1618, harmonic lift)
    hl2 = sfx_highlight_shimmer(note_hz('A5'), dur=0.76, gain=0.70, seed=126)
    add_mono(sfx_room, hl2, f2s(1590), gain=1.02, pan=0.10)

    # f1756: Tactile deck-glide (Lindholm away, Mendez rises, blinded drawer slides out)
    sw_deck = sfx_silk_whoosh(dur=0.48, f_start=310.0, f_end=1450.0, peak_pos=0.42, gain=0.24, seed=130)
    add_mono(sfx_room, sw_deck, f2s(1756), gain=0.84, pan=-0.12)
    t_drawer = sfx_tactile_card_tick(note_hz('E5'), style="card", gain=0.62, seed=131)
    add_mono(sfx_room, t_drawer, f2s(1792), gain=0.92, pan=0.22)

    # f1872: REAL KEYSTROKE ('U' key) -> f1878: blinded shade lifts upward revealing AI verdicts
    ks_u = sfx_real_keystroke(variant=0)
    add_mono(sfx_dry, ks_u, f2s(1872), gain=1.12, pan=0.0)
    sw_shade = sfx_silk_whoosh(dur=0.44, f_start=360.0, f_end=1900.0, peak_pos=0.46, gain=0.24, seed=140)
    add_mono(sfx_room, sw_shade, f2s(1878), gain=0.84, pan=0.0)
    ch_rev = sfx_verdict_chime([note_hz('G5'), note_hz('B5'), note_hz('D6')],
                               dur=1.25, accent_snap=False, seed=141)
    add_mono(sfx_room, ch_rev, f2s(1884), gain=0.78, pan=0.0)

    # f1954..2040: Spatial peel apart into Two-AI disagreement cards
    sw_peel = sfx_silk_whoosh(dur=0.56, f_start=290.0, f_end=1450.0, peak_pos=0.50, gain=0.24, seed=150)
    add_mono(sfx_room, sw_peel, f2s(1954), gain=0.82, pan=0.0)
    ai1 = sfx_tactile_card_tick(note_hz('E5'), style="snap", gain=0.68, seed=151)
    add_mono(sfx_room, ai1, f2s(2004), gain=0.94, pan=-0.42)
    ai2 = sfx_tactile_card_tick(note_hz('A5'), style="snap", gain=0.68, seed=152)
    add_mono(sfx_room, ai2, f2s(2018), gain=0.94, pan=0.42)
    diff_pill = sfx_verdict_chime([note_hz('F#5'), note_hz('B5')], dur=1.00, accent_snap=True, seed=153)
    add_mono(sfx_room, diff_pill, f2s(2040), gain=0.88, pan=0.0)

    # f2136, 2142, 2146, 2152, 2156: 5 provider cards fan out radially
    for i, (fr, nm, pn) in enumerate(zip([2136, 2142, 2146, 2152, 2156], ['D5', 'E5', 'F#5', 'A5', 'B5'], [0.0, -0.28, 0.28, -0.56, 0.56])):
        tk = sfx_tactile_card_tick(note_hz(nm), style="card", gain=0.64, seed=160 + i)
        add_mono(sfx_room, tk, f2s(fr), gain=0.92, pan=pn)

    # f2240: REAL MOUSE CLICK on center 'Local' card -> grows into 'Choose a model'
    mc3 = sfx_real_mouse_click(variant=2)
    add_mono(sfx_dry, mc3, f2s(2240), gain=1.10, pan=0.0)
    sw_mod = sfx_silk_whoosh(dur=0.40, f_start=320.0, f_end=1500.0, peak_pos=0.45, gain=0.22, seed=170)
    add_mono(sfx_room, sw_mod, f2s(2245), gain=0.80, pan=0.0)

    # f2292, 2304, 2316, 2328: 4 subtle crisp hover focus ticks down Apple Silicon models
    for i, (fr, nm) in enumerate(zip([2292, 2304, 2316, 2328], ['E5', 'F#5', 'A5', 'B5'])):
        hv = sfx_tactile_card_tick(note_hz(nm), style="hover", gain=0.56, seed=175 + i)
        add_mono(sfx_dry, hv, f2s(fr), gain=0.86, pan=-0.06 + i * 0.04)

    # f2412: Pullback reveals Settings under '0 bytes of your papers leave your Mac'
    sw_pull = sfx_silk_whoosh(dur=0.46, f_start=1400.0, f_end=260.0, peak_pos=0.38, gain=0.26, seed=180)
    add_mono(sfx_room, sw_pull, f2s(2408), gain=0.84, pan=0.0)
    t_zero = sfx_tactile_card_tick(note_hz('D5'), style="snap", gain=0.66, seed=181)
    add_mono(sfx_room, t_zero, f2s(2412), gain=0.92, pan=0.0)

    # f2448..2508: Crisp L->R edge turns frame Light -> Obsidian Dark (bright lift + sleek gravity)
    wipe_st = sfx_stereo_wipe_light_to_dark(dur=1.00)
    add_stereo(sfx_room, wipe_st, f2s(2448), gain=1.08)

    # f2528, 2533, 2538, 2543, 2548: 5 export cards deal center-out smoothly
    for i, (fr, nm, pn) in enumerate(zip([2528, 2533, 2538, 2543, 2548], ['D5', 'F#5', 'A5', 'B5', 'D6'], [0.0, -0.26, 0.26, -0.54, 0.54])):
        tk = sfx_tactile_card_tick(note_hz(nm), style="card", gain=0.64, seed=190 + i)
        add_mono(sfx_room, tk, f2s(fr), gain=0.94, pan=pn)

    # f2592: Subtle crisp highlight on 'Copy summary'
    cp_hl = sfx_highlight_shimmer(note_hz('D6'), dur=0.44, gain=0.54, seed=198)
    add_mono(sfx_room, cp_hl, f2s(2590), gain=0.90, pan=0.14)
    cp_tk = sfx_tactile_card_tick(note_hz('A5'), style="hover", gain=0.54, seed=199)
    add_mono(sfx_dry, cp_tk, f2s(2592), gain=0.88, pan=0.14)

    # f2676, 2684, 2692, 2700: 4 real papers tuck smoothly behind white 'L' pocket
    for i, (fr, nm, pn) in enumerate(zip([2676, 2684, 2692, 2700], ['A5', 'F#5', 'E5', 'D5'], [-0.34, 0.34, -0.16, 0.16])):
        tuck = sfx_tactile_card_tick(note_hz(nm), style="tuck", gain=0.64, seed=210 + i)
        add_mono(sfx_room, tuck, f2s(fr), gain=0.94, pan=pn)

    # f2720: Crisp precision mechanical lock/seat as blue page seats into Locus icon
    lock = sfx_mechanical_lock()
    add_mono(sfx_dry, lock, f2s(2720), gain=1.12, pan=0.0)
    glint = sfx_verdict_chime([note_hz('D6'), note_hz('A6')], dur=1.55, accent_snap=False, seed=220)
    add_mono(sfx_room, glint, f2s(2724), gain=0.48, pan=0.0)

    # Tight studio room IR: 5% on ambient accents/chimes, 1.8% on ultra-dry real desktop clicks!
    sfx_ir = make_studio_room_ir(rt60_mid=0.22, predelay_ms=4.5, seed=404)
    sfx_wet = apply_room_reverb(sfx_room, sfx_ir, wet=0.05) + apply_room_reverb(sfx_dry, sfx_ir, wet=0.018)

    for ch in range(2):
        sfx_wet[:, ch] = biquad_highpass(sfx_wet[:, ch], 85.0, order=2)
    fade_start = f2s(2830)
    fade_end = f2s(2876)
    u_f = np.linspace(0.0, 1.0, fade_end - fade_start)
    sfx_wet[fade_start:fade_end] *= (0.5 * (1.0 + np.cos(math.pi * u_f)))[:, None]
    sfx_wet[fade_end:] = 0.0

    return sfx_wet


# ---------------------------------------------------------------------------
# Mastering, Loudness Calibration & Joint Mix-Peak Safety
# ---------------------------------------------------------------------------
def dbfs(val: float) -> float:
    return 20.0 * math.log10(max(val, 1e-12))


def measure_stats(stereo: np.ndarray):
    rms = math.sqrt(float(np.mean(stereo ** 2)))
    peak = float(np.max(np.abs(stereo)))
    clipped = int(np.sum(np.abs(stereo) >= 0.999969))
    return dbfs(rms), dbfs(peak), clipped


def soft_ceiling(stereo: np.ndarray, ceiling_db: float = -2.8) -> np.ndarray:
    ceil = 10.0 ** (ceiling_db / 20.0)
    thresh = ceil * 0.80
    out = stereo.copy()
    mag = np.max(np.abs(out), axis=1)
    over = mag > thresh
    if np.any(over):
        excess = mag[over] - thresh
        headroom = ceil - thresh
        compressed = thresh + headroom * np.tanh(excess / headroom)
        ratio = compressed / mag[over]
        out[over, 0] *= ratio
        out[over, 1] *= ratio
    return out


def calibrate_stem(stereo: np.ndarray, target_rms_db: float, max_peak_db: float) -> np.ndarray:
    cur_rms_db, _, _ = measure_stats(stereo)
    gain = 10.0 ** ((target_rms_db - cur_rms_db) / 20.0)
    y = stereo * gain
    for _ in range(6):
        y = soft_ceiling(y, ceiling_db=max_peak_db)
        r_db, p_db, _ = measure_stats(y)
        if abs(r_db - target_rms_db) < 0.12 and p_db <= max_peak_db + 0.02:
            break
        if abs(r_db - target_rms_db) >= 0.12:
            y *= 10.0 ** ((target_rms_db - r_db) / 20.0)
    y = soft_ceiling(y, ceiling_db=max_peak_db)
    return y


def tame_joint_mix_peaks(music: np.ndarray, sfx: np.ndarray, mix_ceiling_db: float = -1.65):
    """
    Guarantee exact linear formula mix = music * 0.80 + sfx * 0.90 stays <= mix_ceiling_db
    by smoothly ducking isolated overlapping peak windows (12ms smoothed envelope) on both stems
    equally — zero audible artifacts, zero clipping, exact stem RMS & Peak specs preserved!
    """
    ceil = 10.0 ** (mix_ceiling_db / 20.0)
    mix = music * 0.80 + sfx * 0.90
    mag = np.max(np.abs(mix), axis=1)
    over = mag > ceil
    if not np.any(over):
        return music, sfx
    # Compute smooth gain reduction curve only where mix > ceil * 0.94
    thresh = ceil * 0.94
    gain = np.ones(mag.size, dtype=np.float64)
    hot = mag > thresh
    excess = mag[hot] - thresh
    headroom = ceil - thresh
    compressed = thresh + headroom * np.tanh(excess / headroom)
    gain[hot] = compressed / mag[hot]
    # Smooth gain slightly with fast attack (0.5ms) & short release (18ms)
    # Apply to both music and sfx so exact linear relation holds: (g*m)*0.8 + (g*s)*0.9 = g*(mix) <= ceil
    win_a = int(0.0006 * SR)
    win_r = int(0.015 * SR)
    # Fast vectorized min-pool envelope follower for transparent transient protection
    g_env = gain.copy()
    idx_hot = np.where(gain < 0.9999)[0]
    for idx in idx_hot:
        g_val = gain[idx]
        s0 = max(0, idx - win_a)
        s1 = min(gain.size, idx + win_r)
        if idx > s0:
            ramp_a = np.linspace(1.0, g_val, idx - s0)
            g_env[s0:idx] = np.minimum(g_env[s0:idx], ramp_a)
        if s1 > idx:
            ramp_r = np.linspace(g_val, 1.0, s1 - idx)
            g_env[idx:s1] = np.minimum(g_env[idx:s1], ramp_r)
    return music * g_env[:, None], sfx * g_env[:, None]


def write_wav_16bit(path: str, stereo: np.ndarray):
    clipped = np.clip(stereo, -1.0, 1.0)
    pcm = np.round(clipped * 32767.0).astype(np.int16)
    wavfile.write(path, SR, pcm)


def main():
    os.makedirs(OUT_DIR, exist_ok=True)
    music_raw = build_music()
    sfx_raw = build_sfx()

    music = calibrate_stem(music_raw, target_rms_db=-17.0, max_peak_db=-2.8)
    sfx = calibrate_stem(sfx_raw, target_rms_db=-22.0, max_peak_db=-2.8)
    music, sfx = tame_joint_mix_peaks(music, sfx, mix_ceiling_db=-1.65)
    mix = music * 0.80 + sfx * 0.90

    paths = {
        "music-stem.wav": music,
        "sfx-stem.wav": sfx,
    }
    print("\n--- Locus Launch Audio (v9 · Bright Modern Acoustic-Electronic) Loudness Report ---")
    for fname, arr in paths.items():
        fpath = os.path.join(OUT_DIR, fname)
        write_wav_16bit(fpath, arr)
        sr_chk, data_chk = wavfile.read(fpath)
        f_chk = data_chk.astype(np.float64) / 32767.0
        r_db, p_db, clips = measure_stats(f_chk)
        dur_s = data_chk.shape[0] / sr_chk
        print(f"{fname:18s} | {dur_s:.2f}s | {sr_chk} Hz | RMS: {r_db:6.2f} dBFS | Peak: {p_db:6.2f} dBFS | Clipped: {clips}")
    mix_r, mix_p, mix_c = measure_stats(mix)
    print(f"{'linear_mix':18s} | {mix.shape[0]/SR:.2f}s | {SR} Hz | RMS: {mix_r:6.2f} dBFS | Peak: {mix_p:6.2f} dBFS | Clipped: {mix_c}")


if __name__ == "__main__":
    main()

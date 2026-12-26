#!/usr/bin/env python3
"""Locus launch film, Real-Song Candidate A: warm, legato chill-house. 120 BPM, B minor / D major.

Four parts only: breathing pad + Rhodes chords, one legato bass, one drum pocket, one sung motif.
Writes songA_music.wav, songA_sfx.wav, songA_mix.wav (48 kHz / 16-bit / stereo / 48.000 s).

Tempo is a constant 120 BPM (30 frames per beat). The bar line is re-anchored only inside
drumless gaps, so the big picture cues fall on real downbeats:
  A  f0     intro, groove drops f240, drums filter out by f1060
  B  f1368  p. 1 click = downbeat; 4 bars -> one-beat breath f1848 (U key f1872)
     f1878  shade lifts = downbeat; bar 4 = f2238 (Local click f2240); stop for f2412
  C  f2514  dark wipe finished = downbeat; IV - V - I into the f2724 tonic
"""
import os

import numpy as np
from scipy import signal
from scipy.io import wavfile
from scipy.ndimage import minimum_filter1d, uniform_filter1d

SR, FPS, DUR = 48000, 60, 48.0
N = int(SR * DUR)
BEAT = 0.5
BAR = 2.0
OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "public", "audio")
os.makedirs(OUT, exist_ok=True)
rng = np.random.default_rng(1204)
T = np.arange(N) / SR


def f(frame):
    return frame / FPS


def hz(m):
    return 440.0 * 2.0 ** ((m - 69) / 12.0)


def tt(d):
    return np.arange(int(round(d * SR))) / SR


def dbg(d):
    return 10 ** (d / 20)


# ------------------------------------------------------------------ DSP
def filt(x, kind, fc, order=2):
    return signal.sosfilt(signal.butter(order, fc, btype=kind, fs=SR, output="sos"), x, axis=0)


def shelf_or_peak(x, kind, fc, gain_db, q=0.8):
    A = 10 ** (gain_db / 40)
    w = 2 * np.pi * fc / SR
    c, s = np.cos(w), np.sin(w)
    if kind == "peak":
        al = s / (2 * q)
        b = [1 + al * A, -2 * c, 1 - al * A]
        a = [1 + al / A, -2 * c, 1 - al / A]
    else:
        r = 2 * np.sqrt(A) * s / 2 * np.sqrt(2)
        k = 1 if kind == "high" else -1
        b = [A * ((A + 1) + k * (A - 1) * c + r), -2 * k * A * ((A - 1) + k * (A + 1) * c),
             A * ((A + 1) + k * (A - 1) * c - r)]
        a = [(A + 1) - k * (A - 1) * c + r, 2 * k * ((A - 1) - k * (A + 1) * c),
             (A + 1) - k * (A - 1) * c - r]
    b, a = np.array(b) / a[0], np.array(a) / a[0]
    return signal.lfilter(b, a, x, axis=0)


def swept_lp(x, cutoff, q=0.8, poles=4, block=64):
    """Analog-style low-pass whose cutoff follows `cutoff` (per sample), state carried."""
    mono = x.ndim == 1
    x = x[:, None] if mono else x
    ns = poles // 2
    qs = [q] if ns == 1 else [0.541, q * 1.3]
    zi = np.zeros((ns, 2, x.shape[1]))
    y = np.empty_like(x)
    for i in range(0, len(x), block):
        w = 2 * np.pi * min(float(cutoff[i]), 20000) / SR
        c, s = np.cos(w), np.sin(w)
        rows = []
        for qq in qs:
            al = s / (2 * qq)
            a0 = 1 + al
            rows.append([(1 - c) / 2 / a0, (1 - c) / a0, (1 - c) / 2 / a0,
                         1, -2 * c / a0, (1 - al) / a0])
        y[i:i + block], zi = signal.sosfilt(np.array(rows), x[i:i + block], axis=0, zi=zi)
    return y[:, 0] if mono else y


def curve(points, log=False):
    ts, vs = zip(*points)
    if log:
        return np.exp(np.interp(T, ts, np.log(vs)))
    return np.interp(T, ts, vs)


def fcurve(points, log=False):
    return curve([(f(a), b) for a, b in points], log)


def edges(x, a=0.001, r=0.01):
    na, nr = max(1, int(a * SR)), max(1, int(r * SR))
    e = np.ones(len(x))
    e[:na] *= 0.5 - 0.5 * np.cos(np.pi * np.arange(na) / na)
    e[-nr:] *= 0.5 + 0.5 * np.cos(np.pi * (np.arange(nr) + 1) / nr)
    return x * (e if x.ndim == 1 else e[:, None])


def place(bus, x, t, gain=1.0, pan=0.0):
    i = int(round(t * SR))
    if i < 0:
        x, i = x[-i:], 0
    n = min(len(x), len(bus) - i)
    if n <= 0:
        return
    th = (pan + 1) * np.pi / 4
    g = np.array([np.cos(th), np.sin(th)]) * np.sqrt(2)
    bus[i:i + n] += (x[:n, None] if x.ndim == 1 else x[:n]) * gain * g


def saw(freq):
    """Band-limited saw from a per-sample frequency array."""
    dt = freq / SR
    p = (rng.random() + np.cumsum(dt)) % 1.0
    y = 2 * p - 1
    m = p < dt
    u = p[m] / dt[m]
    y[m] -= 2 * u - u * u - 1
    m = p > 1 - dt
    u = (p[m] - 1) / dt[m]
    y[m] -= u * u + 2 * u + 1
    return y


def make_ir(rts, length, pre, build=0.012, hp=180):
    """Smooth stereo plate: each band has its own decay, so highs die first like a real room."""
    n = int(length * SR)
    t = np.arange(n) / SR
    ir = np.zeros((n + int(pre * SR), 2))
    for (lo, hi, rt, amp) in rts:
        for c in range(2):
            x = filt(rng.standard_normal(n), "bandpass", [lo, hi]) * 10 ** (-3 * t / rt)
            ir[int(pre * SR):, c] += amp * x
    ir[int(pre * SR):] *= (1 - np.exp(-t / build))[:, None]
    ir = filt(ir, "highpass", hp)
    return ir / np.sqrt(np.sum(ir ** 2, axis=0))


def conv(x, ir):
    return np.stack([signal.fftconvolve(x[:, c], ir[:, c])[:len(x)] for c in range(2)], axis=1)


def delay_taps(x, time, fb, n=6, lp=2600, hp=350):
    """Ping-pong tape echo: every repeat is darker and hops sides."""
    out = np.zeros_like(x)
    y = x.mean(axis=1)
    d = int(time * SR)
    for k in range(1, n + 1):
        y = filt(filt(y, "lowpass", lp, 1), "highpass", hp, 1) * (1 if k == 1 else fb)
        if k * d >= N:
            break
        p = 0.75 if k % 2 else -0.75
        th = (p + 1) * np.pi / 4
        out[k * d:, 0] += y[:N - k * d] * np.cos(th)
        out[k * d:, 1] += y[:N - k * d] * np.sin(th)
    return out


def chorus(x, depth=0.0016, base=0.011, rate=0.42, mix=0.35):
    out = x.copy()
    idx = np.arange(len(x))
    for c in range(2):
        d = (base + depth * np.sin(2 * np.pi * rate * T[:len(x)] + c * np.pi / 2)) * SR
        out[:, c] = (1 - 0.3 * mix) * x[:, c] + mix * np.interp(idx - d, idx, x[:, c], left=0)
    return out


# ------------------------------------------------------------------ instruments
def rhodes(midi, dur, vel=0.7, release=0.28):
    """Electric piano: a decaying tine read through an offset pickup, so hard/early = bark,
    soft/late = nearly pure tone. That changing colour is what makes it sound played."""
    fr = hz(midi)
    t = tt(dur + release)
    tau = 2.6 * (60 / midi) ** 1.6
    amp = vel * (0.72 * np.exp(-t / tau) + 0.28 * np.exp(-t / 0.28))
    wob = 1 + 0.00035 * np.sin(2 * np.pi * 0.8 * t + rng.random() * 6)
    ph = 2 * np.pi * np.cumsum(fr * wob) / SR
    x = amp * np.sin(ph)
    x += 0.055 * vel ** 1.7 * np.sin(ph * 6.27) * np.exp(-t / 0.11)
    x += 0.022 * vel ** 2 * np.sin(ph * 14.1) * np.exp(-t / 0.03)
    off = 0.42
    y = (x * 2.1 + off) / np.sqrt(1 + (x * 2.1 + off) ** 2)
    y -= off / np.sqrt(1 + off ** 2)
    y = y + 0.35 * x
    thump = np.sin(2 * np.pi * 118 * t) * np.exp(-t / 0.012) * 0.05 * vel
    env = np.ones(len(t))
    k = int(dur * SR)
    env[k:] = np.exp(-np.arange(len(t) - k) / SR / (release / 4))
    return edges((y + thump) * env, 0.0025, 0.02)


def lead(midi, dur, vel=0.7, prev=None):
    """Motif voice: felt-soft Rhodes with a quiet breathy sine underneath that holds the note."""
    release = 0.45
    e = rhodes(midi, dur + 0.15, vel, release - 0.15)
    t = tt(dur + release)
    fr = np.full(len(t), hz(midi))
    if prev is not None:
        fr = hz(midi) * 2 ** ((prev - midi) / 12 * np.exp(-t / 0.018))
    vib = 1 + 0.0032 * np.sin(2 * np.pi * 4.9 * t) * np.clip((t - 0.35) / 0.4, 0, 1)
    ph = 2 * np.pi * np.cumsum(fr * vib) / SR
    s = np.sin(ph) + 0.20 * np.sin(2 * ph) + 0.09 * np.sin(3 * ph)
    env = (1 - np.exp(-t / 0.035)) * (0.6 + 0.4 * np.exp(-t / 0.7))
    k = int(dur * SR)
    env[k:] *= np.exp(-np.arange(len(t) - k) / SR / 0.11)
    s = edges(s * env * vel * 0.34, 0.002, 0.03)
    n = min(len(e), len(s))
    return e[:n] + s[:n]


def pad_note(midi, dur, attack, release):
    """Prophet-style voice: two drifting saws per side plus a triangle/sine core."""
    t = tt(dur + release)
    env = np.minimum(1, t / attack)
    env = np.sin(env * np.pi / 2) ** 1.5
    k = int(dur * SR)
    env[k:] *= np.cos(np.pi / 2 * np.arange(len(t) - k) / (len(t) - k)) ** 1.6
    out = np.zeros((len(t), 2))
    for c in range(2):
        for cents in ((-8.5, 2.5) if c == 0 else (8.0, -3.0)):
            r, p = rng.uniform(0.11, 0.31), rng.random() * 6.28
            drift = 2.2 * np.sin(2 * np.pi * r * t + p)
            out[:, c] += 0.46 * saw(hz(midi) * 2 ** ((cents + drift) / 1200))
    ph = 2 * np.pi * hz(midi) * t + rng.random() * 6.28
    core = 0.26 * np.sin(ph) - 0.05 * np.sin(3 * ph) + 0.02 * np.sin(5 * ph)
    return (out + core[:, None]) * env[:, None]


def kick():
    t = tt(0.42)
    fr = 49.5 + 62 * np.exp(-t / 0.028) + 230 * np.exp(-t / 0.0055)
    x = np.sin(2 * np.pi * np.cumsum(fr) / SR) * np.where(t < 0.05, 1, np.exp(-(t - 0.05) / 0.088))
    x = np.tanh(1.7 * x) / np.tanh(1.7)
    x = filt(x, "lowpass", 5200)
    cl = filt(rng.standard_normal(len(t)), "bandpass", [1800, 6000]) * np.exp(-t / 0.0022)
    return edges(x + 0.15 * cl, 0.0006, 0.06)


def clap(seed):
    """Layered clap: three hand flams, a dry snare/rim body, decorrelated stereo tail."""
    r = np.random.default_rng(seed)
    t = tt(0.34)
    out = np.zeros((len(t), 2))
    common = r.standard_normal(len(t))
    for c in range(2):
        n = 0.75 * common + 0.65 * r.standard_normal(len(t))
        n = filt(filt(n, "bandpass", [950, 7200]), "lowpass", 9500, 1)
        n = n + 0.7 * shelf_or_peak(n, "peak", 1500, 5, 1.2)
        env = np.zeros(len(t))
        for off, a in ((0, 0.55), (0.0095 + 0.0008 * c, 0.65), (0.0195, 1.0)):
            i = int(off * SR)
            env[i:] = np.maximum(env[i:], a * np.exp(-t[:len(t) - i] / (0.0055 if off < 0.019 else 0.052)))
        out[:, c] = n * env
    body = np.sin(2 * np.pi * (182 * t + 1.1 * (1 - np.exp(-t / 0.012)))) * np.exp(-t / 0.045)
    rim = (np.sin(2 * np.pi * 1690 * t) + 0.5 * np.sin(2 * np.pi * 2410 * t)) * np.exp(-t / 0.006)
    d = int(0.0195 * SR)
    core = np.zeros(len(t))
    core[d:] = (0.75 * body + 0.28 * rim)[:len(t) - d]
    return edges(out * 0.62 + core[:, None] * 0.55, 0.0006, 0.06)


def hat(decay, seed):
    r = np.random.default_rng(seed)
    t = tt(decay * 7)
    metal = sum(signal.square(2 * np.pi * fr * t + r.random() * 6)
                for fr in (2051, 3069, 3661, 5219, 5401, 7993))
    n = 0.11 * metal + 0.62 * r.standard_normal(len(t))
    x = filt(filt(n, "highpass", 7000, 4), "lowpass", 14500)
    return edges(x * np.exp(-t / decay), 0.0008, decay)


def shaker(seed):
    r = np.random.default_rng(seed)
    t = tt(0.12)
    x = filt(r.standard_normal(len(t)), "bandpass", [4800, 10500])
    env = np.minimum(1, t / 0.016) ** 1.4 * np.exp(-np.maximum(0, t - 0.016) / 0.022)
    return edges(x * env, 0.002, 0.03)


def conga(fr):
    t = tt(0.24)
    ph = 2 * np.pi * np.cumsum(fr * (1 + 0.16 * np.exp(-t / 0.012))) / SR
    x = np.sin(ph) * np.exp(-t / 0.055) + 0.25 * np.sin(1.58 * ph) * np.exp(-t / 0.02)
    return edges(x, 0.0015, 0.05)


# ------------------------------------------------------------------ harmony
#          root, voicing (top voice sings C# - B - A - B)
Bm9 = (35, [57, 61, 62, 66, 73])
Gma9 = (31, [57, 59, 62, 66, 71])
Dma9 = (38, [57, 61, 64, 66, 69])
A69 = (33, [57, 59, 61, 64, 71])

# (start frame, end frame, chord)
SONG = [
    (0, 120, Gma9), (120, 240, A69),
    (240, 360, Bm9), (360, 480, Gma9), (480, 600, Dma9), (600, 720, A69),
    (720, 840, Bm9), (840, 960, Gma9), (960, 1072, Dma9),
    (1072, 1302, Gma9), (1302, 1362, Dma9),
    (1368, 1488, Bm9), (1488, 1608, Gma9), (1608, 1728, Dma9), (1728, 1872, A69),
    (1878, 1998, Gma9), (1998, 2118, Dma9), (2118, 2238, A69), (2238, 2358, Bm9),
    (2358, 2400, Gma9),
    (2414, 2514, Dma9),
    (2514, 2634, Gma9), (2634, 2724, A69),
]

pad, keys, mel, low = (np.zeros((N, 2)) for _ in range(4))
drm, clp, hats, perc = (np.zeros((N, 2)) for _ in range(4))

for a, b, (root, v) in SONG:
    d = f(b - a)
    airy = 1062 <= a < 1368 or a == 2414
    atk = 0.9 if a == 0 else (0.55 if airy else 0.075)
    rel = 0.16 if b in (2400, 1362) else (0.75 if airy else 0.42)
    for i, m in enumerate(v):
        place(pad, pad_note(m, d, atk, rel), f(a), 0.20 * (1.0 if i < 4 else 0.8), 0)
    if a >= 1062:                       # choruses and breakdowns gain an octave of air
        for m in v[2:4]:
            place(pad, pad_note(m + 12, d, max(atk, 0.25), rel), f(a), 0.05 if not airy else 0.075)

# Rhodes: one rolled chord per bar, one soft answer on the "and" of 3, pedal held throughout
for a, b, (root, v) in SONG:
    if a == 2414:
        continue
    d = f(b - a)
    low_v = [root + 12 if root > 33 else root + 19] + v
    hits = [(0.0, d, 0.60)]
    if d >= 1.9 and a >= 240 and a != 1072:
        hits = [(0.0, 2.5 * BEAT, 0.62), (2.5 * BEAT + 0.006, d - 2.5 * BEAT, 0.43)]
    for t0, dd, vel in hits:
        for i, m in enumerate(low_v if t0 == 0 else v[1:]):
            strum = i * rng.uniform(0.006, 0.011) * (2.2 if a in (0, 1072, 1302) else 1)
            place(keys, rhodes(m, dd - strum, vel * rng.uniform(0.88, 1.06) * (1.1 if i == 5 else 1), 0.35),
                  f(a) + t0 + strum, 0.115, -0.35 + 0.14 * i)

# ------------------------------------------------------------------ motif (beats from phrase start)
HOOK = [  # F#..E-D | (rest) B-D-E | (rest) F#-A | F#-E
    (1.5, 78, 0.95, .66), (2.5, 76, 0.5, .52), (3.0, 74, 2.2, .62),
    (6.5, 71, 0.5, .50), (7.0, 74, 0.5, .56), (7.5, 76, 2.3, .66),
    (10.5, 78, 0.95, .62), (11.5, 81, 2.0, .70),
    (13.5, 78, 0.5, .52), (14.0, 76, 1.8, .60),
]
phrases = []


def sing(start, notes, gain=1.0):
    prev, end = None, -9
    for b, m, d, v in notes:
        glide_from = prev if prev is not None and b - end < 0.12 else None
        t = f(start) + b * BEAT + rng.uniform(0.0, 0.009)
        place(mel, lead(m, d * BEAT, v * rng.uniform(0.95, 1.05), glide_from), t, 0.30 * gain, 0.06)
        prev, end = m, b + d


sing(120, [(1.5, 73, 0.95, .42), (2.5, 74, 0.5, .42), (3.0, 76, 1.0, .5)], 0.7)     # intro pickup
sing(240, HOOK)
sing(720, HOOK[:6])                                                               # rests over f1024+
sing(1368, HOOK)
sing(1878, HOOK[:8] + [(13.5, 78, 0.5, .52), (14.0, 74, 1.7, .62)])
sing(2514, [(1.5, 78, 0.95, .66), (2.5, 76, 0.5, .54), (3.0, 74, 1.4, .62),
            (4.5, 76, 1.0, .60), (5.5, 73, 1.5, .56)])

# ------------------------------------------------------------------ bass: one voice, glides, never stops
bass_notes = []
APPROACH = {35: 33, 31: 33, 38: 35, 33: 33}


def bass_bar(a, beats, root, walk=True):
    bass_notes.append((f(a), 2.42 * BEAT, root, 1.0))
    if beats >= 4:
        bass_notes.append((f(a) + 2.5 * BEAT, (0.96 if walk else 1.46) * BEAT, root, 0.82))
        if walk:
            bass_notes.append((f(a) + 3.5 * BEAT, 0.49 * BEAT, APPROACH[root], 0.74))


bass_notes.append((f(120), 3.4 * BEAT, 33, 0.55))        # intro swell on A
bass_notes.append((f(120) + 3.5 * BEAT, 0.45 * BEAT, 33, 0.5))
for a, b, (root, v) in SONG:
    if 240 <= a < 960 or 1368 <= a < 1728 or 1878 <= a < 2358 or a == 2514:
        bass_bar(a, 4, root, walk=((a // 120) % 2 == 1))
bass_notes += [(f(960), f(100), 38, 0.95),
               (f(1728), 4 * BEAT, 33, 1.0),
               (f(2358), f(38), 31, 1.0),
               (f(2412), f(96), 26, 1.05),               # 0 bytes: the deep one
               (f(2634), f(86), 33, 0.95)]
bass_notes.sort()

bf = np.zeros(N)
ba = np.zeros(N)
bcut = np.full(N, 240.0)
cur = 33
for i, (t0, d, m, v) in enumerate(bass_notes):
    i0 = int(t0 * SR)
    i1 = int(bass_notes[i + 1][0] * SR) if i + 1 < len(bass_notes) else N
    t = np.arange(i1 - i0) / SR
    bf[i0:i1] = m
    slow = 0.35 if t0 == f(120) else 0.007
    e = (1 - np.exp(-t / slow)) * (0.80 + 0.20 * np.exp(-t / 0.35))
    if m == 26:
        e = (1 - np.exp(-t / 0.006)) * (0.35 + 0.65 * np.exp(-t / 0.9))
    e *= np.where(t < d, 1, np.exp(-(t - d) / 0.022))
    ba[i0:i1] = e * v
    bcut[i0:i1] = 250 + 420 * v * np.exp(-t / 0.16)
bf[:int(bass_notes[0][0] * SR)] = 33
a1 = np.exp(-1 / (0.024 * SR))
bf = signal.lfilter([1 - a1], [1, -a1], bf, zi=[a1 * bf[0]])[0]     # portamento
ba = signal.lfilter([1 - np.exp(-1 / (0.003 * SR))], [1, -np.exp(-1 / (0.003 * SR))], ba)
fr = hz(bf)
ph = 2 * np.pi * np.cumsum(fr) / SR
osc = 0.62 * saw(fr) + 0.30 * saw(fr * 1.0035) + 0.25 * np.sin(2 * ph)
osc = swept_lp(osc, bcut, q=0.85)
bass = np.tanh(1.35 * (0.62 * osc + 0.62 * np.sin(ph)) * ba) / 1.1
bass += 0.24 * filt(np.tanh(3.0 * bass) - bass, "bandpass", [120, 900], 1)       # speaks on laptops
bass = filt(bass, "lowpass", 1400)
low += bass[:, None] * 0.66

# ------------------------------------------------------------------ drums
KICK = kick()
CLAPS = [clap(10 + i) for i in range(4)]
CH = [hat(0.020 + 0.002 * i, 40 + i) for i in range(6)]
OH = [hat(0.075, 60 + i) for i in range(3)]
SH = [shaker(80 + i) for i in range(6)]
SWING = 0.010
kicks = []                       # (time, side-chain depth)
HATV = [.34, 0, 1.0, .26, .30, 0, .92, .36, .36, .16, 1.0, .22, .30, 0, .90, .42]
SHKV = [.55, .22, .85, .30, .50, .25, .90, .34, .55, .20, .85, .32, .48, .28, .92, .40]


def groove(a, beats, lv, last=None):
    """lv: kick, clap, hat, shaker, open hat, perc levels."""
    k, c, h, s, o, p = lv
    for step in range(int(round(beats * 4))):
        t = f(a) + step * BEAT / 4
        if last is not None and t >= f(last) - 1e-6:
            break
        q = step % 16
        late = SWING if step % 2 else 0.0
        jit = rng.uniform(-0.0025, 0.0035)
        hv = rng.uniform(0.86, 1.08)
        if step % 4 == 0 and k:
            place(drm, KICK, t, 0.66 * k * (1.0 if q in (0, 8) else 0.95))
            kicks.append((t, 1.0))
        if q in (4, 12) and c:
            place(clp, CLAPS[(step // 8) % 4], t - 0.0165, 0.235 * c * (1 if q == 4 else 1.05))
        if h and HATV[q]:
            place(hats, CH[step % 6], t + late + jit, 0.150 * h * HATV[q] * hv, 0.22)
        if o and q % 4 == 2:
            place(hats, OH[(step // 4) % 3], t + jit * 0.5, 0.075 * o * hv, -0.18)
        if s:
            place(perc, SH[step % 6], t + late + 0.002 + jit, 0.115 * s * SHKV[q] * hv, -0.42)
        if p:
            for qq, tone, g, pn in ((3, 311, .55, .4), (6, 233, .8, .3), (11, 311, .5, .45), (14, 233, .6, .3)):
                if q == qq and (step // 16 % 2 == 0 or qq in (6, 11)):
                    place(perc, conga(tone * (0.944 if qq in (6, 14) else 1)), t + late + jit, 0.075 * p * g, pn)


# intro: hats lean in over the last bar, chords already breathing to a silent kick
for i in range(4, 8):
    kicks.append((f(30 * i), 0.55 + 0.1 * (i - 4)))
groove(120, 4, (0, 0, 0.42, 0.45, 0, 0), last=232)
groove(240, 16, (1, 1, 1, 0.65, 0, 0))
groove(720, 11.4, (1, 1, 1, 0.95, 0.75, 0.8), last=1056)
groove(1368, 16, (1, 1, 1, 1, 1, 1))
groove(1878, 16, (1, 1, 1, 1.05, 1.1, 1), last=2358)
groove(2358, 1.5, (1, 0, 1, 0.8, 1, 0), last=2400)
groove(2514, 5.4, (1, 1, 1, 1, 1.1, 1), last=2676)
# clap pickups into the two lifts
place(clp, CLAPS[1], f(708) - 0.0165 + SWING, 0.10)
place(clp, CLAPS[2], f(2220 + 7.5) - 0.0165 + SWING, 0.09)

# the drums leave through a closing filter instead of just stopping
drum_cut = fcurve([(0, 18000), (112, 18000), (113, 2500), (240, 9000), (241, 18000), (1010, 18000),
                   (1062, 260), (1200, 260), (1240, 18000), (2880, 18000)], log=True)
drum_fade = fcurve([(0, 1), (1024, 1), (1066, 0), (1200, 0), (1240, 1), (2880, 1)])
fi0, fi1 = int(f(980) * SR), int(f(1240) * SR)

# ------------------------------------------------------------------ side-chain
pump = np.zeros(N)
sc = tt(0.20)
atk = np.minimum(1, sc / 0.006)
shape = atk * np.where(sc < 0.02, 1, 0.5 + 0.5 * np.cos(np.pi * np.clip((sc - 0.02) / 0.135, 0, 1)))
for t0, g in kicks:
    i = max(0, int((t0 - 0.003) * SR))
    n = min(len(shape), N - i)
    pump[i:i + n] = np.maximum(pump[i:i + n], g * shape[:n])


def duck(x, depth_db):
    return x * dbg(-depth_db * pump)[:, None]


# ------------------------------------------------------------------ tone + space
pad_cut = fcurve([(0, 420), (110, 900), (238, 2300), (240, 2300), (600, 2700), (960, 3100), (1072, 1900),
                  (1302, 3600), (1362, 3900), (1368, 3500), (1848, 3900), (2358, 4400), (2400, 3000),
                  (2412, 420), (2448, 520), (2508, 4800), (2676, 4800), (2724, 4200), (2880, 900)], log=True)
for a, b, ch in SONG:                    # each chord blooms a little as it is played
    i0 = int(f(a) * SR)
    t = np.arange(min(N - i0, int(1.5 * SR))) / SR
    if a not in (0, 2414):
        pad_cut[i0:i0 + len(t)] *= 1 + 0.22 * np.exp(-t / 0.45) * (1 - np.exp(-t / 0.03))

# final tonic: everything the song has been leaning towards
TF = f(2724)
for i, m in enumerate([50, 57, 61, 64, 66, 69]):
    place(pad, pad_note(m, 1.25, 0.05, 1.25), TF, 0.20)
for i, m in enumerate([38, 50, 57, 61, 64, 66, 74, 78]):
    place(keys, rhodes(m, 2.2, 0.60 if m != 74 else 0.72, 0.33), TF + 0.016 * i, 0.135, -0.35 + 0.1 * i)
te = tt(f(2876) - TF)
sub = np.sin(2 * np.pi * hz(38) * te) + 0.25 * np.sin(2 * np.pi * hz(50) * te)
place(low, edges(np.tanh(1.2 * sub * np.exp(-te / 0.75)), 0.008, 0.3), TF, 0.25)
place(drm, KICK, TF, 0.40)

pad = swept_lp(filt(pad, "highpass", 130), pad_cut, q=0.85)
pad_lvl = fcurve([(0, 1.55), (120, 1.35), (240, 1), (1040, 1), (1100, 1.25), (1302, 1.25), (1362, 1.1),
                  (1368, 1), (2400, 1), (2412, 1.6), (2460, 1.35), (2508, 1.1), (2514, 1), (2880, 1)])
pad *= pad_lvl[:, None]
keys_cut = fcurve([(0, 1100), (238, 3800), (240, 3800), (1368, 4800), (2880, 5200)], log=True)
trem = 0.10 * np.sin(2 * np.pi * 2.0 * T)            # suitcase stereo tremolo, in tempo
keys = swept_lp(chorus(filt(keys, "highpass", 110)), keys_cut, poles=2)
keys *= np.stack([1 + trem, 1 - trem], axis=1)
mel = filt(chorus(mel, mix=0.22), "lowpass", 6500, 1)

hall = make_ir([(150, 600, 1.7, 1.0), (600, 2500, 2.0, 0.85), (2500, 8000, 1.1, 0.40)], 2.4, 0.022, hp=220)
room = make_ir([(300, 1500, 0.45, 0.8), (1500, 9000, 0.38, 0.8)], 0.55, 0.007, 0.004, 350)

echo = delay_taps(mel, 0.375, 0.42)
send = 0.55 * pad + 0.8 * keys + 1.1 * mel + 0.7 * echo
send *= fcurve([(0, 1.3), (240, 1), (1040, 1), (1072, 1.7), (1355, 1.6), (1368, 1), (2400, 1.1),
                (2514, 1), (2700, 1.2), (2880, 1.2)])[:, None]
wet = conv(send, hall)

# reversed chord swells breathe into the drops, then leave a tiny hole for the hit
for end, ch, length, g in ((238, A69, 1.6, .8), (1361, A69, 1.1, 1.0), (2511, Dma9, 1.1, .9)):
    src = np.zeros((int((length + 0.6) * SR), 2))
    for i, m in enumerate(ch[1]):
        place(src, rhodes(m + 12, 0.35, 0.6), 0, 0.12, -0.5 + 0.25 * i)
    r = np.stack([signal.fftconvolve(src[:, c], hall[:, c])[:int(length * SR)] for c in range(2)], axis=1)
    place(wet, edges(r[::-1], 0.3, 0.012), f(end) - length, g * 1.3)

tonal = (duck(0.56 * pad, 4.5) + duck(1.35 * keys, 3.2) + duck(0.74 * mel + 0.38 * echo, 1.8)
         + duck(0.15 * wet, 4.5))
low = duck(low, 7.0)

clp, hats, perc = 1.7 * clp, 3.0 * hats, 2.3 * perc
clp_wet = clp + 0.20 * conv(clp, room) + 0.04 * conv(clp, hall)
top = clp_wet + hats + perc + 0.08 * conv(perc + 0.4 * hats, room)
top *= dbg(-1.6 * pump)[:, None]
drums = np.tanh(1.15 * (drm + top)) / 1.15
seg = swept_lp(drums[fi0:fi1], drum_cut[fi0:fi1], q=0.8)
xf = np.clip(np.arange(fi1 - fi0) / (0.25 * SR), 0, 1)[:, None]
drums[fi0:fi1] = drums[fi0:fi1] * (1 - xf) + seg * xf
drums *= drum_fade[:, None]
# re-open cleanly: nothing sounds between f1066 and f1240, so the state reset is silent

# a soft open cymbal wash marks the section changes, tucked far back
for fr0, g in ((240, .8), (1368, 1.0), (1878, .8), (2514, 1.0)):
    t = tt(1.5)
    w = np.stack([filt(rng.standard_normal(len(t)), "bandpass", [4500, 11000]) for _ in range(2)], 1)
    place(drums, edges(w * np.exp(-t / 0.36)[:, None], 0.004, 0.3), f(fr0), 0.050 * g)

mid = tonal.mean(axis=1)
side = filt((tonal[:, 0] - tonal[:, 1]) / 2, "highpass", 220, 1) * 1.25
tonal = np.stack([mid + side, mid - side], axis=1)
tonal = shelf_or_peak(tonal, "peak", 330, -3.5, 0.7)        # keep the low-mids from clouding
tonal = shelf_or_peak(tonal, "peak", 1900, 3.5, 0.6)
tonal = shelf_or_peak(tonal, "high", 3200, 3.0)
tonal *= dbg(fcurve([(0, 2.0), (236, 1.0), (240, 0), (1056, 0), (1090, 3.2), (1358, 3.2), (1366, 0), (1848, 0),
                     (1856, 2), (1874, 2), (1878, 0), (2440, 0), (2500, 1.5), (2514, 0), (2880, 0)]))[:, None]

MUSIC_PARTS = {"tonal": tonal * 1.0, "bass": low, "drums": drums}
music = sum(MUSIC_PARTS.values())
music = shelf_or_peak(music, "low", 62, -2.0)

# the mix leans back a hair for each real input event so it reads as part of the record
auto = np.ones(N)
for frame, db_, hold in ((1120, 5, .10), (1368, 2.5, .06), (1872, 5, .06), (2240, 2.5, .08), (2720, 3, .02)):
    auto *= dbg(-db_ * fcurve([(0, 0), (frame - 4, 0), (frame - 0.5, 1), (frame + hold * 60, 1),
                               (frame + hold * 60 + 10, 0), (2880, 0)]))
music *= auto[:, None]


# ================================================================== SFX
def mouse_click(variant=0):
    """Two-stage desktop micro-switch (same model as the approved click in the shipping film)."""
    r = np.random.default_rng(7100 + variant * 41)
    rel = (0.036, 0.041, 0.034)[variant]
    shift = (1.0, 1.04, 0.97)[variant]
    out = np.zeros(int(0.095 * SR))

    def stage(up):
        t = tt(0.015)
        p = shift * (1.18 if up else 1.0)
        n = filt(r.standard_normal(len(t)), "bandpass", [2700 * p, 9200 * min(1.18, p)])
        n *= np.exp(-t / (0.00048 if up else 0.00065)) * (1 - np.exp(-t / 0.00005))
        b = (0.70 * np.sin(2 * np.pi * 1450 * p * t) * np.exp(-t / 0.0014)
             + 0.72 * np.sin(2 * np.pi * 3580 * p * t + 0.4) * np.exp(-t / 0.00095)
             + 0.38 * np.sin(2 * np.pi * 6400 * p * t + 1.1) * np.exp(-t / 0.00055))
        thud = 0 if up else 0.30 * np.sin(2 * np.pi * 320 * t) * np.exp(-t / 0.003)
        x = 1.55 * n + 0.58 * b + thud
        x[1] += 0.40 if up else 0.72
        x[2] -= 0.24 if up else 0.44
        return x

    d, u = stage(False), 0.52 * stage(True)
    out[:len(d)] += d
    i = int(rel * SR)
    out[i:i + len(u)] += u
    out = filt(out, "highpass", 180)
    return out / np.max(np.abs(out))


def keystroke():
    """Laptop U key: fingertip contact, low bottom-out thock, upstroke."""
    r = np.random.default_rng(8200)
    out = np.zeros(int(0.13 * SR))
    t = tt(0.012)
    out[:len(t)] += filt(r.standard_normal(len(t)), "bandpass", [2200, 7200]) * np.exp(-t / 0.001) * 0.68
    t, i = tt(0.026), int(0.0025 * SR)
    th = (np.sin(2 * np.pi * 395 * t) * np.exp(-t / 0.0056)
          + 0.78 * np.sin(2 * np.pi * 1120 * t + 0.5) * np.exp(-t / 0.0032)
          + 0.42 * np.sin(2 * np.pi * 2780 * t + 1.0) * np.exp(-t / 0.0015))
    n = filt(r.standard_normal(len(t)), "bandpass", [580, 3100]) * np.exp(-t / 0.0025)
    out[i:i + len(t)] += 0.78 * th + 0.58 * n
    t, i = tt(0.015), int(0.066 * SR)
    u = (filt(r.standard_normal(len(t)), "bandpass", [2600, 7600]) * np.exp(-t / 0.001) * 0.58
         + 0.48 * np.sin(2 * np.pi * 1520 * t) * np.exp(-t / 0.002))
    out[i:i + len(t)] += 0.45 * u
    out = filt(out, "highpass", 130)
    return out / np.max(np.abs(out))


def chime(notes, dur=2.4, soft=1.0, spread=0.012):
    """Rosewood mallet on a glass bar: woody knock, warm fundamental, slow glassy ring."""
    out = np.zeros((int(dur * SR), 2))
    for i, m in enumerate(notes):
        t = tt(dur - i * spread)
        fr0 = hz(m)
        x = (np.sin(2 * np.pi * fr0 * t) * (0.7 * np.exp(-t / 0.85) + 0.3 * np.exp(-t / 0.12))
             + 0.20 * np.sin(2 * np.pi * fr0 * 2.003 * t) * np.exp(-t / 0.26)
             + 0.13 * soft * np.sin(2 * np.pi * fr0 * 3.93 * t) * np.exp(-t / 0.055)
             + 0.05 * soft * np.sin(2 * np.pi * fr0 * 6.1 * t) * np.exp(-t / 0.02))
        x *= 1 - np.exp(-t / 0.0014)
        kn = np.sin(2 * np.pi * 410 * t) * np.exp(-t / 0.007) * (0.25 if i == 0 else 0)
        place(out, edges(x + kn, 0.0006, 0.35), i * spread, 1 / (1 + 0.22 * i), (-0.22, 0.22, -0.1, 0.1)[i % 4])
    return out / np.max(np.abs(out))


def wood(m, decay=0.026, noise=0.5, seed=0):
    """Small dry card/drawer contact: mostly wood, only a hint of pitch."""
    r = np.random.default_rng(300 + seed)
    t = tt(0.16)
    fr0 = hz(m)
    x = (np.sin(2 * np.pi * fr0 * t) * np.exp(-t / decay)
         + 0.45 * np.sin(2 * np.pi * fr0 * 2.71 * t) * np.exp(-t / (decay * 0.3))
         + 0.5 * np.sin(2 * np.pi * 235 * t) * np.exp(-t / 0.009))
    x += noise * filt(r.standard_normal(len(t)), "bandpass", [1800, 6500]) * np.exp(-t / 0.0012)
    x = edges(x, 0.0004, 0.03)
    return x / np.max(np.abs(x))


def snap(m, seed=0):
    """Magnetic seat: tight double contact with a short tuned ring."""
    w = wood(m, 0.085, 0.8, seed)
    x = np.zeros(int(0.2 * SR))
    x[:len(w)] += w
    p = wood(m + 12, 0.010, 1.0, seed + 50)
    i = int(0.009 * SR)
    x[i:i + len(p)] += 0.45 * p[:len(x) - i]
    return x / np.max(np.abs(x))


def lock():
    r = np.random.default_rng(9270)
    x = np.zeros(int(0.14 * SR))
    t = tt(0.05)
    x[:len(t)] += (0.9 * np.sin(2 * np.pi * 205 * t) * np.exp(-t / 0.009)
                   + 0.5 * np.sin(2 * np.pi * 1420 * t) * np.exp(-t / 0.0025)
                   + 0.55 * filt(r.standard_normal(len(t)), "bandpass", [1800, 6600]) * np.exp(-t / 0.0014))
    t, i = tt(0.09), int(0.020 * SR)
    x[i:i + len(t)] += (0.85 * filt(r.standard_normal(len(t)), "bandpass", [3000, 9500]) * np.exp(-t / 0.0009)
                        + 0.5 * np.sin(2 * np.pi * 3350 * t) * np.exp(-t / 0.002)
                        + 0.55 * np.sin(2 * np.pi * 142 * t) * np.exp(-t / 0.014))
    x = edges(x, 0.0002, 0.02)
    return x / np.max(np.abs(x))


ui, acc = np.zeros((N, 2)), np.zeros((N, 2))


def at(bus, x, frame, g, pan=0.0):
    place(bus, x, f(frame), g, pan)


at(acc, wood(62, 0.05, 0.3, 1), 50, 0.26)                                   # wordmark settles
at(acc, snap(66, 2), 112, 0.34, 0.05)                                       # page becomes highlight
at(acc, wood(69, 0.03, 0.4, 3), 204, 0.18, 0.1)
for i, fr0 in enumerate((328, 334, 340, 346)):                              # source cards
    at(acc, wood((62, 64, 66, 69)[i], 0.026, 0.5, 10 + i), fr0, 0.24 + 0.02 * i, -0.45 + 0.3 * i)
at(acc, wood(57, 0.04, 0.5, 20), 434, 0.28, 0.15)                           # folder
for i, fr0 in enumerate((502, 510, 518, 526)):                              # record match
    at(acc, snap((74, 76, 78, 81)[i], 30 + i), fr0, 0.27 + 0.02 * i, -0.44 + 0.29 * i)
for i, fr0 in enumerate((752, 762, 772)):                                   # phrases lift
    at(acc, wood((69, 74, 78)[i], 0.035, 0.35, 40 + i), fr0, 0.24, -0.28 + 0.29 * i)
at(acc, snap(76, 50), 853, 0.24, -0.26)                                     # connectors land
at(acc, snap(78, 51), 869, 0.26, 0.26)
at(acc, snap(62, 60), 1024, 0.34)                                           # app seats
tl = tt(0.35)
at(acc, edges(np.sin(2 * np.pi * (73.4 * tl + 0.9 * (1 - np.exp(-tl / 0.02)))) * np.exp(-tl / 0.07), 0.002, 0.1), 1024, 0.32)

at(ui, mouse_click(0), 1120, 0.52, 0.05)                                     # Analyze paper
VERDICTS = [(1152, [76, 71], 0.50, -0.14), (1188, [78, 69], 0.54, -0.05),
            (1224, [81, 74], 0.57, 0.05), (1260, [83, 78], 0.60, 0.14)]
for i, (fr0, notes, g, p) in enumerate(VERDICTS):
    at(acc, chime(notes, 2.6, 0.7 if i == 0 else 1.0), fr0, 0.60 * g, p)
at(acc, chime([74, 78, 81, 86], 3.0, 1.0, 0.018), 1302, 0.40)               # Suggestion
at(ui, mouse_click(1), 1368, 0.56, -0.06)                                    # p. 1

at(acc, chime([78, 85], 1.6, 0.5), 1456, 0.22, -0.12)                       # highlight 1
at(acc, chime([81, 86], 1.8, 0.5), 1618, 0.24, 0.12)                        # highlight 2
at(acc, wood(57, 0.045, 0.5, 70), 1756, 0.28, -0.2)                         # deck glide
at(acc, wood(64, 0.03, 0.6, 71), 1800, 0.30, 0.3)
at(ui, keystroke(), 1872, 0.54)                                              # U
at(acc, chime([79, 83, 86], 2.0, 0.6), 1880, 0.24)
at(acc, snap(74, 80), 2004, 0.26, -0.42)                                    # two AIs
at(acc, snap(76, 81), 2018, 0.26, 0.42)
at(acc, chime([78, 83], 1.4, 0.6), 2040, 0.24)
for i, fr0 in enumerate((2136, 2142, 2146, 2152, 2156)):                    # provider fan
    at(acc, wood((62, 64, 66, 69, 71)[i], 0.026, 0.5, 90 + i), fr0, 0.26, (0, -.28, .28, -.55, .55)[i])
at(ui, mouse_click(2), 2240, 0.56)                                           # Local
for i, fr0 in enumerate((2292, 2304, 2316, 2328)):
    at(ui, wood((76, 78, 81, 83)[i], 0.007, 0.8, 100 + i), fr0, 0.20, -0.06 + 0.04 * i)
at(acc, wood(50, 0.09, 0.4, 110), 2412, 0.42)                               # 0 bytes
at(acc, chime([81, 86, 90], 2.2, 0.5, 0.03), 2478, 0.20)                    # dark arrives
for i, fr0 in enumerate((2528, 2533, 2538, 2543, 2548)):                    # export cards
    at(acc, wood((62, 66, 69, 71, 74)[i], 0.026, 0.5, 120 + i), fr0, 0.26, (0, -.26, .26, -.54, .54)[i])
at(ui, wood(81, 0.012, 0.7, 130), 2592, 0.24, 0.14)
for i, fr0 in enumerate((2676, 2684, 2692, 2700)):                          # papers tuck in
    at(acc, wood((69, 66, 64, 62)[i] - 12, 0.022, 0.5, 140 + i), fr0, 0.25, (-.34, .34, -.16, .16)[i])
at(ui, lock(), 2720, 0.50)
at(acc, chime([86, 93], 2.4, 0.4), 2724, 0.14)

sfx = acc + 0.16 * conv(acc, hall) + 0.05 * conv(acc, room) + ui + 0.05 * conv(ui, room)
sfx = filt(sfx, "highpass", 45)


# ================================================================== mastering
def db(x):
    return 20 * np.log10(max(float(x), 1e-12))


def rms(x):
    return float(np.sqrt(np.mean(x ** 2)))


def limit_gain(x, ceiling_db, look=0.004, smooth=0.004):
    c = dbg(ceiling_db)
    g = np.minimum(1.0, c / np.maximum(np.max(np.abs(x), axis=1), 1e-12))
    g = minimum_filter1d(g, 2 * int(look * SR) + 1)
    return uniform_filter1d(g, int(smooth * SR))[:, None]


def glue(x, thr_db, ratio, atk_s=0.030, rel_s=0.16):
    """Slow bus compressor, linked stereo: the parts lean on each other like one record."""
    e = filt(x, "highpass", 90, 1)
    p = np.mean(e ** 2, axis=1)
    a = np.exp(-1 / (0.012 * SR))
    lv = 10 * np.log10(signal.lfilter([1 - a], [1, -a], p) + 1e-9)
    gr = np.maximum(0, lv - thr_db) * (1 - 1 / ratio)
    a = np.exp(-1 / (rel_s * SR))
    gr = signal.lfilter([1 - a], [1, -a], gr)
    return x * dbg(-gr)[:, None], gr


end = 0.5 + 0.5 * np.cos(np.pi * np.clip((T - f(2790)) / (f(2874) - f(2790)), 0, 1))


def master(x, target, ceiling, color=False):
    y = filt(x, "highpass", 28) if color else x.copy()
    info = 0.0
    if color:
        y *= dbg(target) / rms(y)
        y, gr = glue(y, -19.0, 2.0)
        info = float(np.percentile(gr, 95))
        y = shelf_or_peak(y, "high", 8500, 1.5)
        y = np.tanh(1.1 * y) / 1.1
    y *= end[:, None]
    y[int(f(2874) * SR):] = 0
    g = dbg(target) / rms(y)
    for _ in range(12):
        out = y * g * limit_gain(y * g, ceiling)
        g *= dbg(target) / rms(out)
    lg = limit_gain(y * g, ceiling)
    return y * g * lg, info, lg


music_m, gr95, lg_m = master(music, -16.9, -2.8, True)
sfx_m, _, lg_s = master(sfx, -23.9, -2.8)
joint = limit_gain(music_m * 0.82 + sfx_m * 0.88, -1.8, 0.003, 0.003)   # same gain on both stems,
music_m, sfx_m = music_m * joint, sfx_m * joint                        # so mix = m*.82 + s*.88 exactly


def write(name, x):
    pcm = np.round(np.clip(x, -1, 1) * 32767).astype(np.int16)
    wavfile.write(os.path.join(OUT, name), SR, pcm)
    y = pcm / 32767
    tp = max(np.max(np.abs(signal.resample_poly(y[:, c], 4, 1))) for c in range(2))
    clipped = int(np.sum(np.abs(pcm.astype(int)) >= 32767))
    print(f"{name:17s} {len(pcm) / SR:.3f}s  RMS {db(rms(y)):6.2f} dBFS  peak {db(np.max(np.abs(y))):5.2f} dBFS"
          f"  true peak {db(tp):5.2f} dBTP  clipped {clipped}")


if __name__ == "__main__":
    write("music-stem.wav", music_m)
    write("sfx-stem.wav", sfx_m)
    mix = music_m * 0.82 + sfx_m * 0.88
    print(f"linear_mix        {len(mix) / SR:.3f}s  RMS {db(rms(mix)):6.2f} dBFS  peak {db(np.max(np.abs(mix))):5.2f} dBFS")
    print(f"glue GR p95 {gr95:.1f} dB | music limiter max {-db(lg_m.min()):.1f} dB | "
          f"sfx limiter max {-db(lg_s.min()):.1f} dB | joint max {-db(joint.min()):.1f} dB")
    if os.environ.get("DEBUG_PARTS"):
        np.savez(os.environ["DEBUG_PARTS"], pad=pad, keys=keys, mel=mel, echo=echo, wet=wet, drm=drm, clp=clp,
                 hats=hats, perc=perc, **MUSIC_PARTS)

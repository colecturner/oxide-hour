#!/usr/bin/env python3
# Oxide Hour: synthesizes the secret unit's sounds. Original work, 2026.
# GPL v3 or later with additional terms. See LICENSE.md.
#
# Not in retail. Every sound is made here from oscillators and noise (no
# recordings, no third-party audio): a creature's voice is a jittery
# glottal pulse train at a very low pitch plus breath noise, through three
# formant band-passes and a soft clip; impacts are a falling sine thump
# under low-passed noise. Fixed seeds, so the files are reproducible.
# Output: 22,050 Hz mono 16-bit WAVs, IDTect*.wav, which
# crates/logic/assets/kaiju/IDTectAudio.ini names.
#
#   python3 tools/kaiju_sounds.py OUT_DIR
import math
import random
import struct
import sys
import wave

RATE = 22050


def write(path, samples):
    peak = max(1e-9, max(abs(s) for s in samples))
    gain = 0.89 / peak
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(b"".join(struct.pack("<h", int(max(-1.0, min(1.0, s * gain)) * 32767)) for s in samples))


class Biquad:
    """RBJ cookbook band-pass (constant peak gain) or low-pass."""

    def __init__(self, kind, freq, q):
        w0 = 2 * math.pi * freq / RATE
        alpha = math.sin(w0) / (2 * q)
        cos = math.cos(w0)
        if kind == "band":
            b = (alpha, 0.0, -alpha)
        else:
            b = ((1 - cos) / 2, 1 - cos, (1 - cos) / 2)
        a0 = 1 + alpha
        self.b = [x / a0 for x in b]
        self.a = [-2 * cos / a0, (1 - alpha) / a0]
        self.x1 = self.x2 = self.y1 = self.y2 = 0.0

    def __call__(self, x):
        y = self.b[0] * x + self.b[1] * self.x1 + self.b[2] * self.x2 - self.a[0] * self.y1 - self.a[1] * self.y2
        self.x2, self.x1, self.y2, self.y1 = self.x1, x, self.y1, y
        return y


def envelope(t, length, attack, release):
    if t < attack:
        return t / attack
    if t > length - release:
        return max(0.0, (length - t) / release)
    return 1.0


def voice(seed, length, pitch, formants, breath=0.35, drive=2.5, attack=0.08, release=0.35, swell=0.0):
    """A growl or roar. `pitch(t)` is the fundamental in Hz at time t."""
    rnd = random.Random(seed)
    filters = [(Biquad("band", f, q), g) for f, q, g in formants]
    low = Biquad("low", 3200, 0.7)
    out = []
    phase = 0.0
    jitter = 0.0
    n = int(length * RATE)
    for i in range(n):
        t = i / RATE
        # Pitch wobble: slow vibrato plus a random walk (the rasp).
        jitter = 0.995 * jitter + 0.02 * rnd.uniform(-1, 1)
        f0 = pitch(t) * (1 + 0.04 * math.sin(2 * math.pi * 5.5 * t) + 0.25 * jitter)
        phase += f0 / RATE
        if phase >= 1.0:
            phase -= 1.0
        # A glottal pulse: a sharp rise and a slower fall each cycle.
        pulse = (phase / 0.15) if phase < 0.15 else math.exp(-(phase - 0.15) * 6.0)
        source = pulse - 0.35 + breath * rnd.uniform(-1, 1)
        shaped = sum(f(source) * g for f, g in filters)
        shaped = math.tanh(drive * shaped)
        amp = envelope(t, length, attack, release) * (1 + swell * t / length)
        out.append(low(shaped) * amp)
    return out


def thump(seed, length, start_hz, end_hz, noise=0.6, decay=6.0):
    """An impact: a falling sine under low-passed noise."""
    rnd = random.Random(seed)
    low = Biquad("low", 420, 0.8)
    out = []
    phase = 0.0
    for i in range(int(length * RATE)):
        t = i / RATE
        f = end_hz + (start_hz - end_hz) * math.exp(-t * 9)
        phase += 2 * math.pi * f / RATE
        body = math.sin(phase) * math.exp(-t * decay)
        grit = low(rnd.uniform(-1, 1)) * noise * math.exp(-t * decay * 1.6)
        out.append(math.tanh(1.8 * (body + grit)))
    return out


def rumble(seed, length, cutoff=180.0, grain=0.4):
    """Earth moving: low noise with crumbling bursts."""
    rnd = random.Random(seed)
    low = Biquad("low", cutoff, 0.7)
    low2 = Biquad("low", cutoff * 2.5, 0.7)
    out = []
    burst = 0.0
    for i in range(int(length * RATE)):
        t = i / RATE
        if rnd.random() < 30.0 / RATE:
            burst = rnd.uniform(0.5, 1.0)
        burst *= 0.9993
        x = low(rnd.uniform(-1, 1)) * 3 + low2(rnd.uniform(-1, 1)) * grain * burst
        out.append(x * envelope(t, length, 0.25, 0.6))
    return out


def mix(*tracks):
    n = max(len(t) for t in tracks)
    return [sum(t[i] for t in tracks if i < len(t)) for i in range(n)]


def delay(samples, seconds, gain):
    pad = [0.0] * int(seconds * RATE)
    return mix(samples, [s * gain for s in pad + samples])


# Formants (Hz, Q, gain) of a huge throat: low and wide.
THROAT = [(260, 2.0, 1.0), (620, 3.0, 0.55), (1500, 4.0, 0.25)]
ROAR = [(320, 1.6, 1.0), (850, 2.2, 0.7), (2100, 3.0, 0.4)]


def sounds():
    s = {}
    # Select: three low growls.
    for k, (seed, base, length) in enumerate([(11, 44, 1.1), (12, 39, 1.3), (13, 50, 0.95)]):
        s[f"IDTectGrowl{'abc'[k]}"] = voice(seed, length, lambda t, b=base: b * (1 + 0.15 * math.sin(math.pi * t / 1.2)), THROAT, breath=0.3, drive=2.2)
    # Move: a short snort-rumble, then a grunt.
    for k, (seed, base) in enumerate([(21, 58), (22, 52)]):
        grunt = voice(seed, 0.6, lambda t, b=base: b * (1.2 - 0.4 * t), THROAT, breath=0.6, drive=3.0, attack=0.02, release=0.25)
        s[f"IDTectGrunt{'ab'[k]}"] = grunt
    # Attack: two roars, a falling pitch.
    for k, (seed, start, end, length) in enumerate([(31, 95, 62, 1.5), (32, 110, 70, 1.3)]):
        s[f"IDTectRoar{'ab'[k]}"] = voice(
            seed, length, lambda t, a=start, b=end, n=length: a + (b - a) * t / n, ROAR, breath=0.45, drive=3.5, attack=0.05
        )
    # The Roar ability: a long swelling roar with a slap-back echo.
    big = voice(41, 2.6, lambda t: 75 + 40 * math.sin(math.pi * min(1.0, t / 2.2)) - 12 * t, ROAR, breath=0.5, drive=4.0, attack=0.15, release=0.7, swell=0.4)
    s["IDTectRoarBig"] = delay(delay(big, 0.11, 0.35), 0.29, 0.2)
    # Footsteps (the move start) and the stomp.
    s["IDTectStepa"] = thump(51, 0.7, 120, 38)
    s["IDTectStepb"] = thump(52, 0.7, 105, 34)
    s["IDTectStomp"] = mix(thump(61, 1.6, 140, 28, noise=1.0, decay=3.0), rumble(62, 1.6, cutoff=140, grain=0.8))
    # Burrowing: earth churning.
    s["IDTectDig"] = rumble(71, 2.4)
    return s


def main():
    out = sys.argv[1]
    for name, samples in sounds().items():
        write(f"{out}/{name}.wav", samples)


if __name__ == "__main__":
    main()

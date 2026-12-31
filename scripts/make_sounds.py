#!/usr/bin/env python3
r"""GhalBol's ringtone and the sound of a new message: marimba and vibraphone, from the recordings in the
soundfont FluidR3_GM.sf2 (Debian and Ubuntu: fluid-soundfont-gm; licence in
apps/ghalbol/resources/licences/sound-FluidR3.txt). Needs fluidsynth, ffmpeg and numpy.

    scripts/make_sounds.py /usr/share/sounds/sf2/FluidR3_GM.sf2 apps/ghalbol/resources/android/res/raw
"""
import struct, subprocess, sys, tempfile, wave, numpy as np
R, FONT, RESULTS, OUT = 48000, sys.argv[1], sys.argv[2], tempfile.mkdtemp()
def var(n):
    b = [n & 127]
    while n := n >> 7: b.insert(0, n & 127 | 128)
    return bytes(b)
def midi(path, program, notes):
    ev = [(0, bytes([0xC0, program]))]
    for at, key, vel, dur in notes:
        ev += [(at, bytes([0x90, key, vel])), (at + dur, bytes([0x80, key, 0]))]
    ev.sort(key=lambda e: e[0]); last, body = 0, b"\0\xff\x51\x03\x0f\x42\x40"   # 1 s a beat, 1000 ticks
    for at, data in ev:
        t = int(at * 1000); body += var(t - last) + data; last = t
    body += var(1500) + b"\xff\x2f\0"
    open(path, "wb").write(b"MThd" + struct.pack(">IHHH", 6, 0, 1, 1000) + b"MTrk" + struct.pack(">I", len(body)) + body)
def play(program, notes, gain):
    midi(f"{OUT}/x.mid", program, notes)
    subprocess.run(["fluidsynth", "-niq", "-r", str(R), "-g", "0.6", "-C", "0", "-o", "synth.reverb.room-size=0.35",
        "-o", "synth.reverb.level=0.35", "-O", "s16", "-F", f"{OUT}/x.wav", FONT, f"{OUT}/x.mid"], check=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    w = wave.open(f"{OUT}/x.wav"); s = np.frombuffer(w.readframes(w.getnframes()), "<i2").reshape(-1, 2).mean(1)
    return gain * s / np.abs(s).max()
def finish(name, length, layers, drive=1.6, fades=.45):
    n = int(R * length); s = np.zeros(n)
    for l in layers: s[:min(n, len(l))] += l[:n]
    f = np.fft.rfft(s, 2 * n); hz = np.fft.rfftfreq(2 * n, 1 / R)
    s = np.fft.irfft(f * (hz**4 / (hz**4 + 350.0**4)))[:n]            # what a phone can't play only costs loudness
    s = np.tanh(drive * s / np.abs(s).max())
    tail = int(n * fades); s[-tail:] *= np.cos(np.linspace(0, np.pi / 2, tail)) ** 2
    s *= .94 / np.abs(s).max()
    with wave.open(f"{OUT}/{name}.wav", "wb") as w:
        w.setnchannels(1); w.setsampwidth(2); w.setframerate(R); w.writeframes((s * 32767).astype("<i2").tobytes())
MARIMBA, VIBRAPHONE = 12, 11
finish("message", 1.4, [play(MARIMBA, [(0, 79, 120, .4), (.1, 84, 120, .4), (.2, 91, 126, .8)], 1), play(VIBRAPHONE, [(.2, 91, 110, 1.1)], .55)])
# The three notes of the message, and an answer to them, twice; the app adds a short pause and starts again.
TUNE = [(0, 79), (.14, 84), (.28, 91), (.56, 88), (.7, 84), (.84, 88), (1.12, 86), (1.26, 79), (1.4, 86), (1.68, 84)]
ring = [(at + part * 2.24, key, 122, .45) for part in (0, 1) for at, key in TUNE]
long = [(part * 2.24 + at, key, 105, .9) for part in (0, 1) for at, key in ((.28, 91), (.84, 88), (1.4, 86), (1.68, 84))]
finish("ring", 5.0, [play(MARIMBA, ring, 1), play(VIBRAPHONE, long, .5)], fades=.12)
for name in ("message", "ring"):
    subprocess.run(["ffmpeg", "-v", "error", "-y", "-i", f"{OUT}/{name}.wav", "-c:a", "libvorbis", "-q:a", "6", f"{RESULTS}/ghalbol_{name}.ogg"], check=True)
# For Apple's call page: ffmpeg -i ghalbol_ring.ogg -c:a adpcm_ima_qt apps/ghalbol/resources/ios/ghalbol_ring.caf

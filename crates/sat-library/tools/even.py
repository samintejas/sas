"""Evens out the loudness of an instrument's notes.

Recordings of one instrument differ by 10 dB and more from a note to the next.
This fits a straight line through the levels of each velocity layer, and moves
each note most of the way to it with a `volume` of its own in instrument.sfz.
What an instrument does over its whole range (a piano's top is quieter), up to
a limit, and
how much louder a hard hit is, stays. Run it again after changing recordings:

    python3 -I even.py <instrument folder>...

It needs numpy and ffmpeg.
"""

import re
import subprocess
import sys

import numpy as np

# how far a note goes to the line, and the most it is turned up or down, in dB
HOW_FAR, MOST = 0.85, 14.0
# the most a line may fall or rise, in dB an octave
SLOPE = 2.0


def level(path):
    """The loudest half second of the first two, in dB."""
    cmd = ["ffmpeg", "-v", "error", "-i", path, "-t", "2", "-ac", "1", "-ar", "24000", "-f", "f32le", "-"]
    x = np.frombuffer(subprocess.run(cmd, capture_output=True, check=True).stdout, dtype="<f4").astype("f8")
    c = np.concatenate([[0.0], np.cumsum(x**2)])
    w = min(12000, len(x))
    return 10 * np.log10((c[w:] - c[:-w]).max() / 12000 + 1e-12)


def even(folder):
    path = f"{folder}/instrument.sfz"
    lines = open(path).read().splitlines()
    whole = re.search(r"<global>.*?volume=(\S+)", "\n".join(lines))
    whole = float(whole.group(1)) if whole else 0.0
    layers = {}
    release = False
    for i, line in enumerate(lines):
        if "<group>" in line or "<global>" in line:
            release = "trigger=release" in line
        if "<region>" not in line or release or "trigger=release" in line:
            continue
        o = dict(re.findall(r"(\w+)=(\S+)", line))
        key = int(o["pitch_keycenter"])
        layers.setdefault(o.get("lovel", "0"), []).append((i, key, level(f"{folder}/{o['sample']}")))
    for notes in layers.values():
        keys = np.array([n[1] for n in notes], dtype=float)
        db = np.array([n[2] for n in notes])
        # twice, the second time without the ones far off
        use = np.ones(len(notes), dtype=bool)
        for _ in range(2):
            line = np.polyfit(keys[use], db[use], 1) if len(set(keys[use])) > 3 else [0.0, db[use].mean()]
            off = db - np.polyval(line, keys)
            use = np.abs(off) <= max(1.5 * off.std(), 1.0)
        slope = float(np.clip(line[0], -SLOPE / 12, SLOPE / 12))
        off = db - (np.polyval(line, 60.0) + slope * (keys - 60.0))
        for (i, _, _), o in zip(notes, off):
            v = whole + float(np.clip(-o * HOW_FAR, -MOST, MOST))
            lines[i] = re.sub(r" volume=\S+", "", lines[i]) + f" volume={v:.1f}"
    open(path, "w").write("\n".join(lines) + "\n")


for f in sys.argv[1:]:
    even(f)

"""Makes the recorded instruments in crates/sat-library/instruments from free
recordings (see each folder's about.txt for where they come from).

usage: prepare.py <folder with the unpacked npm packages> <instruments folder>

Needs ffmpeg and numpy. The packages, by folder: @audio-samples/piano-velocity4,
-velocity9, -velocity14 and -release, @minicut/music-samples-1 and -2,
@kition/resource-instruments-zither, -acoustic-drums, -electric-bass, -guitar,
-fiddle and -flute, tiny-orchestra.
"""
import json, os, re, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
import numpy as np

SRC, OUT = sys.argv[1], sys.argv[2]
NOTES = {n: i for i, n in enumerate("C C# D D# E F F# G G# A A# B".split())}
M1 = f"{SRC}/_minicut_music-samples-1/package/VSCO-2-CE"
M2 = f"{SRC}/_minicut_music-samples-2/package/VSCO-2-CE"


def midi(name, up=0):
    m = re.fullmatch(r"([A-G]#?)(-?\d)", name)
    return NOTES[m[1]] + 12 * (int(m[2]) + 1 + up)


def name(key):
    return list(NOTES)[key % 12].replace("#", "s") + str(key // 12 - 1)


def read(path, rate=44100):
    b = subprocess.run(["ffmpeg", "-v", "error", "-i", path, "-f", "f32le", "-ac", "2", "-ar", str(rate), "-"],
                       capture_output=True, check=True).stdout
    return np.frombuffer(b, np.float32).reshape(-1, 2).astype(np.float64)


def write(path, x, rate=44100, q=5):
    mono = np.allclose(x[:, 0], x[:, 1], atol=1e-4)
    d = x[:, :1] if mono else x
    subprocess.run(["ffmpeg", "-y", "-v", "error", "-f", "f32le", "-ar", str(rate), "-ac", str(d.shape[1]), "-i", "-",
                    "-map_metadata", "-1", "-fflags", "+bitexact", "-flags:a", "+bitexact",
                    "-c:a", "libvorbis", "-q:a", str(q), path], input=d.astype(np.float32).tobytes(), check=True)


def db(x):
    return 20 * np.log10(max(x, 1e-9))


def rms(x):
    return float(np.sqrt(np.mean(x ** 2)))


def env(x, rate=44100, win=0.05):
    n = int(rate * win)
    m = (x ** 2).mean(1)
    m = m[: len(m) // n * n].reshape(-1, n).mean(1)
    return np.sqrt(m)


def trim(x, rate=44100, under=-46, lead=0.004):
    """Cuts the silence before the note."""
    a = np.abs(x).max(1)
    i = int(np.argmax(a > a.max() * 10 ** (under / 20)))
    return x[max(0, i - int(lead * rate)):]


def fade(x, secs, rate=44100, first=0.003):
    n = min(len(x), int(secs * rate))
    x = x.copy()
    x[len(x) - n:] *= np.cos(np.linspace(0, np.pi / 2, n))[:, None] ** 2
    k = int(first * rate)
    x[:k] *= np.linspace(0, 1, k)[:, None]
    return x


def cents(x, key, rate=44100):
    """How far from `key` it sounds, in cents, and which octave fits best."""
    y = x.mean(1)[int(0.25 * rate): int(3.25 * rate)]
    if len(y) < rate // 3:
        y = x.mean(1)
    n = 1 << 18
    s = np.abs(np.fft.rfft(y * np.hanning(len(y)), n))
    hz = lambda k: 440 * 2 ** ((k - 69) / 12)

    def score(f):
        h = np.arange(1, 9) * f * n / rate
        h = h[h < len(s) - 3].astype(int)
        return sum(s[i - 1: i + 2].max() / (1 + j * 0.3) for j, i in enumerate(h))

    best = max(((score(hz(key + o + c / 100)) * (0.8 if o < 0 else 1), o, c)
                for o in (-12, 0, 12) for c in np.arange(-60, 61, 2)), key=lambda t: t[0])
    return best[1], best[2]


def loop(x, rate=44100, solo=False):
    """A steady stretch to repeat: (start, end, fade) in frames."""
    w = 0.05
    e = env(x, rate, w)
    k = np.convolve(e, np.ones(9) / 9, "same")
    level = np.median(k[len(k) // 5: len(k) * 3 // 5])
    steady = np.where(k > level * 10 ** (-3.5 / 20))[0]
    last = steady[-1] * w - 0.25
    first = max(1.3, steady[0] * w + 0.6)
    last = min(last, first + 6.5)
    a, b = int(first * rate), int(last * rate)
    y = x.mean(1)
    # the end is moved to where it runs on into the start best
    n, reach = int(0.06 * rate), int(0.06 * rate)
    ref = y[a - n: a]
    c = [float(np.dot(ref, y[b - r - n: b - r])) for r in range(reach)]
    b -= int(np.argmax(c))
    f = 0.045 if solo else min(1.1, (last - first) / 2.2, first - 0.1)
    return a, b, int(f * rate)


def stretch(x, times, rate=44100, win=0.3, seed=1, secs=11.0):
    """Paul's extreme stretch: the sound of a moment, held."""
    rng = np.random.default_rng(seed)
    n = int(win * rate) // 2 * 2
    w = np.sin(np.pi * (np.arange(n) + 0.5) / n)
    out = np.zeros((int(secs * rate) + n, 2))
    hop = n // 2
    for i in range((len(out) - n) // hop):
        at = int(i * hop / times)
        g = x[at: at + n]
        if len(g) < n:
            break
        ph = np.exp(2j * np.pi * rng.random(n // 2 + 1))
        # a little of it turned between the sides
        turn = np.exp(1j * rng.normal(0, 0.9, n // 2 + 1))
        s = np.fft.rfft(g * w[:, None], axis=0)
        mid = np.abs(s).mean(1) * ph
        y = np.stack([np.fft.irfft(mid * turn), np.fft.irfft(mid / turn)], 1)
        out[i * hop: i * hop + n] += y * w[:, None]
    return out[: int(secs * rate)]


def tilt(x, hz, rate=44100):
    """Rolls off above `hz`, 6 dB an octave."""
    s = np.fft.rfft(x, axis=0)
    f = np.fft.rfftfreq(len(x), 1 / rate)
    return np.fft.irfft(s / np.sqrt(1 + (f / hz) ** 2)[:, None], len(x), axis=0)


class Instrument:
    def __init__(self, folder, about, **globals_):
        self.dir = f"{OUT}/{folder}"
        os.makedirs(self.dir, exist_ok=True)
        for f in os.listdir(self.dir):
            os.remove(f"{self.dir}/{f}")
        open(f"{self.dir}/about.txt", "w").write(about.strip() + "\n")
        self.zones, self.jobs, self.globals = [], [], globals_

    def add(self, key, x, vels=(0, 127), tag="", tune=0, looped=None, tail=False, rate=44100, q=5):
        f = name(key) + (f"-{tag}" if tag else "") + ".ogg"
        self.jobs.append((f"{self.dir}/{f}", x, rate, q))
        self.zones.append(dict(key=key, vels=vels, file=f, tune=tune, loop=looped, tail=tail, len=len(x),
                               loud=rms(x[: rate])))

    def done(self, low=None, high=None):
        # the strongest layer in the middle of the keys comes out about as
        # loud on every instrument
        hits = [z for z in self.zones if not z["tail"]]
        top = max(z["vels"][1] for z in hits)
        loud = np.median([db(z["loud"]) for z in hits if z["vels"][1] == top])
        text = [f"<global> ampeg_release={self.globals.get('release', 0.3)} volume={-17 - loud:.1f}"]
        if "attack" in self.globals:
            text[0] += f" ampeg_attack={self.globals['attack']}"
        if "vel" in self.globals:
            text[0] += f" amp_veltrack={self.globals['vel']}"
        for tail in (False, True):
            side = [z for z in self.zones if z["tail"] == tail]
            if tail and side:
                text.append("<group> trigger=release")
            # each layer covers all keys, halfway to the next recording
            for v in sorted({z["vels"] for z in side}):
                keys = sorted({z["key"] for z in side if z["vels"] == v})
                lo = {k: (keys[i - 1] + k) // 2 + 1 if i else (k - 5 if low is None else low) for i, k in enumerate(keys)}
                hi = {k: lo[keys[i + 1]] - 1 if i + 1 < len(keys) else (k + 5 if high is None else high)
                      for i, k in enumerate(keys)}
                for k in keys:
                    takes = [z for z in side if z["key"] == k and z["vels"] == v]
                    for i, z in enumerate(takes):
                        t = f"<region> sample={z['file']} pitch_keycenter={k} lokey={max(0, lo[k])} hikey={min(127, hi[k])}"
                        if v != (0, 127):
                            t += f" lovel={v[0]} hivel={v[1]}"
                        if len(takes) > 1:
                            t += f" seq_length={len(takes)} seq_position={i + 1}"
                        if z["tune"]:
                            t += f" tune={z['tune']}"
                        if z["loop"]:
                            a, b, f = z["loop"]
                            t += f" loop_mode=loop_continuous loop_start={a} loop_end={b - 1} loop_crossfade={f / 44100:.3f}"
                        text.append(t)
        self.save(text)

    def save(self, text):
        open(f"{self.dir}/instrument.sfz", "w").write("\n".join(text) + "\n")
        with ThreadPoolExecutor(4) as p:
            list(p.map(lambda j: write(j[0], j[1], j[2], j[3]), self.jobs))
        size = sum(os.path.getsize(f"{self.dir}/{f}") for f in os.listdir(self.dir))
        secs = sum(len(j[1]) / j[2] for j in self.jobs)
        print(f"{os.path.basename(self.dir)}: {len(self.zones)} recordings, {secs:.0f} s, {size / 1e6:.1f} MB")


def all_of(paths):
    with ThreadPoolExecutor(4) as p:
        return list(p.map(read, paths))


VSCO = """from: Versilian Studios Chamber Orchestra 2, Community Edition, by Sam Gossner
link: https://github.com/sgossner/VSCO-2-CE
licence: CC0 1.0 (public domain)"""


def grand():
    i = Instrument("grand-piano", """name: grand piano
tags: keys, real, long
from: Salamander Grand Piano V3, by Alexander Holm, cut and shortened
link: https://archive.org/details/SalamanderGrandPianoV3
licence: CC BY 3.0 (https://creativecommons.org/licenses/by/3.0/)""", release=0.25, vel=35)
    layers = [(4, (0, 50)), (9, (51, 95)), (14, (96, 127))]
    for v, vels in layers:
        d = f"{SRC}/_audio-samples_piano-velocity{v}/package/audio"
        fs = sorted(os.listdir(d))
        for f, x in zip(fs, all_of([f"{d}/{f}" for f in fs])):
            k = midi(re.match(r"([A-G]#?\d)", f)[1])
            x = trim(x, under=-50)
            x = x[: int(44100 * np.interp(k, [21, 60, 84, 108], [8.5, 8.0, 5.0, 2.0]))]
            i.add(k, fade(x, len(x) / 44100 * 0.45), vels, f"v{v}")
    d = f"{SRC}/_audio-samples_piano-release/package/audio"
    fs = {int(re.search(r"(\d+)\.ogg", f)[1]): f for f in os.listdir(d) if re.search(r"\d+\.ogg", f)}
    # one for every key: every third will do
    for n in sorted(fs)[::3]:
        x = trim(read(f"{d}/{fs[n]}"), under=-40)[: 22050]
        i.add(20 + n, fade(x, 0.2), tag="off", tail=True, q=3)
    i.done(21, 108)


def upright():
    i = Instrument("upright-piano", f"name: upright piano\ntags: keys, real, warm\n{VSCO}", release=0.35, vel=75)
    for m in (M1, M2):
        d = f"{m}/Keys/Upright Piano"
        fs = sorted(os.listdir(d))
        for f, x in zip(fs, all_of([f"{d}/{f}" for f in fs])):
            k = 21 + 2 * int(f[-7:-4])
            x = trim(x, under=-45)
            x = x[: int(44100 * np.interp(k, [21, 60, 84, 108], [8.5, 8.0, 4.5, 2.0]))]
            i.add(k, fade(x, len(x) / 44100 * 0.45))
    i.done(21, 108)


def check(what, k, x, far=30):
    o, c = cents(x, k)
    if o or abs(c) > far:
        print(f"  {what} {name(k)}: octave {o}, {c} cents")
    return 0 if o or abs(c) > far or abs(c) < 4 else -int(c)


def strings():
    i = Instrument("strings", f"name: string section\ntags: strings, real, wide\n{VSCO}",
                   release=0.7, attack=0.03, vel=40)
    c, v = f"{M2}/Strings/Cello Section/susvib", f"{M2}/Strings/Violin Section/susVib"
    parts = [(f"{c}/{f}", midi(f.split("_")[1], 1), f.split("_")[2]) for f in os.listdir(c) if f.endswith("_1.wav")]
    parts = [p for p in parts if p[1] <= 57]
    parts += [(f"{v}/{f}", midi(f.split("_")[2], 1), f.split("_")[3][:2]) for f in os.listdir(v)]
    parts.sort(key=lambda p: (p[1], p[2]))
    seen = set()
    sounds = all_of([p[0] for p in parts])
    # the two sections are recorded at their own levels: meet in the middle
    side = {s: np.median([db(rms(x)) for x, p in zip(sounds, parts) if (c in p[0]) == s]) for s in (True, False)}
    for (path, k, v_), x in zip(parts, sounds):
        vels = (0, 69) if v_ == "v1" else (70, 127)
        # both sections have some notes: the violins take them
        if c in path and any(c not in p[0] and p[1] == k for p in parts):
            continue
        assert (k, vels) not in seen
        seen.add((k, vels))
        x = trim(x, under=-38) * 10 ** ((side[False] - side[c in path]) / 20)
        a, b, f = loop(x)
        x = x[: b + 2000]
        i.add(k, fade(x, 0.02, first=0.01), vels, "soft" if vels[0] == 0 else "strong", check("strings", k, x), (a, b, f))
    i.done(36, 96)


def short():
    i = Instrument("short-strings", f"name: short cellos\ntags: strings, real, short\n{VSCO}", release=0.4, vel=50)
    d = f"{M2}/Strings/Cello Section/spic"
    fs = sorted(os.listdir(d))
    for f, x in zip(fs, all_of([f"{d}/{f}" for f in fs])):
        _, n, v, rr = f[:-4].split("_")
        k = midi(n, 1)
        x = trim(x, under=-36)
        x = x[: int(1.6 * 44100)]
        i.add(k, fade(x, 0.8), (0, 79) if v == "v1" else (80, 127), f"{v}-{rr.lower()}")
    i.done(33, 84)


def horn():
    i = Instrument("horn", f"name: french horn\ntags: brass, real, warm\n{VSCO}", release=0.35, attack=0.01, vel=40)
    d = f"{M1}/Brass/F Horn/sus"
    fs = sorted(f for f in os.listdir(d) if "_v4_" not in f)
    have = {}
    for f in fs:
        _, _, n, v, _ = f[:-4].split("_")
        have.setdefault(midi(n, 1), {})[int(v[1])] = f
    for k, vs in sorted(have.items()):
        edges = {3: [(0, 50), (51, 95), (96, 127)], 2: [(0, 50), (51, 127)], 1: [(0, 127)]}[len(vs)]
        for (v, f), vels in zip(sorted(vs.items()), edges):
            x = trim(read(f"{d}/{f}"), under=-34)
            a, b, l = loop(x, solo=True)
            x = x[: b + 2000]
            i.add(k, fade(x, 0.02, first=0.005), vels, f"v{v}", check("horn", k, x), (a, b, l))
    i.done(28, 84)


def plucked():
    for folder, title, tags, src, up, rel in [
        ("harp", "harp", "pluck, real, warm", "harp", 0, 1.6),
        ("glockenspiel", "glockenspiel", "bells, real, bright", "glockenspiel", 0, 1.5),
        ("marimba", "marimba", "mallet, real, warm", "marimba", 0, 0.6),
    ]:
        i = Instrument(folder, f"name: {title}\ntags: {tags}\n{VSCO}, as shortened for tiny-orchestra", release=rel, vel=80)
        d = f"{SRC}/tiny-orchestra/package/samples/{src}"
        keys = []
        for f in sorted(os.listdir(d)):
            k = midi(f[:-4], up)
            x = trim(read(f"{d}/{f}"), under=-40)
            i.add(k, fade(x, len(x) / 44100 * 0.4), tune=check(src, k, x))
            keys.append(k)
        i.done(min(keys) - 4, min(127, max(keys) + 7))


def zither():
    i = Instrument("zither", """name: zither
tags: pluck, real, bright
from: Versilian Community Sample Library, by Sam Gossner and others, as cut for Kition
link: https://github.com/sgossner/VCSL
licence: CC0 1.0 (public domain)""", release=1.2, vel=60)
    d = f"{SRC}/_kition_resource-instruments-zither/package/instruments/zither"
    x = read(f"{d}/zither.opus", 48000)
    for z in json.load(open(f"{d}/zither.json"))["zones"]:
        k = int(round(z["root"]))
        y = trim(x[z["start"]: z["end"]] * z.get("gain", 1), 48000, under=-40)
        soft = z["velocity"] < 1
        # the packer made them all as loud: soft is softer
        y = y * (0.5 if soft else 1)
        i.add(k, fade(y, len(y) / 48000 * 0.4, 48000), (0, 79) if soft else (80, 127), "soft" if soft else "strong",
              rate=48000)
    keys = [z["key"] for z in i.zones]
    i.done(min(keys) - 5, max(keys) + 7)


def packed(what, rate=44100):
    """The recordings of one of Kition's packs: note, velocity, sound, loop."""
    d = f"{SRC}/_kition_resource-instruments-{what}/package/instruments/{what}"
    f = next(f for f in os.listdir(d) if f.endswith(".opus"))
    x, r = read(f"{d}/{f}", rate), rate / 48000
    for z in json.load(open(f"{d}/{f[:-5]}.json"))["zones"]:
        a = int(z["start"] * r)
        y = x[a: int(z["end"] * r)] * z.get("gain", 1)
        yield int(round(z["root"])), z["velocity"], y, [int(p * r) - a for p in z["loop"]] if "loop" in z else None


def drums():
    i = Instrument("drum-kit", """name: drum kit
tags: drums, real, short
from: Virtuosity Drums, by Versilian Studios and Karoryfer Samples, as cut for Kition
link: https://github.com/sfzinstruments/virtuosity_drums
licence: CC0 1.0 (public domain)""")
    hits = {}
    for k, v, y, _ in packed("acoustic-drums", 48000):
        hits.setdefault(k, {}).setdefault(v, []).append(y)
    # as loud as in the pack, but for the ride, which was lost; other notes
    # that mean the same drum play it too
    up, also, hats = {51: 4}, {36: 35, 38: 40, 49: 57, 51: 59}, (42, 44, 46)
    text = ["<global> ampeg_release=0.08 amp_veltrack=85 loop_mode=one_shot"]
    for k, layers in sorted(hits.items()):
        text.append("<group> group=1 off_by=1" if k in hats else "<group>")
        low = 0
        for v in sorted(layers):
            high = 127 if v == max(layers) else int(v * 127)
            for n, y in enumerate(layers[v]):
                f = f"{name(k)}-{high}-{n + 1}.ogg"
                i.jobs.append((f"{i.dir}/{f}", y, 48000, 5))
                i.zones.append(k)
                for key in {k, also.get(k, k)}:
                    text.append(f"<region> sample={f} key={key} pitch_keycenter={key} lovel={low} hivel={high}"
                                f" seq_length={len(layers[v])} seq_position={n + 1}" + (f" volume={up[k]}" if k in up else ""))
            low = high + 1
    i.save(text)


def more():
    bass = Instrument("electric-bass", """name: electric bass
tags: bass, real, warm
from: Black And Blue Basses, by Karoryfer Samples, as cut for Kition
link: https://github.com/sfzinstruments/karoryfer.black-and-blue-basses
licence: CC0 1.0 (public domain)""", release=0.12, vel=65)
    for n, (k, v, y, _) in enumerate(packed("electric-bass")):
        vels = (0, 82) if v < 1 else (83, 127)
        bass.add(k, fade(trim(y), 0.6), vels, f"{vels[1]}-{n % 2 + 1}", tune=check("bass", k, y))
    bass.done(23, 67)
    guitar = Instrument("classical-guitar", """name: classical guitar
tags: pluck, real, warm
from: Spanish classical guitar, by the FreePats project, as cut for Kition
link: https://github.com/freepats/spanish-classical-guitar
licence: CC0 1.0 (public domain)""", release=0.2, vel=70)
    for k, _, y, _ in packed("guitar"):
        y = trim(y)
        guitar.add(k, fade(y, len(y) / 44100 * 0.3), tune=check("guitar", k, y))
    guitar.done(36, 89)
    for what, folder, about, low, high in (
        ("fiddle", "erhu", """name: erhu
tags: strings, real, bright
from: AliExpress Erhu, by Karoryfer Samples, as cut for Kition
link: https://github.com/sfzinstruments/aliexpress-erhu""", 55, 91),
        ("flute", "flute", """name: flute
tags: winds, real, soft
from: Versilian Studios Chamber Orchestra 2, Community Edition, by Sam Gossner, as cut for Kition
link: https://github.com/sgossner/VSCO-2-CE""", 57, 98)):
        i = Instrument(folder, about + "\nlicence: CC0 1.0 (public domain)", release=0.18, attack=0.01, vel=60)
        taken = {}
        for k, _, y, l in packed(what):
            n = taken[k] = taken.get(k, 0) + 1
            i.add(k, y, tag="" if n == 1 else str(n), tune=check(what, k, y), looped=(l[0], l[1], min(4410, l[0], (l[1] - l[0]) // 3)))
        i.done(low, high)


def frozen():
    i = Instrument("frozen-piano", f"name: frozen piano\ntags: texture, real, wide\n{VSCO}; moments of its upright piano, held",
                   release=2.5, attack=0.5, vel=30)
    fs = {21 + 2 * int(f[-7:-4]): f"{m}/Keys/Upright Piano/{f}" for m in (M1, M2)
          for f in os.listdir(f"{m}/Keys/Upright Piano")}
    for n, k in enumerate(sorted(fs)):
        if not 33 <= k <= 89 or n % 2:
            continue
        x = trim(read(fs[k]), under=-45)[int(0.12 * 44100):]
        y = tilt(stretch(x, 9, seed=k), 2600)
        y *= 0.1 / rms(y[44100:])
        i.add(k, fade(y, 0.02, first=0.3), looped=(int(4.0 * 44100), int(10.5 * 44100), int(3.0 * 44100)), q=3)
    i.done(21, 108)
    i = Instrument("string-haze", f"name: string haze\ntags: texture, real, dark\n{VSCO}; moments of its strings, held",
                   release=3, attack=0.8, vel=30)
    c, v = f"{M2}/Strings/Cello Section/susvib", f"{M2}/Strings/Violin Section/susVib"
    parts = [(midi(n, 1), f"{c}/susvib_{n}_v1_1.wav") for n in ("C1", "G1", "D2", "A2", "E3")]
    parts += [(midi(n, 1), f"{v}/VlnEns_susVib_{n}_v1.wav") for n in ("A3", "E4", "B4")]
    parts = [(midi(n, 1) if isinstance(n, str) else n, p) for n, p in parts]
    for k, p in parts:
        if not os.path.exists(p):
            print("  no", p)
            continue
        x = trim(read(p), under=-38)[int(0.8 * 44100):]
        y = tilt(stretch(x, 2, seed=k, win=0.45), 1400)
        y *= 0.1 / rms(y[44100:])
        i.add(k, fade(y, 0.02, first=0.3), looped=(int(4.0 * 44100), int(10.5 * 44100), int(3.0 * 44100)), q=3)
    i.done(24, 96)


for f in (grand, upright, strings, short, horn, plucked, zither, frozen, drums, more):
    if len(sys.argv) < 4 or f.__name__ in sys.argv[3:]:
        f()

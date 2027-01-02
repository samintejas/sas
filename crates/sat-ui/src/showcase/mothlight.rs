//! "mothlight": two minutes in E major over a half-time beat. A small falling
//! figure on a mallet is there from the first second, and echoes in dotted
//! eighths; the drops give it a driven 808 locked to a hard kick, hats that
//! roll up and down, a cowbell, and an arp whose highest notes strike bells. The break has a tune of its own, and the
//! last drop plays both.

use super::*;
use sat_modules::chords::quality::{DOM7, SUS4};
use sat_modules::fx::DELAY;

use sat_dsp::sync::length;

const BPM: f32 = 143.0;

/// The bars where each part starts.
const VERSE: i64 = 4;
const LIFT: i64 = 12;
const DROP: i64 = 16;
const BREAK: i64 = 32;
const LIFT_2: i64 = 44;
const DROP_2: i64 = 48;
const HOME: i64 = 64;
const END: i64 = 72;

/// How far above e major's relative f minor the recorded sounds are tuned.
const TUNED: f32 = -4.0;

/// The drop: amaj9, b, g#m7, c#m9, amaj9, b, emaj9, and a g#7 that wants c#m
/// but falls back to a.
const GLOW: [Change; 8] = [
    (0, 1, deg(3, 5)),
    (1, 1, fixed(7, ADD9)),
    (2, 1, deg(2, 4)),
    (3, 1, deg(5, 5)),
    (4, 1, deg(3, 5)),
    (5, 1, fixed(7, ADD9)),
    (6, 1, deg(0, 5)),
    (7, 1, fixed(4, DOM7)),
];
/// The same without ninths, for thick sounds.
const GLOW_BARE: [Change; 8] = [
    (0, 1, deg(3, 4)),
    (1, 1, deg(4, 3)),
    (2, 1, deg(2, 4)),
    (3, 1, deg(5, 4)),
    (4, 1, deg(3, 4)),
    (5, 1, deg(4, 3)),
    (6, 1, deg(0, 4)),
    (7, 1, fixed(4, DOM7)),
];
const GLOW_ROOTS: [u8; 8] = [33, 35, 32, 37, 33, 35, 28, 32];
const DUSK: [Change; 4] = [(0, 2, deg(5, 5)), (2, 2, deg(3, 5)), (4, 2, deg(0, 5)), (6, 2, fixed(7, ADD9))];
/// Its second half alone.
const DUSK_END: [Change; 2] = [(0, 2, deg(0, 5)), (2, 2, fixed(7, ADD9))];
const DUSK_ROOTS: [u8; 8] = [37, 37, 33, 33, 28, 28, 35, 35];
const CLIMB: [Change; 4] = [(0, 1, deg(1, 5)), (1, 1, deg(2, 4)), (2, 1, deg(3, 5)), (3, 1, fixed(7, SUS4))];
/// The break, which ends on a minor chord from outside the key.
const DREAM: [Change; 6] = [
    (0, 2, deg(1, 5)),
    (2, 2, deg(3, 5)),
    (4, 2, deg(5, 5)),
    (6, 2, fixed(7, ADD9)),
    (8, 2, deg(3, 5)),
    (10, 2, fixed(5, MIN6)),
];
const MIN6: u8 = 14;
const LAND: [Change; 3] = [(0, 2, deg(3, 5)), (2, 2, fixed(7, ADD9)), (4, 4, deg(0, 5))];

/// The figure, two bars to a line: (start, length) in sixteenths, pitch. It
/// always falls from the same e, and lands somewhere else each time.
const FIGURE: [[(i64, i64, u8); 9]; 4] = [
    [(0, 2, 88), (2, 2, 87), (4, 5, 83), (10, 2, 80), (12, 2, 83), (14, 6, 85), (20, 2, 83), (22, 2, 80), (24, 6, 78)],
    [(0, 2, 88), (2, 2, 87), (4, 5, 83), (10, 2, 78), (12, 2, 80), (14, 6, 87), (20, 2, 85), (22, 2, 83), (24, 6, 80)],
    [(0, 2, 88), (2, 2, 87), (4, 5, 83), (10, 2, 83), (12, 2, 85), (14, 6, 90), (20, 2, 87), (22, 2, 85), (24, 6, 83)],
    [(0, 2, 92), (2, 2, 90), (4, 5, 87), (10, 2, 83), (12, 2, 87), (14, 6, 90), (20, 2, 87), (22, 2, 84), (24, 5, 80)],
];
/// Its second and fourth lines when they answer instead of falling again.
const ANSWER: [[(i64, i64, u8); 9]; 2] = [
    [(0, 3, 90), (3, 3, 87), (6, 6, 83), (12, 4, 87), (16, 3, 88), (19, 3, 87), (22, 6, 85), (28, 3, 83), (0, 0, 0)],
    [(0, 3, 83), (3, 3, 87), (6, 6, 90), (12, 4, 92), (16, 3, 87), (19, 3, 84), (22, 8, 80), (0, 0, 0), (0, 0, 0)],
];
/// What is left of it in the verse: questions, and one answer.
const ASKING: [(i64, i64, u8); 15] = [
    (4, 2, 80),
    (6, 2, 83),
    (10, 6, 87),
    (36, 2, 80),
    (38, 2, 83),
    (42, 6, 85),
    (68, 2, 83),
    (70, 2, 87),
    (74, 6, 90),
    (100, 2, 83),
    (102, 2, 85),
    (106, 5, 87),
    (112, 2, 85),
    (114, 2, 83),
    (116, 8, 78),
];
/// The break's tune, over [`DREAM`].
const DREAMING: [(i64, i64, u8); 20] = [
    (0, 12, 73),
    (12, 4, 76),
    (16, 12, 80),
    (28, 4, 78),
    (32, 10, 76),
    (42, 6, 73),
    (48, 14, 71),
    (62, 2, 73),
    (64, 12, 75),
    (76, 4, 76),
    (80, 12, 80),
    (92, 4, 83),
    (96, 16, 78),
    (112, 8, 75),
    (120, 8, 71),
    (128, 12, 73),
    (140, 4, 76),
    (144, 12, 83),
    (156, 4, 80),
    (160, 14, 81),
];
const WAKING: [(i64, i64, u8); 2] = [(176, 8, 78), (184, 8, 76)];
/// And what becomes of it over [`GLOW`], under the figure.
const BELOW: [(i64, i64, u8); 13] = [
    (0, 12, 73),
    (12, 4, 76),
    (16, 12, 75),
    (28, 4, 73),
    (32, 12, 71),
    (44, 4, 75),
    (48, 16, 76),
    (64, 12, 73),
    (76, 4, 76),
    (80, 12, 78),
    (92, 4, 80),
    (96, 16, 83),
    (112, 15, 84),
];

/// The 808's first two bars, over and over: start and length in sixteenths,
/// semitones above the root, strength. What is still held when the next note
/// starts slides into it; the rest are hits, and the kick plays them too. It
/// makes room for the snare on every ninth sixteenth.
const ROLLING: [(i64, i64, i8, f32); 9] = [
    (0, 3, 0, 1.0),
    (3, 4, 0, 0.85),
    (10, 4, 0, 0.95),
    (14, 2, 0, 0.8),
    (16, 6, 0, 1.0),
    (22, 2, 0, 0.8),
    (26, 3, 0, 0.95),
    (28, 2, 12, 0.8),
    (30, 2, 0, 0.7),
];
/// The two bars that answer them.
const REPLYING: [(i64, i64, i8, f32); 10] = [
    (0, 5, 0, 1.0),
    (6, 2, 0, 0.85),
    (10, 3, 0, 0.95),
    (12, 3, 12, 0.8),
    (16, 3, 0, 1.0),
    (19, 4, 0, 0.9),
    (22, 2, 7, 0.8),
    (26, 2, 0, 0.95),
    (28, 3, 0, 0.85),
    (30, 2, 12, 0.8),
];

/// Two bars of one riff, two of the other, twice, over `roots`.
fn rolling(roots: &[u8; 8]) -> Vec<Note> {
    let (a, z) = (line(roots, &ROLLING), line(roots, &REPLYING));
    let second = |x: &Note| x.start.0.rem_euclid(bars(4).0) >= bars(2).0;
    a.into_iter().filter(|x| !second(x)).chain(z.into_iter().filter(second)).collect()
}

/// The 808: long, driven until its edges fold over, and it slides.
const SLIDING: Patch = (
    &[(
        BASS_808,
        P,
        &[("level", 0.0), ("decay", 2.4), ("punch", 9.0), ("drive", 0.8), ("glide", 0.045), ("tone", 3200.0)],
    )],
    &[(0, "pitch", 1, "pitch"), (0, "gate", 1, "gate"), (0, "vel", 1, "vel")],
);

/// The mallet: a sine with a bright tine that is gone at once, and a softer
/// one an octave up. The harder the hit, the more of the tine.
const MALLET: Patch = (
    &[
        (ADSR, P, &[("a", 0.001), ("d", 0.12), ("s", 0.0), ("r", 0.1)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
        (FM_OP, P, &[("ratio", 12.0), ("level", 0.55)]),
        (FM_OP, P, &[("ratio", 3.0), ("fm", 0.28), ("level", 0.8)]),
        (VCO, P, &[("wave", 1.0), ("tune", 12.0), ("fine", 4.0), ("level", 0.22)]),
        (MIXER, P, &[("g1", 0.0), ("g2", -2.0), ("g3", -60.0)]),
        (ADSR, P, &[("a", 0.002), ("d", 0.5), ("s", 0.05), ("r", 0.35)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
        (VCA, P, &[]),
        (VOICE_OUT, P, &[("voices", 10.0), ("level", -4.0)]),
    ],
    &[
        (0, "gate", 1, "gate"),
        (1, "env", 2, "a"),
        (0, "vel", 2, "b"),
        (0, "pitch", 3, "pitch"),
        (2, "out", 3, "amp"),
        (0, "pitch", 4, "pitch"),
        (3, "out", 4, "fm"),
        (0, "pitch", 5, "pitch"),
        (4, "out", 6, "1"),
        (5, "out", 6, "2"),
        (0, "gate", 7, "gate"),
        (7, "env", 8, "a"),
        (0, "vel", 8, "b"),
        (6, "out", 9, "in"),
        (8, "out", 9, "cv"),
        (9, "out", 10, "in"),
    ],
);

fn figure(up: i8, vel: f32) -> Vec<Note> {
    let [a, b, c, d] = &FIGURE;
    tune(&[a, b, c, d], up, vel)
}

fn answered(up: i8, vel: f32) -> Vec<Note> {
    tune(&[&FIGURE[0], &ANSWER[0], &FIGURE[2], &ANSWER[1]], up, vel)
}

/// Builds the song.
pub fn song() -> Demo {
    let mut doc = Document::new(43);
    let mut b = B { ops: Vec::new(), ids: 0x2000, plays: Vec::new(), clocks: Vec::new(), lanes: Vec::new() };
    let mut sounds = sat_disk::Pool::new();
    let bar = 240.0 / BPM;
    let snd = showcase_sounds::tuned(bar, TUNED);
    let mut pool = |b: &mut B, id: u128, name: &str, s: &sat_disk::Sample| -> AudioId {
        let f = sounds.add_with_id(AudioId::from_u128(0x1000 + id), name, s.clone());
        b.ops.push(Op::AddAudio { file: f.clone() });
        f.id
    };
    let club: Vec<(&str, AudioId)> =
        snd.club.iter().enumerate().map(|(i, (name, s))| (*name, pool(&mut b, 0xa0 + i as u128, name, s))).collect();
    let drum = |name: &str| club.iter().find(|c| c.0 == name).expect("a drum").1;
    let street = showcase_sounds::street();
    let street: Vec<(&str, AudioId)> =
        street.iter().enumerate().map(|(i, (name, s))| (*name, pool(&mut b, 0xf0 + i as u128, name, s))).collect();
    let hard = |name: &str| street.iter().find(|c| c.0 == name).expect("a drum").1;
    let crash = pool(&mut b, 0xbf, "crash", &showcase_sounds::hit("crash"));
    let human: Chain = &[(GROOVE, &[("random", 0.08)]), (VELOCITY, &[("random", 0.2)])];

    // ---- drums: half time, one clap to a bar
    let drums = b.group("drums", 0, None);
    let (kick, src, ins) = b.track("kick", 0, Some(drums));
    let on = b.samplers(kick, src, ins, &[(36, hard("hard kick"), -1.0)]);
    let low = b.roll(&on);
    let hits = |at: &[(i64, f32)]| at.iter().map(|(s, v)| n(*s, 1, 36, *v)).collect::<Vec<_>>();
    let few = hits(&[(0, 0.9), (10, 0.7), (16, 0.9), (26, 0.65)]);
    b.drawn(&on, &low, "soft", 0, 2, few, &[(VERSE, 8), (40, 4), (HOME, 4)]);
    // the kick hits where the 808 does
    let locked: Vec<Note> = [(0, &ROLLING[..]), (32, &REPLYING[..])]
        .iter()
        .flat_map(|(at, riff)| {
            riff.iter().filter(|x| x.2 == 0).map(|(s, _, _, v)| n(at + s, 1, 36, *v)).collect::<Vec<_>>()
        })
        .collect();
    let k_main = b.drawn(&on, &low, "with the 808", 0, 4, locked.clone(), &[(DROP, 12), (DROP_2, 12)]);
    // the last bar's second half is left to the snare
    let mut turn = locked;
    turn.retain(|x| x.start < Ticks::sixteenths(56));
    b.drawn(&on, &low, "with the 808, turning", 0, 4, turn, &[(28, 4), (60, 4)]);

    let (kit, src, ins) = b.track("kit", 0, Some(drums));
    const SNARE: u8 = 40;
    const CLAP: u8 = 38;
    const RIM: u8 = 37;
    const HAT: u8 = 42;
    const HAT_UP: u8 = 43;
    const HAT_DOWN: u8 = 44;
    const OPEN: u8 = 46;
    let pads = [
        (SNARE, hard("hard snare"), -3.0),
        (CLAP, hard("dry clap"), -8.0),
        (HAT, hard("hat"), -9.0),
        (HAT_UP, hard("hat up"), -9.5),
        (HAT_DOWN, hard("hat down"), -8.5),
        (OPEN, hard("open hat"), -13.0),
        (RIM, hard("rim"), -10.0),
    ];
    let on = b.samplers(kit, src, ins, &pads);
    let hand = b.roll(&on);
    // `many` hats from sixteenth `from`, evenly over `over` of them, that go
    // from `lo` to `hi` in strength and through `pads` in pitch
    let hats = |from: i64, over: i64, many: i64, (lo, hi): (f32, f32), pads: &[u8]| -> Vec<Note> {
        let six = Ticks::sixteenths(1).0;
        (0..many)
            .map(|i| Note {
                start: Ticks(six * from + six * over * i / many),
                len: Ticks(six / 3),
                ..n(0, 1, pads[i as usize * pads.len() / many as usize], lo + (hi - lo) * i as f32 / many as f32)
            })
            .collect()
    };
    // eighths with a few doubled, and rolls in threes, sixes and eights
    // that bend up or down; four bars that never turn the same way
    type Roll<'a> = (i64, i64, i64, (f32, f32), &'a [u8]);
    let rolled = |rolls: &[Roll]| -> Vec<Note> {
        let free = |s: &i64| !rolls.iter().any(|(at, over, ..)| (*at..at + over).contains(s));
        let beat = (0..64).filter(|s| s % 2 == 0 || [5, 21, 37, 51].contains(s)).filter(free).map(|s| {
            n(
                s,
                1,
                HAT,
                if s % 8 == 0 {
                    0.9
                } else if s % 4 == 0 {
                    0.75
                } else if s % 2 == 0 {
                    0.6
                } else {
                    0.4
                },
            )
        });
        beat.chain(rolls.iter().flat_map(|(at, over, many, vel, pads)| hats(*at, *over, *many, *vel, pads))).collect()
    };
    let bent = || {
        rolled(&[
            (12, 4, 6, (0.5, 0.85), &[HAT]),
            (22, 2, 4, (0.4, 0.8), &[HAT, HAT_UP]),
            (28, 4, 12, (0.85, 0.4), &[HAT_UP, HAT, HAT_DOWN]),
            (38, 2, 3, (0.5, 0.8), &[HAT]),
            (46, 2, 8, (0.3, 0.85), &[HAT]),
            (54, 2, 4, (0.8, 0.5), &[HAT, HAT_DOWN]),
            (58, 6, 9, (0.45, 0.9), &[HAT_DOWN, HAT, HAT_UP]),
        ])
    };
    // the first time round it has fewer of them
    let plain = || {
        rolled(&[
            (14, 2, 3, (0.45, 0.8), &[HAT]),
            (30, 2, 4, (0.4, 0.8), &[HAT]),
            (60, 4, 12, (0.35, 0.9), &[HAT, HAT_UP]),
        ])
    };
    let back = |last: &[(i64, u8, f32)]| -> Vec<Note> {
        let two = (0..4).flat_map(|i| [n(i * 16 + 8, 1, SNARE, 1.0), n(i * 16 + 8, 1, CLAP, 0.85)]);
        two.chain(last.iter().map(|(s, p, v)| n(*s, 1, *p, *v))).collect()
    };
    let rims: Vec<Note> = (0..4).map(|i| n(i * 16 + 8, 1, RIM, 0.9)).collect();
    let quiet = [rims, hats(0, 64, 32, (0.4, 0.5), &[HAT]), hats(30, 2, 3, (0.3, 0.5), &[HAT])].concat();
    b.drawn(&on, &hand, "kit, soft", 0, 4, quiet, &[(VERSE, 8), (40, 4), (HOME, 4)]);
    let ghosts = [(15, SNARE, 0.08), (29, OPEN, 0.7), (39, RIM, 0.7), (42, RIM, 0.6), (61, SNARE, 0.1)];
    let t_main = b.drawn(&on, &hand, "kit", 0, 4, [back(&ghosts), plain()].concat(), &[(DROP, 8), (DROP_2, 8)]);
    let ghosts = [(3, RIM, 0.6), (15, SNARE, 0.08), (18, OPEN, 0.7), (35, RIM, 0.6), (45, SNARE, 0.1), (50, OPEN, 0.7)];
    b.drawn(&on, &hand, "kit, rolling", 0, 4, [back(&ghosts), bent()].concat(), &[(24, 4), (56, 4)]);
    // the end of a round: everything stops for a beat, and the snare runs
    let mut stop = [back(&ghosts), bent()].concat();
    stop.retain(|x| x.start < Ticks::sixteenths(56));
    stop.extend([(56, 1.0), (59, 0.8), (60, 0.5), (61, 0.65), (62, 0.8), (63, 0.95)].map(|(s, v)| n(s, 1, SNARE, v)));
    b.drawn(&on, &hand, "kit, turning", 0, 4, stop, &[(28, 4), (60, 4)]);
    // the lifts have no drums but a hat that winds up
    let up = [
        hats(0, 32, 16, (0.3, 0.5), &[HAT]),
        hats(32, 16, 16, (0.35, 0.55), &[HAT]),
        hats(48, 8, 16, (0.4, 0.8), &[HAT_DOWN, HAT, HAT_UP]),
    ];
    b.drawn(&on, &hand, "winding", 0, 4, up.concat(), &[(LIFT, 4), (LIFT_2, 4)]);

    // a cowbell on two notes that sit in every chord but the last
    let (bell, src, ins) = b.track("cowbell", 2, Some(drums));
    let on = b.samplers(bell, src, ins, &[(56, hard("cowbell"), -6.0), (57, hard("high cowbell"), -6.0)]);
    let hand = b.roll(&on);
    let (c, f) = (56, 57);
    let riff = [(3, c, 0.8), (6, c, 0.9), (9, f, 0.75), (12, c, 0.7), (19, c, 0.8), (22, f, 0.9), (25, c, 0.7)];
    let riff = (0..4).flat_map(|i| riff.map(|(s, p, v)| n(i * 32 + s, 1, p, v)));
    let riff = riff.filter(|x| x.start < bars(7)).collect();
    b.drawn(&on, &hand, "cowbell", 2, 8, riff, &[(24, 8), (56, 8)]);

    let (ring, src, ins) = b.track("crash", 0, Some(drums));
    let on = b.samplers(ring, src, ins, &[(49, crash, -6.0)]);
    let once = b.roll(&on);
    let places = [(DROP, 4), (24, 4), (DROP_2, 4), (56, 4), (HOME, 4)];
    b.drawn(&on, &once, "crash", 0, 4, vec![n(0, 8, 49, 0.85)], &places);

    // small tuned sounds, a loop of three beats against one of five
    let (perc, src, ins) = b.track("percussion", 2, Some(drums));
    let pads = [(37, drum("click"), -9.0), (60, drum("shaker"), -12.0), (62, drum("wood"), -9.0)];
    let on = b.samplers(perc, src, ins, &pads);
    let few = b.rings(src, &[(37, 12, 5, 0, 0.55, 1), (62, 20, 7, 2, 0.5, 2)], 0.0, human);
    b.clip(&on, &few, "three and five", 2, 15, &[(8, 8), (36, 8), (HOME, 6)]);
    let more = [(37, 12, 5, 0, 0.7, 1), (60, 16, 8, 2, 0.55, 0), (62, 20, 7, 2, 0.5, 2)];
    let more = b.rings(src, &more, 0.0, human);
    let p_main = b.clip(&on, &more, "with a shaker", 2, 15, &[(DROP, 16), (DROP_2, 16)]);

    // ---- low
    let low_end = b.group("low", 1, None);
    let (bass, src, ins) = b.track("bass", 1, Some(low_end));
    let bass_on = b.patch(bass, src, ins, BASS);
    let under = b.roll(&bass_on);
    let lazy = [(0, 5, 0, 0.9), (10, 3, 0, 0.8), (14, 2, 12, 0.6), (16, 5, 0, 0.9), (27, 2, 7, 0.65), (29, 3, 12, 0.7)];
    b.drawn(&bass_on, &under, "lazy", 1, 8, line(&DUSK_ROOTS, &lazy), &[(VERSE, 8)]);
    let b_main = b.drawn(&bass_on, &under, "with the 808", 1, 8, rolling(&GLOW_ROOTS), &[(56, 8)]);
    b.cc(
        b_main,
        bass_on.at(6),
        "cutoff",
        &[(0.0, 500.0, Curve::Bend(0.3)), (7.0, 1300.0, Curve::Linear), (8.0, 500.0, Curve::Hold)],
    );
    let (sub, src, ins) = b.track("sub", 1, Some(low_end));
    let sub_on = b.patch(sub, src, ins, SLIDING);
    let deep = b.roll(&sub_on);
    let s_main = b.drawn(&sub_on, &deep, "808", 1, 8, rolling(&GLOW_ROOTS), &[(DROP, 8), (DROP_2, 8)]);
    // the second time it stops with the drums
    let mut falling = rolling(&GLOW_ROOTS);
    falling.retain(|x| x.start < Ticks::sixteenths(120));
    b.drawn(&sub_on, &deep, "808, turning", 1, 8, falling, &[(24, 8), (56, 8)]);
    let held = [30, 33, 37, 35, 33, 33].iter().enumerate().map(|(i, r)| n(i as i64 * 32, 30, *r, 0.42)).collect();
    b.drawn(&sub_on, &deep, "long notes", 1, 12, held, &[(BREAK, 12)]);
    let last = vec![n(0, 30, 33, 0.5), n(32, 30, 35, 0.5), n(64, 40, 28, 0.5)];
    b.drawn(&sub_on, &deep, "landing", 1, 8, last, &[(HOME, 8)]);

    // ---- synths
    let music = b.group("synths", 6, None);
    let (pad, src, ins) = b.track("pads", 6, Some(music));
    let pad_ins = ins;
    let on = b.patch(pad, src, ins, PADS);
    let held = [("octave", 3.0), ("voicing", 3.0), ("gate", 1.0), ("vel", 0.7), ("bass", 1.0)];
    let ids = b.builder(&on, &held, &[]);
    b.chords(&on, &ids, "glow, near", 6, &GLOW, &[(0, 4)]);
    b.chords(&on, &ids, "dusk", 6, &DUSK, &[(VERSE, 8)]);
    b.chords(&on, &ids, "climb", 6, &CLIMB, &[(LIFT, 4), (LIFT_2, 4)]);
    let c_glow = b.chords(&on, &ids, "glow", 6, &GLOW, &[(DROP, 8), (24, 8), (DROP_2, 8), (56, 8)])[0];
    b.chords(&on, &ids, "dream", 6, &DREAM, &[(BREAK, 12)]);
    b.chords(&on, &ids, "land", 6, &LAND, &[(HOME, 8)]);

    // the chords as an arp; each part has its own way with it
    let (arp, src, ins) = b.track("arp", 5, Some(music));
    let arp_ins = ins;
    let arp_on = b.patch(arp, src, ins, PULSAR);
    let close = [("octave", 4.0), ("gate", 1.0), ("vel", 0.75)];
    let wide = [("octave", 4.0), ("voicing", 1.0), ("gate", 1.0), ("vel", 0.75)];
    type Link = (&'static str, &'static [(&'static str, f32)]);
    let drift: Link = (VELOCITY, &[("random", 0.22)]);
    let time: Link = (GROOVE, &[]);
    let up2 = [("octaves", 2.0), ("gate", 0.45)];
    let turn = [("octaves", 2.0), ("mode", 2.0), ("gate", 0.6)];
    let wander = b.builder(&arp_on, &close, &[(ARP, &turn), (CHANCE, &[("chance", 0.8)]), time, drift]);
    let skip = b.builder(&arp_on, &wide, &[(ARP, &up2), time, drift]);
    let run = b.builder(&arp_on, &close, &[(ARP, &up2), time, drift]);
    let selected = b.chords(&arp_on, &wander, "arp wanders", 5, &DUSK, &[(VERSE, 8)])[0];
    b.chords(&arp_on, &run, "arp climbs", 5, &CLIMB, &[(LIFT, 4), (LIFT_2, 4)]);
    let skips = b.chords(&arp_on, &skip, "arp skips", 5, &GLOW, &[(DROP, 8), (DROP_2, 8)]);
    b.chords(&arp_on, &run, "arp runs", 5, &GLOW, &[(24, 8), (56, 8)]);
    b.chords(&arp_on, &wander, "arp dreams", 5, &DREAM, &[(BREAK, 12)]);
    b.chords(&arp_on, &wander, "arp leaves", 5, &LAND, &[(HOME, 6)]);
    for ids in [&wander, &run, &skip] {
        b.moves(&arp_on, arp_on.at(11), "out", ids[1], "mode", 0.25);
    }
    let clock = b.notes(src, &[(EUCLID, &[("steps", 16.0), ("hits", 10.0)])])[0];
    b.cable(clock, "gate", skip[1], "clock");
    b.clocks.extend(skips.iter().map(|c| (*c, clock)));

    // each time the arp reaches its top a bell answers
    let (glass, src, ins) = b.track("bells", 3, Some(music));
    let on = b.patch(glass, src, ins, GLASS);
    let high = [("octave", 5.0), ("gate", 1.0), ("vel", 0.75)];
    let pick = [("rate", 2.0), ("mode", 3.0), ("octaves", 1.0), ("gate", 0.9)];
    let answer = b.builder(&on, &high, &[(ARP, &pick), (VELOCITY, &[("random", 0.35)])]);
    b.cable(on.at(8), "out", answer[1], "clock");
    b.chords(&on, &answer, "bells at dusk", 3, &DUSK, &[(VERSE, 8)]);
    let g_glow = b.chords(&on, &answer, "bells", 3, &GLOW, &[(DROP, 8), (24, 8), (DROP_2, 8), (56, 8)])[0];
    b.chords(&on, &answer, "bells in the dream", 3, &DREAM, &[(BREAK, 12)]);
    b.chords(&on, &answer, "bells leave", 3, &LAND, &[(HOME, 8)]);

    // plucked strings where there is room
    let (harp, src, ins) = b.track("harp", 2, Some(music));
    let on = b.patch(harp, src, ins, HARP);
    let broken = [("octave", 3.0), ("voicing", 4.0), ("rhythm", 9.0), ("gate", 0.95), ("vel", 0.72)];
    let loose: Link = (VELOCITY, &[("random", 0.35)]);
    let rolled = b.builder(&on, &broken, &[time, loose]);
    b.chords(&on, &rolled, "harp", 2, &DREAM, &[(BREAK, 12)]);
    b.chords(&on, &rolled, "harp lands", 2, &LAND, &[(HOME, 7)]);
    b.chords(&on, &rolled, "harp at dusk", 2, &DUSK_END, &[(8, 4)]);

    // the wall: pushed chords in the first drop, held ones later
    let (wall, src, ins) = b.track("wall", 4, Some(music));
    let wall_ins = ins;
    let wall_on = b.patch(wall, src, ins, WALL);
    let pushed = [("octave", 4.0), ("rhythm", 6.0), ("gate", 0.75), ("vel", 0.85)];
    let pushed = b.builder(&wall_on, &pushed, &[time]);
    let w_push = b.chords(&wall_on, &pushed, "wall, pushed", 4, &GLOW_BARE, &[(DROP_2, 8)])[0];
    let big = [("octave", 3.0), ("voicing", 4.0), ("gate", 0.97), ("vel", 0.85)];
    let big = b.builder(&wall_on, &big, &[]);
    let w_big = b.chords(&wall_on, &big, "wall, held", 4, &GLOW_BARE, &[(24, 8), (56, 8)]);
    let rising = [("octave", 4.0), ("rhythm", 3.0), ("gate", 0.55), ("vel", 0.8)];
    let rising = b.builder(&wall_on, &rising, &[time]);
    for clip in b.chords(&wall_on, &rising, "wall rises", 4, &CLIMB, &[(LIFT_2, 4)]) {
        for f in [3, 4] {
            b.cc(clip, wall_on.at(f), "cutoff", &[(0.0, 260.0, Curve::Bend(0.5)), (4.0, 6000.0, Curve::Linear)]);
        }
    }

    // ---- the figure
    let (mallet, src, ins) = b.track("mallet", 7, Some(music));
    let mal_ins = ins;
    let mal_on = b.patch(mallet, src, ins, MALLET);
    let hand = b.roll(&mal_on);
    let mut near = figure(0, 0.85);
    near.retain(|x| x.start < bars(4));
    let m_near = b.drawn(&mal_on, &hand, "figure, near", 7, 4, near, &[(0, 4)]);
    let asking = ASKING.map(|(s, l, p)| n(s, l, p, 0.75)).to_vec();
    b.drawn(&mal_on, &hand, "figure, asking", 7, 8, asking, &[(VERSE, 8)]);
    let m_whole = b.drawn(&mal_on, &hand, "figure", 7, 8, figure(0, 0.95), &[(DROP, 8), (DROP_2, 8)]);
    // the second time small notes run between the big ones, each by chance
    let mut more = answered(0, 0.95);
    for (at, p) in [(7, 95), (9, 92), (28, 90), (30, 92), (60, 92), (62, 95), (71, 95), (73, 92), (92, 90), (94, 95)] {
        let pan = Expr { pan: if at % 4 < 2 { 0.5 } else { -0.5 }, pan_range: 0.5, ..Expr::NONE };
        more.push(Note { chance: 0.7, expr: pan, ..n(at, 1, p, 0.5) });
    }
    b.drawn(&mal_on, &hand, "figure, again", 7, 8, more, &[(24, 8), (56, 8)]);
    // the lifts take its first notes round and round
    let wind =
        (0..56).map(|s| n(s, 1, [76, 80, 83][s as usize % 3] + if s >= 32 { 12 } else { 0 }, 0.4 + 0.008 * s as f32));
    b.drawn(&mal_on, &hand, "figure, winding", 7, 4, wind.collect(), &[(LIFT, 4), (LIFT_2, 4)]);
    let mut bye = figure(0, 0.75);
    bye.retain(|x| x.start < bars(2));
    bye.extend(
        [(64, 2, 88), (66, 2, 87), (68, 4, 83), (74, 2, 80), (76, 2, 83), (78, 14, 92)]
            .map(|(s, l, p)| n(s, l, p, 0.7)),
    );
    let m_bye = b.drawn(&mal_on, &hand, "figure, leaving", 7, 8, bye, &[(HOME, 8)]);

    // saws that play it an octave down in the drops
    let (saws, src, ins) = b.track("saws", 4, Some(music));
    let saw_ins = ins;
    let saw_on = b.patch(saws, src, ins, SIGNAL);
    let hand = b.roll(&saw_on);
    let s_fig = b.drawn(&saw_on, &hand, "figure, saws", 4, 8, figure(-12, 0.9), &[(DROP, 8)]);
    b.drawn(&saw_on, &hand, "answer, saws", 4, 8, answered(-12, 0.9), &[(24, 8), (56, 8)]);

    // ---- the lead, phrased as a singer would
    let (lead, src, ins) = b.track("lead", 3, Some(music));
    let lead_ins = ins;
    let lead_on = b.patch(lead, src, ins, LEAD);
    let voice = b.notes(src, &[(PIANO_ROLL, &[(sat_modules::MORE, 1.0)])]);
    let dream = sung(&mut b, &[&DREAMING[..], &WAKING[..]].concat());
    let l_dream = b.drawn(&lead_on, &voice, "dreaming", 3, 12, dream, &[(BREAK, 12)]);
    let below = sung(&mut b, &BELOW);
    b.drawn(&lead_on, &voice, "dreaming, below", 3, 8, below, &[(DROP_2, 16)]);

    // a voice that is not one answers in the gaps of the figure
    let (talk, src, ins) = b.track("voice", 1, Some(music));
    let talk_on = b.patch(talk, src, ins, TALK);
    let mouth = b.notes(src, &[(PIANO_ROLL, &[(sat_modules::MORE, 1.0)])]);
    let mut words = Vec::new();
    for (i, (p, q)) in [(64, 66), (63, 68), (64, 66), (68, 66)].into_iter().enumerate() {
        for (s, l, p, from, to) in [(8, 1, p, 0.7, 0.9), (9, 1, p + 12, 0.2, 0.4), (30, 2, q, 0.1, 0.8)] {
            let (id, end) = (CurveId::from_u128(b.fixed_id()), l as f64 / 16.0);
            let slide = [bp(0.0, from, Curve::Linear), bp(end, to, Curve::Linear)].into_iter().collect();
            b.ops.push(Op::SetCurves { id, curves: NoteCurves { slide, ..NoteCurves::default() } });
            let mut note = n(i as i64 * 32 + s, l, p, 0.85);
            note.expr.curves = Some(id);
            words.push(note);
        }
    }
    b.drawn(&talk_on, &mouth, "voice", 1, 8, words, &[(24, 8), (DROP_2, 16)]);

    // ---- recordings
    let (fx, _, _) = b.track("transitions", 5, None);
    let secs = |s: &sat_disk::Sample| s.l.len() as f32 / s.rate;
    let long = |s: f32| Ticks::sixteenths((s * BPM / 15.0).ceil().max(1.0) as i64);
    let whole = |audio: AudioId, name: &str| AudioClip::single(Take { audio, name: name.into(), offset: 0 });
    let riser = pool(&mut b, 0xc1, "riser", &snd.riser);
    let impact = pool(&mut b, 0xc2, "impact", &snd.impact);
    let fall = pool(&mut b, 0xc3, "downlifter", &snd.downlifter);
    let back = pool(&mut b, 0xc4, "reverse crash", &snd.reverse);
    b.audio_clip(fx, "riser", 5, bars(LIFT_2), bars(4) - Ticks::quarters(2), whole(riser, "riser"));
    for at in [DROP, BREAK, DROP_2, HOME] {
        b.audio_clip(fx, "impact", 5, bars(at), long(secs(&snd.impact)), whole(impact, "impact"));
    }
    for at in [34, 66] {
        b.audio_clip(fx, "downlifter", 5, bars(at), long(secs(&snd.downlifter)), whole(fall, "downlifter"));
    }
    let rev = long(secs(&snd.reverse));
    for end in [24, 56] {
        b.audio_clip(fx, "reverse crash", 5, bars(end) - rev, rev, whole(back, "reverse crash"));
    }
    let (candy, _, _) = b.track("details", 2, None);
    let small: Vec<(&str, AudioId, f32)> = snd
        .candy
        .iter()
        .enumerate()
        .map(|(i, (name, s))| (*name, pool(&mut b, 0xd0 + i as u128, name, s), secs(s)))
        .collect();
    for (bar, s, name) in [
        (7, 12, "bubbles"),
        (15, 8, "stutter"),
        (19, 12, "glitch"),
        (23, 8, "chimes"),
        (27, 12, "bubbles"),
        (31, 8, "sub drop"),
        (35, 8, "chimes"),
        (47, 8, "stutter"),
        (51, 12, "glitch"),
        (55, 0, "whoosh"),
        (59, 12, "bubbles"),
        (63, 8, "sub drop"),
        (69, 0, "chimes"),
    ] {
        let (_, id, secs) = small.iter().find(|x| x.0 == name).expect("a sound");
        b.audio_clip(candy, name, 2, bars(bar) + Ticks::sixteenths(s), long(*secs), whole(*id, name));
    }
    let (bed, _, _) = b.track("air", 6, None);
    let (crackle, wind) = (pool(&mut b, 0xe0, "crackle", &snd.vinyl), pool(&mut b, 0xe1, "wind", &snd.air));
    for (at, o) in [(0, 0), (4, 0), (8, 4), (64, 0), (68, 2)] {
        b.audio_clip(
            bed,
            "crackle",
            6,
            bars(at),
            bars(4),
            AudioClip { fade_out: bars(o), ..whole(crackle, "crackle") },
        );
    }
    let wind = AudioClip { fade_in: bars(2), fade_out: bars(4), ..whole(wind, "wind") };
    b.audio_clip(bed, "wind", 6, bars(BREAK), bars(14), wind);

    // ---- the launcher
    let scenes: [(&str, Vec<(TrackId, ClipId)>); 3] = [
        ("near", vec![(mallet, m_near)]),
        (
            "drop",
            vec![
                (kick, k_main),
                (kit, t_main),
                (perc, p_main),
                (bass, b_main),
                (sub, s_main),
                (pad, c_glow),
                (arp, skips[0]),
                (glass, g_glow),
                (wall, w_push),
                (mallet, m_whole),
                (saws, s_fig),
            ],
        ),
        ("dream", vec![(lead, l_dream), (wall, w_big[0]), (mallet, m_bye)]),
    ];
    for (i, (name, slots)) in scenes.into_iter().enumerate() {
        let id = SceneId::from_u128(b.fixed_id());
        b.ops.push(Op::AddScene { id, name: name.into(), index: i });
        for (track, clip) in slots {
            b.ops.push(Op::SetSlot { scene: id, track, clip: Some(clip) });
        }
    }

    // ---- returns, faders
    let hall = b.ret("hall", 6);
    let echo = b.ret("echo", 3);
    let room = b.ret("room", 0);
    let pluck = b.ret("pluck echo", 7);
    for (track, target, level_db) in [
        (pad, hall, -8.0),
        (arp, hall, -15.0),
        (arp, echo, -14.0),
        (glass, hall, -7.0),
        (glass, pluck, 0.0),
        (harp, hall, -9.0),
        (harp, pluck, 0.0),
        (wall, hall, -13.0),
        (mallet, hall, -11.0),
        (mallet, pluck, -3.0),
        (saws, hall, -16.0),
        (lead, hall, -9.0),
        (lead, echo, -11.0),
        (talk, hall, -8.0),
        (talk, echo, -8.0),
        (kit, room, -12.0),
        (kit, hall, -24.0),
        (ring, hall, -14.0),
        (bell, room, -14.0),
        (bell, pluck, -14.0),
        (perc, room, -12.0),
        (perc, echo, -15.0),
        (candy, hall, -10.0),
        (candy, echo, -6.0),
        (fx, hall, -10.0),
    ] {
        b.ops.push(Op::AddSend { track, target, level_db, pre_fader: false });
    }
    for (track, db) in [
        (drums, 0.0),
        (kick, 1.0),
        (kit, 5.0),
        (ring, -9.0),
        (perc, -5.0),
        (bell, -5.0),
        (low_end, 0.0),
        (bass, -3.0),
        (sub, -2.5),
        (music, 0.0),
        (pad, 1.5),
        (arp, -2.5),
        (glass, -7.0),
        (harp, -3.0),
        (wall, 0.0),
        (mallet, 0.0),
        (saws, -3.0),
        (lead, -3.5),
        (talk, -5.0),
        (fx, -11.0),
        (candy, -10.0),
        (bed, -19.0),
        (hall, -5.0),
        (echo, -8.0),
        (room, -9.0),
        (pluck, 0.0),
    ] {
        b.ops.push(Op::SetValue { target: ParamTarget::Gain(track), value: db });
    }
    for (track, pan) in [(glass, -0.25), (perc, 0.15), (bell, -0.18), (harp, 0.12), (ring, -0.1), (talk, 0.2)] {
        b.ops.push(Op::SetValue { target: ParamTarget::Pan(track), value: pan });
    }

    // ---- fx: the kick (bus a) pushes what holds out of its way, the lead and
    // the mallet (bus b) what is behind them, and the plucks (bus c) their own
    // echo, which so comes up between the notes
    const KICK: usize = 0;
    const TUNES: usize = 1;
    const PLUCKS: usize = 2;
    let pumped =
        |ratio: f32, release: f32| [("thresh", -30.0), ("ratio", ratio), ("attack", 0.001), ("release", release)];
    let (hard, easy, some) = (pumped(2.4, 0.2), pumped(1.7, 0.2), pumped(1.3, 0.12));
    // (the 808 only lets the click through: its own hit is part of the kick)
    let quick = pumped(1.8, 0.07);
    let behind = [("thresh", -26.0), ("ratio", 1.4), ("attack", 0.008), ("release", 0.2)];
    let above = |hz: f32| [("mode", 2.0), ("cutoff", hz), ("res", 0.0)];
    let echoing = |len: f32, feedback: f32, hz: f32, mix: f32| {
        [("sync", 1.0), ("len", len), ("feedback", feedback), ("mode", 1.0), ("cutoff", hz), ("mix", mix)]
    };
    let kick_fx = b.fx(
        &doc,
        kick,
        &[
            (EQ, &[("mid", -2.0), ("high", 3.0), ("freq", 350.0)]),
            (DRIVE, &[("drive", 5.0), ("level", -2.0), ("mix", 0.4)]),
        ],
    );
    b.key(&doc, kick, kick_fx[1], KICK, None);
    b.fx(
        &doc,
        kit,
        &[
            (FX_FILTER, &above(190.0)),
            (DRIVE, &[("drive", 7.0), ("tone", 16_000.0), ("level", -4.0)]),
            (COMP, &[("thresh", -18.0), ("ratio", 2.5), ("attack", 0.008), ("release", 0.08), ("makeup", 2.0)]),
            (LIMITER, &[("ceiling", -6.0), ("release", 0.04)]),
        ],
    );
    b.fx(&doc, ring, &[(FX_FILTER, &above(500.0))]);
    b.fx(
        &doc,
        perc,
        &[(FX_FILTER, &above(180.0)), (DELAY, &[("sync", 1.0), ("len", 5.0), ("feedback", 0.4), ("mix", 0.3)])],
    );
    let drum_bus = b.fx(
        &doc,
        drums,
        &[
            (FX_FILTER, &[("mode", 2.0), ("cutoff", 20.0), ("res", 0.2)]),
            (COMP, &[("thresh", -12.0), ("ratio", 2.0), ("attack", 0.02), ("release", 0.12), ("makeup", 1.0)]),
            (DRIVE, &[("drive", 7.0), ("tone", 12_000.0), ("level", -3.0), ("mix", 0.35)]),
        ],
    );
    let bass_fx = b.fx(
        &doc,
        bass,
        &[
            (FX_FILTER, &above(95.0)),
            (DRIVE, &[("drive", 8.0), ("tone", 6000.0), ("level", -2.0), ("mix", 0.4)]),
            (COMP, &[("thresh", -16.0), ("ratio", 3.0), ("attack", 0.008), ("release", 0.08), ("makeup", 2.0)]),
            (COMP, &hard),
            (UTILITY, &[("width", 0.0)]),
        ],
    );
    b.ducked_by(&doc, bass, bass_fx[3], KICK);
    let sub_fx = b.fx(
        &doc,
        sub,
        &[
            (DRIVE, &[("drive", 26.0), ("bias", 0.25), ("tone", 4500.0), ("level", -6.0), ("mix", 0.65)]),
            // what a phone's speaker has of it
            (EQ, &[("mid", 5.0), ("freq", 550.0)]),
            (COMP, &quick),
            (UTILITY, &[("width", 0.0)]),
        ],
    );
    b.ducked_by(&doc, sub, sub_fx[2], KICK);
    let pad_fx = b.fx(
        &doc,
        pad,
        &[
            (CHORUS, &[("rate", 0.35), ("depth", 0.55), ("delay", 0.016), ("mix", 0.4)]),
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 900.0), ("res", 0.1)]),
            (FX_FILTER, &above(180.0)),
            (EQ, &[("mid", -3.5), ("high", 1.5), ("freq", 420.0)]),
            (COMP, &hard),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, pad, pad_fx[4], KICK);
    b.ducked_by(&doc, pad, pad_fx[5], TUNES);
    let arp_fx = b.fx(
        &doc,
        arp,
        &[
            (PHASER, &[("rate", 0.13), ("depth", 0.6), ("feedback", 0.35), ("mix", 0.35)]),
            (FILTER_DELAY, &echoing(8.0, 0.45, 1800.0, 0.28)),
            (FX_FILTER, &above(350.0)),
            (COMP, &easy),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, arp, arp_fx[3], KICK);
    b.ducked_by(&doc, arp, arp_fx[4], TUNES);
    let glass_fx =
        b.fx(&doc, glass, &[(CHORUS, &[("rate", 0.5), ("depth", 0.35), ("mix", 0.35)]), (FX_FILTER, &above(700.0))]);
    b.key(&doc, glass, glass_fx[1], PLUCKS, None);
    let harp_fx = b.fx(
        &doc,
        harp,
        &[
            (FX_FILTER, &above(160.0)),
            (EQ, &[("mid", -2.0), ("freq", 500.0), ("high", 2.0)]),
            (CHORUS, &[("rate", 0.25), ("depth", 0.3), ("mix", 0.3)]),
            (COMP, &[("thresh", -22.0), ("ratio", 2.5), ("attack", 0.012), ("release", 0.15), ("makeup", 3.0)]),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, harp, harp_fx[4], TUNES);
    b.key(&doc, harp, harp_fx[3], PLUCKS, None);
    let wall_fx = b.fx(
        &doc,
        wall,
        &[
            // chops the last half bar of a line, only in the held regions
            (TREMOLO, &[("sync", 1.0), ("len", length("1/16")), ("wave", 2.0), ("depth", 0.95)]),
            (FX_FILTER, &above(230.0)),
            (DRIVE, &[("drive", 6.0), ("tone", 14_000.0), ("level", -2.0), ("mix", 0.4)]),
            (EQ, &[("mid", -3.5), ("high", 1.5), ("freq", 900.0)]),
            (COMP, &hard),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, wall, wall_fx[4], KICK);
    b.ducked_by(&doc, wall, wall_fx[5], TUNES);
    let mal_fx = b.fx(
        &doc,
        mallet,
        &[
            (FX_FILTER, &above(220.0)),
            (COMP, &[("thresh", -22.0), ("ratio", 3.0), ("attack", 0.006), ("release", 0.12), ("makeup", 5.0)]),
            (EQ, &[("mid", 1.5), ("freq", 2200.0), ("high", 2.0)]),
            (CHORUS, &[("rate", 0.6), ("depth", 0.25), ("mix", 0.3)]),
            (LIMITER, &[("ceiling", -6.0), ("release", 0.05)]),
        ],
    );
    b.key(&doc, mallet, mal_fx[2], TUNES, None);
    b.key(&doc, mallet, mal_fx[2], PLUCKS, None);
    let saw_fx = b.fx(
        &doc,
        saws,
        &[
            (FX_FILTER, &above(260.0)),
            (COMP, &[("thresh", -22.0), ("ratio", 4.0), ("attack", 0.002), ("release", 0.09), ("makeup", 6.0)]),
            (CHORUS, &[("rate", 0.6), ("depth", 0.35), ("mix", 0.4)]),
            (COMP, &some),
            (LIMITER, &[("ceiling", -7.0), ("release", 0.05)]),
        ],
    );
    b.ducked_by(&doc, saws, saw_fx[3], KICK);
    let lead_fx = b.fx(
        &doc,
        lead,
        &[
            (DRIVE, &[("drive", 9.0), ("tone", 9000.0), ("level", -3.0), ("mix", 0.45)]),
            (COMP, &[("thresh", -20.0), ("ratio", 3.0), ("attack", 0.01), ("release", 0.12), ("makeup", 3.0)]),
            (CHORUS, &[("rate", 0.5), ("depth", 0.35), ("mix", 0.4)]),
            (EQ, &[("low", -5.0), ("mid", 2.0), ("high", 1.5), ("freq", 2200.0)]),
            (COMP, &some),
        ],
    );
    b.ducked_by(&doc, lead, lead_fx[4], KICK);
    b.key(&doc, lead, lead_fx[3], TUNES, None);
    b.fx(
        &doc,
        talk,
        &[
            (FX_FILTER, &above(300.0)),
            (FLANGER, &[("rate", 0.2), ("depth", 0.5), ("feedback", 0.3), ("mix", 0.3)]),
            (COMP, &[("thresh", -22.0), ("ratio", 4.0), ("attack", 0.002), ("release", 0.08), ("makeup", 4.0)]),
        ],
    );
    b.fx(&doc, bed, &[(FX_FILTER, &above(300.0))]);
    let hall_fx = b.fx(
        &doc,
        hall,
        &[
            (HALL, &[("size", 0.85), ("decay", 4.5), ("pre", 0.03), ("damp", 9000.0), ("mod", 0.5), ("mix", 1.0)]),
            (FX_FILTER, &above(450.0)),
            (COMP, &easy),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, hall, hall_fx[2], KICK);
    b.ducked_by(&doc, hall, hall_fx[3], TUNES);
    let echo_fx = b.fx(&doc, echo, &[(FILTER_DELAY, &echoing(6.0, 0.5, 1900.0, 1.0)), (UTILITY, &[("width", 1.3)])]);
    // dotted eighths from side to side, duller each time, over the sixteenths
    let pluck_fx = b.fx(
        &doc,
        pluck,
        &[
            (
                FILTER_DELAY,
                &[
                    ("sync", 1.0),
                    ("len", length("1/8.")),
                    ("feedback", 0.66),
                    ("mode", 0.0),
                    ("cutoff", 4200.0),
                    ("res", 0.1),
                    ("ping", 1.0),
                    ("mix", 1.0),
                ],
            ),
            (FX_FILTER, &above(450.0)),
            (CHORUS, &[("rate", 0.3), ("depth", 0.3), ("mix", 0.3)]),
            (COMP, &[("thresh", -28.0), ("ratio", 1.6), ("attack", 0.004), ("release", 0.14)]),
        ],
    );
    b.ducked_by(&doc, pluck, pluck_fx[3], PLUCKS);
    b.fx(&doc, room, &[(REVERB, &[("size", 0.25), ("decay", 0.6), ("pre", 0.01), ("lowcut", 400.0), ("mix", 1.0)])]);
    b.fx(
        &doc,
        doc.master,
        &[
            (COMP, &[("thresh", -12.0), ("ratio", 1.6), ("attack", 0.03), ("release", 0.15)]),
            (EQ, &[("low", -0.5), ("mid", -1.5), ("freq", 800.0), ("high", 2.5)]),
            (UTILITY, &[("gain", 5.0)]),
            (LIMITER, &[("ceiling", -3.0), ("release", 0.1)]),
        ],
    );

    b.macro_slot(pad_ins, 0, "tone", &[(FILTER, "cutoff", 0.3, 0.8)]);
    b.macro_slot(arp_ins, 0, "tail", &[(ADSR, "d", 0.4, 0.8), (ADSR, "r", 0.4, 0.8)]);
    b.macro_slot(wall_ins, 0, "wide", &[(UNISON, "detune", 0.0, 0.6)]);
    b.macro_slot(mal_ins, 0, "tine", &[(FM_OP, "level", 0.0, 1.0)]);
    b.macro_slot(saw_ins, 0, "snap", &[(LADDER, "amount", 0.5, 1.0)]);
    b.macro_slot(lead_ins, 0, "glide", &[(SLEW, "rise", 0.0, 0.7), (SLEW, "fall", 0.0, 0.7)]);

    // ---- automation along the song
    let m = |module: ModuleId, param: &str| ParamTarget::Module { module, param: param.into() };
    let (hold, flat) = (Curve::Hold, Curve::Linear);
    b.lane(
        m(pad_fx[1], "cutoff"),
        &[
            (0.0, 700.0, flat),
            (4.0, 1400.0, flat),
            (12.0, 2600.0, Curve::Bend(-0.3)),
            (15.5, 600.0, hold),
            (16.0, 6000.0, hold),
            (32.0, 1300.0, Curve::Bend(0.3)),
            (44.0, 6000.0, Curve::Bend(-0.3)),
            (47.5, 600.0, hold),
            (48.0, 8000.0, hold),
            (64.0, 6000.0, Curve::Bend(-0.3)),
            (72.0, 500.0, flat),
        ],
    );
    b.lane(
        m(arp_on.at(7), "cutoff"),
        &[
            (4.0, 400.0, Curve::Bend(0.3)),
            (12.0, 1000.0, Curve::Bend(0.4)),
            (16.0, 3500.0, hold),
            (16.1, 1000.0, flat),
            (24.0, 1300.0, flat),
            (32.0, 2400.0, hold),
            (32.1, 400.0, Curve::Bend(0.3)),
            (44.0, 1000.0, Curve::Bend(0.4)),
            (48.0, 3500.0, hold),
            (48.1, 1200.0, flat),
            (64.0, 2600.0, Curve::Bend(-0.3)),
            (70.0, 400.0, flat),
        ],
    );
    b.lane(
        m(saw_on.at(7), "cutoff"),
        &[(16.0, 900.0, flat), (32.0, 2200.0, hold), (48.0, 1300.0, flat), (64.0, 2600.0, flat)],
    );
    b.lane(
        m(lead_on.at(10), "cutoff"),
        &[(32.0, 1000.0, flat), (44.0, 2600.0, hold), (48.0, 2200.0, flat), (64.0, 3800.0, flat)],
    );
    b.lane(
        m(drum_bus[0], "cutoff"),
        &[
            (0.0, 20.0, hold),
            (12.0, 60.0, Curve::Bend(0.6)),
            (15.9, 700.0, hold),
            (16.0, 20.0, hold),
            (44.0, 60.0, Curve::Bend(0.5)),
            (47.9, 900.0, hold),
            (48.0, 20.0, hold),
        ],
    );
    b.lane(
        m(hall_fx[0], "decay"),
        &[(0.0, 4.5, hold), (16.0, 3.0, hold), (32.0, 6.0, hold), (48.0, 3.0, hold), (64.0, 7.0, hold)],
    );
    b.lane(
        m(echo_fx[0], "feedback"),
        &[(0.0, 0.5, hold), (31.0, 0.78, hold), (33.0, 0.5, hold), (63.0, 0.75, Curve::Bend(0.4)), (71.0, 0.4, flat)],
    );
    // the end of a line is thrown into the echo
    // (its echo is louder where there is room for it)
    let mut throws: Vec<(f64, f32, Curve)> = vec![(0.0, 1.0, hold)];
    for at in [3.5, 11.25, 19.5, 23.5, 31.5, 51.5, 55.5, 63.5, 69.0] {
        let usual = if (16.0..32.0).contains(&at) || (48.0..64.0).contains(&at) { -2.0 } else { 1.0 };
        throws.extend([(at, 4.0, hold), (at + 0.4, usual, hold)]);
    }
    throws.extend([(16.0, -2.0, hold), (32.0, 1.0, hold), (48.0, -2.0, hold), (64.0, 1.0, hold)]);
    throws.sort_by(|a, b| a.0.total_cmp(&b.0));
    b.lane(ParamTarget::SendLevel { track: mallet, target: pluck }, &throws);
    // for two beats before each drop all is still
    b.lane(
        ParamTarget::Gain(music),
        &[
            (0.0, -2.5, hold),
            (4.0, -3.0, hold),
            (12.0, -3.5, flat),
            (15.49, -1.5, hold),
            (15.5, -18.0, hold),
            (16.0, 0.0, hold),
            (32.0, -2.5, flat),
            (44.0, -4.5, flat),
            (47.49, -3.5, hold),
            (47.5, -18.0, hold),
            (48.0, 0.0, hold),
            (64.0, -2.0, hold),
            (69.0, -2.0, Curve::Bend(0.3)),
            (72.0, -8.0, flat),
        ],
    );
    for (track, points) in [
        (mallet, vec![(0.0, -7.0), (4.0, -4.0), (16.0, -2.5), (32.0, -3.0), (48.0, -2.0), (56.0, -3.0), (64.0, -5.0)]),
        (lead, vec![(32.0, -6.5), (48.0, -5.0), (56.0, -4.5)]),
        (arp, vec![(4.0, -4.0), (16.0, -1.0), (32.0, -3.5), (48.0, -1.0), (64.0, -4.0)]),
        (glass, vec![(4.0, -8.0), (16.0, -4.5), (32.0, -6.5), (48.0, -4.5), (64.0, -7.0)]),
        (harp, vec![(8.0, -7.5), (32.0, -3.0), (64.0, -4.0)]),
        // what comes before a drop leaves it room to be big
        (drums, vec![(0.0, -3.5), (16.0, 0.0), (32.0, -3.0), (48.0, 0.0), (64.0, -2.5)]),
        (low_end, vec![(0.0, -3.5), (16.0, 0.0), (32.0, -2.0), (48.0, 0.0), (64.0, -2.5)]),
    ] {
        let steps: Vec<(f64, f32, Curve)> = points.into_iter().map(|(at, db)| (at, db, hold)).collect();
        b.lane(ParamTarget::Gain(track), &steps);
    }

    // ---- song settings
    b.ops.push(Op::SetKey { key: Key { root: 4, scale: 1 } });
    b.ops.push(Op::SetGroove { groove: sat_modules::groove::named("mpc 16-54").expect("a groove") });
    let tempo = doc.tempo_lane;
    let slowing = [bp(0.0, BPM, hold), bp(68.0, BPM, flat), bp(72.0, 126.0, flat)];
    b.ops.push(Op::SetLanePoints { id: tempo, points: slowing.into_iter().collect() });
    b.ops.push(Op::SetLoop { range: LoopRange { start: bars(DROP), end: bars(DROP + 8), enabled: true } });
    let parts = [
        ("near", 0, 6),
        ("dusk", VERSE, 1),
        ("lift", LIFT, 4),
        ("glow", DROP, 3),
        ("dream", BREAK, 6),
        ("lift 2", LIFT_2, 4),
        ("both", DROP_2, 3),
        ("home", HOME, 6),
    ];
    b.sections(&parts, END);

    b.settle(&mut doc);
    // the chopper works only at the end of the held regions
    let walls: Vec<ClipId> = b.plays.iter().map(|p| p.0).filter(|c| doc.clips[c].track == wall).collect();
    for clip in walls {
        let ops = sat_modules::blocks::switch(&doc, wall_fx[0], clip, false);
        carry_out(&mut doc, ops);
    }
    for clip in w_big {
        let end = Vector::unit(Block::over(bars(7) + Ticks::quarters(2), bars(8)));
        carry_out(&mut doc, vec![Op::SetBlocks { clip, module: wall_fx[0], blocks: end }]);
    }
    b.finish(&mut doc);
    Demo { doc, selected, sounds }
}

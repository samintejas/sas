//! The song, "ember tide": two minutes in E major over a half-time beat. A
//! small falling figure on a harp is there from the first second, and echoes in
//! dotted eighths; the drops give it an 808, rolling hats, strings, a guitar
//! and an arp, and soft bells on the strong beats. Guitar, harp, bells, piano
//! and strings are recordings that come with the app. The break has a tune of
//! its own, which the last drop plays under the figure.

use super::*;
use crate::demo_sounds;
use sat_modules::chords::quality::{DOM7, SUS4};
use sat_modules::fx::{DELAY, SCOPE, SPECTRUM};
use sat_modules::instrument::MULTI;
use sat_modules::keymap;

use sat_dsp::sync::length;

/// Its tempo.
pub const BPM: f32 = 143.0;

/// The bars where each part starts.
const VERSE: i64 = 4;
const LIFT: i64 = 12;
const DROP: i64 = 16;
const BREAK: i64 = 32;
const LIFT_2: i64 = 44;
const DROP_2: i64 = 48;
const HOME: i64 = 64;
const END: i64 = 72;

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

/// The 808: it seldom slides, and has enough grit to be heard on small speakers.
const SLIDING: Patch = (
    &[(
        BASS_808,
        P,
        &[("level", 0.0), ("decay", 1.3), ("punch", 4.0), ("drive", 0.5), ("glide", 0.07), ("tone", 2600.0)],
    )],
    &[(0, "pitch", 1, "pitch"), (0, "gate", 1, "gate"), (0, "vel", 1, "vel")],
);

/// A recorded harp, with a little of a struck tine on top that is gone at
/// once. The harder the hit, the more of the tine.
const STRUCK: Patch = (
    &[
        (MULTI, P, &[]),
        (ADSR, P, &[("a", 0.001), ("d", 0.12), ("s", 0.0), ("r", 0.1)]),
        (MATH, P, &[("mode", 2.0), ("b", 1.0)]),
        (FM_OP, P, &[("ratio", 12.0), ("level", 0.55)]),
        (FM_OP, P, &[("ratio", 3.0), ("fm", 0.28), ("level", 0.8)]),
        (ADSR, P, &[("a", 0.002), ("d", 0.3), ("s", 0.0), ("r", 0.2)]),
        (VCA, P, &[]),
        (MIXER, P, &[("g1", 0.0), ("g2", -15.0), ("g3", -60.0)]),
        (VOICE_OUT, P, &[("voices", 12.0), ("level", 0.0)]),
    ],
    &[
        (0, "pitch", 1, "pitch"),
        (0, "gate", 1, "gate"),
        (0, "vel", 1, "vel"),
        (0, "gate", 2, "gate"),
        (2, "env", 3, "a"),
        (0, "vel", 3, "b"),
        (0, "pitch", 4, "pitch"),
        (3, "out", 4, "amp"),
        (0, "pitch", 5, "pitch"),
        (4, "out", 5, "fm"),
        (0, "gate", 6, "gate"),
        (5, "out", 7, "in"),
        (6, "env", 7, "cv"),
        (1, "out", 8, "1"),
        (7, "out", 8, "2"),
        (8, "out", 9, "in"),
    ],
);
/// A recorded instrument as it is.
const RECORDED: Patch = (&[(MULTI, P, &[])], &[(0, "pitch", 1, "pitch"), (0, "gate", 1, "gate"), (0, "vel", 1, "vel")]);

/// Ops that load the recordings called `name` into the multisampler
/// `module`, with `knobs` as given.
fn load(doc: &Document, module: ModuleId, name: &str, knobs: &[(&'static str, f32)]) -> Vec<Op> {
    let mut x = keymap::recorded(name).expect("a recorded instrument");
    x.knobs.extend(knobs.iter().copied());
    keymap::load(doc, module, x)
}

/// `notes` as a hand on a guitar's neck plays them: long ones are bent up to,
/// the bigger bends a whole tone, and shake once they have rung for a while.
/// Long is from `held` sixteenths on.
fn fretted(b: &mut B, notes: &[(i64, i64, u8)], held: i64) -> Vec<Note> {
    let mut out = Vec::new();
    let mut long = 0;
    for (s, l, p) in notes {
        let mut note = n(*s, *l, *p, if *s % 16 == 0 { 0.95 } else { 0.78 });
        if *l >= held {
            let (id, end) = (CurveId::from_u128(b.fixed_id()), *l as f64 / 16.0);
            let (from, over) = if long % 3 == 1 { (-2.0, 0.11) } else { (-0.35, 0.03) };
            long += 1;
            let mut bend =
                vec![bp(0.0, from, Curve::Hold), bp(0.02, from, Curve::Linear), bp(over, 0.0, Curve::Linear)];
            // five and a half times a second, a point at every turn and between
            let (step, still) = (5.5f64.recip() / 4.0 * BPM as f64 / 240.0, (end * 0.35).max(over + 0.08));
            for i in 0.. {
                let at = still + step * i as f64;
                if at >= end {
                    break;
                }
                let depth = 0.3 * ((at - still) / (end * 0.4)).min(1.0) as f32;
                bend.push(bp(at, depth * [0.0, 1.0, 0.0, -0.6][i % 4], Curve::Linear));
            }
            b.ops.push(Op::SetCurves {
                id,
                curves: NoteCurves { bend: bend.into_iter().collect(), ..NoteCurves::default() },
            });
            note.expr.curves = Some(id);
        }
        out.push(note);
    }
    out
}

fn figure(up: i8, vel: f32) -> Vec<Note> {
    let [a, b, c, d] = &FIGURE;
    tune(&[a, b, c, d], up, vel)
}

fn answered(up: i8, vel: f32) -> Vec<Note> {
    tune(&[&FIGURE[0], &ANSWER[0], &FIGURE[2], &ANSWER[1]], up, vel)
}

/// Builds the song.
pub fn demo() -> Demo {
    let mut doc = Document::new(43);
    let mut b = B { ops: Vec::new(), ids: 0x2000, plays: Vec::new(), clocks: Vec::new(), lanes: Vec::new() };
    let mut sounds = sat_disk::Pool::new();
    let snd = demo_sounds::of_song();
    let mut pool = |b: &mut B, id: u128, name: &str, s: &sat_disk::Sample| -> AudioId {
        let f = sounds.add_with_id(AudioId::from_u128(0x1000 + id), name, s.clone());
        b.ops.push(Op::AddAudio { file: f.clone() });
        f.id
    };
    let club: Vec<(&str, AudioId)> =
        snd.club.iter().enumerate().map(|(i, (name, s))| (*name, pool(&mut b, 0xa0 + i as u128, name, s))).collect();
    let drum = |name: &str| club.iter().find(|c| c.0 == name).expect("a drum").1;
    let crash = pool(&mut b, 0xbf, "crash", &demo_sounds::hit("crash"));
    let human: Chain = &[(GROOVE, &[("random", 0.08)]), (VELOCITY, &[("random", 0.2)])];

    // ---- drums: half time, one clap to a bar
    let drums = b.group("drums", 0, None);
    let (kick, src, ins) = b.track("kick", 0, Some(drums));
    let on = b.samplers(kick, src, ins, &[(36, drum("deep kick"), -1.0)]);
    let low = b.roll(&on);
    let hits = |at: &[(i64, f32)]| at.iter().map(|(s, v)| n(*s, 1, 36, *v)).collect::<Vec<_>>();
    let few = hits(&[(0, 0.9), (10, 0.7), (16, 0.9), (26, 0.65)]);
    b.drawn(&on, &low, "soft", 0, 2, few, &[(VERSE, 8), (40, 4), (HOME, 4)]);
    let k_main = hits(&[(0, 1.0), (7, 0.75), (10, 0.95), (16, 1.0), (19, 0.8), (26, 0.95)]);
    let k_main = b.drawn(&on, &low, "half time", 0, 2, k_main, &[(DROP, 14), (DROP_2, 14)]);
    let turn = hits(&[(0, 1.0), (3, 0.75), (6, 0.85), (10, 0.95), (16, 1.0), (18, 0.75), (21, 0.85)]);
    b.drawn(&on, &low, "half time, turning", 0, 2, turn, &[(30, 2), (62, 2)]);

    let (kit, src, ins) = b.track("kit", 0, Some(drums));
    let pads = [
        (38, drum("club clap"), -5.0),
        (40, drum("club snare"), -5.0),
        (42, drum("tight hat"), -9.0),
        (46, drum("airy hat"), -14.0),
        (37, drum("low wood"), -8.0),
    ];
    let on = b.samplers(kit, src, ins, &pads);
    let hand = b.roll(&on);
    // `many` hats from sixteenth `from`, evenly over `over` of them, that grow
    // from `lo` to `hi`
    let hats = |from: i64, over: i64, many: i64, lo: f32, hi: f32| -> Vec<Note> {
        let six = Ticks::sixteenths(1).0;
        (0..many)
            .map(|i| Note {
                start: Ticks(six * from + six * over * i / many),
                len: Ticks(six / 3),
                ..n(0, 1, 42, lo + (hi - lo) * i as f32 / many as f32)
            })
            .collect()
    };
    // eighths with some of them split, four bars that never turn the same way
    let busy = |soft: f32| -> Vec<Note> {
        let rolls = [(14, 2, 4), (22, 2, 3), (28, 4, 12), (38, 2, 4), (46, 1, 2), (54, 2, 6), (58, 2, 3), (62, 2, 8)];
        let mut out: Vec<Note> = (0..32)
            .map(|i| i * 2)
            .filter(|s| !rolls.iter().any(|(at, over, _)| (*at..at + over).contains(s)))
            .flat_map(|s| hats(s, 2, 1, if s % 8 == 0 { 0.85 } else { 0.6 }, 1.0))
            .collect();
        for (at, over, many) in rolls {
            out.extend(hats(at, over, many, 0.35, 0.8));
        }
        out.iter_mut().for_each(|x| x.velocity *= soft);
        out
    };
    let claps = |soft: f32, last: &[(i64, u8, f32)]| -> Vec<Note> {
        let back = (0..4).flat_map(|i| [n(i * 16 + 8, 1, 38, soft), n(i * 16 + 8, 1, 40, 0.8 * soft)]);
        back.chain(last.iter().map(|(s, p, v)| n(*s, 1, *p, *v * soft))).collect()
    };
    let wood = |soft: f32| -> Vec<Note> { (0..4).map(|i| n(i * 16 + 8, 1, 37, soft)).collect() };
    // eighths that swell, two of them split
    let mut steady = hats(0, 64, 32, 0.4, 0.55);
    steady.retain(|x| ![Ticks::sixteenths(30), Ticks::sixteenths(60)].contains(&x.start));
    let quiet = [wood(0.9), steady, hats(30, 2, 3, 0.3, 0.5), hats(60, 2, 4, 0.3, 0.6)].concat();
    b.drawn(&on, &hand, "kit, soft", 0, 4, quiet, &[(VERSE, 8), (40, 4), (HOME, 4)]);
    let main = [claps(1.0, &[(30, 46, 0.7), (39, 40, 0.4), (61, 40, 0.45)]), busy(0.9)].concat();
    let t_main = b.drawn(&on, &hand, "kit", 0, 4, main, &[(DROP, 12), (DROP_2, 12)]);
    let fill = [claps(1.0, &[(55, 40, 0.5), (59, 40, 0.65), (61, 40, 0.75), (62, 40, 0.9)]), busy(0.9)].concat();
    b.drawn(&on, &hand, "kit, turning", 0, 4, fill, &[(28, 4), (60, 4)]);
    // the lifts have no drums but a hat that winds up
    let up = [hats(0, 32, 16, 0.3, 0.5), hats(32, 16, 16, 0.35, 0.55), hats(48, 8, 16, 0.4, 0.8)].concat();
    b.drawn(&on, &hand, "winding", 0, 4, up, &[(LIFT, 4), (LIFT_2, 4)]);

    let (ring, src, ins) = b.track("crash", 0, Some(drums));
    let on = b.samplers(ring, src, ins, &[(49, crash, -6.0)]);
    let once = b.roll(&on);
    let places = [(DROP, 4), (24, 4), (DROP_2, 4), (56, 4), (HOME, 4)];
    b.drawn(&on, &once, "crash", 0, 4, vec![n(0, 8, 49, 0.85)], &places);

    // small tuned sounds, a loop of three beats against one of five
    let (perc, src, ins) = b.track("percussion", 2, Some(drums));
    let pads =
        [(37, drum("click"), -9.0), (60, drum("blip"), -11.0), (45, drum("fm tom"), -8.0), (62, drum("wood"), -9.0)];
    let on = b.samplers(perc, src, ins, &pads);
    let few = b.rings(src, &[(37, 12, 5, 0, 0.55, 1), (62, 20, 7, 2, 0.5, 2)], 0.0, human);
    b.clip(&on, &few, "three and five", 2, 15, &[(8, 8), (36, 8), (HOME, 6)]);
    let more = [(37, 12, 5, 0, 0.7, 1), (60, 16, 3, 3, 0.55, 1), (45, 16, 2, 6, 0.75, 0), (62, 20, 7, 2, 0.5, 2)];
    let more = b.rings(src, &more, 0.0, human);
    let p_main = b.clip(&on, &more, "all four", 2, 15, &[(DROP, 16), (DROP_2, 16)]);

    // ---- low
    let low_end = b.group("low", 1, None);
    let (bass, src, ins) = b.track("bass", 1, Some(low_end));
    let bass_on = b.patch(bass, src, ins, BASS);
    let under = b.roll(&bass_on);
    let lazy = [(0, 5, 0, 0.9), (10, 3, 0, 0.8), (14, 2, 12, 0.6), (16, 5, 0, 0.9), (27, 2, 7, 0.65), (29, 3, 12, 0.7)];
    let mut lazy = line(&DUSK_ROOTS, &lazy);
    // (swung, its last note would hang over the region's end)
    lazy.last_mut().expect("notes").len = Ticks::sixteenths(2);
    b.drawn(&bass_on, &under, "lazy", 1, 8, lazy, &[(VERSE, 8)]);
    let bounce = [
        (0, 3, 0, 1.0),
        (3, 1, 12, 0.6),
        (6, 2, 0, 0.85),
        (10, 3, 0, 0.95),
        (13, 1, 12, 0.65),
        (14, 2, 7, 0.8),
        (16, 3, 0, 1.0),
        (19, 2, 0, 0.8),
        (22, 1, 12, 0.6),
        (26, 2, 0, 0.95),
        (29, 1, 7, 0.7),
        (30, 2, 12, 0.8),
    ];
    let b_main = b.drawn(&bass_on, &under, "bouncing", 1, 8, line(&GLOW_ROOTS, &bounce), &[(56, 8)]);
    b.cc(
        b_main,
        bass_on.at(6),
        "cutoff",
        &[(0.0, 500.0, Curve::Bend(0.3)), (7.0, 1300.0, Curve::Linear), (8.0, 500.0, Curve::Hold)],
    );
    let (sub, src, ins) = b.track("sub", 1, Some(low_end));
    let sub_on = b.patch(sub, src, ins, SLIDING);
    let deep = b.roll(&sub_on);
    let slides =
        [(0, 7, 0, 1.0), (7, 3, 0, 0.75), (10, 5, 0, 0.95), (16, 3, 0, 1.0), (19, 6, 0, 0.8), (26, 5, 0, 0.95)];
    let s_main = b.drawn(&sub_on, &deep, "808", 1, 8, line(&GLOW_ROOTS, &slides), &[(DROP, 8), (DROP_2, 8)]);
    // one slide to eight bars: a note that starts while another is held
    let mut once = line(&GLOW_ROOTS, &slides);
    once.push(n(60, 3, GLOW_ROOTS[3] + 12, 0.8));
    b.drawn(&sub_on, &deep, "808, one slide", 1, 8, once, &[(24, 8), (56, 8)]);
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

    // a piano where there is room
    let (piano, src, ins) = b.track("piano", 2, Some(music));
    let on = b.patch(piano, src, ins, RECORDED);
    b.ops.extend(load(&doc, on.at(1), "upright piano", &[("vel", 0.7), ("release", 0.5)]));
    let broken = [("octave", 3.0), ("voicing", 4.0), ("rhythm", 9.0), ("gate", 0.95), ("vel", 0.72)];
    let loose: Link = (VELOCITY, &[("random", 0.35)]);
    let rolled = b.builder(&on, &broken, &[time, loose]);
    b.chords(&on, &rolled, "piano", 2, &DREAM, &[(BREAK, 12)]);
    b.chords(&on, &rolled, "piano lands", 2, &LAND, &[(HOME, 7)]);
    b.chords(&on, &rolled, "piano at dusk", 2, &DUSK_END, &[(8, 4)]);

    // the wall: pushed chords in the first drop, held ones later
    let (wall, src, ins) = b.track("wall", 4, Some(music));
    let wall_ins = ins;
    let wall_on = b.patch(wall, src, ins, WALL);
    let pushed = [("octave", 4.0), ("rhythm", 6.0), ("gate", 0.75), ("vel", 0.85)];
    let pushed = b.builder(&wall_on, &pushed, &[time]);
    let w_push = b.chords(&wall_on, &pushed, "wall, pushed", 4, &GLOW_BARE, &[(DROP, 8), (DROP_2, 8)])[0];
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

    // strings that hold the chords when it gets big, and in the break
    let (strings, src, ins) = b.track("strings", 6, Some(music));
    let on = b.patch(strings, src, ins, RECORDED);
    let slow = [("attack", 0.35), ("release", 1.2), ("vel", 0.4)];
    b.ops.extend(load(&doc, on.at(1), "string section", &slow));
    let held = [("octave", 4.0), ("voicing", 4.0), ("gate", 1.0), ("vel", 0.75)];
    let ids = b.builder(&on, &held, &[]);
    b.chords(&on, &ids, "strings rise", 6, &CLIMB, &[(LIFT, 4), (LIFT_2, 4)]);
    b.chords(&on, &ids, "strings", 6, &GLOW_BARE, &[(24, 8), (56, 8)]);
    b.chords(&on, &ids, "strings dream", 6, &DREAM, &[(BREAK, 12)]);
    b.chords(&on, &ids, "strings land", 6, &LAND, &[(HOME, 7)]);

    // ---- the figure
    let (harp, src, ins) = b.track("harp", 7, Some(music));
    let mal_ins = ins;
    let mal_on = b.patch(harp, src, ins, STRUCK);
    b.ops.extend(load(&doc, mal_on.at(1), "harp", &[("vel", 0.6), ("release", 0.8)]));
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

    // soft bells strike with its notes on the strong beats, later in the song
    let (glass, src, ins) = b.track("bells", 3, Some(music));
    let on = b.patch(glass, src, ins, RECORDED);
    b.ops.extend(load(&doc, on.at(1), "glockenspiel", &[("vel", 0.7)]));
    let hand = b.roll(&on);
    let strong = |notes: Vec<Note>| -> Vec<Note> {
        let half = Ticks::quarters(2).0;
        let on_beat = notes.into_iter().filter(|x| x.start.0 % half == 0 && x.chance >= 1.0);
        on_beat.map(|x| Note { velocity: 0.55, len: Ticks::quarters(2), ..x }).collect()
    };
    let g_glow = b.drawn(&on, &hand, "bells", 3, 8, strong(figure(0, 0.6)), &[(DROP_2, 8)]);
    b.drawn(&on, &hand, "bells, again", 3, 8, strong(answered(0, 0.6)), &[(24, 8), (56, 8)]);

    // saws that play it an octave down in the drops
    let (saws, src, ins) = b.track("saws", 4, Some(music));
    let saw_ins = ins;
    let saw_on = b.patch(saws, src, ins, SIGNAL);
    let hand = b.roll(&saw_on);
    let s_fig = b.drawn(&saw_on, &hand, "figure, saws", 4, 8, figure(-12, 0.9), &[(DROP, 8)]);
    b.drawn(&saw_on, &hand, "answer, saws", 4, 8, answered(-12, 0.9), &[(24, 8), (56, 8)]);

    // ---- the lead: an electric guitar through an amp
    let (lead, src, ins) = b.track("guitar", 3, Some(music));
    let lead_on = b.patch(lead, src, ins, RECORDED);
    b.ops.extend(load(&doc, lead_on.at(1), "electric guitar", &[("release", 0.09), ("vel", 0.35)]));
    let voice = b.notes(src, &[(PIANO_ROLL, &[(sat_modules::MORE, 1.0)])]);
    let dream = fretted(&mut b, &[&DREAMING[..], &WAKING[..]].concat(), 8);
    let l_dream = b.drawn(&lead_on, &voice, "dreaming", 3, 12, dream, &[(BREAK, 12)]);
    let below = fretted(&mut b, &BELOW, 8);
    b.drawn(&lead_on, &voice, "dreaming, below", 3, 8, below, &[(DROP_2, 16)]);
    // in the first drop it digs into the harp's figure, an octave below
    for (name, notes, at) in [("figure, guitar", figure(-12, 1.0), DROP), ("answer, guitar", answered(-12, 1.0), 24)] {
        let six = Ticks::sixteenths(1).0;
        let notes: Vec<_> = notes.iter().map(|x| (x.start.0 / six, x.len.0 / six, x.pitch)).collect();
        let notes = fretted(&mut b, &notes, 5);
        b.drawn(&lead_on, &voice, name, 3, 8, notes, &[(at, 8)]);
    }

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
    for at in [LIFT, LIFT_2] {
        b.audio_clip(fx, "riser", 5, bars(at), bars(4) - Ticks::quarters(2), whole(riser, "riser"));
    }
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
        ("near", vec![(harp, m_near)]),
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
                (harp, m_whole),
                (saws, s_fig),
            ],
        ),
        ("dream", vec![(lead, l_dream), (wall, w_big[0]), (harp, m_bye)]),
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
        (piano, hall, -9.0),
        (strings, hall, -8.0),
        (piano, pluck, 0.0),
        (wall, hall, -13.0),
        (harp, hall, -11.0),
        (harp, pluck, -3.0),
        (lead, pluck, -60.0),
        (saws, hall, -16.0),
        (lead, hall, -9.0),
        (lead, echo, -11.0),
        (talk, hall, -8.0),
        (talk, echo, -8.0),
        (kit, room, -12.0),
        (kit, hall, -19.0),
        (ring, hall, -14.0),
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
        (kick, -4.0),
        (kit, 2.0),
        (ring, -9.0),
        (perc, -4.0),
        (low_end, 0.0),
        (bass, -3.0),
        (sub, 0.0),
        (music, 0.0),
        (pad, 1.5),
        (arp, -2.5),
        (glass, -7.0),
        (piano, 3.5),
        (strings, -4.0),
        (wall, 0.0),
        (harp, 0.0),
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
    for (track, pan) in [(glass, -0.25), (perc, 0.15), (piano, 0.12), (ring, -0.1), (talk, 0.2)] {
        b.ops.push(Op::SetValue { target: ParamTarget::Pan(track), value: pan });
    }

    // ---- fx: the kick (bus a) pushes what holds out of its way, the lead and
    // the harp (bus b) what is behind them, and the plucks (bus c) their own
    // echo, which so comes up between the notes
    const KICK: usize = 0;
    const TUNES: usize = 1;
    const PLUCKS: usize = 2;
    let pumped =
        |ratio: f32, release: f32| [("thresh", -30.0), ("ratio", ratio), ("attack", 0.001), ("release", release)];
    let (hard, easy, some) = (pumped(2.4, 0.2), pumped(1.7, 0.2), pumped(1.3, 0.12));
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
            (DRIVE, &[("drive", 16.0), ("bias", 0.2), ("tone", 2600.0), ("level", -5.0), ("mix", 0.5)]),
            (COMP, &hard),
            (UTILITY, &[("width", 0.0)]),
        ],
    );
    b.ducked_by(&doc, sub, sub_fx[1], KICK);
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
            // to look at in the panel, which opens on this track
            (SCOPE, &[]),
            (SPECTRUM, &[]),
        ],
    );
    b.ducked_by(&doc, arp, arp_fx[3], KICK);
    b.ducked_by(&doc, arp, arp_fx[4], TUNES);
    let string_fx = b.fx(
        &doc,
        strings,
        &[
            (FX_FILTER, &above(220.0)),
            (EQ, &[("mid", -2.0), ("freq", 450.0), ("high", 1.5)]),
            (COMP, &easy),
            (COMP, &behind),
            (UTILITY, &[("width", 0.55)]),
        ],
    );
    b.ducked_by(&doc, strings, string_fx[2], KICK);
    b.ducked_by(&doc, strings, string_fx[3], TUNES);
    b.fx(&doc, glass, &[(FX_FILTER, &above(700.0)), (FX_FILTER, &[("mode", 0.0), ("cutoff", 6500.0), ("res", 0.0)])]);
    let piano_fx = b.fx(
        &doc,
        piano,
        &[
            (FX_FILTER, &above(160.0)),
            (EQ, &[("mid", -2.0), ("freq", 500.0), ("high", 5.0)]),
            (CHORUS, &[("rate", 0.25), ("depth", 0.3), ("mix", 0.3)]),
            (COMP, &[("thresh", -22.0), ("ratio", 2.5), ("attack", 0.012), ("release", 0.15), ("makeup", 3.0)]),
            (COMP, &behind),
        ],
    );
    b.ducked_by(&doc, piano, piano_fx[4], TUNES);
    b.key(&doc, piano, piano_fx[3], PLUCKS, None);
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
        harp,
        &[
            (FX_FILTER, &above(220.0)),
            (COMP, &[("thresh", -22.0), ("ratio", 3.0), ("attack", 0.006), ("release", 0.12), ("makeup", 5.0)]),
            (EQ, &[("mid", 1.5), ("freq", 2200.0), ("high", 2.0)]),
            (CHORUS, &[("rate", 0.6), ("depth", 0.25), ("mix", 0.3)]),
            (LIMITER, &[("ceiling", -6.0), ("release", 0.05)]),
        ],
    );
    b.key(&doc, harp, mal_fx[2], TUNES, None);
    b.key(&doc, harp, mal_fx[2], PLUCKS, None);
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
    // an amp, driven until the notes sing, and its speaker, which has nothing
    // above five kilohertz
    let lead_fx = b.fx(
        &doc,
        lead,
        &[
            (FX_FILTER, &above(140.0)),
            (COMP, &[("thresh", -30.0), ("ratio", 3.0), ("attack", 0.03), ("release", 0.2), ("makeup", 10.0)]),
            (EQ, &[("low", -6.0), ("mid", 5.0), ("freq", 900.0), ("high", -2.0)]),
            (DRIVE, &[("drive", 22.0), ("bias", 0.18), ("tone", 7000.0), ("level", -4.0)]),
            (EQ, &[("low", -3.0), ("mid", 9.0), ("freq", 2600.0), ("high", -4.0)]),
            (FX_FILTER, &[("mode", 0.0), ("cutoff", 5200.0), ("res", 0.15)]),
            (FX_FILTER, &above(180.0)),
            (COMP, &some),
        ],
    );
    b.ducked_by(&doc, lead, lead_fx[7], KICK);
    b.key(&doc, lead, lead_fx[6], TUNES, None);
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
        let usual = if (16.0..32.0).contains(&at) || (48.0..64.0).contains(&at) {
            if at < 32.0 { 3.5 } else { -2.0 }
        } else {
            1.0
        };
        throws.extend([(at, 4.0, hold), (at + 0.4, usual, hold)]);
    }
    throws.extend([(16.0, 3.5, hold), (32.0, 1.0, hold), (48.0, -2.0, hold), (64.0, 1.0, hold)]);
    throws.sort_by(|a, b| a.0.total_cmp(&b.0));
    b.lane(ParamTarget::SendLevel { track: harp, target: pluck }, &throws);
    // the first drop has the most of it: the guitar goes there too, and it
    // bounces from side to side for two bars
    let only = [(0.0, -60.0, hold), (16.0, 3.0, hold), (32.0, -60.0, hold)];
    b.lane(ParamTarget::SendLevel { track: lead, target: pluck }, &only);
    b.lane(m(pluck_fx[0], "feedback"), &[(0.0, 0.66, hold), (16.0, 0.82, hold), (32.0, 0.66, hold)]);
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
        (harp, vec![(0.0, -7.0), (4.0, -4.0), (16.0, -2.5), (32.0, -3.0), (48.0, -2.0), (56.0, -3.0), (64.0, -5.0)]),
        (pluck, vec![(0.0, 0.0), (16.0, 1.5), (32.0, 0.0)]),
        (lead, vec![(16.0, -6.5), (32.0, -6.0), (48.0, -7.0), (56.0, -6.0)]),
        (arp, vec![(4.0, -4.0), (16.0, -1.0), (32.0, -3.5), (48.0, -1.0), (64.0, -4.0)]),
        (glass, vec![(0.0, -9.0), (48.0, -10.0)]),
        (piano, vec![(8.0, -1.0), (32.0, 2.0), (64.0, -1.5), (68.0, -5.5)]),
        (strings, vec![(0.0, -4.0), (64.0, -7.0), (68.0, -9.5)]),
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
    // the recordings that come with the app
    let lost = sounds.load(std::path::Path::new(""), &doc);
    assert!(lost.is_empty(), "{lost:?}");
    Demo { doc, selected, sounds }
}

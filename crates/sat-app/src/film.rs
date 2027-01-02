//! Films the app for a showcase video: a script moves the mouse over the real
//! app while the real engine plays, one video frame at a time, with no window
//! and no audio device. The camera follows the mouse.
//!
//! `cargo test --release -p sat-app film::shoot -- --ignored --nocapture`
//! with `FILM_OUT=<folder>` (video.mp4, audio.wav), `FILM_SIZE=3840x2160`,
//! `FILM_FROM=<secs>` to film only the end, `FILM_STILLS=<secs>,<secs>` for
//! pictures of those moments only.
//!
//! The story is in `story.rs`; the lens is in `lens.rs`.

mod lens;
mod story;

use std::io::Write;

use super::*;
use lens::{Lens, Pose};

/// The window filmed, in points.
pub const WIN: (f64, f64) = (1600.0, 900.0);
const FPS: f64 = 60.0;
const RATE: f64 = 48_000.0;
/// What the engine plays during a frame.
const BLOCK: usize = (RATE / FPS) as usize;

/// Where the camera should be. It gets there smoothly: see [`smooth`].
#[derive(Debug, Clone, Copy)]
pub struct Aim {
    /// How much of the window's height is in view, in points.
    pub height: f64,
    /// How it is turned, in degrees.
    pub yaw: f64,
    pub pitch: f64,
    pub roll: f64,
    /// Between `at` (0) and the mouse (1).
    pub follow: f64,
    pub at: Point,
    /// How blurred what is out of focus is.
    pub open: f64,
    /// How long it takes to get there, in seconds.
    pub ease: f64,
}

/// What one frame needs besides the picture of the window.
#[derive(Debug, Clone)]
struct Shot {
    mouse: Point,
    /// How far the button is down.
    down: f64,
    aim: Aim,
    /// A word on the picture, and how much of it shows.
    word: (&'static str, f64),
    /// The end card, and how dark the picture is behind it.
    end: f64,
}

/// What a pass over the script is for.
enum Take {
    /// Only finding out where the mouse goes.
    Rehearsal,
    Film {
        poses: Vec<Pose>,
        lens: Box<Lens>,
        out: Out,
        from: usize,
    },
}

enum Out {
    Video(std::process::Child),
    Stills(Vec<usize>, PathBuf),
}

pub struct Film {
    pub app: App,
    shots: Vec<Shot>,
    sound: Vec<[f32; 2]>,
    take: Take,
    pub aim: Aim,
    word: &'static str,
    word_on: f64,
    down: f64,
    held: bool,
    end: f64,
    ending: bool,
    /// The frame at which the song's bar 0 plays.
    zero: usize,
}

impl Film {
    fn new(take: Take) -> Film {
        let (doc, pool, name) = story::set();
        let mut app = App::new(doc, Project::new(None, name.into(), 0), None, pool);
        app.dock.left_open = false;
        app.ui_scale = 1.0;
        app.look = sat_theme::Look::CarbonLight;
        app.theme = sat_theme::Theme::of(app.look);
        Film {
            app,
            shots: Vec::new(),
            sound: Vec::new(),
            take,
            aim: Aim {
                height: 900.0,
                yaw: 0.0,
                pitch: 0.0,
                roll: 0.0,
                follow: 0.0,
                at: Point::new(WIN.0 / 2.0, WIN.1 / 2.0),
                open: 0.5,
                ease: 0.5,
            },
            word: "",
            word_on: 0.0,
            down: 0.0,
            held: false,
            end: 0.0,
            ending: false,
            zero: usize::MAX,
        }
    }

    pub fn doc(&self) -> &Document {
        self.app.history.doc()
    }

    /// One frame of film.
    pub fn frame(&mut self) {
        let a = &mut self.app;
        a.sync_live();
        a.playback.take_stretched(a.history.doc());
        a.run_session();
        a.take_jobs();
        a.browse_tick();
        let (mut l, mut r) = ([0.0f32; BLOCK], [0.0f32; BLOCK]);
        a.playback.bench.as_mut().expect("an engine").process(&mut l, &mut r);
        self.sound.extend(l.iter().zip(&r).map(|(l, r)| [*l, *r]));
        // meters fall by the clock: a frame has passed
        a.last_frame = Instant::now() - Duration::from_secs_f64(1.0 / FPS);
        let scene = a.lay_out(WIN.0, WIN.1);
        let step = |x: f64, on: bool, secs: f64| (x + if on { 1.0 } else { -1.0 } / (secs * FPS)).clamp(0.0, 1.0);
        self.down = step(self.down, self.held, 0.07);
        self.word_on = step(self.word_on, !self.word.is_empty(), 0.25);
        self.end = step(self.end, self.ending, 1.1);
        let word = if self.word.is_empty() { self.shots.last().map_or("", |s| s.word.0) } else { self.word };
        self.shots.push(Shot {
            mouse: a.cursor,
            down: self.down,
            aim: self.aim,
            word: (word, self.word_on),
            end: self.end,
        });
        let i = self.shots.len() - 1;
        let Take::Film { poses, lens, out, from } = &mut self.take else { return };
        if let Out::Stills(at, _) = out
            && !at.contains(&i)
        {
            return;
        }
        if i < *from {
            return;
        }
        let pose = poses[i.min(poses.len() - 1)];
        let next = poses[(i + 1).min(poses.len() - 1)];
        let shot = self.shots[i].clone();
        let base = color(a.theme.c.bg_base);
        let rgba = lens.shoot(&scene, base, &pose, &next, &shot, &mut a.fonts, i);
        match out {
            Out::Video(ff) => ff.stdin.as_mut().unwrap().write_all(&rgba).expect("ffmpeg takes frames"),
            Out::Stills(_, dir) => {
                let (width, height) = lens.size;
                let img = sat_ui::gfx::Image { width, height, rgba };
                img.save_png(&dir.join(format!("{:06.2}.png", i as f64 / FPS))).expect("writes");
            }
        }
        if i.is_multiple_of(300) {
            eprintln!("filmed {:.0} s", i as f64 / FPS);
        }
    }

    /// Lets `secs` go by.
    pub fn rest(&mut self, secs: f64) {
        for _ in 0..(secs * FPS).round() as usize {
            self.frame();
        }
    }

    /// Lets time go by until the song is at `bar`.
    pub fn until(&mut self, bar: f64) {
        let to = self.at_bar(bar);
        if self.shots.len() > to + 2 {
            eprintln!("late for bar {bar}: by {:.2} s", (self.shots.len() - to) as f64 / FPS);
        }
        while self.shots.len() < to {
            self.frame();
        }
    }

    fn at_bar(&self, bar: f64) -> usize {
        self.zero + (bar * story::BAR * FPS).round() as usize
    }

    /// Seconds left until the song is at `bar`.
    pub fn left(&self, bar: f64) -> f64 {
        (self.at_bar(bar) as f64 - self.shots.len() as f64) / FPS
    }

    /// The song starts with the next frame.
    pub fn starts(&mut self) {
        self.zero = self.shots.len();
    }

    /// Moves the mouse to `to` in `secs`, as a hand does: it speeds up, slows
    /// down, and does not go quite straight.
    pub fn go(&mut self, to: Point, secs: f64) {
        let from = self.app.cursor;
        let d = to - from;
        let side = Vec2::new(-d.y, d.x) * if self.shots.len().is_multiple_of(2) { 0.05 } else { -0.04 };
        let n = ((secs * FPS).round() as usize).max(1);
        for i in 1..=n {
            let t = i as f64 / n as f64;
            let s = t * t * t * (10.0 - 15.0 * t + 6.0 * t * t);
            let bow = if self.held { 0.0 } else { (s * std::f64::consts::PI).sin() };
            self.app.cursor = from + d * s + side * bow;
            self.app.moved();
            self.frame();
        }
    }

    pub fn press(&mut self) {
        self.app.last_click = None;
        self.app.press();
        self.held = true;
    }

    pub fn release(&mut self) {
        self.app.released();
        self.app.last_click = None;
        self.held = false;
    }

    /// Goes to `to` in `secs` and clicks.
    pub fn click(&mut self, to: Point, secs: f64) {
        self.go(to, secs);
        self.press();
        self.rest(0.07);
        self.release();
        self.frame();
    }

    /// Goes to `from` in `secs`, and drags from there to `to` in `over`.
    pub fn drag(&mut self, from: Point, secs: f64, to: Point, over: f64) {
        self.go(from, secs);
        self.press();
        self.rest(0.05);
        self.go(to, over);
        self.rest(0.04);
        self.release();
        self.frame();
    }

    pub fn key(&mut self, k: &str, ctrl: bool) {
        self.app.mods = if ctrl { ModifiersState::CONTROL } else { ModifiersState::empty() };
        let key = match k {
            "space" => Key::Named(NamedKey::Space),
            "enter" => Key::Named(NamedKey::Enter),
            "esc" => Key::Named(NamedKey::Escape),
            "tab" => Key::Named(NamedKey::Tab),
            k => Key::Character(k.into()),
        };
        self.app.key(&key);
        self.app.mods = ModifiersState::empty();
    }

    pub fn say(&mut self, word: &'static str) {
        self.word = word;
    }

    pub fn end(&mut self) {
        self.ending = true;
    }

    /// Points the camera: `height` points of the window in view, turned by
    /// (yaw, pitch, roll) degrees, on the mouse by `follow`, else on `at`.
    pub fn cam(&mut self, height: f64, turn: (f64, f64, f64), follow: f64, at: Point, ease: f64) {
        let (yaw, pitch, roll) = turn;
        self.aim = Aim { height, yaw, pitch, roll, follow, at, ease, ..self.aim };
    }
}

/// The camera's way: every aim eased into and out of, known beforehand.
fn smooth(shots: &[Shot]) -> Vec<Pose> {
    let raw: Vec<[f64; 7]> = shots
        .iter()
        .map(|s| {
            let a = &s.aim;
            let p = a.at + (s.mouse - a.at) * a.follow;
            [p.x, p.y, a.height.ln(), a.yaw, a.pitch, a.roll, a.open]
        })
        .collect();
    let mut ease: Vec<f64> = shots.iter().map(|s| s.aim.ease).collect();
    // the ease itself changes over a while, so that there is no jolt
    let soft = ease.clone();
    for (i, e) in ease.iter_mut().enumerate() {
        let w = (0.25 * FPS) as usize;
        let near = &soft[i.saturating_sub(w)..(i + w + 1).min(soft.len())];
        *e = near.iter().sum::<f64>() / near.len() as f64;
    }
    (0..raw.len())
        .map(|i| {
            // (a bell about as wide as the move is long)
            let s = ease[i] * FPS * 0.42;
            let w = (s * 3.0).ceil() as i64;
            let (mut sum, mut all) = ([0.0; 7], 0.0);
            for k in -w..=w {
                let j = (i as i64 + k).clamp(0, raw.len() as i64 - 1) as usize;
                let g = (-0.5 * (k as f64 / s).powi(2)).exp();
                all += g;
                for (a, b) in sum.iter_mut().zip(&raw[j]) {
                    *a += g * b;
                }
            }
            let v = sum.map(|x| x / all);
            let h = v[2].exp();
            // it does not look past the window's edge while it is close
            let (hw, hh) = (h * 8.0 / 9.0, h / 2.0);
            let keep = |x: f64, half: f64, full: f64, out: f64| {
                if half * 2.0 >= full { full / 2.0 } else { x.clamp(half - out, full - half + out) }
            };
            let t = i as f64 / FPS;
            // a hand holds it
            let sway = |a: f64, b: f64| (t * a).sin() * 0.6 + (t * b + 1.0).sin() * 0.4;
            Pose {
                focus: Point::new(keep(v[0], hw, WIN.0, h * 0.10), keep(v[1], hh, WIN.1, h * 0.06)),
                height: h,
                yaw: v[3] + 0.5 * sway(0.7, 1.13),
                pitch: v[4] + 0.4 * sway(0.9, 1.31),
                roll: v[5] + 0.12 * sway(0.5, 0.83),
                open: v[6],
            }
        })
        .collect()
}

#[test]
#[ignore = "takes minutes, and makes a video"]
fn shoot() {
    let out = PathBuf::from(std::env::var("FILM_OUT").expect("FILM_OUT: a folder"));
    std::fs::create_dir_all(&out).unwrap();
    let size = std::env::var("FILM_SIZE").unwrap_or("1920x1080".into());
    let (w, h) = size.split_once('x').map(|(w, h)| (w.parse().unwrap(), h.parse().unwrap())).expect("a size");
    let stills = std::env::var("FILM_STILLS").ok();
    let mut f = Film::new(Take::Rehearsal);
    story::tell(&mut f);
    let held = f.app.playback.compensation();
    eprintln!("rehearsed {:.2} s; the sound is {:.1} ms late", f.shots.len() as f64 / FPS, held * 1000.0);
    // the sound comes out of the engine late by what it compensates for
    let late = (held * RATE).round() as usize;
    let n = f.sound.len();
    let at = |i: usize| f.sound.get(i + late).copied().unwrap_or_default();
    let (l, r) = ((0..n).map(|i| at(i)[0]).collect(), (0..n).map(|i| at(i)[1]).collect());
    sat_disk::encode(&out.join("audio.wav"), &sat_disk::Sample { rate: RATE as f32, l, r }).unwrap();
    if std::env::var_os("FILM_SOUND").is_some() {
        return;
    }
    let poses = smooth(&f.shots);
    let to = match stills {
        Some(s) => {
            let at = s.split(',').map(|x| (x.trim().parse::<f64>().unwrap() * FPS).round() as usize).collect();
            Out::Stills(at, out.clone())
        }
        None => {
            let crf = std::env::var("FILM_CRF").unwrap_or("15".into());
            let args = format!(
                "-y -loglevel error -f rawvideo -pix_fmt rgba -s {w}x{h} -r {FPS} -i - -c:v libx264 -preset medium \
                 -crf {crf} -vf scale=out_color_matrix=bt709:out_range=tv,format=yuv420p \
                 -color_primaries bt709 -color_trc bt709 -colorspace bt709"
            );
            let mut c = std::process::Command::new("ffmpeg");
            c.args(args.split_whitespace()).arg(out.join("video.mp4")).stdin(std::process::Stdio::piped());
            Out::Video(c.spawn().expect("ffmpeg"))
        }
    };
    let from = std::env::var("FILM_FROM").map_or(0, |s| (s.parse::<f64>().unwrap() * FPS).round() as usize);
    let lens = Box::new(Lens::new((w, h)));
    let first = std::mem::take(&mut f.sound);
    let mut f = Film::new(Take::Film { poses, lens, out: to, from });
    story::tell(&mut f);
    // what is seen is what is heard: both passes sounded the same
    let apart = f.sound.iter().zip(&first).position(|(a, b)| (a[0] - b[0]).abs() > 0.05);
    assert!(apart.is_none(), "the picture is not of this sound from {:.2} s on", apart.unwrap() as f64 / RATE);
    if let Take::Film { out: Out::Video(mut ff), .. } = f.take {
        drop(ff.stdin.take());
        assert!(ff.wait().unwrap().success());
    }
}

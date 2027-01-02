//! Renders the demo project to a PNG without a window.
//!
//! `cargo run -p sat-ui --example screenshot -- out.png [scale] [clip|mixer|macros|<clip name>] [grid|instrument|fx]`
//!
//! A clip name selects that clip and shows it in the bottom panel. A fourth
//! argument `grid` shows the selected clip's source grid instead of the arrangement.
//! `SAT_PALETTE=<query>` draws the command palette open with that query.
//! `SAT_BROWSER_QUERY=<text>` types a search into the browser (with `SAT_DOCK=browser`);
//! `SAT_BROWSER=<key>[,<key>...]` opens those folders of its tree and picks the last (as in
//! `modules>instruments>m:wavetable`), `SAT_BROWSER_TRY=1` as if it were being tried.
//! `SAT_GRID_CLIPS=<n>` adds n clips to the selected clip's track (to fill the clip dock);
//! `SAT_GRID_SCROLL=<px>` scrolls the clip dock. `SAT_ZOOM=<zoom>` zooms the patch canvas (scrolled to its start).
//! `SAT_FACES=instrument|fx|notes` (with `:lfo,clock` only those kinds) fills the selected clip's instrument zone (fx zone for `fx`)
//! with one of every module of that kind, to check their faces.
//! `SAT_MOD=<words>` routes an lfo and the envelope onto the selected clip's patch filter cutoff
//! (an lfo is added if there is none), with three voices sounding: `knob` puts the pointer on
//! the cutoff, `src` selects the lfo; neither leaves the knobs at rest. `focus` opens the cutoff's modulation card, `list` opens the filter's
//! mod list, `map` puts the lfo in mapping mode, `more` adds an lfo route to the amp level with
//! the envelope as its via and one route read unipolar, `fx` adds an fx filter the lfo moves and a
//! ring mod fed by the oscillator (cables across zones), `cv` a euclid in the source zone whose gate moves the
//! cutoff and whose cv drives the lfo's rate, `notes` a euclid of two rings and an arp on the
//! clip with the lfo on their knobs and choices
//! `SAT_CVNOTES=1` lets an lfo and a random play the selected clip's instrument.
//! `SAT_FEEDBACK=1` cables the selected clip's patch vca back into its mixer (a feedback cable).
//! `SAT_GROUP=closed|open|knobs` groups the selected clip's patch filter, vca and adsr (shown as one card, opened, or with four knobs and a port on its card).
//! `SAT_BACK=1` cables a delay in the selected clip's track fx back into its patch mixer (a block late).
//! `SAT_VCA=1` puts some of the demo's tracks on two VCAs; `SAT_MIXER_X=<px>` scrolls the mixer.
//! `SAT_LAUNCH=1` gives a clip of the second scene a follow action, about to bring the next clip, and opens its settings.
//! `SAT_POP=clip` opens the selected clip's settings, `scale` or `groove` the song's from the top bar, `roll` the
//! piano roll's scale (which then uses the song's, or with `SAT_ROLL=named` one called "chorus"; `heard` puts a scale module after it).
//! `SAT_BUS=1` gives the selected clip's track fx a send to bus 2 and a comp whose side chain hears bus 1.
//! `SAT_LIVE=1` plays the selected clip from a new euclid whose pulses an lfo moves (a live source).
//! `SAT_OWN=1` gives the selected clip a euclid and an arp of its own in place of its note modules.
//! `SAT_LAYERS=1` gives the selected clip's sampler two more samplers of the same sound, and a note split
//! sending each its own range of the track's source (`SAT_LAYERS=out`: the third plays into a reverb on its own out;
//! `filter`: the second plays through a filter into the effects, the third is unplugged; `16`: a split with 16 outputs).
//! `SAT_PRESET=name|menu` picks the selected clip's track's instrument modules for a preset and shows the name box
//! (`name`), or lists three saved presets in the browser (`menu`, with `SAT_DOCK=browser`).
//! `SAT_DOCK=<words>` sets the docked areas: `noleft`, `browser`, `collapsed`, `max` (panel maximized), `focus`
//! (main view zoomed), `tall` (a 480 px panel). Every editor shares the panel's
//! height (`tall`, or `SAT_PANEL_H=<px>`). `SAT_STEPS` sets the euclid editor (see below).
//! `SAT_COMPARE=<bar>,<track>,..` shows those tracks in the spectrum of the selected one (view `panel`) as they
//! sound up to that bar; `SAT_QUICK=wide` shows it large, `eq` an eq over it, `scope` and `history` add those too.
//! `SAT_QUICK=<words>` fills the quick-tweak panel (view `panel`): `cards` adds a level history and
//! notes to the selected clip's track, `fold` folds the scope, `large` shows the macros large (`wide` the
//! spectrum), `learn` waits for a knob to map, `typing` has the caret in the notes.
//! `SAT_SCOPES=<word>[,<word>...]` plays the song into the selected clip and shows live signals on the selected clip's
//! track, its patch fitted (view `grid`): `click=<module kind>` selects that module, `hover=<kind>` puts the pointer
//! on a cable out of it, `pin=<kind>` pins its first output to the panel.
//! `SAT_SOUND=<name>` makes that sound of the browser the selected clip's track's, with recording `SAT_RECORDING=<n>` picked.
//! `SAT_EQ=1` puts a parametric eq after the effects of the selected clip's track, its card in the middle of the
//! patch (with `SAT_SCOPES=1` over the sound of the song, one band moved by an lfo).
//! `SAT_TIDY=1` tidies the selected clip's patch after the above.
//! `SAT_UI_SCALE` sets the interface scale (0.9).
//! `SAT_LAUNCHER=0` hides the clip launcher beside the arrangement (shown, with the second scene playing, by default),
//! `SAT_TIMELINE=0` the timeline;
//! `SAT_TRACK_H` and `SAT_PX_PER_BAR` set the arrange zoom, `SAT_ARRANGE_Y` its scroll.
//! `SAT_SOURCE=<module name>` picks that source's tab in the clip panel (the selected clip's); a module kind, such
//! as `turing`, adds one first.
//! `SAT_KEY=<root>,<scale>` sets the project key (indexes into the scale
//! lists); `SAT_ROLL=<words>` sets the piano roll: `zoomed` (audio regions too), `fold`, `inkey`
//! (key chooser open), `zoom=<px per beat>`, `x0=<ticks>`, `row=<px>`, `gain` or `pan` (the lane under the notes shows that clip envelope),
//! `npan`/`ngain` (note pan or gain lane), `bend`/`press`/`slide` (that lane, some notes given curves),
//! `random` (the inspector's randomize page, every play; with `now`, the
//! scatter-once page with some amounts set), `rolled` (the clip's notes scattered once first) and `ranges` (the
//! clip's notes given every-play ranges first); `quant` shows the quantize page; `cc` a cc lane, `ccmenu` its picker; `behind` a
//! turing playing along, `makers` generators by their notes.
//! `SAT_AUDIO=<words>` shows an audio clip's editor: `loop` swaps its audio for a generated two-bar
//! drum loop at 96 bpm, `warp` turns warp on, `pin` adds a pin dragged a sixteenth late, `repitch` or `complex` sets that mode, `pitch` shifts it up a fifth, `slice` slices it to a new track and shows its notes,
//! `notes` writes down its melody (with `loop`, its drums) on a new track.
//! `SAT_ARRANGE=<words>` sets the arrangement: `sel` (clips selected), `range` (a time selection), `drag` (the
//! selection dragged a track down), `loopoff` (the loop brace off), `section` (the second one selected), `rename` (it renamed),
//! `scrolled` (clips run past the timeline's left edge), `tall` (the bass track and a lane resized on
//! their own), `stopq` (a stop queued on the
//! bass track, launches quantized to 4 bars), `edge` (the resize handle on a clip's left edge), `blocks` (module rows
//! with blocks under the selected clip's track).

use sat_doc::sat_time::Ticks;
use sat_modules::shared::{Place, Sort, Uses};
use sat_ui::arrange::{ArrangeState, TransportView};
use sat_ui::dock::{Dock, Zoom};
use sat_ui::gfx::{Gpu, scaled};
use sat_ui::paint::{Fonts, color};
use sat_ui::panel::PanelView;
use sat_ui::piano_roll::RollView;
use sat_ui::shell::{self, Frame, MainView};
use sat_ui::steps::StepView;

/// The piano roll of the selected clip.
fn demo_roll(d: &sat_ui::demo::Demo) -> Option<sat_doc::ModuleId> {
    sat_ui::piano_roll::clip_notes(&d.doc, d.selected, None).0
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "arrange.png".into());
    let scale: f64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let view = args.next().unwrap_or_default();
    let panel = match view.as_str() {
        "mixer" => PanelView::Mixer,
        "macros" | "panel" => PanelView::Quick,
        _ => PanelView::Clip,
    };
    let words = std::env::var("SAT_DOCK").unwrap_or_default();
    let has = |w: &str| words.split(',').any(|x| x.trim() == w);
    // SAT_SETTINGS=interface|audio|midi|editing|keys draws the settings window open
    let settings = std::env::var("SAT_SETTINGS").ok().map(|s| sat_ui::settings::SettingsView {
        section: sat_ui::settings::Section::ALL.into_iter().find(|x| x.label() == s).unwrap_or_default(),
        look: sat_theme::Look::default(),
        ui_scale: 0.9,
        note_len: sat_doc::sat_time::Ticks(sat_doc::sat_time::PPQ / 4),
        stop_returns: true,
        device: "built-in output".into(),
        sample_rate: 48000.0,
        latency_ms: 10.7,
        compensation: (72, 1.5),
        buffer: Some(1024),
        frames: 1024,
        xruns: 0,
        load: 0.06,
        realtime: true,
        threads: None,
        running_threads: 3,
        midi: vec![
            sat_ui::settings::MidiPortView {
                label: "Launchkey Mini MK3 MIDI 1".into(),
                on: true,
                open: true,
                lit: true,
                error: String::new(),
            },
            sat_ui::settings::MidiPortView { label: "Midi Through Port-0".into(), on: false, ..Default::default() },
        ],
        midi_error: String::new(),
        midi_targets: vec!["lead".into()],
        mappings: vec![
            ("cc 21 · ch 1".into(), "lead · cutoff".into()),
            ("cc 22 · ch 1".into(), "drums · gain".into()),
            ("cc 1 · ch 1".into(), "keys · macro 1".into()),
        ],
        metronome: true,
        click_db: -6,
        count_in: 1,
        rec_quantize: Some(sat_doc::sat_time::Ticks(sat_doc::sat_time::PPQ / 4)),
        overdub: false,
    });
    let dock = Dock {
        left_open: !has("noleft"),
        panel_open: !has("collapsed"),
        roll_h: if has("tall") { 480.0 } else { sat_ui::dock::PANEL_H },
        zoom: if has("max") {
            Some(Zoom::Panel)
        } else if has("focus") {
            Some(Zoom::Main)
        } else {
            None
        },
        ..Default::default()
    };
    let mut demo = sat_ui::demo::demo();
    if let Some(c) = demo.doc.clips.values().find(|c| c.name == view) {
        demo.selected = c.id;
    }
    // SAT_STEPS=<words>: the euclid editor: lane=N, step=N, page=N, scroll=px; `edits` gives the
    // selected clip's lanes swing, ratchets, flams, a chance and a euclid lane of five pulses
    let mut step_view = StepView::default();
    if let Ok(words) = std::env::var("SAT_STEPS") {
        use sat_doc::*;
        use sat_modules::euclid;
        let num = |k: &str| {
            words.split(',').find_map(|w| {
                w.trim().strip_prefix(k).and_then(|v| v.strip_prefix('=')).and_then(|v| v.parse::<f64>().ok())
            })
        };
        step_view.lane = num("lane").unwrap_or(0.0) as usize;
        step_view.step = num("step").map(|v| v as usize);
        step_view.page = num("page").unwrap_or(0.0) as usize;
        if words.split(',').any(|w| w.trim() == "edits") {
            let clip = demo.selected;
            let module = sat_modules::editing_source(&demo.doc, clip).unwrap();
            let mut h = History::new(demo.doc.clone(), 10);
            let lane_of =
                |d: &Document, note: u8| euclid::lanes(&d.modules[&module]).iter().position(|l| l.note == note);
            let set = |param: String, value: f32| Op::SetValue { target: ParamTarget::Module { module, param }, value };
            let edit = |h: &mut History, e: Step| {
                let ops = euclid::set_step(h.doc(), module, clip, e);
                h.apply("e", ops).unwrap();
            };
            if let Some(hat) = lane_of(h.doc(), 42) {
                h.apply("swing", [set(euclid::key(hat, "swing"), 0.35)]).unwrap();
                let hat = hat as u16;
                edit(&mut h, Step { force: 1, ratchet: 3, ..Step::at(hat, 7) });
                edit(&mut h, Step { force: 1, ratchet: 2, velocity: Some(0.6), ..Step::at(hat, 15) });
                edit(&mut h, Step { force: 1, chance: 0.5, velocity: Some(0.5), ..Step::at(hat, 11) });
            }
            if let Some(sn) = lane_of(h.doc(), 40).or_else(|| lane_of(h.doc(), 38)) {
                let sn = sn as u16;
                edit(&mut h, Step { force: 1, flam: true, ..Step::at(sn, 12) });
                edit(&mut h, Step { force: 1, velocity: Some(0.35), nudge: -0.2, ..Step::at(sn, 14) });
            }
            let ops = euclid::add_lane(h.doc(), module, 37, 5).unwrap();
            h.apply("lane", ops).unwrap();
            let n = euclid::lane_count(&h.doc().modules[&module]) - 1;
            h.apply(
                "rot",
                [set(euclid::key(n, "rot"), 2.0), set(euclid::key(n, "rate"), 0.0), set(euclid::key(n, "vel"), 0.5)],
            )
            .unwrap();
            demo.doc = h.doc().clone();
        }
    }
    if let Ok(words) = std::env::var("SAT_AUDIO") {
        use sat_doc::*;
        let has = |w: &str| words.split(',').any(|x| x.trim() == w);
        let clip = demo.doc.clips.values().find(|c| c.audio.is_some()).unwrap().id;
        demo.selected = clip;
        let mut h = History::new(demo.doc.clone(), 10);
        if has("loop") {
            // kick on 1 and 3, snare on 2 and 4, hats on eighths, at 96 bpm
            let (sr, beat) = (48_000usize, 30_000usize);
            let mut l = vec![0.0f32; beat * 8];
            let mut hit = |at: usize, len: usize, f: &dyn Fn(usize) -> f32| {
                for j in 0..len.min(l.len() - at) {
                    l[at + j] += f(j);
                }
            };
            for b in 0..8 {
                let at = b * beat;
                if b % 2 == 0 {
                    hit(at, 30_000, &|j| {
                        let t = j as f32 / sr as f32;
                        (t * 55.0 * std::f32::consts::TAU * (1.0 + 2.0 * (-t * 30.0).exp())).sin()
                            * (-t * 9.0).exp()
                            * 0.9
                    });
                } else {
                    hit(at, 9_000, &|j| ((j * 7919 % 211) as f32 / 105.0 - 1.0) * (-(j as f32) / 1500.0).exp() * 0.6);
                }
                for e in 0..2 {
                    hit(at + e * beat / 2 + 40, 2_000, &|j| {
                        ((j * 104_729 % 97) as f32 / 48.0 - 1.0) * (-(j as f32) / 250.0).exp() * 0.25
                    });
                }
            }
            let file = demo.sounds.add("break 96", sat_disk::Sample { rate: sr as f32, r: l.clone(), l });
            let take = Take { audio: file.id, name: "break".into(), offset: 0 };
            let a = AudioClip { xfade_ms: 20.0, ..AudioClip::single(take) };
            h.apply("loop", [Op::AddAudio { file }, Op::SetClipAudio { clip, audio: Some(a) }]).unwrap();
        }
        if has("warp") {
            let a = sat_ui::audio_edit::toggled_warp(h.doc(), clip).unwrap();
            h.apply("warp", [Op::SetClipAudio { clip, audio: Some(a) }]).unwrap();
        }
        if has("pin") {
            let mut a = sat_ui::audio_edit::with_pin(h.doc(), clip, Ticks::quarters(6)).unwrap();
            a.warp = a.warp.map(|w| w.moved(1, Ticks::quarters(6) + Ticks::sixteenths(1)));
            h.apply("pin", [Op::SetClipAudio { clip, audio: Some(a) }]).unwrap();
        }
        if has("repitch") {
            let a = sat_ui::audio_edit::with_mode(h.doc(), clip, WarpMode::Repitch).unwrap();
            h.apply("mode", [Op::SetClipAudio { clip, audio: Some(a) }]).unwrap();
        }
        if has("complex") {
            let a = sat_ui::audio_edit::with_mode(h.doc(), clip, WarpMode::Complex).unwrap();
            h.apply("mode", [Op::SetClipAudio { clip, audio: Some(a) }]).unwrap();
        }
        if has("pitch") {
            let mut a = h.doc().clips[&clip].audio.clone().unwrap();
            a.warp = a.warp.map(|w| Warp { pitch: 7.0, ..w });
            h.apply("pitch", [Op::SetClipAudio { clip, audio: Some(a) }]).unwrap();
        }
        if has("notes") {
            use sat_ui::import::Listen;
            let what = if has("loop") { Listen::Drums } else { Listen::Melody { bends: true } };
            let (_, new, ops) = sat_ui::import::hear_to_track(h.doc(), &demo.sounds, clip, what).unwrap();
            h.apply("audio to midi", ops).unwrap();
            demo.selected = new;
        }
        if has("slice") {
            let a = h.doc().clips[&clip].audio.clone().unwrap();
            let id = a.takes[0].audio;
            let tempo = h.doc().tempo_map().unwrap();
            let onsets = demo.sounds.onsets(id).unwrap().to_vec();
            let (track, ops) = sat_ui::slice::slice_to_track(h.doc(), &tempo, clip, &onsets, 48_000.0).unwrap();
            h.apply("slice", ops).unwrap();
            demo.selected = h.doc().clips.values().find(|c| c.track == track).unwrap().id;
        }
        demo.doc = h.doc().clone();
    }
    if let Ok(k) = std::env::var("SAT_KEY") {
        let mut it = k.split(',').filter_map(|v| v.trim().parse::<u8>().ok());
        demo.doc.key = sat_doc::Key { root: it.next().unwrap_or(0), scale: it.next().unwrap_or(1) };
    }
    if std::env::var("SAT_ROLL").is_ok_and(|v| v.contains("heard"))
        && let Some(roll) = demo_roll(&demo)
    {
        let m = &demo.doc.modules[&roll];
        let (scale, op) = sat_modules::add_module(&demo.doc, m.zone, "scale", (290.0, 200.0));
        sat_doc::apply(&mut demo.doc, op).expect("a scale module");
        // between the roll and what it plays
        let was: Vec<sat_doc::Cable> = demo.doc.cables.values().filter(|k| k.from.module == roll).cloned().collect();
        let mut ops: Vec<_> = was.iter().map(|k| sat_doc::Op::Disconnect { id: k.id }).collect();
        ops.extend(was.into_iter().map(|k| sat_doc::Op::Connect {
            id: sat_doc::CableId::new(),
            from: sat_doc::PortRef::new(scale, &k.from.port),
            to: k.to,
        }));
        ops.extend(sat_modules::wires::chain_ops(&demo.doc, roll, scale, "").expect("cables"));
        for op in ops {
            sat_doc::apply(&mut demo.doc, op).expect("a cable");
        }
    }
    if std::env::var("SAT_ROLL").is_ok_and(|v| v.contains("song") || v.contains("named")) {
        let (slot, op) = sat_modules::shared::add(&demo.doc, Sort::Scale, Uses::Song).expect("a free slot");
        sat_doc::apply(&mut demo.doc, op).expect("a scale");
        let key = sat_doc::Key { root: 2, scale: 3 };
        let op = sat_doc::Op::SetNamedScale { slot, scale: Some(sat_doc::NamedScale { name: "chorus".into(), key }) };
        sat_doc::apply(&mut demo.doc, op).expect("a scale");
        let named = std::env::var("SAT_ROLL").is_ok_and(|v| v.contains("named"));
        let uses = if named { Uses::Named(slot) } else { Uses::Song };
        if let Some(module) = demo_roll(&demo) {
            let target = sat_doc::ParamTarget::Module { module, param: "key".into() };
            sat_doc::apply(&mut demo.doc, sat_doc::Op::SetValue { target, value: uses.value() }).expect("a scale");
        }
    }
    let roll_words = std::env::var("SAT_ROLL").unwrap_or_default();
    let roll_val = |k: &str| {
        roll_words
            .split(',')
            .find_map(|w| w.trim().strip_prefix(k).and_then(|v| v.strip_prefix('=')).map(str::to_owned))
    };
    let roll_has = |w: &str| roll_words.split(',').any(|x| x.trim() == w);
    let mut random = sat_ui::randomize::Randomize::default();
    if roll_has("random") || roll_has("rolled") {
        use sat_ui::randomize::Param;
        for (p, a) in [
            (Param::Velocity, 0.4),
            (Param::Timing, 0.15),
            (Param::Length, 0.3),
            (Param::Pan, 0.8),
            (Param::Gain, 0.25),
        ] {
            random.set(p, a);
        }
    }
    // `ranges` gives the clip's notes every-play ranges (and some pan) to show
    if roll_has("rolled") || roll_has("ranges") {
        use sat_ui::randomize::NoteValue;
        let clip = demo.doc.clips[&demo.selected].clone();
        let (module, notes) = sat_ui::piano_roll::clip_notes(&demo.doc, clip.id, None);
        let e = if roll_has("rolled") {
            sat_ui::randomize::notes(&notes, &[], &random, Ticks(240), None, clip.length)
        } else {
            sat_ui::randomize::map_targets(&notes, &[], |n| {
                let k = (n.start.0 / 240) as f32;
                let n = NoteValue::Velocity.with_amount(n, 0.2 + 0.15 * (k % 3.0));
                let n = NoteValue::Pan.with_amount(n, 0.3 + 0.1 * (k % 4.0));
                let n = NoteValue::Pan.with_pos(n, 0.5 + 0.08 * ((k % 5.0) - 2.0) as f64);
                NoteValue::Gain.with_amount(n, 0.25)
            })
        };
        let ops = vec![sat_doc::Op::WritePattern { module: module.unwrap(), clip: clip.id, notes: e.notes.into() }];
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        h.apply("randomize", ops).expect("randomize applies");
        demo.doc = h.doc().clone();
    }
    // `cc` gives the clip a cc lane for its filter cutoff (or first knob) and shows it; `ccmenu` opens the picker
    let mut cc = None;
    if roll_has("cc") || roll_has("ccmenu") {
        use sat_doc::{Breakpoint, Curve, Op};
        let clip = demo.doc.clips[&demo.selected].clone();
        let targets = sat_ui::piano_roll::cc_targets(&demo.doc, clip.track);
        let pick = targets
            .iter()
            .filter_map(|(t, l)| t.clone().map(|t| (t, l)))
            .find(|(_, l)| l.contains("cutoff"))
            .or_else(|| targets.iter().find_map(|(t, l)| t.clone().map(|t| (t, l))))
            .map(|(t, _)| t);
        if let Some(t) = pick {
            let lo = sat_ui::automation::value_at(&demo.doc, &t, 0.25);
            let hi = sat_ui::automation::value_at(&demo.doc, &t, 0.85);
            let q = clip.length.0 / 8;
            let pts: Vec<Breakpoint> = (0..8)
                .map(|k| Breakpoint {
                    tick: Ticks(k * q),
                    value: if k % 2 == 0 { lo } else { hi },
                    curve: if k % 4 == 3 { Curve::Hold } else { Curve::Linear },
                })
                .collect();
            let mut h = sat_doc::History::new(demo.doc.clone(), 4);
            h.apply("row", sat_ui::automation::missing_row(&demo.doc, &t)).unwrap();
            h.apply("cc", vec![Op::SetClipEnvelope { clip: clip.id, target: t.clone(), points: pts.into() }])
                .expect("cc lane applies");
            demo.doc = h.doc().clone();
            cc = Some(t);
        }
    }
    // `bend`, `press` and `slide` show that lane, and give every third note
    // of the clip curves of its own
    if roll_has("bend") || roll_has("press") || roll_has("slide") {
        use sat_doc::{Breakpoint, Curve, CurveId, NoteCurves, Op};
        let clip = demo.doc.clips[&demo.selected].id;
        let (module, notes) = sat_ui::piano_roll::clip_notes(&demo.doc, clip, None);
        let mut notes = notes;
        let mut ops = Vec::new();
        for (k, n) in notes.iter_mut().enumerate().filter(|(k, _)| k % 3 == 1) {
            let p = |x: f64, value: f32| Breakpoint {
                tick: Ticks((n.len.0 as f64 * x) as i64),
                value,
                curve: Curve::Linear,
            };
            let up = if k % 2 == 0 { 2.0 } else { -5.0 };
            let id = CurveId::new();
            let curves = NoteCurves {
                bend: vec![p(0.0, 0.0), p(0.4, 0.0), p(0.7, up), p(1.0, up * 0.8)].into(),
                pressure: vec![p(0.0, 0.1), p(0.5, 0.9), p(1.0, 0.3)].into(),
                slide: vec![p(0.0, 0.8), p(0.6, 0.2), p(1.0, 0.5)].into(),
            };
            ops.push(Op::SetCurves { id, curves });
            n.expr.curves = Some(id);
        }
        ops.push(Op::WritePattern { module: module.unwrap(), clip, notes: notes.into() });
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        h.apply("curves", ops).expect("curves apply");
        demo.doc = h.doc().clone();
    }
    let stretch = sat_ui::time_zoom::TimeZoom::default();
    if roll_has("behind") {
        // a turing plays along in the selected region
        let c = demo.doc.clips[&demo.selected].clone();
        let zone = demo.doc.tracks[&c.track].source_zone.expect("a track with notes");
        let mut h = sat_doc::History::new(demo.doc.clone(), 10);
        let (t, op) = sat_modules::add_module(h.doc(), zone, sat_modules::TURING, (0.0, 400.0));
        h.apply("add", [op]).expect("the turing applies");
        h.apply("play", sat_modules::play_ops(h.doc(), c.track, t, c.id)).expect("it plays");
        demo.doc = h.doc().clone();
    }
    let roll = RollView {
        stretch: if roll_words.contains("zoomed") { stretch.zoomed(4.0, 0.6, 1.0e4) } else { stretch },
        cc,
        makers: roll_has("makers"),
        cc_menu: roll_has("ccmenu"),
        side: if roll_has("random") || roll_has("rolled") || roll_has("ranges") {
            Some(sat_ui::piano_roll::SidePage::Random)
        } else if roll_has("quant") {
            Some(sat_ui::piano_roll::SidePage::Quantize)
        } else {
            None
        },
        random,
        quant: if roll_has("quant") {
            sat_ui::quantize::Quantize { strength: 0.75, swing: 0.4, humanize: 0.15, ..Default::default() }
        } else {
            Default::default()
        },
        random_mode: if roll_has("now") || roll_has("rolled") {
            sat_ui::randomize::RandomMode::Now
        } else {
            sat_ui::randomize::RandomMode::EveryPlay
        },
        fold: roll_has("fold"),
        in_key: roll_has("inkey"),
        lane: if roll_has("gain") {
            sat_ui::piano_roll::RollLane::EnvGain
        } else if roll_has("pan") {
            sat_ui::piano_roll::RollLane::EnvPan
        } else if roll_has("npan") {
            sat_ui::piano_roll::RollLane::Pan
        } else if roll_has("ngain") {
            sat_ui::piano_roll::RollLane::Gain
        } else if roll_has("bend") {
            sat_ui::piano_roll::RollLane::Bend
        } else if roll_has("press") {
            sat_ui::piano_roll::RollLane::Pressure
        } else if roll_has("slide") {
            sat_ui::piano_roll::RollLane::Slide
        } else if roll_has("cc") || roll_has("ccmenu") {
            sat_ui::piano_roll::RollLane::Cc
        } else {
            sat_ui::piano_roll::RollLane::Velocity
        },
        zoom: roll_val("zoom").and_then(|v| v.parse().ok()),
        x0: Ticks(roll_val("x0").and_then(|v| v.parse().ok()).unwrap_or(0)),
        row_h: roll_val("row").and_then(|v| v.parse().ok()).unwrap_or(sat_ui::piano_roll::ROW_H),
        ..Default::default()
    };
    // SAT_THEME="carbon light"|carbon|graphite|dark
    let look = std::env::var("SAT_THEME").ok().and_then(|n| sat_theme::Look::named(&n)).unwrap_or_default();
    let theme = sat_theme::Theme::of(look);
    let mut fonts = Fonts::new();
    let mut scene = vello::Scene::new();
    // SAT_LAUNCHER=1 shows the clip launcher beside the arrangement (with
    // the second scene playing); SAT_TRACK_H sets the track height
    let launcher = std::env::var("SAT_LAUNCHER").map_or(true, |v| v != "0");
    let mut state = ArrangeState {
        selected_clip: Some(demo.selected),
        selected_track: Some(demo.doc.clips[&demo.selected].track),
        launcher,
        timeline: std::env::var("SAT_TIMELINE").map_or(true, |v| v != "0"),
        track_h: std::env::var("SAT_TRACK_H").ok().and_then(|v| v.parse().ok()).unwrap_or(sat_ui::arrange::TRACK_H),
        px_per_bar: std::env::var("SAT_PX_PER_BAR").ok().and_then(|v| v.parse().ok()).unwrap_or(76.0),
        ..Default::default()
    };
    // SAT_SOURCE=<module name> picks that source's tab in the clip panel
    if let Ok(name) = std::env::var("SAT_SOURCE") {
        // a kind of source the track lacks is added to it
        let zone = demo.doc.tracks[&demo.doc.clips[&demo.selected].track].source_zone;
        if let (Some(zone), Some((kind, _))) = (zone, sat_modules::SOURCES.iter().find(|(k, _)| *k == name)) {
            let (id, op) = sat_modules::add_module(&demo.doc, zone, kind, (0.0, 260.0));
            let on = sat_modules::play_ops(&demo.doc, demo.doc.clips[&demo.selected].track, id, demo.selected);
            let mut h = sat_doc::History::new(demo.doc.clone(), 4);
            h.apply("add", [vec![op], on].concat()).unwrap();
            demo.doc = h.doc().clone();
            state.panel_source = Some(id);
        }
        let sources = sat_modules::editing_sources(&demo.doc, demo.selected);
        let named = sources.iter().map(|(m, _)| *m).find(|m| demo.doc.modules[m].name == name);
        state.panel_source = state.panel_source.or(named);
    }
    // SAT_ARRANGE=<words>: `sel` selects every clip in bars 5–8, `range` draws a
    // time selection over bars 5–7 of the first three clip tracks, `drag`
    // shows the selection being dragged a track down, `loopoff` turns the loop off
    let arrange_words = std::env::var("SAT_ARRANGE").unwrap_or_default();
    {
        use sat_ui::arrange_edit as ae;
        let bars = sat_ui::demo::bars;
        let tracks: std::collections::BTreeSet<_> = ae::clip_tracks(&demo.doc).into_iter().take(3).collect();
        if arrange_words.contains("sel") {
            let all = ae::clip_tracks(&demo.doc).into_iter().collect();
            state.selection = ae::placements_in(&demo.doc, &all, bars(4), bars(8)).into_iter().map(|p| p.id).collect();
        }
        if arrange_words.contains("range") {
            state.selection =
                ae::placements_in(&demo.doc, &tracks, bars(4), bars(6)).into_iter().map(|p| p.id).collect();
            state.time_sel = Some(sat_ui::arrange::TimeSel { start: bars(4), end: bars(6), tracks });
        }
        // `edge`: the pointer over the left edge of the first clip at bar 9 (its resize handle shows)
        if arrange_words.contains("edge") {
            let all = ae::clip_tracks(&demo.doc).into_iter().collect();
            state.hover_edge = ae::placements_in(&demo.doc, &all, bars(8), bars(9)).first().map(|p| (p.id, false));
        }
        if arrange_words.contains("drag") {
            state.drag_rows = 1;
        }
        // `blocks`: the selected clip's track gets a turing beside its piano
        // roll and rows for both, an lfo and its effects, with blocks drawn
        if arrange_words.contains("blocks") {
            use sat_modules::blocks;
            use sat_ui::blockrow;
            let track = demo.doc.clips[&demo.selected].track;
            let all = ae::placements_in(&demo.doc, &[track].into(), bars(0), bars(96));
            let first = all.iter().map(|p| p.start).min().unwrap_or_default();
            state.origin = first - bars(1);
            let mut h = sat_doc::History::new(demo.doc.clone(), 4);
            let source = h.doc().tracks[&track].source_zone.unwrap();
            let (turing, op) = sat_modules::add_module(h.doc(), source, sat_modules::TURING, (0.0, 400.0));
            let mut ops = vec![op];
            ops.extend(blocks::follow(h.doc(), &ops, Some(demo.selected)));
            h.apply("turing", ops).unwrap();
            if let Some(z) = h.doc().tracks[&track].instrument_zone {
                let (_, op) = sat_modules::add_module(h.doc(), z, sat_modules::instrument::LFO, (0.0, 600.0));
                h.apply("lfo", [op]).unwrap();
            }
            let d = h.doc();
            let can: Vec<_> = d.modules.values().filter(|m| d.zones[&m.zone].track == track).map(|m| m.id).collect();
            for m in can.iter().filter(|m| blocks::can_row(d, **m)).copied().collect::<Vec<_>>() {
                let ops = blockrow::toggle(h.doc(), m);
                if !h.doc().modules[&m].row {
                    h.apply("row", ops).unwrap();
                    let all: Vec<_> =
                        h.doc().clips_on(track).map(|c| c.id).filter(|c| blocks::enabled(h.doc(), m, *c)).collect();
                    for clip in all {
                        h.apply("off", blocks::switch(h.doc(), m, clip, false)).unwrap();
                    }
                    let (ops, made) = blockrow::draw_ops(h.doc(), h.doc(), m, first + bars(2), first + bars(4));
                    h.apply("draw", ops).unwrap();
                    state.blocks = made;
                }
            }
            let (ops, _) = blockrow::draw_ops(h.doc(), h.doc(), turing, first + bars(4), first + bars(6));
            h.apply("draw", ops).unwrap();
            demo.doc = h.doc().clone();
        }
        if arrange_words.contains("section") {
            state.selected_section = demo.doc.sections.get(1).map(|s| s.id);
        }
        if arrange_words.contains("rename") {
            state.renaming =
                demo.doc.sections.get(1).map(|s| (sat_ui::arrange::Rename::Section(s.id), "chorus".into()));
        }
        if arrange_words.contains("loopoff") {
            demo.doc.loop_range.enabled = false;
        }
        // `scrolled`: the timeline scrolled so clips run past its left edge
        if arrange_words.contains("scrolled") {
            state.origin = if state.px_per_bar > 150.0 { bars(8) + Ticks(2880) } else { bars(5) + Ticks(1920) };
        }
        // `tall`: the bass track and the first automation lane made taller on their own
        if arrange_words.contains("tall") {
            use sat_ui::arrange::RowSize;
            if let Some(t) = demo.doc.tracks.values().find(|t| t.name == "bass") {
                state.sizes.insert(RowSize::Track(t.id), 150.0);
            }
            if let Some(l) = demo.doc.lanes.values().find(|l| matches!(l.target, sat_doc::ParamTarget::Module { .. })) {
                state.sizes.insert(RowSize::Lane(l.id), 96.0);
            }
        }
    }
    if let Some(n) = std::env::var("SAT_GRID_CLIPS").ok().and_then(|v| v.parse::<usize>().ok()) {
        let track = demo.doc.clips[&demo.selected].track;
        let color = demo.doc.tracks[&track].color;
        let ops: Vec<_> = (0..n)
            .map(|i| sat_doc::Op::AddClip {
                id: sat_doc::ClipId::new(),
                track,
                name: format!("variation {}", i + 1),
                color,
                length: sat_ui::demo::bars(1 + (i % 4) as i64),
                looped: true,
                seed: i as u64,
            })
            .collect();
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        h.apply("clips", ops).unwrap();
        demo.doc = h.doc().clone();
    }
    let (mut mod_knob, mut mod_src, mut live_mods) = (None, None, sat_ui::patch::LiveMods::new());
    let mod_live = std::env::var_os("SAT_MOD").is_some();
    let preset_word = std::env::var("SAT_PRESET").ok();
    let mut mod_open = Vec::new();
    let mut mod_map = None;
    let mut mod_focus = None;
    if let Ok(words) = std::env::var("SAT_MOD") {
        use sat_doc::{ModRoute, ModRouteId, Op, PortRef};
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let find = |doc: &sat_doc::Document, kind: &str| doc.modules_on(zone).find(|m| m.kind == kind).map(|m| m.id);
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let lfo = match find(h.doc(), "lfo") {
            Some(l) => l,
            None => {
                let (id, op) = sat_modules::add_module(h.doc(), zone, "lfo", sat_ui::patch::free_pos(h.doc(), zone));
                h.apply("lfo", [op]).unwrap();
                id
            }
        };
        let filter = find(h.doc(), "filter").expect("a filter in the patch");
        let mut ops = Vec::new();
        for (from, depth) in
            [(PortRef::new(lfo, "out"), 0.18), (PortRef::new(find(h.doc(), "adsr").unwrap(), "env"), 0.3)]
        {
            let id = ModRouteId::new();
            let route = ModRoute::new(id, zone, from, filter, "cutoff", depth);
            ops.push(Op::SetModRoute { id, route: Some(route) });
        }
        h.apply("mod", ops).unwrap();
        demo.doc = h.doc().clone();
        live_mods.knobs.insert((filter, "cutoff".to_string()), vec![0.71, 0.64, 0.79]);
        if words.contains("more") {
            let env = find(h.doc(), "adsr").unwrap();
            let mut ops = Vec::new();
            if let Some(amp) = find(h.doc(), "vca").or_else(|| find(h.doc(), "amp")) {
                let id = ModRouteId::new();
                let mut route = ModRoute::new(id, zone, PortRef::new(lfo, "out"), amp, "level", -0.3);
                route.via = Some(PortRef::new(env, "env"));
                ops.push(Op::SetModRoute { id, route: Some(route) });
            }
            let id = ModRouteId::new();
            let mut route = ModRoute::new(id, zone, PortRef::new(lfo, "out"), filter, "res", 0.4);
            route.polarity = sat_doc::Polarity::Uni;
            ops.push(Op::SetModRoute { id, route: Some(route) });
            h.apply("more", ops).unwrap();
            demo.doc = h.doc().clone();
        }
        if words.contains("fx") {
            // across the zones: the lfo moves an fx filter, the oscillator is a ring mod's carrier
            let fxz = demo.doc.tracks[&track].fx_zones[0];
            let (filt, ops) = sat_modules::fx::insert(h.doc(), fxz, sat_modules::fx::FX_FILTER);
            h.apply("filter", ops).unwrap();
            let (ring, ops) = sat_modules::fx::insert(h.doc(), fxz, sat_modules::fx::RING_MOD);
            h.apply("ring", ops).unwrap();
            let id = ModRouteId::new();
            let route = ModRoute::new(id, fxz, PortRef::new(lfo, "out"), filt, "cutoff", 0.35);
            h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
            if let Some(osc) = find(h.doc(), "vco") {
                let ops = sat_modules::patch(h.doc(), &PortRef::new(osc, "out"), &PortRef::new(ring, "carrier"), None)
                    .expect("forward cable");
                h.apply("carrier", ops).unwrap();
            }
            demo.doc = h.doc().clone();
            live_mods.knobs.insert((filt, "cutoff".to_string()), vec![0.58]);
        }
        if words.contains("cv") {
            // a source's notes as CV: a euclid's gate pumps the cutoff
            let src = demo.doc.tracks[&track].source_zone.unwrap();
            let eu = match demo.doc.modules_on(src).find(|m| m.kind == sat_modules::EUCLID) {
                Some(m) => m.id,
                None => {
                    let pos = sat_ui::patch::free_pos(h.doc(), src);
                    let (id, op) = sat_modules::add_module(h.doc(), src, sat_modules::EUCLID, pos);
                    h.apply("euclid", [op]).unwrap();
                    id
                }
            };
            let id = ModRouteId::new();
            let route = ModRoute::new(id, zone, PortRef::new(eu, "gate"), filter, "cutoff", 0.3);
            h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
            if let Some(ops) = sat_modules::patch(h.doc(), &PortRef::new(eu, "cv"), &PortRef::new(lfo, "rate"), None) {
                h.apply("cv", ops).unwrap();
            }
            demo.doc = h.doc().clone();
            mod_src = Some(eu);
        }
        if words.contains("notes") {
            let src = demo.doc.tracks[&track].source_zone.unwrap();
            let (eu, op) = sat_modules::add_module(h.doc(), src, sat_modules::EUCLID, (0.0, 0.0));
            h.apply("euclid", [op]).unwrap();
            let (arp, op) = sat_modules::add_module(h.doc(), src, sat_modules::notefx::ARP, (0.0, 190.0));
            let mut ops = vec![op];
            ops.extend(sat_modules::euclid::add_lane(h.doc(), eu, 60, 5).unwrap());
            for m in h.doc().modules_on(src).filter(|m| m.id != eu) {
                ops.push(Op::RemoveModule { id: m.id });
            }
            for (i, (module, key)) in
                [(eu, "hits"), (eu, "note"), (eu, "vel"), (eu, "l1.hits"), (arp, "rate"), (arp, "mode"), (arp, "gate")]
                    .into_iter()
                    .enumerate()
            {
                let id = ModRouteId::new();
                let route = ModRoute::new(id, src, PortRef::new(lfo, "out"), module, key, 0.3);
                ops.push(Op::SetModRoute { id, route: Some(route) });
                live_mods.knobs.insert((module, key.to_string()), vec![0.3 + 0.1 * i as f32]);
            }
            h.apply("notes", ops).unwrap();
            let ops = sat_modules::wires::chain_ops(h.doc(), eu, arp, "");
            h.apply("cable", ops.unwrap()).unwrap();
            demo.doc = h.doc().clone();
            mod_knob = Some((eu, "hits"));
            state.panel_source = Some(eu);
        }
        if words.contains("list") {
            mod_open.push(filter);
        }
        if words.contains("map") {
            mod_map = Some(PortRef::new(lfo, "out"));
            mod_src = Some(lfo);
        }
        if words.contains("focus") {
            mod_focus = Some((filter, "cutoff"));
        }
        if words.contains("knob") {
            mod_knob = Some((filter, "cutoff"));
        }
        if words.contains("src") {
            mod_src = Some(lfo);
        }
    }
    if std::env::var_os("SAT_CVNOTES").is_some() {
        use sat_doc::{Op, ParamTarget, PortRef};
        use sat_modules::instrument as ins;
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let entries = sat_modules::wires::entries(h.doc(), track);
        // the control modules in a row under the instrument
        let pos = entries.iter().map(|(_, to)| h.doc().modules[&to.module].pos);
        let (x0, y0) = pos.fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.0), a.1.max(p.1)));
        let y0 = y0 + 330.0;
        let add = |h: &mut sat_doc::History, kind: &str, i: f32, row: f32| {
            let (id, op) = sat_modules::add_module(h.doc(), zone, kind, (x0 + 240.0 * i, y0 + 250.0 * row));
            h.apply("add", [op]).unwrap();
            id
        };
        let rnd = add(&mut h, ins::RANDOM, 0.0, 0.0);
        let q = add(&mut h, ins::QUANTIZE, 1.0, 0.0);
        let lfo = add(&mut h, ins::LFO, 1.0, 1.0);
        let set =
            |m, p: &str, value| Op::SetValue { target: ParamTarget::Module { module: m, param: p.into() }, value };
        h.apply("knobs", [set(lfo, "rate", 6.0), set(lfo, "wave", 3.0), set(q, "transpose", -24.0)]).unwrap();
        let mut cables = vec![(PortRef::new(rnd, "step"), PortRef::new(q, "pitch"))];
        cables.extend(entries.into_iter().filter_map(|(sig, to)| match sig {
            sat_modules::wires::Sig::Pitch => Some((PortRef::new(q, "out"), to)),
            sat_modules::wires::Sig::Gate => Some((PortRef::new(lfo, "uni"), to)),
            sat_modules::wires::Sig::Vel => None,
        }));
        for (from, to) in cables {
            if let Some(ops) = sat_modules::patch(h.doc(), &from, &to, None) {
                h.apply("cable", ops).unwrap();
            }
        }
        demo.doc = h.doc().clone();
    }
    if std::env::var_os("SAT_FEEDBACK").is_some() {
        use sat_doc::PortRef;
        use sat_modules::instrument as ins;
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let find = |h: &sat_doc::History, k: &str| h.doc().modules_on(zone).find(|m| m.kind == k).map(|m| m.id);
        // the vca's output back into the mixer's free input
        if let (Some(vca), Some(mix)) = (find(&h, ins::VCA), find(&h, ins::MIXER))
            && let Some(ops) = sat_modules::patch(h.doc(), &PortRef::new(vca, "out"), &PortRef::new(mix, "3"), None)
        {
            h.apply("cable", ops).unwrap();
        }
        demo.doc = h.doc().clone();
    }
    if let Ok(word) = std::env::var("SAT_GROUP") {
        use sat_modules::instrument as ins;
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let members: im::Vector<sat_doc::ModuleId> = demo
            .doc
            .modules_on(zone)
            .filter(|m| [ins::FILTER, ins::VCA, ins::ADSR].contains(&m.kind.as_str()))
            .map(|m| m.id)
            .collect();
        let id = sat_doc::GroupId::new();
        let find = |k: &str| demo.doc.modules_on(zone).find(|m| m.kind == k).map(|m| m.id);
        let mut group = sat_doc::Group::new(id, "tone shaper", members);
        group.open = word == "open";
        if word == "knobs"
            && let (Some(f), Some(a)) = (find(ins::FILTER), find(ins::ADSR))
        {
            // a subpatch: four knobs and the adsr's gate on its card
            for (m, k) in [(f, "cutoff"), (f, "res"), (a, "a"), (a, "r")] {
                group.knobs.push_back((m, k.to_string()));
            }
            group.ports.push_back((f, "cutoff".to_string()));
        }
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        h.apply("group", [sat_doc::Op::SetGroup { id, group: Some(group) }]).unwrap();
        demo.doc = h.doc().clone();
    }
    if std::env::var_os("SAT_BACK").is_some() {
        use sat_doc::PortRef;
        use sat_modules::{fx, instrument as ins};
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let fxz = demo.doc.tracks[&track].fx_zones[0];
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let found = h.doc().modules_on(fxz).find(|m| m.kind == fx::DELAY).map(|m| m.id);
        let delay = match found {
            Some(d) => d,
            None => {
                let (d, ops) = fx::insert(h.doc(), fxz, fx::DELAY);
                h.apply("delay", ops).unwrap();
                d
            }
        };
        // the delay's output back into the mixer's free input
        let mix = h.doc().modules_on(zone).find(|m| m.kind == ins::MIXER).map(|m| m.id);
        if let Some(ops) =
            mix.and_then(|mix| sat_modules::patch(h.doc(), &PortRef::new(delay, "out"), &PortRef::new(mix, "3"), None))
        {
            h.apply("cable", ops).unwrap();
        }
        demo.doc = h.doc().clone();
    }
    if let Some(y) = std::env::var("SAT_ARRANGE_Y").ok().and_then(|v| v.parse().ok()) {
        state.scroll_y = y;
    }
    if std::env::var_os("SAT_VCA").is_some() {
        use sat_doc::{Curve, LaneId, Op, ParamTarget, TrackKind};
        let named = |n: &str| demo.doc.tracks.values().find(|t| t.name == n).expect("a demo track").id;
        let mut ops = Vec::new();
        for (name, color, gain, on) in
            [("low end", 1, -2.0, vec!["kit", "bass"]), ("melody", 3, -5.0, vec!["arp", "harp", "bells"])]
        {
            let (v, op) = Op::add_bus(TrackKind::Vca, name, None, 99);
            ops.extend([op, Op::SetTrackColor { id: v, color: sat_doc::Color(color) }]);
            ops.push(Op::SetValue { target: ParamTarget::Gain(v), value: gain });
            ops.extend(on.into_iter().map(|t| Op::SetVca { id: named(t), vca: Some(v) }));
            let id = LaneId::new();
            let at = |bar: i64, value: f32| sat_doc::Breakpoint {
                tick: Ticks(bar * 4 * sat_doc::sat_time::PPQ),
                value,
                curve: Curve::Linear,
            };
            ops.push(Op::AddLane { id, target: ParamTarget::Gain(v) });
            ops.push(Op::SetLanePoints {
                id,
                points: [at(0, gain - 14.0), at(6, gain), at(16, gain)].into_iter().collect(),
            });
        }
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        h.apply("vcas", ops).unwrap();
        demo.doc = h.doc().clone();
    }
    if std::env::var_os("SAT_BUS").is_some() {
        use sat_doc::{Op, ParamTarget, PortRef};
        use sat_modules::{bus, fx};
        let track = demo.doc.clips[&demo.selected].track;
        let fxz = demo.doc.tracks[&track].fx_zones[0];
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let (send, ops) = fx::insert(h.doc(), fxz, fx::FX_SEND);
        h.apply("send", ops).unwrap();
        let (comp, ops) = fx::insert(h.doc(), fxz, fx::COMP);
        h.apply("comp", ops).unwrap();
        let (x, y) = h.doc().modules[&comp].pos;
        let (recv, op) = sat_modules::add_module(h.doc(), fxz, fx::FX_RECEIVE, (x - 200.0, y + 230.0));
        h.apply("receive", [op]).unwrap();
        let ops = sat_modules::patch(h.doc(), &PortRef::new(recv, "out"), &PortRef::new(comp, "side"), None).unwrap();
        h.apply("cable", ops).unwrap();
        let target = ParamTarget::Module { module: send, param: bus::BUS.into() };
        h.apply("bus", [Op::SetValue { target, value: 1.0 }]).unwrap();
        demo.doc = h.doc().clone();
    }
    if std::env::var_os("SAT_LIVE").is_some() {
        use sat_doc::{ModRoute, ModRouteId, Op, ParamTarget, PortRef};
        use sat_modules::instrument as ins;
        let clip = demo.selected;
        let track = demo.doc.clips[&clip].track;
        let (src, zone) = {
            let t = &demo.doc.tracks[&track];
            (t.source_zone.unwrap(), t.instrument_zone.unwrap())
        };
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let entry = sat_modules::wires::entries(h.doc(), track).swap_remove(0).1;
        let old = sat_modules::clip_sources(h.doc(), clip);
        let (x0, y0) = h.doc().modules[&entry.module].pos;
        // a euclid plays the clip, an lfo moves its pulses
        let at = old.first().map_or((0.0, 0.0), |m| h.doc().modules[m].pos);
        let (euclid, op) = sat_modules::add_module(h.doc(), src, sat_modules::EUCLID, (at.0, at.1 + 240.0));
        h.apply("euclid", [op]).unwrap();
        let mut ops = sat_modules::play_ops(h.doc(), track, euclid, clip);
        ops.extend(old.into_iter().flat_map(|m| sat_modules::unplug_ops(h.doc(), m)));
        h.apply("play", ops).unwrap();
        let (lfo, op) = sat_modules::add_module(h.doc(), zone, ins::LFO, (x0, y0 + 330.0));
        h.apply("lfo", [op]).unwrap();
        let set =
            |m, p: &str, value| Op::SetValue { target: ParamTarget::Module { module: m, param: p.into() }, value };
        h.apply("knobs", [set(lfo, "rate", 0.25), set(euclid, "hits", 5.0)]).unwrap();
        let id = ModRouteId::new();
        let route = ModRoute::new(id, src, PortRef::new(lfo, "uni"), euclid, "hits", 0.15);
        h.apply("route", [Op::SetModRoute { id, route: Some(route) }]).unwrap();
        demo.doc = h.doc().clone();
    }
    if std::env::var_os("SAT_OWN").is_some() {
        use sat_doc::{Op, ParamTarget};
        let clip = demo.selected;
        let track = demo.doc.clips[&clip].track;
        let src = demo.doc.tracks[&track].source_zone.unwrap();
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let old: Vec<_> = h.doc().modules_on(src).map(|m| Op::RemoveModule { id: m.id }).collect();
        h.apply("make way", old).unwrap();
        let (euclid, op) = sat_modules::add_module(h.doc(), src, sat_modules::EUCLID, (0.0, 0.0));
        h.apply("euclid", [op]).unwrap();
        let ops = sat_modules::play_ops(h.doc(), track, euclid, clip);
        h.apply("play", ops).unwrap();
        let from = h.doc().modules[&euclid].clone();
        let at = (sat_ui::patch::card_w(&from) as f32 + 40.0, 0.0);
        let (arp, op) = sat_modules::add_module(h.doc(), src, sat_modules::notefx::ARP, at);
        let mut ops = vec![op];
        ops.extend(sat_modules::library::insert_after(h.doc(), &from, arp, sat_modules::notefx::ARP).unwrap());
        let set =
            |p: &str, value| Op::SetValue { target: ParamTarget::Module { module: euclid, param: p.into() }, value };
        ops.extend([set("hits", 5.0), set("steps", 16.0)]);
        h.apply("arp", ops).unwrap();
        assert_eq!(sat_modules::clip_sources(h.doc(), clip), [arp]);
        demo.doc = h.doc().clone();
    }
    if std::env::var_os("SAT_LAYERS").is_some() {
        use sat_doc::{Op, ParamTarget, PortRef};
        use sat_modules::instrument as ins;
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let first = h.doc().modules_on(zone).find(|m| m.kind == ins::SAMPLER).expect("a sampler").clone();
        let src = sat_modules::clip_sources(h.doc(), demo.selected)[0];
        let (x0, y0) = first.pos;
        let mut all = vec![first.id];
        for (i, name) in ["low", "high"].into_iter().enumerate() {
            let id = sat_doc::ModuleId::new();
            let pos = (x0, y0 + 420.0 * (i + 1) as f32);
            let (kind, params) = (ins::SAMPLER.into(), first.params.clone());
            let mut ops = vec![Op::AddModule { id, grid: zone, kind, name: name.into(), params, pos }];
            ins::plug_in(h.doc(), &mut ops);
            h.apply("sampler", ops).unwrap();
            if let Some(a) = first.audio {
                h.apply("sound", [Op::SetModuleAudio { module: id, audio: Some(a) }]).unwrap();
            }
            all.push(id);
        }
        let set = |m, k: &str, v| Op::SetValue { target: ParamTarget::Module { module: m, param: k.into() }, value: v };
        h.apply("tunes", [set(all[1], "tune", -12.0), set(all[2], "tune", 7.0)]).unwrap();
        // one note split sends a range to each sampler
        let (split, op) = sat_modules::add_module(h.doc(), zone, ins::NOTE_SPLIT, (x0, y0));
        h.apply("split", [op]).unwrap();
        let moves: Vec<Op> = all
            .iter()
            .map(|m| {
                let p = h.doc().modules[m].pos;
                Op::MoveModule { id: *m, pos: (p.0 + 280.0, p.1) }
            })
            .collect();
        h.apply("move", moves).unwrap();
        let ranges = [(40.0, 47.0), (0.0, 39.0), (48.0, 127.0)];
        let mut ops = Vec::new();
        for (i, (lo, hi)) in ranges.iter().enumerate() {
            ops.push(set(split, &format!("lo{}", i + 1), *lo));
            ops.push(set(split, &format!("hi{}", i + 1), *hi));
        }
        // `SAT_LAYERS=<n>`, over 1: a split with that many outputs
        if let Some(n) = std::env::var("SAT_LAYERS").ok().and_then(|v| v.parse::<f32>().ok()).filter(|n| *n > 1.0) {
            ops.push(set(split, ins::OUTPUTS, n));
        }
        h.apply("ranges", ops).unwrap();
        // the split takes over the sampler's own cable
        let old: Vec<Op> =
            h.doc().cables.values().filter(|k| k.to.module == first.id).map(|k| Op::Disconnect { id: k.id }).collect();
        h.apply("unplug", old).unwrap();
        let mut cables = ["pitch", "gate"].map(|p| (PortRef::new(src, p), PortRef::new(split, p))).to_vec();
        for (i, m) in all.iter().copied().enumerate() {
            cables.push((PortRef::new(src, "pitch"), PortRef::new(m, "pitch")));
            cables.push((PortRef::new(split, (i + 1).to_string()), PortRef::new(m, "gate")));
        }
        for (from, to) in cables {
            if let Some(ops) = sat_modules::patch(h.doc(), &from, &to, None) {
                h.apply("cable", ops).unwrap();
            }
        }
        // `SAT_LAYERS=filter`: the low sampler goes through a filter, the high one nowhere
        if std::env::var("SAT_LAYERS").is_ok_and(|v| v == "filter") {
            let fxz = h.doc().tracks[&track].fx_zones[0];
            let entry = h.doc().modules_on(fxz).find(|m| m.kind == sat_modules::fx::FX_IN).map(|m| m.id).unwrap();
            let (x, y) = h.doc().modules[&all[1]].pos;
            let (filter, op) = sat_modules::add_module(h.doc(), zone, ins::FILTER, (x + 520.0, y));
            h.apply("filter", [op]).unwrap();
            for (a, b) in [(all[1], filter), (filter, entry)] {
                let ops = sat_modules::patch(h.doc(), &PortRef::new(a, "out"), &PortRef::new(b, "in"), None).unwrap();
                h.apply("cable", ops).unwrap();
            }
        }
        // `SAT_LAYERS=out`: the high sampler plays into a reverb of its own
        if std::env::var("SAT_LAYERS").is_ok_and(|v| v == "out") {
            use sat_modules::fx;
            let fxz = h.doc().tracks[&track].fx_zones[0];
            let out = h.doc().modules_on(fxz).find(|m| m.kind == fx::FX_OUT).map(|m| m.id);
            let (x, y) = h.doc().modules[&all[2]].pos;
            let (verb, op) = sat_modules::add_module(h.doc(), fxz, fx::REVERB, (x + 300.0, y));
            h.apply("reverb", [op]).unwrap();
            for (a, b) in [(PortRef::new(all[2], "out"), PortRef::new(verb, "in"))]
                .into_iter()
                .chain(out.map(|o| (PortRef::new(verb, "out"), PortRef::new(o, "in"))))
            {
                if let Some(ops) = sat_modules::patch(h.doc(), &a, &b, None) {
                    h.apply("cable", ops).unwrap();
                }
            }
        }
        demo.doc = h.doc().clone();
    }
    if let Ok(which) = std::env::var("SAT_FACES") {
        let track = demo.doc.clips[&demo.selected].track;
        let t = &demo.doc.tracks[&track];
        let (which, only) = which.split_once(':').unwrap_or((&which, ""));
        let zone = match which {
            "fx" => t.fx_zones[0],
            "notes" => t.source_zone.unwrap(),
            _ => t.instrument_zone.unwrap(),
        };
        let mut kinds: Vec<&str> = match which {
            "fx" => sat_modules::fx::MODULES.iter().map(|(k, _)| *k).collect(),
            "notes" => sat_modules::SOURCES.iter().map(|(k, _)| *k).collect(),
            _ => sat_modules::instrument::MODULES.iter().map(|(k, _)| *k).collect(),
        };
        kinds.retain(|k| only.is_empty() || only.split(',').any(|o| o == *k));
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let old: Vec<_> = h.doc().modules_on(zone).map(|m| sat_doc::Op::RemoveModule { id: m.id }).collect();
        h.apply("clear", old).unwrap();
        let (mut x, mut y, mut col_h) = (0.0f32, 0.0f32, 0.0f32);
        for k in kinds {
            let (id, op) = sat_modules::add_module(h.doc(), zone, k, (x, y));
            h.apply("add", [op]).unwrap();
            // a sound to show on those that play one
            if let Some(a) = h.doc().audio.keys().next().copied()
                && k == sat_modules::instrument::GRANULAR
            {
                h.apply("sound", [sat_doc::Op::SetModuleAudio { module: id, audio: Some(a) }]).unwrap();
            }
            let m = h.doc().modules[&id].clone();
            if x + sat_ui::patch::card_w(&m) as f32 > 1330.0 {
                (x, y, col_h) = (0.0, y + col_h + 16.0, 0.0);
                h.apply("wrap", [sat_doc::Op::MoveModule { id, pos: (x, y) }]).unwrap();
            }
            let ch = sat_ui::patch::card_h(h.doc(), &m) as f32;
            col_h = col_h.max(ch);
            x += sat_ui::patch::card_w(&m) as f32 + 16.0;
        }
        demo.doc = h.doc().clone();
    }
    let view = match args.next().as_deref() {
        Some("grid") => MainView::Grid(demo.doc.tracks[&demo.doc.clips[&demo.selected].track].source_zone.unwrap()),
        Some("fx") => MainView::Grid(demo.doc.tracks[&demo.doc.clips[&demo.selected].track].fx_zones[0]),
        Some("instrument") => {
            MainView::Grid(demo.doc.tracks[&demo.doc.clips[&demo.selected].track].instrument_zone.unwrap())
        }
        _ => MainView::Arrange,
    };
    // in the clip launcher, the second scene playing and the break queued on the drums
    use sat_ui::session::Due;
    let mut session = sat_ui::session::SessionView::default();
    if launcher {
        let verse = demo.doc.scenes[1].id;
        for ((scene, track), clip) in demo.doc.slots.iter() {
            if *scene == verse {
                session.playing.insert(*track, *clip);
                session.scenes.insert(*track, verse);
                session.started.insert(*track, sat_ui::demo::bars(4));
                session.following.insert(*track);
            }
        }
        let brk = demo.doc.scenes[2].id;
        if let Some(((_, t), c)) = demo.doc.slots.iter().find(|((s, _), _)| *s == brk) {
            session.queued.insert(*t, Due::new(Some(*c), sat_ui::demo::bars(8)).in_scene(Some(brk)));
        }
    }
    // SAT_ARRANGE=stopq: the bass track has a stop queued for bar 9, and launches wait 4 bars
    if launcher && arrange_words.contains("stopq") {
        demo.doc.launch_quant = sat_doc::LaunchQuant::Bars4;
        if let Some(t) = demo.doc.tracks.values().find(|t| t.name == "bass") {
            session.queued.insert(t.id, Due::new(None, sat_ui::demo::bars(8)));
        }
    }
    // SAT_LAUNCH=1: a clip's launch settings, its follow action about to bring the next clip
    let launch = std::env::var("SAT_LAUNCH").ok();
    if launch.is_some() {
        use sat_doc::{ClipLaunch, Follow, FollowAction, FollowAfter, LaunchMode, LaunchQuant, Op, apply};
        let (verse, brk) = (demo.doc.scenes[1].id, demo.doc.scenes[2].id);
        let slots = &demo.doc.slots;
        let differs =
            |t: &sat_doc::TrackId| slots.get(&(verse, *t)).zip(slots.get(&(brk, *t))).is_some_and(|(a, b)| a != b);
        let track = demo.doc.tracks_in_order().into_iter().find(differs).expect("a clip changes in the break");
        let (now, next) = (demo.doc.slots[&(verse, track)], demo.doc.slots[&(brk, track)]);
        let follow = Follow {
            after: FollowAfter::Bars(4),
            a: FollowAction::Next,
            b: FollowAction::Scene(demo.doc.scenes[0].id),
            chance: 0.75,
        };
        let launch =
            ClipLaunch { follow: Some(follow), quant: Some(LaunchQuant::Beat), legato: true, ..Default::default() };
        apply(&mut demo.doc, Op::SetClipLaunch { clip: now, launch }).unwrap();
        let launch = ClipLaunch { mode: LaunchMode::Toggle, ..Default::default() };
        apply(&mut demo.doc, Op::SetClipLaunch { clip: next, launch }).unwrap();
        session.queued.clear();
        session.queued.insert(track, Due::new(Some(next), sat_ui::demo::bars(8)).in_scene(Some(brk)));
        state.selected_clip = Some(now);
        state.selected_track = Some(track);
        demo.selected = now;
    }
    let pop = {
        use sat_ui::pop::{Pop, PopView};
        let clip = launch.is_some() || std::env::var("SAT_POP").is_ok_and(|v| v == "clip");
        let place = match std::env::var("SAT_POP").as_deref() {
            Ok("scale") => Some((Place::Shared(Sort::Scale, Uses::Song), (470.0, 40.0))),
            Ok("groove") => Some((Place::Shared(Sort::Groove, Uses::Song), (620.0, 40.0))),
            Ok("roll") => demo_roll(&demo).map(|m| (Place::Module(m), (70.0, 560.0))),
            _ => None,
        };
        let what = mod_focus
            .map(|(m, k)| Pop::Mods(sat_ui::mod_inspector::Focus::Knob(m, k)))
            .or(clip.then_some(Pop::Clip(demo.selected)));
        place
            .map(|(p, at)| PopView { what: Pop::Setting(p), at: at.into() })
            .or(what.map(|what| PopView { what, at: vello::kurbo::Point::new(1100.0, 640.0) }))
    };
    // SAT_PALETTE=<query> draws the command palette open with that query
    let palette = std::env::var("SAT_PALETTE").ok().map(|query| sat_ui::palette::PaletteView { query, index: 0 });
    // SAT_UI_SCALE: the app's interface scale (0.9 by default), so a
    // screenshot shows as much as the window does
    let scale_ui: f64 = std::env::var("SAT_UI_SCALE").ok().and_then(|v| v.parse().ok()).unwrap_or(0.9);
    let (w, h) = (1440.0 / scale_ui, 900.0 / scale_ui);
    let levels = sat_ui::demo::levels(&demo.doc);
    let mut dock = dock;
    // SAT_PANEL_H=<px> sets the shared bottom panel height
    if let Some(h) = std::env::var("SAT_PANEL_H").ok().and_then(|v| v.parse().ok()) {
        dock.roll_h = h;
    }
    // notes are edited in the patch: the song shows the quick panel
    let panel = if view == MainView::Arrange && panel == PanelView::Clip { PanelView::Quick } else { panel };
    dock.panel_h = dock.target(shell::panel_kind(&demo.doc, panel, state.selected_clip, state.panel_source));
    // SAT_TIDY=1 tidies the patch after all that
    if std::env::var_os("SAT_TIDY").is_some() {
        for op in sat_ui::patch::tidy(&demo.doc, demo.doc.clips[&demo.selected].track) {
            sat_doc::apply(&mut demo.doc, op).unwrap();
        }
    }
    // the patch view opens with its zone's first card at the left edge
    let zoom: Option<f64> = std::env::var("SAT_ZOOM").ok().and_then(|v| v.parse().ok());
    let jump = match view {
        MainView::Grid(z) => sat_ui::patch::jump(&demo.doc, z),
        _ => vello::kurbo::Vec2::ZERO,
    };
    // the browser, with folders open and something picked
    let mut browser = sat_ui::browser::BrowserView {
        query: std::env::var("SAT_BROWSER_QUERY").unwrap_or_default(),
        typing: std::env::var_os("SAT_BROWSER_QUERY").is_some(),
        trying: std::env::var_os("SAT_BROWSER_TRY").is_some(),
        focus: true,
        reveal: true,
        action: "add to lead".into(),
        saved: ["s:reese", "n:tresillo"].map(String::from).into(),
        suits: sat_ui::browser::suits(&demo.doc, state.selected_track, state.selected_clip, None),
        presets: if preset_word.as_deref() == Some("menu") {
            vec!["chop kit".into(), "drum split".into(), "wobble bass".into()]
        } else {
            Vec::new()
        },
        ..Default::default()
    };
    if preset_word.as_deref() == Some("menu") {
        browser.set_open("saved", true);
    }
    for key in std::env::var("SAT_BROWSER").iter().flat_map(|v| v.split(',')) {
        for (i, _) in key.match_indices('>') {
            browser.set_open(&key[..i], true);
        }
        browser.set_open(key, true);
        browser.at = Some(key.into());
    }
    let quick_words = std::env::var("SAT_QUICK").unwrap_or_default();
    let quick_has = |w: &str| quick_words.split(',').any(|x| x.trim() == w);
    let mut quick = sat_ui::quick::QuickView::default();
    {
        use sat_modules::fx;
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].fx_zones[0];
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        for (kind, word) in [(fx::STEREO, "image"), (fx::TUNER, "image"), (fx::HISTORY, "cards"), (fx::NOTES, "cards")]
        {
            if !quick_has(word) {
                continue;
            }
            let (id, ops) = fx::insert(h.doc(), zone, kind);
            h.apply(kind, ops).unwrap();
            if kind == fx::NOTES {
                let text = "open the cutoff slowly into the second drop, then pull the res back\n\n- try the hall on the last chord";
                h.apply("text", [sat_doc::Op::SetModuleText { module: id, text: text.into() }]).unwrap();
                let at = text.len() - 11;
                quick.typing = quick_has("typing").then(|| sat_ui::quick::Typing { module: id, text: text.into(), at });
            }
        }
        demo.doc = h.doc().clone();
        // a detuned saw through a filter that opens and shuts
        let heard = std::sync::Arc::new(sat_engine::Watch::default());
        let (mut a, mut b, mut lp) = (0.0f32, 0.0f32, 0.0f32);
        for i in 0..sat_engine::WATCH_LEVELS * sat_engine::WATCH_STEP {
            let t = i as f32 / 48_000.0;
            (a, b) = ((a + 110.0 / 48_000.0) % 1.0, (b + 111.1 / 48_000.0) % 1.0);
            let beat = (t * 2.0) % 1.0;
            lp += (a + b - 1.0 - lp) * (0.03 + 0.25 * (-beat * 4.0).exp());
            let x = lp * (0.2 + 0.6 * (-beat * 2.0).exp());
            // each side leans on one of the two
            heard.write(&[x + (a - 0.5) * 0.12], &[x * 0.9 + (b - 0.5) * 0.12]);
        }
        let mut sizes = None;
        for m in demo.doc.modules_on(zone) {
            if fx::shows_audio(&m.kind) {
                live_mods.watches.insert((m.id, 0), heard.clone());
            }
            if m.kind == fx::SCOPE && quick_has("fold") {
                let size = sat_doc::CardSize { folded: true, ..Default::default() };
                let t = h.doc().tracks[&track].clone();
                sizes = Some(t.panel_sizes.update(Some(m.id), size));
            }
            if m.kind == fx::SPECTRUM && quick_has("wide") || m.kind == fx::STEREO && quick_has("wide image") {
                quick.large = Some((track, Some(m.id)));
            }
        }
        if let Some(s) = sizes {
            demo.doc.tracks.get_mut(&track).unwrap().panel_sizes = s;
        }
    }
    // other tracks in the selected one's spectrum, as the song sounds
    let mut over = None;
    if let Ok(names) = std::env::var("SAT_COMPARE") {
        use sat_modules::{compare, fx};
        let mut words = names.split(',');
        let bar: f64 = words.next().and_then(|w| w.parse().ok()).unwrap_or(1.0);
        let track = demo.doc.clips[&demo.selected].track;
        let zone = demo.doc.tracks[&track].fx_zones[0];
        let mut hist = sat_doc::History::new(demo.doc.clone(), 16);
        let has = hist.doc().modules_on(zone).find(|m| m.kind == fx::SPECTRUM).map(|m| m.id);
        let m = has.unwrap_or_else(|| {
            let (m, ops) = fx::insert(hist.doc(), zone, fx::SPECTRUM);
            hist.apply("spectrum", ops).unwrap();
            m
        });
        for word in words {
            let t = hist.doc().tracks.values().find(|t| t.name == word).unwrap_or_else(|| panic!("no track {word}")).id;
            let ops = compare::add(hist.doc(), m, t).expect("there is room");
            hist.apply("compare", ops).unwrap();
        }
        // an eq drawn over it, with the worst of the clash cut
        if quick_has("eq") {
            let (id, ops) = compare::add_eq(hist.doc(), m).expect("one sound to shape");
            hist.apply("eq", ops).unwrap();
            let set = |k: &str, value: f32| sat_doc::Op::SetValue {
                target: sat_doc::ParamTarget::Module { module: id, param: k.into() },
                value,
            };
            hist.apply("cut", [set("b3.freq", 53.0), set("b3.gain", -8.0), set("b3.q", 1.6)]).unwrap();
            over = Some((id, 2));
        }
        let more = [(fx::SCOPE, "scope"), (fx::HISTORY, "history")].into_iter().filter(|(_, w)| quick_has(w));
        for (kind, _) in more {
            let (id, ops) = fx::insert(hist.doc(), zone, kind);
            hist.apply("add", ops).unwrap();
            let shown: Vec<_> = compare::inputs(hist.doc(), m).iter().skip(1).filter_map(|i| i.track).collect();
            for t in shown {
                let ops = compare::add(hist.doc(), id, t).expect("there is room");
                hist.apply("compare", ops).unwrap();
            }
        }
        let ops = sat_ui::patch::tidy(hist.doc(), track);
        hist.apply("tidy", ops).unwrap();
        demo.doc = hist.doc().clone();
        if quick_has("wide") {
            quick.large = Some((track, Some(m)));
        }
        let c = sat_compile::compile_with(&demo.doc, 48_000.0, 256, demo.sounds.sounds()).unwrap();
        for x in demo.doc.modules_on(zone) {
            for j in 0..fx::MIX_INS {
                if let Some(w) = c.watch(x.id, j) {
                    live_mods.watches.insert((x.id, j), w.clone());
                }
            }
        }
        let playhead = Ticks(((bar - 1.0) * 3840.0) as i64);
        let secs = |t: Ticks| c.tempo.tick_to_secs(t.0 as f64);
        live_mods.rate = 48_000.0;
        live_mods.bar = secs(playhead) - secs(playhead - Ticks(3840));
        let meters: Vec<_> = demo.doc.tracks.keys().filter_map(|t| Some((*t, c.meter(*t)?.clone()))).collect();
        let end = (secs(playhead) * 48_000.0) as i64;
        let from = (secs(playhead - Ticks(2 * 3840)) * 48_000.0).max(0.0) as i64;
        let (mut e, mut handle) = sat_engine::engine(c.schedule, 64);
        handle.send(sat_engine::Command::Locate(from)).unwrap();
        handle.send(sat_engine::Command::Play).unwrap();
        let (mut a, mut b) = ([0.0f32; 256], [0.0f32; 256]);
        let mut aside = vello::Scene::new();
        for i in 0..(end - from) / 256 {
            e.process(&mut a, &mut b);
            if i % 8 == 0 {
                live_mods.faders = meters.iter().map(|(t, m)| (*t, m.fader())).collect();
                aside.reset();
                let mut p = sat_ui::paint::Painter { scene: &mut aside, fonts: &mut fonts };
                let r = vello::kurbo::Rect::new(0.0, 0.0, 600.0, 200.0);
                sat_ui::compare::draw(&mut p, &theme, &demo.doc, &demo.doc.modules[&m], &live_mods, false, r);
            }
        }
    }
    if quick_has("large") {
        quick.large = Some((demo.doc.clips[&demo.selected].track, None));
    }
    let mut recording = None;
    if let Ok(name) = std::env::var("SAT_SOUND") {
        let track = demo.doc.clips[&demo.selected].track;
        let sound = sat_modules::library::SOUNDS.iter().find(|s| s.name == name).expect("a sound of the browser");
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let mut ops = sound.ops(h.doc(), track);
        ops.extend(sat_ui::patch::part_new(h.doc(), &ops));
        h.apply("sound", ops).unwrap();
        demo.doc = h.doc().clone();
        let n = std::env::var("SAT_RECORDING").ok().and_then(|n| n.parse().ok());
        recording = n.zip(demo.doc.modules.values().find(|m| m.name == name)).map(|(n, m)| (m.id, n));
    }
    let mut eq = None;
    if std::env::var_os("SAT_EQ").is_some() {
        use sat_modules::{fx, peq};
        let zone = demo.doc.tracks[&demo.doc.clips[&demo.selected].track].fx_zones[0];
        let mut h = sat_doc::History::new(demo.doc.clone(), 4);
        let (id, mut ops) = fx::insert(h.doc(), zone, fx::PEQ);
        ops.extend(sat_ui::patch::part_new(h.doc(), &ops));
        h.apply("eq", ops).unwrap();
        let set = |key: &str, value: f32| sat_doc::Op::SetValue {
            target: sat_doc::ParamTarget::Module { module: id, param: key.into() },
            value,
        };
        let turned = [
            ("b1.on", 2.0),
            ("b1.freq", 45.0),
            ("b2.gain", 4.0),
            ("b2.freq", 90.0),
            ("b3.freq", 320.0),
            ("b3.gain", -7.5),
            ("b3.q", 2.2),
            ("b4.gain", 3.0),
            ("b5.gain", 5.0),
            ("b5.on", 1.0),
        ];
        h.apply("turn", turned.map(|(k, v)| set(k, v))).unwrap();
        let (lfo, op) = sat_modules::add_module(h.doc(), zone, fx::FX_LFO, (0.0, 560.0));
        let rate = sat_doc::ParamTarget::Module { module: lfo, param: "rate".into() };
        h.apply("lfo", [op, sat_doc::Op::SetValue { target: rate, value: 0.6 }]).unwrap();
        let (r, from) = (sat_doc::ModRouteId::new(), sat_doc::PortRef::new(lfo, "out"));
        let route = sat_doc::ModRoute::new(r, zone, from, id, peq::key(3, peq::GAIN), -0.5);
        h.apply("route", [sat_doc::Op::SetModRoute { id: r, route: Some(route) }]).unwrap();
        demo.doc = h.doc().clone();
        eq = Some(id);
    }
    let mut patch_view = sat_ui::patch::PatchView {
        recording,
        band: eq.map(|m| (m, 2)).or(over),
        knob: mod_knob,
        selected: mod_src,
        open_mods: mod_open,
        mapping: mod_map,
        scroll: match zoom {
            Some(_) => vello::kurbo::Vec2::ZERO,
            None => jump + vello::kurbo::Vec2::new(if mod_live { 170.0 } else { 0.0 }, 0.0),
        },
        zoom: zoom.unwrap_or(1.0),
        picked: if preset_word.as_deref() == Some("name") {
            let track = demo.doc.clips[&demo.selected].track;
            let zone = demo.doc.tracks[&track].instrument_zone.unwrap();
            demo.doc.modules_on(zone).map(|m| m.id).collect()
        } else {
            Vec::new()
        },
        naming: (preset_word.as_deref() == Some("name")).then(|| "wobble bass".to_string()),
        ..Default::default()
    };
    let mut playhead = Ticks(6 * 3840 + 960 + 240);
    let mut pointer = vello::kurbo::Point::new(700.0, 300.0);
    if let Ok(words) = std::env::var("SAT_SCOPES") {
        use sat_modules::signals;
        let track = demo.doc.clips[&demo.selected].track;
        let of = |doc: &sat_doc::Document, kind: &str| {
            let tr = &doc.tracks[&track];
            let mut zones = tr.source_zone.into_iter().chain(tr.instrument_zone).chain(tr.fx_zones.iter().copied());
            let ours = |m: &&sat_doc::Module| m.kind == kind;
            zones.find_map(|z| doc.modules_on(z).find(ours).map(|m| m.id))
        };
        let first_out = |doc: &sat_doc::Document, m: sat_doc::ModuleId| {
            let out = sat_modules::ports(&doc.modules[&m].kind).iter().find(|p| !p.input).expect("an output");
            sat_doc::PortRef::new(m, out.key)
        };
        // look=span/start/view, each the number of a choice
        let mut look = signals::Look::default();
        if let Some(w) = words.split(',').find_map(|w| w.strip_prefix("look=")) {
            let n: Vec<u8> = w.split('/').map(|n| n.parse().unwrap()).collect();
            look = signals::Look { span: n[0], per_note: n[1] > 0, view: n[2] };
        }
        patch_view.look = look;
        let mut hist = sat_doc::History::new(demo.doc.clone(), 4);
        for kind in words.split(',').filter_map(|w| w.strip_prefix("pin=")) {
            if let Some(m) = of(hist.doc(), kind) {
                let ops = signals::toggle_pin(hist.doc(), &first_out(hist.doc(), m), look);
                hist.apply("pin", ops).unwrap();
            }
        }
        demo.doc = hist.doc().clone();
        for kind in words.split(',').filter_map(|w| w.strip_prefix("click=")) {
            patch_view.selected = of(&demo.doc, kind);
        }
        if let MainView::Grid(z) = view {
            let room = shell::ShellLayout::new(w, h, &dock).arrange;
            (patch_view.zoom, patch_view.scroll) = sat_ui::patch::open(&demo.doc, track, room.size());
            let l = sat_ui::patch::layout(&demo.doc, z, room, &patch_view, Some(demo.selected)).unwrap();
            for kind in words.split(',').filter_map(|w| w.strip_prefix("hover=")) {
                let m = of(&demo.doc, kind);
                let on = (0..(room.width() * room.height()) as usize / 9).map(|i| {
                    let n = (room.width() / 3.0) as usize;
                    vello::kurbo::Point::new(room.x0 + (i % n) as f64 * 3.0, room.y0 + (i / n) as f64 * 3.0)
                });
                let hits: Vec<_> =
                    on.filter(|p| l.cable_at(&demo.doc, *p).is_some_and(|(port, _)| Some(port.module) == m)).collect();
                pointer = hits.get(hits.len() / 2).copied().unwrap_or(pointer);
            }
        }
        // three seconds of the song, up to where the playhead stands: in the clip
        if let Some(p) = demo.doc.placements.values().filter(|p| p.clip == demo.selected).min_by_key(|p| p.start) {
            playhead = p.start + Ticks(2 * 3840 + 1500);
        }
        let mut c = sat_compile::compile_with(&demo.doc, 48_000.0, 256, demo.sounds.sounds()).unwrap();
        let probes = std::sync::Arc::new(sat_engine::Probes::default());
        c.schedule.set_probes(&probes);
        let mut keys: Vec<u64> = Vec::new();
        if let MainView::Grid(z) = view {
            let room = shell::ShellLayout::new(w, h, &dock).arrange;
            let mut l = sat_ui::patch::layout(&demo.doc, z, room, &patch_view, Some(demo.selected)).unwrap();
            l.hover = l.cable_at(&demo.doc, pointer).map(|(p, k)| sat_ui::signals::hover(p, k, pointer, room));
            keys = sat_ui::signals::looked_at(&demo.doc, Some(&l), None);
        }
        keys.extend(demo.doc.modules.values().filter_map(|m| m.watch.as_ref()).map(signals::port_key));
        probes.show(&keys, &[]);
        let end = (c.tempo.tick_to_secs(playhead.0 as f64) * 48_000.0) as i64;
        for m in demo.doc.modules.keys() {
            live_mods.watches.extend(c.watch(*m, 0).map(|w| ((*m, 0), w.clone())));
        }
        let (mut e, mut handle) = sat_engine::engine(c.schedule.clone(), 64);
        handle.send(sat_engine::Command::Locate((end - 144_000).max(0))).unwrap();
        handle.send(sat_engine::Command::Play).unwrap();
        let (mut a, mut b) = ([0.0f32; 256], [0.0f32; 256]);
        for _ in 0..144_000 / 256 {
            e.process(&mut a, &mut b);
        }
        if let Some(m) = eq {
            let key = sat_modules::peq::key(3, sat_modules::peq::GAIN);
            live_mods.knobs.insert((m, key.into()), c.live_mod(m, key));
        }
        live_mods.probes = Some(probes);
        live_mods.rate = 48_000.0;
        let on = |p: &&sat_doc::Placement| playhead >= p.start && playhead < p.start + p.length;
        for p in demo.doc.placements.values().filter(on) {
            let clip = &demo.doc.clips[&p.clip];
            let at = (playhead - p.start + p.offset).0.rem_euclid(clip.length.0);
            live_mods.playing.insert(clip.track, (clip.id, Ticks(at), 0));
        }
    }
    if let (Some(id), MainView::Grid(z)) = (eq, view) {
        let room = shell::ShellLayout::new(w, h, &dock).arrange;
        (patch_view.zoom, patch_view.selected) = (zoom.unwrap_or(1.0), Some(id));
        let l = sat_ui::patch::layout(&demo.doc, z, room, &patch_view, Some(demo.selected)).unwrap();
        let at = l.to_view(l.card(id).unwrap().rect.center());
        patch_view.scroll += at - room.center();
    }
    let frame = Frame {
        context: None,
        doc: &demo.doc,
        name: "untitled set",
        arrange: &state,
        transport: TransportView { playhead, playing: true, recording: false, ..Default::default() },
        dock,
        pop,
        pointer,
        status: "built-in output @ 48000 Hz",
        job: None,
        midi: std::env::var("SAT_MIDI_LIT").ok().map(|v| v == "1"),
        midi_map: std::env::var("SAT_MIDI_MAP").ok().map(|v| (!v.is_empty()).then_some(v)),
        ui_scale: scale_ui,
        panel,
        quick: &quick,
        mixer_scroll: std::env::var("SAT_MIXER_X").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0),
        levels: &levels,
        live_mods: &live_mods,
        edited: false,
        roll: &roll,
        steps: &step_view,
        chords: &sat_ui::chords::ChordView {
            selected: std::env::var("SAT_CHORD_SEL").ok().and_then(|v| v.parse().ok()),
            held: std::env::var_os("SAT_CHORD_HELD").map(|_| sat_modules::chords::Step::Degree(5, 3)),
            ..Default::default()
        },
        view,
        grid: &patch_view,
        learn: quick_has("learn"),
        sounds: &demo.sounds,
        plugins: &Default::default(),
        session: &session,
        palette: palette.as_ref(),
        browser: &browser,
        settings: settings.as_ref(),
        file_menu: false,
        drag_clip: None,
        drag_item: None,
        stretching: false,
    };
    let t = std::time::Instant::now();
    shell::draw(&mut scene, &mut fonts, &theme, &frame, w, h);
    let build = t.elapsed();
    let mut gpu = Gpu::headless()?;
    let t = std::time::Instant::now();
    let px = scale * scale_ui;
    let img =
        gpu.render_rgba(&scaled(&scene, px), (w * px).round() as u32, (h * px).round() as u32, color(theme.c.bg_base))?;
    println!(
        "{}: scene {:.1} ms, render {:.1} ms",
        gpu.adapter_name,
        build.as_secs_f64() * 1e3,
        t.elapsed().as_secs_f64() * 1e3
    );
    img.save_png(std::path::Path::new(&out))?;
    println!("wrote {out}");
    Ok(())
}

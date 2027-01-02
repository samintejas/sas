// The patch on the home page: a handful of modules made with Web Audio that
// work as they do in the app. Notes are pitch and gate signals, every cable
// can be pulled, and every picture shows the signal that is really there.
(() => {
  const rig = document.getElementById('rig');
  const run = document.getElementById('run');
  if (!rig) return;
  const still = matchMedia('(prefers-reduced-motion: reduce)');
  const BPM = 104, STEP = 60 / BPM / 4, SCALE = [0, 3, 5, 7, 10];
  const clamp = (v, a, b) => Math.min(b, Math.max(a, v));
  const pct = v => Math.round(v * 100) + '%';
  const hz = v => v >= 1000 ? (v / 1000).toFixed(2) + 'k' : Math.round(v) + '';
  const ms = v => v >= 1 ? v.toFixed(2) + 's' : Math.round(v * 1000) + 'ms';

  // knobs: [label, min, max, start, shown as, runs exponentially]
  const MODS = {
    turing: { name: 'turing', ins: [], outs: ['pitch', 'gate'], knobs: { change: ['change', 0, 1, .1, pct], range: ['range', 5, 36, 24, v => Math.round(v)], dens: ['dens', .1, 1, .75, pct] } },
    vco: { name: 'vco', ins: ['pitch'], outs: ['~out'], pick: ['saw', 'square'], knobs: { tune: ['tune', -12, 12, 0, v => (v > 0 ? '+' : '') + Math.round(v) + 'st'] } },
    ladder: { name: 'ladder', ins: ['~in', 'cutoff', 'env'], outs: ['~out'], knobs: { cutoff: ['cutoff', 60, 9000, 620, hz, 1], res: ['res', 0, 1, .45, pct], amt: ['env amt', 0, 1, .5, pct] } },
    vca: { name: 'vca', ins: ['~in', 'cv'], outs: ['~out'], knobs: { level: ['level', 0, 1, .7, pct] } },
    delay: { name: 'delay', ins: ['~in'], outs: ['~out'], knobs: { feedback: ['feedback', 0, .9, .45, pct], mix: ['mix', 0, 1, .35, pct] } },
    look: { name: 'scope + spectrum', ins: ['~in'], outs: [] },
    lfo: { name: 'lfo', ins: [], outs: ['out'], knobs: { rate: ['rate', .05, 8, .3, v => v.toFixed(v < 1 ? 2 : 1) + 'hz', 1], depth: ['depth', 0, 1, .4, pct] } },
    adsr: { name: 'adsr', ins: ['gate'], outs: ['env'], knobs: { a: ['a', .002, .5, .004, ms, 1], d: ['d', .02, 1.5, .22, ms, 1], s: ['s', 0, 1, .25, pct] } },
  };
  const CABLES = [
    ['turing.pitch', 'vco.pitch'], ['turing.gate', 'adsr.gate'], ['vco.out', 'ladder.in'], ['ladder.out', 'vca.in'], ['lfo.out', 'ladder.cutoff'],
    ['adsr.env', 'ladder.env'], ['adsr.env', 'vca.cv'], ['vca.out', 'delay.in'], ['delay.out', 'look.in'],
  ].map(([from, to]) => ({ from, to, on: true }));
  const V = {}, el = {}, views = {};
  const plugged = to => CABLES.find(c => c.to === to)?.on;
  let wave = 'saw';

  // ---- the cards
  const NS = 'http://www.w3.org/2000/svg';
  const make = (tag, cls, text) => { const e = document.createElement(tag); if (cls) e.className = cls; if (text != null) e.textContent = text; return e; };
  const arc = (from, to) => {
    const at = k => { const a = (k * 270 - 225) * Math.PI / 180; return `${16 + 13.5 * Math.cos(a)} ${16 + 13.5 * Math.sin(a)}`; };
    return `M${at(from)}A13.5 13.5 0 ${to - from > 2 / 3 ? 1 : 0} 1 ${at(to)}`;
  };
  const pos = (k, v) => k[5] ? Math.log(v / k[1]) / Math.log(k[2] / k[1]) : (v - k[1]) / (k[2] - k[1]);
  const val = (k, p) => k[5] ? k[1] * (k[2] / k[1]) ** p : k[1] + (k[2] - k[1]) * p;
  function knob(id, key, k) {
    const e = make('div', 'knob');
    e.tabIndex = 0;
    e.setAttribute('role', 'slider');
    e.setAttribute('aria-label', `${MODS[id].name} ${k[0]}`);
    e.innerHTML = `<span>${k[0]}</span><svg viewBox="0 0 32 32" aria-hidden="true"><path class="rail" d="${arc(0, 1)}"/><path class="arc"/><circle cx="16" cy="16" r="9.5"/><path class="hand"/></svg><output></output>`;
    const [, ring] = e.querySelectorAll('path'), hand = e.querySelector('.hand'), out = e.querySelector('output');
    const show = () => {
      const p = clamp(pos(k, V[id][key]), 0, 1), a = (p * 270 - 225) * Math.PI / 180;
      ring.setAttribute('d', p > .004 ? arc(0, p) : 'M0 0');
      hand.setAttribute('d', `M${16 + 4 * Math.cos(a)} ${16 + 4 * Math.sin(a)}L${16 + 9 * Math.cos(a)} ${16 + 9 * Math.sin(a)}`);
      out.textContent = k[4](V[id][key]);
      e.setAttribute('aria-valuenow', Math.round(p * 100));
      e.setAttribute('aria-valuemin', 0);
      e.setAttribute('aria-valuemax', 100);
      e.setAttribute('aria-valuetext', out.textContent);
    };
    const set = p => { V[id][key] = val(k, clamp(p, 0, 1)); show(); turned(); };
    let from = null;
    e.addEventListener('pointerdown', ev => { from = [ev.clientY, ev.clientX, pos(k, V[id][key])]; e.setPointerCapture(ev.pointerId); e.focus({ preventScroll: true }); ev.preventDefault(); });
    e.addEventListener('pointermove', ev => { if (from) set(from[2] + (from[0] - ev.clientY + (ev.clientX - from[1]) * .5) / (ev.shiftKey ? 800 : 160)); });
    for (const n of ['pointerup', 'pointercancel']) e.addEventListener(n, () => from = null);
    e.addEventListener('dblclick', () => set(pos(k, k[3])));
    e.addEventListener('keydown', ev => {
      const by = { ArrowUp: .02, ArrowRight: .02, ArrowDown: -.02, ArrowLeft: -.02, PageUp: .1, PageDown: -.1 }[ev.key];
      if (by) set(pos(k, V[id][key]) + by);
      else if (ev.key === 'Home' || ev.key === 'End') set(ev.key === 'End' ? 1 : 0);
      else return;
      ev.preventDefault();
    });
    show();
    return e;
  }
  const svg = document.createElementNS(NS, 'svg');
  rig.append(svg);
  for (const [id, m] of Object.entries(MODS)) {
    V[id] = {};
    for (const [key, k] of Object.entries(m.knobs || {})) V[id][key] = k[3];
    const card = el[id] = make('section', `mod m-${id}`);
    card.setAttribute('aria-label', m.name);
    card.append(make('header', '', m.name));
    const body = make('div', 'in'), ins = make('div', 'ins'), mid = make('div', 'show'), outs = make('div', 'outs');
    for (const p of m.ins) {
      const name = p.replace('~', ''), to = `${id}.${name}`, cable = CABLES.find(c => c.to === to);
      const b = cable.port = make('button', `port ${p[0] === '~' ? 'audio' : 'signal'} plugged`, name);
      b.type = 'button';
      b.setAttribute('aria-pressed', 'true');
      b.setAttribute('aria-label', `${m.name}, ${name}: cable from ${MODS[cable.from.split('.')[0]].name}`);
      b.addEventListener('click', () => {
        cable.on = !cable.on;
        b.classList.toggle('plugged', cable.on);
        b.setAttribute('aria-pressed', cable.on);
        place();
        patch();
        turned();
      });
      ins.append(b);
    }
    for (const p of m.outs) outs.append(make('div', `port plugged ${p[0] === '~' ? 'audio' : 'signal'}`, p.replace('~', '')));
    if (id === 'look') mid.append(views.wave = make('canvas', 'wave'), views.spec = make('canvas', 'spec'));
    else if (id !== 'vca' && id !== 'delay') mid.append(views[id] = make('canvas'));
    body.append(ins, mid, outs);
    if (m.pick) {
      const row = make('div', 'pick');
      for (const w of m.pick) {
        const b = make('button', '', w);
        b.type = 'button';
        b.setAttribute('aria-pressed', w === wave);
        b.addEventListener('click', () => { wave = w; for (const o of row.children) o.setAttribute('aria-pressed', o === b); turned(); });
        row.append(b);
      }
      body.append(row);
    }
    if (m.knobs) {
      const row = make('div', 'knobs');
      for (const [key, k] of Object.entries(m.knobs)) row.append(knob(id, key, k));
      body.append(row);
    }
    card.append(body);
    rig.append(card);
  }

  rig.append(make('p', 'hint', 'Drag a knob. Click an input to pull its cable or put it back. Point at a cable to see what runs through it.'));

  // ---- the cables
  for (const c of CABLES) {
    const [id, out] = c.from.split('.');
    c.source = [...el[id].querySelectorAll('.outs .port')].find(p => p.textContent === out);
    c.audio = c.source.classList.contains('audio');
    c.line = document.createElementNS(NS, 'path');
    c.line.setAttribute('class', `cable${c.audio ? ' audio' : ''}`);
    c.grab = document.createElementNS(NS, 'path');
    c.grab.setAttribute('class', 'grab');
    svg.append(c.line, c.grab);
    c.grab.addEventListener('pointerenter', ev => look(c, ev));
    c.grab.addEventListener('pointermove', ev => look(c, ev));
    c.grab.addEventListener('pointerdown', ev => look(c, ev));
    c.grab.addEventListener('pointerleave', ev => { if (ev.pointerType === 'mouse') look(null); });
  }
  addEventListener('pointerdown', ev => { if (!ev.target.closest?.('.grab')) look(null); });
  function place() {
    const o = rig.getBoundingClientRect();
    for (const c of CABLES) {
      const a = c.source.getBoundingClientRect(), b = c.port.getBoundingClientRect();
      const x = a.right - o.left, y = a.top + a.height / 2 - o.top, X = b.left - o.left, Y = b.top + b.height / 2 - o.top;
      const back = X < x + 8, r = back ? Math.min(60, 16 + Math.abs(Y - y) / 5) : Math.max(14, (X - x) / 2);
      // one that runs back goes through the gap between the rows
      const gap = back && Math.abs(Y - y) > 60 ? (() => {
        const from = c.source.closest('.mod').getBoundingClientRect(), to = c.port.closest('.mod').getBoundingClientRect();
        const down = to.top > from.top, m = (down ? (from.bottom + to.top) : (from.top + to.bottom)) / 2 - o.top, s = Math.min(r, 14);
        return `M${x} ${y}C${x + s * 1.4} ${y} ${x + s * 1.4} ${m} ${x - s} ${m}L${X + s} ${m}C${X - s * 1.4} ${m} ${X - s * 1.4} ${Y} ${X} ${Y}`;
      })() : `M${x} ${y}C${x + r} ${y} ${X - r} ${Y} ${X} ${Y}`;
      c.line.setAttribute('d', gap);
      c.grab.setAttribute('d', gap);
      c.line.style.display = c.grab.style.display = c.on ? '' : 'none';
    }
  }
  const peek = make('div', 'peek');
  peek.hidden = true;
  peek.append(make('b'), make('canvas'));
  rig.append(peek);
  let looked = null;
  function look(c, ev) {
    if (c !== looked) {
      looked?.line.classList.remove('on');
      c?.line.classList.add('on');
      looked = c;
      peek.hidden = !c;
      if (c) peek.firstChild.textContent = `${c.from.replace('.', ' · ').replace('turing', 'turing')}`;
    }
    if (c) {
      const o = rig.getBoundingClientRect();
      peek.style.left = clamp(ev.clientX - o.left - 105, 0, o.width - 210) + 'px';
      peek.style.top = ev.clientY - o.top + (ev.clientY > 260 ? -138 : 24) + 'px';
      if (!moving) draw();
    }
  }

  // ---- the notes: a loop of eight steps, each of which may change
  let seed = 7;
  const dice = () => (seed = (seed * 48271) % 2147483647) / 2147483647;
  const steps = Array.from({ length: 8 }, () => ({ at: dice(), go: dice() }));
  const note = s => { const n = Math.floor(s.at * V.turing.range / 12 * 5); return 36 + 12 * Math.floor(n / 5) + SCALE[n % 5]; };
  // what has been played: {t, pitch, gate, end}
  let played = [], next = 0, count = 0;
  const freq = p => 440 * 2 ** ((p - 69) / 12);
  function step(t) {
    const s = steps[count++ % 8];
    if (count > 8 && dice() < V.turing.change) { s.at = dice(); s.go = dice(); }
    const e = { t, i: (count - 1) % 8, pitch: note(s), gate: s.go < V.turing.dens, end: t + STEP * .6 };
    played.push(e);
    if (played.length > 80) played.shift();
    if (audio) play(e);
  }
  const now = () => audio ? audio.ctx.currentTime : performance.now() / 1000 - zero;
  let zero = performance.now() / 1000;
  const held = t => { let e = played[0]; for (const p of played) if (p.t <= t) e = p; return e; };
  const lastGate = t => { let e = null; for (const p of played) if (p.gate && p.t <= t) e = p; return e; };
  function envelope(t) {
    const e = plugged('adsr.gate') && lastGate(t);
    if (!e) return 0;
    const { a, d, s } = V.adsr, at = x => x < a ? x / a : s + (1 - s) * Math.exp(-(x - a) / (d / 3)), x = t - e.t;
    return t < e.end ? at(x) : at(e.end - e.t) * Math.exp(-(t - e.end) / .05);
  }
  const lfo = t => Math.sin(2 * Math.PI * phase(t)) * V.lfo.depth;
  let lfoAt = 0, lfoT = 0;
  const phase = t => lfoAt + (t - lfoT) * V.lfo.rate;
  const signal = {
    'turing.pitch': t => ((held(t)?.pitch ?? 36) - 30) / 46,
    'turing.gate': t => { const e = held(t); return e?.gate && t < e.end ? .9 : .04; },
    'adsr.env': t => .04 + envelope(t) * .88,
    'lfo.out': t => .5 + lfo(t) * .46,
  };
  const cutoff = t => V.ladder.cutoff * 2 ** ((plugged('ladder.cutoff') ? lfo(t) * 2.5 : 0) + (plugged('ladder.env') ? envelope(t) * V.ladder.amt * 5 : 0));
  const pitch = t => freq((plugged('vco.pitch') ? held(t)?.pitch ?? 36 : 48) + Math.round(V.vco.tune));
  // how much a ladder lets through at f
  const through = (f, t) => { const c = cutoff(t), x = f / c, q = .7 + V.ladder.res * 9; return 1 / Math.sqrt((1 - x * x) ** 2 + (x / q) ** 2) / Math.sqrt(1 + x ** 4) / (1 + V.ladder.res); };

  // ---- the sound
  let audio = null;
  function start() {
    const ctx = new (window.AudioContext || window.webkitAudioContext)({ latencyHint: 'interactive' });
    const g = v => { const n = ctx.createGain(); n.gain.value = v; return n; };
    const konst = v => { const n = ctx.createConstantSource(); n.offset.value = v; n.start(); return n; };
    const tap = n => { const a = ctx.createAnalyser(); a.fftSize = 4096; a.smoothingTimeConstant = .6; n.connect(a); return a; };
    const osc = ctx.createOscillator(), vcoOut = g(.5), f1 = ctx.createBiquadFilter(), f2 = ctx.createBiquadFilter(), ladderOut = g(1);
    const vca = g(0), vcaOut = g(1), d = ctx.createDelay(1), fb = g(0), wet = g(0), dry = g(1), delayOut = g(1), tone = ctx.createBiquadFilter(), master = g(0), stop = ctx.createDynamicsCompressor();
    const env = konst(0), lfoN = ctx.createOscillator(), lfoG = g(0), envToCut = g(0), envToVca = g(1);
    osc.start(); lfoN.start();
    f1.type = f2.type = 'lowpass'; tone.type = 'lowpass'; tone.frequency.value = 3200;
    d.delayTime.value = STEP * 3;
    osc.connect(vcoOut); f1.connect(f2); f2.connect(ladderOut); vca.connect(vcaOut);
    lfoN.connect(lfoG);
    for (const f of [f1, f2]) envToCut.connect(f.detune);
    envToVca.connect(vca.gain);
    d.connect(tone); tone.connect(fb); fb.connect(d); tone.connect(wet); wet.connect(delayOut); dry.connect(delayOut);
    master.connect(stop); stop.connect(ctx.destination);
    audio = { ctx, osc, vcoOut, f1, f2, ladderOut, vca, vcaOut, d, fb, wet, dry, delayOut, master, env, lfoN, lfoG, envToCut, envToVca,
      taps: { 'vco.out': tap(vcoOut), 'ladder.out': tap(ladderOut), 'vca.out': tap(vcaOut), 'delay.out': tap(delayOut) } };
    ctx.resume();
    patch();
    turned();
    master.gain.setTargetAtTime(.6, ctx.currentTime, .03);
    played = []; count = 0; next = ctx.currentTime + .08; lfoAt = 0; lfoT = ctx.currentTime;
    audio.timer = setInterval(ahead, 25);
  }
  function stop() {
    const a = audio;
    if (!a) return;
    clearInterval(a.timer);
    a.master.gain.cancelScheduledValues(0);
    a.master.gain.setTargetAtTime(0, a.ctx.currentTime, .03);
    setTimeout(() => a.ctx.close(), 250);
    audio = null;
    zero = performance.now() / 1000; played = []; next = 0; lfoAt = 0; lfoT = 0;
  }
  const ahead = () => { while (next < now() + .15) { step(Math.max(next, now())); next += STEP; } };
  // cables as they are plugged
  function patch() {
    if (!audio) return;
    const a = audio, link = (from, to, on) => { try { from.disconnect(to); } catch { /* it was not */ } if (on) from.connect(to); };
    link(a.vcoOut, a.f1, plugged('ladder.in'));
    link(a.ladderOut, a.vca, plugged('vca.in'));
    for (const f of [a.f1, a.f2]) link(a.lfoG, f.detune, plugged('ladder.cutoff'));
    link(a.env, a.envToCut, plugged('ladder.env'));
    link(a.env, a.envToVca, plugged('vca.cv'));
    link(a.vcaOut, a.d, plugged('delay.in'));
    link(a.vcaOut, a.dry, plugged('delay.in'));
    link(a.delayOut, a.master, plugged('look.in'));
  }
  // knobs as they stand
  function turned() {
    if (!moving) requestAnimationFrame(draw);
    if (!audio) return;
    const a = audio, t = a.ctx.currentTime, to = (p, v) => p.setTargetAtTime(v, t, .015);
    a.osc.type = wave === 'saw' ? 'sawtooth' : 'square';
    to(a.osc.detune, Math.round(V.vco.tune) * 100);
    if (!plugged('vco.pitch')) { a.osc.frequency.cancelScheduledValues(t); to(a.osc.frequency, freq(48)); }
    if (!plugged('adsr.gate')) { a.env.offset.cancelScheduledValues(t); to(a.env.offset, 0); }
    for (const f of [a.f1, a.f2]) to(f.frequency, V.ladder.cutoff);
    to(a.f1.Q, V.ladder.res * 17); to(a.f2.Q, V.ladder.res * 4);
    to(a.envToCut.gain, V.ladder.amt * 6000);
    lfoAt = phase(t) % 1; lfoT = t;
    to(a.lfoN.frequency, V.lfo.rate); to(a.lfoG.gain, V.lfo.depth * 3000);
    // with nothing in its cv, a vca stays open
    to(a.vca.gain, plugged('vca.cv') ? 0 : .3);
    to(a.vcaOut.gain, V.vca.level);
    to(a.fb.gain, V.delay.feedback); to(a.wet.gain, V.delay.mix); to(a.dry.gain, 1 - V.delay.mix * .4);
  }
  function play(e) {
    const a = audio, t = e.t;
    if (plugged('vco.pitch')) a.osc.frequency.setValueAtTime(freq(e.pitch), t);
    if (!e.gate || !plugged('adsr.gate')) return;
    const o = a.env.offset, { a: up, d, s } = V.adsr, end = t + STEP * .6;
    o.cancelScheduledValues(t);
    o.setTargetAtTime(1, t, up / 3);
    if (t + up < end) o.setTargetAtTime(s, t + up, d / 3);
    o.setTargetAtTime(0, end, .05);
  }

  // ---- the pictures
  let ink = {};
  const colours = () => {
    const s = getComputedStyle(document.documentElement), probe = make('i');
    document.body.append(probe);
    for (const n of ['ink', 'line', 'faint', 'mod', 'instrument', 'source', 'fx', 'well']) { probe.style.color = `var(--${n})`; ink[n] = getComputedStyle(probe).color; }
    probe.remove();
    return s;
  };
  function pen(c) {
    const d = Math.min(2, devicePixelRatio || 1), w = c.clientWidth, h = c.clientHeight;
    if (c.width !== Math.round(w * d) || c.height !== Math.round(h * d)) { c.width = Math.round(w * d); c.height = Math.round(h * d); }
    const g = c.getContext('2d');
    g.setTransform(d, 0, 0, d, 0, 0);
    g.clearRect(0, 0, w, h);
    return [g, w, h];
  }
  function line(g, w, h, f, colour, fill) {
    g.beginPath();
    for (let x = 0; x <= w; x++) { const y = h - f(x / w) * h; x ? g.lineTo(x, y) : g.moveTo(x, y); }
    g.strokeStyle = colour; g.lineWidth = 1.6; g.stroke();
    if (fill) { g.lineTo(w, h); g.lineTo(0, h); g.globalAlpha = .13; g.fillStyle = colour; g.fill(); g.globalAlpha = 1; }
  }
  const grid = (g, w, h, n) => { g.fillStyle = ink.line; for (let i = 1; i < n; i++) g.fillRect(Math.round(w * i / n), 0, 1, h); };
  const buf = new Float32Array(4096);
  // the wave at a point of the patch, and how loud each frequency is there
  const LOOSE = { 'vco.out': [], 'ladder.out': ['ladder.in'], 'vca.out': ['ladder.in', 'vca.in'], 'delay.out': ['ladder.in', 'vca.in', 'delay.in'] };
  function level(at, t) {
    if (!LOOSE[at].every(plugged)) return 0;
    return at === 'vca.out' || at === 'delay.out' ? (plugged('vca.cv') ? envelope(t) : .3) * V.vca.level : 1;
  }
  const part = n => wave === 'saw' ? 1 / n : n % 2 ? 1.3 / n : 0;
  function drawWave(c, at, t) {
    const [g, w, h] = pen(c), f0 = pitch(t);
    g.fillStyle = ink.line; g.fillRect(0, h / 2, w, 1);
    const span = 4 / clamp(f0, 40, 400);
    if (audio) {
      const a = audio.taps[at];
      a.getFloatTimeDomainData(buf);
      let z = 1;
      while (z < 1800 && !(buf[z - 1] <= 0 && buf[z] > 0)) z++;
      const n = Math.min(4000 - z, span * audio.ctx.sampleRate);
      line(g, w, h, x => .5 + clamp(buf[z + Math.floor(x * n)] || 0, -1, 1) * .62, ink.instrument);
    } else {
      const l = level(at, t), all = at === 'vco.out', am = [];
      for (let n = 1; n <= 36; n++) am.push(part(n) * (all ? 1 : Math.min(2.5, through(f0 * n, t))) * l);
      line(g, w, h, x => { let y = 0; for (let n = 0; n < 36; n++) y += am[n] * Math.sin(2 * Math.PI * (n + 1) * x * 4); return .5 + clamp(y * .24, -.47, .47); }, ink.instrument);
    }
  }
  const F0 = 30, F1 = 14000, fx = x => F0 * (F1 / F0) ** x;
  function drawSpec(c, at, t) {
    const [g, w, h] = pen(c), f0 = pitch(t);
    g.font = '10px "Geist Mono", monospace';
    for (const [f, n] of [[100, '100'], [1000, '1k'], [10000, '10k']]) {
      const x = Math.log(f / F0) / Math.log(F1 / F0) * w;
      g.fillStyle = ink.line; g.fillRect(x, 0, 1, h);
      g.fillStyle = ink.faint; g.fillText(n, x + 4, 11);
    }
    if (audio) {
      const a = audio.taps[at], d = drawSpec.d ||= new Float32Array(2048);
      a.getFloatFrequencyData(d);
      const per = audio.ctx.sampleRate / 4096;
      line(g, w, h, x => { const i = fx(x) / per, k = Math.floor(i), v = d[k] + (d[k + 1] - d[k]) * (i - k); return clamp((v + 105) / 85, 0, .9); }, ink.instrument, 1);
    } else {
      const l = level(at, t), all = at === 'vco.out';
      line(g, w, h, x => {
        const f = fx(x), n = Math.max(1, Math.round(f / f0)), off = (f - n * f0) / Math.max(18, f * .012);
        const a = (part(n) || .002) * (all ? 1 : through(f, t)) * l * Math.exp(-off * off * .6) + 1e-5;
        return clamp((20 * Math.log10(a) + 74) / 88, 0, .9);
      }, ink.instrument, 1);
    }
  }
  const SPAN = STEP * 16;
  function trace(c, name, t) {
    const [g, w, h] = pen(c);
    grid(g, w, h, 4);
    line(g, w, h, x => signal[name](t - SPAN * (1 - x)), ink.mod);
  }
  function draw() {
    const t = now();
    { // the eight steps, each as high as its pitch
      const [g, w, h] = pen(views.turing), at = held(t)?.i ?? -1, bw = w / 8;
      steps.forEach((s, i) => {
        const on = s.go < V.turing.dens, y = h - (.12 + (note(s) - 36) / 38 * .8) * h;
        g.fillStyle = ink.source; g.globalAlpha = on ? i === at ? 1 : .5 : .12;
        g.fillRect(i * bw + 1, y, bw - 2, h - y);
        g.globalAlpha = 1;
        if (i === at) { g.fillStyle = ink.ink; g.fillRect(i * bw + 1, h - 3, bw - 2, 3); }
      });
    }
    drawWave(views.vco, 'vco.out', t);
    { const [g, w, h] = pen(views.ladder); grid(g, w, h, 4);
      const r = x => clamp((20 * Math.log10(through(fx(x), t) * (1 + V.ladder.res)) + 42) / 70, 0, 1);
      line(g, w, h, r, ink.ink, 1);
      const x = clamp(Math.log(cutoff(t) / F0) / Math.log(F1 / F0), 0, 1);
      g.beginPath(); g.arc(x * w, h - r(x) * h, 4, 0, 7); g.fillStyle = ink.well; g.fill(); g.strokeStyle = ink.ink; g.lineWidth = 1.5; g.stroke(); }
    trace(views.lfo, 'lfo.out', t);
    trace(views.adsr, 'adsr.env', t);
    if (plugged('look.in')) { drawWave(views.wave, 'delay.out', t); drawSpec(views.spec, 'delay.out', t); } else { pen(views.wave); pen(views.spec); }
    if (looked?.on) looked.audio ? drawSpec(peek.lastChild, looked.from, t) : trace(peek.lastChild, looked.from, t);
  }

  // ---- running: only while it is on screen
  let moving = false, seen = true;
  function frame() {
    if (!moving) return;
    if (!audio) ahead();
    draw();
    requestAnimationFrame(frame);
  }
  function go() {
    const on = seen && !document.hidden && rig.offsetParent && (audio || !still.matches);
    if (on && !moving) { moving = true; if (!audio && next < now() - 1) next = now(); frame(); }
    else if (!on) moving = false;
  }
  function toggle(on) {
    if (on === !!audio) return;
    on ? start() : stop();
    run.setAttribute('aria-pressed', on);
    run.querySelector('span').textContent = on ? 'Stop the patch' : 'Play the patch';
    moving = false;
    requestAnimationFrame(go);
    if (on) dispatchEvent(new CustomEvent('sound', { detail: 'patch' }));
  }
  run.addEventListener('click', () => toggle(!audio));
  addEventListener('sound', e => { if (e.detail !== 'patch') toggle(false); });
  addEventListener('page', e => { if (e.detail !== 'home') toggle(false); colours(); requestAnimationFrame(() => { place(); go(); if (!moving && rig.offsetParent) draw(); }); });
  addEventListener('look', () => { colours(); if (rig.offsetParent) draw(); });
  matchMedia('(prefers-color-scheme: dark)').addEventListener('change', () => { colours(); draw(); });
  document.addEventListener('visibilitychange', go);
  new IntersectionObserver(([e]) => { seen = e.isIntersecting; go(); }).observe(rig);
  new ResizeObserver(() => { place(); if (!moving) draw(); }).observe(rig);
  document.fonts?.ready.then(place);
  // a first bar, so that there is something to see from the start
  colours();
  for (let t = -SPAN * 1.2; t < 0; t += STEP) step(t);
  next = 0;
  place();
  draw();
  go();
})();

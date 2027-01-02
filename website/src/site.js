// Pages, search, the song's player, filters and the theme.
(() => {
  const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const root = document.documentElement;

  // ---- pages: the address after # names a page, or something on one
  const first = document.title;
  function show(jump) {
    const id = decodeURIComponent(location.hash.slice(1)) || 'home';
    let page = $(`[data-page="${CSS.escape(id)}"]`), at = null;
    if (!page) {
      at = document.getElementById(id);
      page = at?.closest('[data-page]') || $('[data-page=home]');
    }
    const name = page.dataset.page, article = at?.closest('.body>article') || $('[data-front]', page) || $('.body>article', page);
    for (const p of $$('[data-page]')) p.classList.toggle('here', p === page);
    for (const a of $$('.body>article', page)) a.classList.toggle('here', a === article);
    const title = article?.dataset.title || page.dataset.title;
    document.title = title ? `${title} · ${first}` : first;
    const near = { keys: 'guide' }[name] || name;
    for (const a of $$('.top nav a')) a.hash === '#' + near ? a.setAttribute('aria-current', 'page') : a.removeAttribute('aria-current');
    for (const a of $$('.side a', page)) {
      const on = a.hash === '#' + id || a.hash === '#' + article?.id && !$(`.side a[href="#${CSS.escape(id)}"]`, page);
      on ? a.setAttribute('aria-current', 'true') : a.removeAttribute('aria-current');
      if (on && jump) { const s = a.closest('.side'), r = a.getBoundingClientRect(); if (s.scrollHeight > s.clientHeight && (r.top < 60 || r.bottom > innerHeight)) s.scrollTop += r.top - innerHeight / 2; }
    }
    for (const l of $$('.side [data-at]', page)) l.classList.toggle('open', l.dataset.at === article?.id);
    if (jump && matchMedia('(max-width: 900px)').matches) for (const d of $$('.side details')) d.open = false;
    if (jump) at && at !== article ? at.scrollIntoView() : scrollTo(0, 0);
    dispatchEvent(new CustomEvent('page', { detail: name }));
  }
  addEventListener('hashchange', () => show(true));
  if (matchMedia('(max-width: 900px)').matches) for (const d of $$('.side details')) d.open = false;

  // ---- light and dark
  $('.theme').addEventListener('click', () => {
    const dark = root.dataset.theme ? root.dataset.theme === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches;
    root.dataset.theme = dark ? 'light' : 'dark';
  });
  new MutationObserver(() => dispatchEvent(new Event('look'))).observe(root, { attributes: true, attributeFilter: ['data-theme'] });

  // ---- search
  const box = $('.palette'), input = $('input', box), list = $('ul', box);
  let found = [], picked = 0;
  function search() {
    const words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
    const score = ([name, , where, more]) => {
      const n = name.toLowerCase(), all = `${n} ${where} ${more}`.toLowerCase();
      if (!words.every(w => all.includes(w))) return 0;
      return 1 + words.reduce((s, w) => s + (n === w ? 9 : n.startsWith(w) ? 5 : n.includes(w) ? 3 : 0), 0);
    };
    found = words.length ? SEARCH.map(e => [score(e), e]).filter(e => e[0]).sort((a, b) => b[0] - a[0]).slice(0, 30).map(e => e[1]) : SEARCH.filter(e => e[2] === 'Guide');
    picked = 0;
    list.replaceChildren(...found.map(([name, id, where], i) => {
      const li = document.createElement('li'), small = document.createElement('small');
      li.append(name, small);
      small.textContent = where;
      li.role = 'option';
      li.addEventListener('click', () => { picked = i; open(); });
      return li;
    }));
    if (!found.length) { const li = document.createElement('li'); li.textContent = 'Nothing by that name'; list.append(li); }
    mark();
  }
  const mark = () => $$('li', list).forEach((l, i) => { l.setAttribute('aria-selected', i === picked); if (i === picked) l.scrollIntoView({ block: 'nearest' }); });
  const open = () => { const f = found[picked]; box.close(); if (f) location.hash = f[1]; };
  const ask = () => { input.value = ''; box.showModal(); search(); input.focus(); };
  $('.find').addEventListener('click', ask);
  input.addEventListener('input', search);
  box.addEventListener('click', e => { if (e.target === box) box.close(); });
  $('form', box).addEventListener('submit', e => { e.preventDefault(); open(); });
  input.addEventListener('keydown', e => {
    const by = { ArrowDown: 1, ArrowUp: -1 }[e.key];
    if (by && found.length) { picked = (picked + by + found.length) % found.length; mark(); e.preventDefault(); }
  });
  addEventListener('keydown', e => {
    if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k' || e.key === '/' && !/input|textarea/i.test(e.target.tagName)) { e.preventDefault(); if (!box.open) ask(); }
  });

  // ---- filters
  const filter = (field, rows, words, after) => field.addEventListener('input', () => {
    const q = field.value.toLowerCase().split(/\s+/).filter(Boolean);
    for (const r of rows) r.hidden = !q.every(w => words(r).includes(w));
    after(q.length);
  });
  filter($('#module-filter'), $$('.cards .card'), r => r.dataset.words, () => {
    for (const s of $$('.shelf')) s.hidden = !$('.card:not([hidden])', s);
    $('.none').hidden = !!$('.shelf:not([hidden])');
  });
  filter($('#key-filter'), $$('.keys tbody tr'), r => r.textContent.toLowerCase(), () => {
    for (const t of $$('.keys .wide')) { const none = !$('tbody tr:not([hidden])', t); t.hidden = none; let e = t.previousElementSibling; while (e && e.tagName !== 'H2') e = e.previousElementSibling; if (e) e.hidden = none; }
    const on = $('#key-filter').value.trim();
    for (const p of $$('.keys>p')) p.hidden = !!on;
  });
  for (const b of $$('.copy')) b.addEventListener('click', async () => {
    const text = $('code', b.parentElement).textContent;
    try { await navigator.clipboard.writeText(text); b.textContent = 'Copied'; } catch { getSelection().selectAllChildren($('code', b.parentElement)); b.textContent = 'Selected'; }
    setTimeout(() => b.textContent = 'Copy', 1600);
  });

  // ---- the demo song, with its sections
  const player = $('#player'), bar = $('canvas', player), key = $('button', player), clock = $('output', player);
  const BAR = 240 / 143, LONG = 130.08;
  const PARTS = [['near', 1, '#eab08e'], ['dusk', 5, '#7bd3c6'], ['lift', 13, '#eab0cb'], ['glow', 17, '#9bc9f3'], ['dream', 33, '#eab08e'], ['lift 2', 45, '#eab0cb'], ['both', 49, '#9bc9f3'], ['home', 65, '#eab08e'], ['', 73, '#8b8b8f']];
  let song = null;
  const time = s => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
  function paint() {
    if (!bar.offsetParent) return;
    const d = Math.min(2, devicePixelRatio || 1), w = bar.clientWidth, h = bar.clientHeight, g = bar.getContext('2d'), at = song?.currentTime || 0;
    bar.width = w * d; bar.height = h * d; g.scale(d, d);
    const css = getComputedStyle(bar), part = t => PARTS.findLast(p => (p[1] - 1) * BAR <= t) || PARTS[0];
    g.font = '11px "Geist Mono", monospace';
    PARTS.forEach((p, i) => {
      const x = (p[1] - 1) * BAR / LONG * w, e = i + 1 < PARTS.length ? (PARTS[i + 1][1] - 1) * BAR / LONG * w : w;
      if (!p[0]) return;
      g.fillStyle = p[2]; g.fillRect(x, 0, e - x - 1, 18);
      if (g.measureText(p[0]).width < e - x - 8) { g.fillStyle = '#121213'; g.fillText(p[0], x + 5, 13); }
    });
    const mid = 18 + (h - 18) / 2, n = Math.floor(w / 3);
    for (let i = 0; i < n; i++) {
      const t = i / n * LONG, a = Math.max(1, PEAKS[Math.floor(i / n * PEAKS.length)] / 100 * (h - 26) / 2);
      g.fillStyle = css.color; g.globalAlpha = t <= at ? 1 : .32;
      g.fillRect(i * 3, mid - a, 2, a * 2);
    }
    g.globalAlpha = 1;
    g.fillRect(at / LONG * w, 0, 1.5, h);
    clock.textContent = `${time(at)} / ${time(LONG)}`;
    bar.setAttribute('aria-valuenow', Math.round(at));
    bar.setAttribute('aria-valuetext', `${time(at)}, ${part(at)[0] || 'the end'}`);
  }
  const get = () => song ||= Object.assign(new Audio('audio/ember-tide.mp3'), { preload: 'auto' });
  const tick = () => { paint(); if (song && !song.paused) requestAnimationFrame(tick); };
  function play(on) {
    if (on) { get().play().then(tick, () => key.setAttribute('aria-pressed', 'false')); dispatchEvent(new CustomEvent('sound', { detail: 'song' })); } else song?.pause();
    key.setAttribute('aria-pressed', on);
    key.setAttribute('aria-label', on ? 'Pause Ember Tide' : 'Play Ember Tide');
    if (song) song.onended = () => play(false);
  }
  const seek = t => { const s = get(); s.currentTime = Math.min(LONG, Math.max(0, t)); paint(); setTimeout(paint, 80); };
  key.addEventListener('click', () => play(!song || song.paused));
  bar.addEventListener('pointerdown', e => seek((e.clientX - bar.getBoundingClientRect().left) / bar.clientWidth * LONG));
  bar.addEventListener('keydown', e => { const by = { ArrowRight: 5, ArrowLeft: -5 }[e.key]; if (by) { seek((song?.currentTime || 0) + by); e.preventDefault(); } });
  addEventListener('sound', e => { if (e.detail !== 'song' && song && !song.paused) play(false); });
  addEventListener('page', () => requestAnimationFrame(paint));
  addEventListener('look', paint);
  new ResizeObserver(paint).observe(bar);
  document.fonts?.ready.then(paint);

  show(!!location.hash);
})();

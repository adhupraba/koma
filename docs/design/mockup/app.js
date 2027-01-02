// Koma mock-up — Marquee. Behaviour lives here; every visual is a Slint-mappable CSS rule (app.css).
'use strict';
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const esc = s => String(s).replace(/[&<>"]/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;'}[c]));
const app = $('#app'), stage = $('#stage'), topbar = $('#topbar');
const Q = new URLSearchParams(location.search);
const prefs = {
  bg: Q.get('bg') === 'art' ? 'art' : (Q.get('bg') === 'app' ? 'app' : 'art'),
  reduced: Q.has('reduced') || matchMedia('(prefers-reduced-motion: reduce)').matches,
  rotate: true, empty: Q.has('empty'), looking: false, subSize: 'Medium', subColour: 'White', subBox: false, skip: 10,
};
const ms = v => prefs.reduced ? 0 : v;
// Window buttons follow the platform: ?os=windows|linux|macos, otherwise the browser's platform.
const OSES = ['windows', 'linux', 'macos'];
let os = OSES.includes(Q.get('os')) ? Q.get('os') : /Mac/.test(navigator.platform) ? 'macos' : /Win/.test(navigator.platform) ? 'windows' : 'linux';
let maximised = false;
function renderChrome() {
  document.body.dataset.os = os;
  const c = $('#chrome');
  const max = os === 'macos' ? 'ph-arrows-out-simple' : maximised ? 'ph-copy' : 'ph-square';
  const b = (cls, label, icon) => '<button class="cap ' + cls + '" data-win="' + cls + '" aria-label="' + label + '"><i class="ph' + (os === 'macos' ? '-bold' : '') + ' ' + icon + '"></i></button>';
  c.innerHTML = os === 'macos' ? b('close', 'Close', 'ph-x') + b('min', 'Minimise', 'ph-minus') + b('max', 'Full screen', max)
    : b('min', 'Minimise', 'ph-minus') + b('max', maximised ? 'Restore' : 'Maximise', max) + b('close', 'Close', 'ph-x');
}
document.addEventListener('click', e => {
  const w = e.target.closest('[data-win]'); if (!w) return;
  if (w.dataset.win === 'max' && os !== 'macos') { maximised = !maximised; renderChrome(); return; }
  if (w.dataset.win === 'max') { toggleFull(); return; }
  toast(w.dataset.win === 'close' ? 'Closing works in the app, not in this mock-up' : 'Minimising works in the app, not in this mock-up');
});
function applyPrefs() { app.classList.toggle('reduced', prefs.reduced); setRoom(currentRoom); }

// ---------- room colour (page colour taken from artwork) ----------
// Mirrors Slint's Color.mix(): result = a * f + b * (1 - f), in sRGB.
function mixHex(a, b, f) {
  const p = x => [1, 3, 5].map(i => parseInt(x.slice(i, i + 2), 16));
  const A = p(a), B = p(b);
  return '#' + A.map((v, i) => Math.round(v * f + B[i] * (1 - f)).toString(16).padStart(2, '0')).join('');
}
const roomFor = x => mixHex(x.pal[1], HOUSE, .4);
let currentRoom = null;
function setRoom(x) { currentRoom = x || null; app.style.setProperty('--room', prefs.bg === 'art' && x ? roomFor(x) : HOUSE); }

// ---------- artwork: placeholder colour, then a 100 ms crossfade when the image "loads" ----------
function artBox(x, w, h, o = {}, cls = '', extra = '') {
  return '<div class="art ' + cls + '" style="background:' + x.pal[2] + '" data-art="' + x.id + '|' + w + '|' + h + '|' + (o.k || '') + '|' + (o.cx ?? '') + '|' + (o.dx ?? '') + '">' + extra + '</div>';
}
let artSeq = 0;
// The left and right buttons at the ends of a strip (UI spec §5): for the pointer only, so no key reaches them.
function addTurns(root) {
  $$('.strip', root).forEach(strip => {
    if (strip.parentNode.classList.contains('strip-row')) return;
    const box = document.createElement('div');
    box.className = 'strip-row';
    strip.replaceWith(box);
    box.innerHTML = '<button class="turn left" tabindex="-1" aria-label="Scroll left"><i class="ph ph-caret-left"></i></button><button class="turn right" tabindex="-1" aria-label="Scroll right"><i class="ph ph-caret-right"></i></button>';
    box.prepend(strip);
    let goal = null; // where a click scrolls to, so that the next one goes on from there
    const turned = forward => {
      const item = strip.firstElementChild.offsetWidth, pitch = item + 22, page = strip.clientWidth - 96;
      const end = Math.max(0, strip.scrollWidth - strip.clientWidth), at = Math.min(goal ?? strip.scrollLeft, end);
      const whole = Math.max(1, Math.floor((page + 22 + .5) / pitch));
      const first = forward ? Math.max(Math.floor((at + page - item + .5) / pitch), Math.floor((at + .5) / pitch)) + 1 : Math.ceil((at - .5) / pitch) - whole;
      return {at, to: Math.max(0, Math.min(first * pitch, end))};
    };
    const show = () => {
      if (!strip.firstElementChild) return;
      // By the layout, which the lift of a card under the pointer does not change.
      const pic = $('.art,.tile,.face', strip.firstElementChild);
      let y = pic.offsetHeight / 2;
      for (let n = pic; n && n !== box; n = n.offsetParent) y += n.offsetTop;
      $$('.turn', box).forEach(b => { const t = turned(b.classList.contains('right')); b.style.top = y - 20 + 'px'; b.classList.toggle('can', Math.abs(t.to - t.at) > .5); });
    };
    box.addEventListener('pointerenter', show);
    strip.addEventListener('scroll', () => { if (goal !== null && Math.abs(strip.scrollLeft - goal) < 1) goal = null; show(); }, {passive: true});
    strip.addEventListener('wheel', () => { goal = null; }, {passive: true});
    // Over a button, which lies beside the strip, a sideways turn still scrolls the strip; the page gets the others.
    $$('.turn', box).forEach(b => b.addEventListener('wheel', e => { if (Math.abs(e.deltaX) > Math.abs(e.deltaY)) { goal = null; strip.scrollLeft += e.deltaX; e.preventDefault(); } }));
    $$('.turn', box).forEach(b => b.addEventListener('click', () => {
      goal = turned(b.classList.contains('right')).to;
      strip.scrollTo({left: goal, behavior: prefs.reduced ? 'auto' : 'smooth'});
      show();
    }));
  });
}
// The clicks of a double click that began on such a button do not reach the card below it when the button goes.
let turning = false;
document.addEventListener('mousedown', e => {
  const turn = e.target.closest('.turn');
  if (e.detail < 2) turning = !!turn;
  if (turn || turning) e.preventDefault();
}, true);
document.addEventListener('click', e => { if (turning && e.detail > 1 && !e.target.closest('.turn')) e.stopPropagation(); }, true);
function hydrateArt(root) {
  addTurns(root);
  $$('[data-art]', root).forEach((el, i) => {
    const [id, w, h, k, cx, dx] = el.dataset.art.split('|');
    el.removeAttribute('data-art');
    const img = document.createElement('div');
    img.className = 'img';
    img.innerHTML = art(byId(id), +w, +h, {k: k + '_' + (artSeq++), cx: cx === '' || cx === undefined ? undefined : +cx, dx: dx ? +dx : 0});
    el.prepend(img);
    setTimeout(() => img.classList.add('in'), Q.has('shot') ? 0 : 30 + (i % 8) * 30);
  });
}
const bulbs = (n, lit, cls = '', attrs = '') => '<span class="bulbs ' + cls + '"' + attrs + '>' + Array.from({length: n}, (_, i) => '<i' + (i < lit ? ' class="lit"' : '') + '></i>').join('') + '</span>';
// A rectangle of bulbs drawn as a dashed path with round caps (Slint: Path + stroke-dash-array).
function bulbFrame(w, h, inset = 9, gap = 15) {
  const r = 'x="' + inset + '" y="' + inset + '" width="' + (w - inset * 2) + '" height="' + (h - inset * 2) + '" rx="3" fill="none"';
  return '<svg class="bulb-frame" viewBox="0 0 ' + w + ' ' + h + '" width="' + w + '" height="' + h + '"><rect class="halo" ' + r + ' stroke-width="11" stroke-linecap="round" stroke-dasharray="0 ' + gap + '"/><rect class="dots" ' + r + ' stroke-width="5" stroke-linecap="round" stroke-dasharray="0 ' + gap + '"/></svg>';
}
// UI spec §2.2: a show's subtitle is its seasons, or its episodes when it has no regular seasons (specials only).
const epCount = x => Object.values(x.eps || {}).reduce((n, eps) => n + eps.length, 0);
const plural = (n, one, many) => n + ' ' + (n === 1 ? one : many);
const fmtLen = x => {
  if (x.kind === 'show') {
    if (x.seasons > 0) return plural(x.seasons, 'season', 'seasons');
    return plural(epCount(x), 'episode', 'episodes');
  }
  if (x.mins == null) return '';
  const m = Math.round(x.mins);
  return Math.floor(m / 60) + 'h ' + String(m % 60).padStart(2, '0') + 'm';
};
// D5: 12 bulbs, clamp(round(12 * fraction), 1..=12); a missing or zero denominator lights 1.
// A card's fraction is position/length (films) or watched/episodes (shows); the mock-up stores it as progress.
function litBulbs(fraction) {
  if (!(fraction > 0)) return 1;
  return Math.max(1, Math.min(12, Math.round(12 * fraction)));
}
const minsLeft = x => Math.round(x.mins * (1 - x.progress));
const inProgress = x => x.progress > 0 && x.progress < 1;
const fmtT = s => { s = Math.max(0, Math.floor(s)); const h = Math.floor(s / 3600), m = Math.floor(s / 60) % 60, ss = s % 60; return (h ? h + ':' + String(m).padStart(2, '0') : m) + ':' + String(ss).padStart(2, '0'); };

// ---------- card templates ----------
function stillCard(x) {
  const sub = x.kind === 'show' ? 'Season ' + x.next.s + ', episode ' + x.next.e : minsLeft(x) + ' min left';
  return '<button class="still" data-play="' + x.id + '" data-ctx="' + x.id + '" aria-label="Resume ' + esc(x.title) + '">' + artBox(x, 320, 180, {k:'c', cx:.6}, '', '<span class="play-hint"><i class="ph-fill ph-play"></i></span>') +
    bulbs(18, Math.max(1, Math.round(18 * x.progress))) + '<span class="card-t">' + esc(x.title) + '</span><span class="card-s">' + sub + '</span></button>';
}
function posterCard(x, big) {
  const sub = x.kind === 'show' ? fmtLen(x) : (x.year ?? '');
  const state = x.progress === 0 ? 'Unwatched' : x.progress === 1 ? 'Watched' : 'In progress';
  const desc = [sub, state].filter(Boolean).join(', ');
  return '<button class="poster-card' + (big ? ' big' : '') + '" data-open="' + x.kind + ':' + x.id + '" data-ctx="' + x.id + '" aria-label="' + esc(x.title) + '" aria-description="' + esc(desc) + '">' +
    artBox(x, big ? 168 : 150, big ? 252 : 225, {k:'pc'}, '', x.progress === 0 ? '<span class="new-bulb" aria-hidden="true"></span>' : '') +
    '<span class="card-t">' + esc(x.title) + '</span><span class="card-s">' + esc(sub) + '</span>' + (big && inProgress(x) ? bulbs(12, litBulbs(x.progress), 'sm card-bulbs', ' aria-hidden="true"') : '') + '</button>';
}
const tileCard = (icon, label, open, cls = 'shelf') => '<button class="' + cls + '" data-open="' + open + '"><span class="tile"><i class="ph ' + icon + '"></i></span><span class="card-t">' + esc(label) + '</span></button>';
const genreTile = (g, id) => '<button class="genre" data-open="films:genre=' + g + '">' + artBox(byId(id), 330, 130, {k:'g'}) + '<span class="wash"></span>' + bulbFrame(330, 130) + '<span>' + g + '</span></button>';
function personCard(name, role) {
  const ini = name.split(' ').map(p => p[0]).join('').slice(0, 2);
  return '<button class="person" data-act="person" data-name="' + esc(name) + '"><span class="face">' + ini + '</span><span class="card-t">' + esc(name) + '</span><span class="card-s">' + esc(role) + '</span></button>';
}
function epCard(show, ep, sel) {
  return '<button class="ep-card' + (sel ? ' sel' : '') + '" data-ep="' + ep.s + ':' + ep.e + '" data-ctx="' + show.id + '">' + artBox(show, 240, 135, {k:'e' + ep.s + '_' + ep.e, cx: .2 + ((ep.e * 37) % 60) / 100, dx: (((ep.e * 37 + ep.s * 11) % 60) - 30) / 100}, '', '<span class="play-hint" data-play="' + show.id + '" data-ep2="' + ep.s + ':' + ep.e + '"><i class="ph-fill ph-play"></i></span>') +
    (ep.progress > 0 ? bulbs(16, Math.max(1, Math.round(16 * ep.progress)), 'sm card-bulbs') : '') + '<span class="card-t">' + ep.e + '. ' + esc(ep.title) + '</span><span class="card-s">' + ep.mins + ' min</span></button>';
}
const row = (title, inner, opts = {}) => '<section class="row' + (opts.first ? ' first' : '') + '"><div class="row-head"><h2 class="h">' + title + '</h2>' + (opts.all ? '<button class="link" data-open="' + opts.all + '">See all</button>' : '') + '</div><div class="strip">' + inner + '</div></section>';

// ---------- navigation stack ----------
const ROUTES = {};
const TABS = ['home', 'films', 'shows', 'files'];
let stack = [];
const topPage = () => stack[stack.length - 1];
function makePage(route, arg) {
  const el = document.createElement('section');
  el.className = 'page';
  el.innerHTML = '<div class="scroll"></div><div class="dim"></div>';
  const pg = {route, arg, el, scroll: el.firstChild, room: null, timers: [], refresh: null};
  pg.render = () => { pg.timers.forEach(clearInterval); pg.timers = []; ROUTES[route](pg, arg); pg.scroll.insertAdjacentHTML('afterbegin', '<div class="wash"></div>'); hydrateArt(el); };
  pg.render();
  pg.scroll.addEventListener('scroll', () => { if (pg === topPage()) topbar.classList.toggle('scrolled', pg.scroll.scrollTop > 24); }, {passive: true});
  return pg;
}
function destroy(pg) { pg.timers.forEach(clearInterval); pg.el.remove(); }
function settle(pg) { setRoom(pg.room); syncTopbar(); topbar.classList.toggle('scrolled', pg.scroll.scrollTop > 24); }
function go(route, arg) {
  const prev = topPage(), pg = makePage(route, arg);
  pg.el.classList.add('enter');
  stage.append(pg.el);
  stack.push(pg);
  pg.el.getBoundingClientRect();
  pg.el.classList.remove('enter');
  if (prev) { prev.el.classList.add('behind'); setTimeout(() => { if (stack.includes(prev) && prev !== topPage()) prev.el.hidden = true; }, ms(260)); }
  settle(pg);
  focusFirst(pg.el);
}
function back() {
  if (stack.length < 2) return;
  const pg = stack.pop(), prev = topPage();
  prev.el.hidden = false;
  prev.el.getBoundingClientRect();
  prev.el.classList.remove('behind');
  pg.el.classList.add('enter');
  setTimeout(() => destroy(pg), ms(260));
  settle(prev);
}
function tab(route, arg) {
  const old = stack.slice();
  const pg = makePage(route, arg);
  pg.el.classList.add('fade');
  stage.append(pg.el);
  stack = [pg];
  pg.el.getBoundingClientRect();
  pg.el.classList.remove('fade');
  old.forEach(o => { o.el.classList.add('fade'); setTimeout(() => destroy(o), ms(260)); });
  settle(pg);
}
function refresh() { const pg = topPage(), y = pg.scroll.scrollTop; pg.render(); pg.scroll.scrollTop = y; setRoom(pg.room); }
function open(target) {
  const [route, ...rest] = target.split(':');
  const arg = rest.join(':');
  if (TABS.includes(route) && !arg) return tab(route);
  if ((route === 'films' || route === 'shows') && arg) { const [k, v] = arg.split('='); libState[route] = {...libState[route], [k]: v}; return tab(route); }
  if (route === 'film' || route === 'show') return go(route, arg);
  go(route, arg);
}
function syncTopbar() {
  const root = stack[0] && stack[0].route;
  $$('.tab', topbar).forEach(t => t.classList.toggle('on', t.dataset.tab === root && stack.length === 1));
  $('#backBtn').classList.toggle('gone', stack.length < 2);
}

// ---------- menus (popups with drill-down submenus) ----------
let menu = null;
function openMenu(anchor, items, opts = {}) {
  closeMenu(true);
  if (anchor.setAttribute && anchor.hasAttribute('aria-expanded')) anchor.setAttribute('aria-expanded', 'true');
  const el = document.createElement('div');
  el.className = 'menu glass';
  el.setAttribute('role', 'menu');
  $('#menus').append(el);
  const levels = [];
  // An action may rebuild the page and with it the button that opened the menu: opts.find gives the new one.
  const opener = () => { if (anchor.isConnected === false && opts.find) anchor = opts.find() || anchor; return anchor; };
  const back = () => { const {from} = levels.pop(); render(levels[levels.length - 1].items, -1, from); };
  const render = (list, dir, at) => {
    const hasTick = list.some(i => i.tick !== undefined);
    const lvl = document.createElement('div');
    lvl.className = 'menu-lvl';
    lvl.innerHTML = (levels.length > 1 ? '<button class="mi head" data-mback><i class="ph ph-caret-left lead"></i><span class="lbl">' + esc(levels[levels.length - 1].title) + '</span></button><div class="msep"></div>' : '') +
      list.map((it, i) => it.sep ? '<div class="msep"></div>' :
        '<button class="mi' + (it.danger ? ' danger' : '') + '" role="menuitem" data-mi="' + i + '">' + (hasTick ? '<span class="tick">' + (it.tick ? '<i class="ph-bold ph-check"></i>' : '') + '</span>' : '') +
        (it.icon ? '<i class="ph ' + it.icon + ' lead"></i>' : '') + '<span class="lbl">' + esc(it.label) + '</span>' + (it.hint ? '<span class="hint">' + esc(it.hint) + '</span>' : '') + (it.sub ? '<i class="ph ph-caret-right hint"></i>' : '') + '</button>').join('');
    el.replaceChildren(lvl);
    if (dir) { lvl.style.transform = 'translateX(' + (dir * 24) + 'px)'; lvl.style.opacity = '0'; lvl.getBoundingClientRect(); lvl.style.transform = ''; lvl.style.opacity = ''; }
    lvl.onclick = e => {
      const b = e.target.closest('[data-mi],[data-mback]'); if (!b) return;
      if (b.hasAttribute('data-mback')) { back(); return; }
      const it = list[+b.dataset.mi];
      if (it.sub) { levels.push({title: it.label, from: +b.dataset.mi, items: typeof it.sub === 'function' ? it.sub() : it.sub}); render(levels[levels.length - 1].items, 1); return; }
      if (it.keep) { it.act && it.act(); if (opts.items) levels[0].items = opts.items(); render(levels[levels.length - 1].items, 0, +b.dataset.mi); return; }
      const before = opener();
      closeMenu(); it.act && it.act();
      if (opener() !== before) anchor.focus({preventScroll: true});
    };
    // The focus goes to the item that kept the menu open or whose submenu closed, else to the ticked choice, else to the first item.
    const chosen = at ?? list.findIndex(i => i.tick && !i.toggle);
    const first = $('[data-mi="' + chosen + '"]', lvl) || $('.mi:not(.head)', lvl); if (first && !Q.has('shot')) first.focus({preventScroll: true});
    const op = opener();
    if (op && op.setAttribute && op.hasAttribute('aria-expanded')) op.setAttribute('aria-expanded', 'true');
    place();
  };
  const place = () => {
    const W = app.clientWidth, H = app.clientHeight, mw = el.offsetWidth, mh = el.offsetHeight;
    let x, y;
    opener();
    if (anchor && anchor.getBoundingClientRect) { const r = anchor.getBoundingClientRect(); x = opts.alignRight ? r.right - mw : r.left; y = opts.above ? r.top - mh - 8 : r.bottom + 8; }
    else { x = anchor.x; y = anchor.y; }
    el.style.left = Math.max(8, Math.min(x, W - mw - 8)) + 'px';
    el.style.top = Math.max(8, Math.min(y, H - mh - 8)) + 'px';
  };
  levels.push({title: opts.title || '', items});
  render(items);
  requestAnimationFrame(() => el.classList.add('in'));
  menu = {el, get anchor() { return opener(); }, back: () => { if (levels.length > 1) { back(); return true; } return false; }};
  return menu;
}
function closeMenu(instant) {
  if (!menu) return;
  const m = menu; menu = null;
  m.el.classList.remove('in');
  setTimeout(() => m.el.remove(), instant ? 0 : ms(110));
  if (m.anchor && m.anchor.setAttribute && m.anchor.hasAttribute('aria-expanded')) m.anchor.setAttribute('aria-expanded', 'false');
  if (m.anchor && m.anchor.focus && !instant) m.anchor.focus({preventScroll: true});
}
document.addEventListener('pointerdown', e => { if (menu && !menu.el.contains(e.target) && !(menu.anchor && menu.anchor.contains && menu.anchor.contains(e.target))) closeMenu(); }, true);

document.addEventListener('wheel', e => { if (menu && !menu.el.contains(e.target)) e.preventDefault(); }, {passive: false});

// ---------- sheets (modal: scrim + panel that fades in while scaling up from 0.92) ----------
const sheets = [];
function openSheet({title, body = '', foot = '', width = 640, height, cls = '', glass, onMount, onClose, raw}) {
  const scrim = document.createElement('div'); scrim.className = 'scrim';
  const el = document.createElement('div');
  el.className = 'sheet ' + (glass ? 'glass ' : '') + cls;
  el.setAttribute('role', 'dialog'); el.setAttribute('aria-modal', 'true');
  el.style.width = 'min(' + width + 'px, calc(100vw - 64px))';
  if (height) el.style.height = 'min(' + height + 'px, 86vh)';
  el.innerHTML = raw || ('<div class="sheet-h"><h3>' + esc(title) + '</h3><button class="x" data-close aria-label="Close"><i class="ph-bold ph-x"></i></button></div><div class="sheet-b">' + body + '</div>' + (foot ? '<div class="sheet-f">' + foot + '</div>' : ''));
  $('#sheets').append(scrim, el);
  const s = {el, scrim, close: () => closeSheet(s), onClose};
  sheets.push(s);
  scrim.onclick = () => s.close();
  el.addEventListener('click', e => { if (e.target.closest('[data-close]')) s.close(); });
  hydrateArt(el);
  onMount && onMount(el, s);
  requestAnimationFrame(() => { scrim.classList.add('in'); el.classList.add('in'); });
  if (!Q.has('shot')) setTimeout(() => focusFirst(el), 30);
  return s;
}
function closeSheet(s) {
  const i = sheets.indexOf(s); if (i < 0) return;
  sheets.splice(i, 1);
  s.scrim.classList.remove('in'); s.el.classList.remove('in');
  setTimeout(() => { s.scrim.remove(); s.el.remove(); }, ms(260));
  s.onClose && s.onClose();
}

// ---------- toasts and tooltips ----------
function toast(text, undo) {
  $$('.toast').forEach(t => t.remove());
  const t = document.createElement('div');
  t.className = 'toast glass';
  t.innerHTML = '<i class="ph-fill ph-check-circle ok"></i><span>' + esc(text) + '</span>' + (undo ? '<button class="btn sm ghost">Undo</button>' : '<span></span>');
  $('#toasts').append(t);
  if (undo) t.querySelector('button').onclick = () => { undo(); t.remove(); };
  requestAnimationFrame(() => t.classList.add('in'));
  setTimeout(() => { t.classList.remove('in'); setTimeout(() => t.remove(), 220); }, 4000);
}
let tipTimer, tipEl = $('#tooltip');
document.addEventListener('pointerover', e => {
  const b = e.target.closest('.ico,.round,.cbtn,.cap,.x,.turn,[data-tip]');
  clearTimeout(tipTimer); tipEl.classList.remove('in');
  if (!b) return;
  const label = b.dataset.tip || b.getAttribute('aria-label'); if (!label) return;
  tipTimer = setTimeout(() => {
    tipEl.textContent = label;
    const r = b.getBoundingClientRect(), w = tipEl.offsetWidth;
    const below = r.bottom + 40 < app.clientHeight - 120;
    tipEl.style.left = Math.max(8, Math.min(r.left + r.width / 2 - w / 2, app.clientWidth - w - 8)) + 'px';
    tipEl.style.top = (below ? r.bottom + 8 : r.top - 38) + 'px';
    tipEl.classList.add('in');
  }, 600);
});
document.addEventListener('pointerdown', () => { clearTimeout(tipTimer); tipEl.classList.remove('in'); });

// ---------- focus engine: spatial navigation for keyboard, remote and gamepad ----------
const FOCUSABLE = 'button:not([disabled]), input, [tabindex="0"]';
function layerEl() {
  if (menu) return menu.el;
  if (sheets.length) return sheets[sheets.length - 1].el;
  if (player.open) return $('#player');
  return null;
}
function candidates() {
  const L = layerEl();
  const list = L ? $$(FOCUSABLE, L) : [...$$(FOCUSABLE, topbar), ...$$(FOCUSABLE, topPage().el)];
  return list.filter(b => b.offsetParent !== null && !b.closest('.gone,[hidden],.turn'));
}
function focusFirst(root) { if (Q.has('shot')) return; const b = $(FOCUSABLE, root); if (b) b.focus({preventScroll: true}); }
function spatial(dir) {
  const cur = document.activeElement, list = candidates();
  if (!cur || !list.includes(cur)) { list[0] && list[0].focus(); return; }
  // Left and Right stay in a row, also in a grid with a single one, so they stop at its ends (UI spec §6).
  const box = dir === 'ArrowLeft' || dir === 'ArrowRight' ? cur.closest('.strip,.grid') : null;
  const row = box && [...box.children].every(c => c.offsetTop === box.firstElementChild.offsetTop) ? box : null;
  const a = cur.getBoundingClientRect(), ax = a.left + a.width / 2, ay = a.top + a.height / 2;
  let best = null, bestD = Infinity;
  for (const b of list) {
    if (b === cur || (row && !row.contains(b))) continue;
    const r = b.getBoundingClientRect(), bx = r.left + r.width / 2, by = r.top + r.height / 2;
    const dx = bx - ax, dy = by - ay;
    let main, cross;
    if (dir === 'ArrowRight') { if (r.left < a.right - 4) continue; main = dx; cross = dy; }
    if (dir === 'ArrowLeft') { if (r.right > a.left + 4) continue; main = -dx; cross = dy; }
    if (dir === 'ArrowDown') { if (r.top < a.bottom - 4) continue; main = dy; cross = dx; }
    if (dir === 'ArrowUp') { if (r.bottom > a.top + 4) continue; main = -dy; cross = dx; }
    const d = main + Math.abs(cross) * 2.2;
    if (d < bestD) { bestD = d; best = b; }
  }
  // At the end of a row the item stays, and comes back into view if it was scrolled away.
  if (!best && row) best = cur;
  if (best) { best.focus({preventScroll: true}); best.scrollIntoView({block: 'nearest', inline: 'nearest', behavior: prefs.reduced ? 'auto' : 'smooth'}); }
}

// ===================== screens =====================
const FEATURED = ['lantern', 'static', 'tide', 'north', 'moons'];
let homeRows = [{id:'continue', on:true}, {id:'favourites', on:true}, {id:'recent', on:true}, {id:'genres', on:true}, {id:'unwatched', on:true}];
const ROW_NAMES = {continue:'Continue watching', favourites:'Favourites', recent:'Recently added', genres:'Genres', unwatched:'Unwatched', toprated:'Top rated', shows:'Shows', docs:'Documentaries'};
const GENRES = [['Drama','lantern'],['Sci-Fi','static'],['Mystery','carto'],['Western','north'],['Documentary','saltwater'],['Romance','moons'],['Thriller','platform'],['Family','kite'],['Comedy','paper']];

function resumeInfo(x) {
  if (x.kind === 'show' && x.next) {
    const ep = episodes(x, x.next.s)[x.next.e - 1];
    return {bulbs: bulbs(24, Math.max(1, Math.round(24 * x.progress))), text: 'Season ' + x.next.s + ', episode ' + x.next.e + ', “' + ep.title + '”: ' + minsLeft(x) + ' min left', cta: 'Resume episode ' + x.next.e};
  }
  if (inProgress(x)) { const done = Math.round(x.mins * x.progress); return {bulbs: bulbs(24, Math.round(24 * x.progress)), text: done + ' min in, ' + (x.mins - done) + ' min left', cta: 'Resume'}; }
  if (x.progress === 1) return {bulbs: bulbs(24, 24), text: 'Watched', cta: 'Play again'};
  return {bulbs: '<span class="bulbs"><i class="lit"></i></span>', text: 'Added this week, not watched yet', cta: 'Play'};
}
function featureHtml(x) {
  const r = resumeInfo(x);
  return '<h1 class="title-xl">' + esc(x.title) + '</h1>' +
    '<div class="facts"><span>' + x.year + '</span><span>' + fmtLen(x) + '</span><span>' + x.genres.join(', ') + '</span><span class="badges"><span class="badge">' + x.cert + '</span><span class="badge">' + x.res + '</span></span></div>' +
    '<p class="desc">' + esc(x.desc) + '</p><div class="resume-row">' + r.bulbs + '<span>' + r.text + '</span></div>' +
    '<div class="cta"><button class="btn primary" data-play="' + x.id + '"><i class="ph-fill ph-play"></i>' + r.cta + '</button><button class="btn ghost" data-open="' + x.kind + ':' + x.id + '">Details</button></div>';
}

ROUTES.home = pg => {
  if (prefs.empty) {
    pg.room = null;
    pg.scroll.innerHTML = '<div class="board-wrap"><div class="board lit-frame" id="board">' + bulbFrame(760, 420, 14, 18) +
      '<h1>Nothing<br>showing yet</h1><p>Add a folder or a network share. Koma finds the films and shows in it and brings their artwork and details here.</p>' +
      '<button class="btn primary" data-act="add-share"><i class="ph-bold ph-plus"></i>Add files</button></div></div>';
    const b = $('#board', pg.el), svg = $('svg', b);
    const fit = () => { const w = b.offsetWidth, h = b.offsetHeight; svg.setAttribute('viewBox', '0 0 ' + w + ' ' + h); svg.setAttribute('width', w); svg.setAttribute('height', h); $$('rect', svg).forEach(r => { r.setAttribute('width', w - 28); r.setAttribute('height', h - 28); }); };
    new ResizeObserver(fit).observe(b);
    return;
  }
  const feats = FEATURED.map(byId);
  const rowHtml = {
    continue: first => row('Continue watching', CATALOGUE.filter(inProgress).map(stillCard).join(''), {first}),
    favourites: first => row('Favourites', [['ph-books','Library','library'],['ph-film-slate','Films','films'],['ph-television-simple','Shows','shows'],['ph-folder-simple','Other','files'],['ph-folder-star','Concert films','folder:nas/Concert films'],['ph-folder-star','Animation','folder:nas/Animation']].map(([i, l, o]) => tileCard(i, l, o)).join(''), {first, all:'files'}),
    recent: first => row('Recently added', CATALOGUE.slice().sort((a, b) => a.added - b.added).slice(0, 12).map(x => posterCard(x)).join(''), {first, all:'films:sort=added'}),
    genres: first => row('Genres', GENRES.map(([g, id]) => genreTile(g, id)).join(''), {first}),
    unwatched: first => row('Unwatched', CATALOGUE.filter(x => x.progress === 0).map(x => posterCard(x)).join(''), {first, all:'films:show=unwatched'}),
    toprated: first => row('Top rated', CATALOGUE.slice().sort((a, b) => b.rating.tmdb - a.rating.tmdb).slice(0, 12).map(x => posterCard(x)).join(''), {first}),
    shows: first => row('Shows', SHOWS.map(x => posterCard(x)).join(''), {first, all:'shows'}),
    docs: first => row('Documentaries', CATALOGUE.filter(x => x.genres.includes('Documentary')).map(x => posterCard(x)).join(''), {first}),
  };
  const visible = homeRows.filter(r => r.on);
  pg.scroll.innerHTML = '<div class="hero" id="hero" aria-roledescription="carousel" aria-label="Featured">' +
    feats.map(x => '<div class="layer">' + artBox(x, 1600, 820, {k:'h', cx:.7}, 'fill') + '</div>').join('') +
    '<div class="shade"></div><div class="shade2"></div><div class="shade3"></div><div class="feature" id="feature" aria-live="polite"></div>' +
    '<div class="rotation" id="rotation" role="group" aria-label="Choose featured title">' + feats.map(x => '<button aria-label="Show ' + esc(x.title) + '"><i></i></button>').join('') + '</div></div>' +
    visible.map((r, i) => rowHtml[r.id](i === 0)).join('') +
    '<footer class="end"><button class="btn ghost" data-act="edit-home"><i class="ph ph-sliders-horizontal"></i>Edit Home</button><span>Choose which rows appear here and in what order.</span></footer><div style="height:72px"></div>';
  const feature = $('#feature', pg.el), layers = $$('.hero .layer', pg.el), dots = $$('#rotation button', pg.el);
  let cur = -1;
  const show = (i, instant) => {
    if (i === cur) return;
    cur = i; const x = feats[i];
    layers.forEach((l, k) => l.classList.toggle('on', k === i));
    dots.forEach((b, k) => { b.classList.toggle('lit', k === i); b.setAttribute('aria-current', k === i); });
    pg.room = x; if (pg === topPage() || !topPage()) setRoom(x);
    if (instant) { feature.innerHTML = featureHtml(x); return; }
    feature.classList.add('out');
    setTimeout(() => { feature.innerHTML = featureHtml(x); feature.classList.remove('out'); }, ms(180));
  };
  show(Math.max(0, FEATURED.indexOf(Q.get('feature'))), true);
  dots.forEach((b, k) => b.onclick = () => show(k));
  let paused = false;
  const hero = $('#hero', pg.el);
  ['pointerenter', 'focusin'].forEach(e => hero.addEventListener(e, () => paused = true));
  ['pointerleave', 'focusout'].forEach(e => hero.addEventListener(e, () => paused = false));
  pg.timers.push(setInterval(() => { if (!paused && prefs.rotate && !prefs.reduced && pg === topPage() && !player.open) show((cur + 1) % feats.length); }, 10000));
};

// ----- Films / Shows -----
// Sort, filter and view mode live per tab in memory for the session (D7); default order is Recently added.
const libState = {films: {sort:'added', show:'all', genre:'', view:'grid', seg:'all'}, shows: {sort:'added', show:'all', genre:'', view:'grid', seg:'all'}};
const SORTS = {added:'Recently added', title:'Title', year:'Year', rating:'Rating', length:'Length'};
const byTitle = (a, b) => a.title.replace(/^The /, '').localeCompare(b.title.replace(/^The /, ''));
const ratingOf = x => x.rating && x.rating.tmdb != null ? x.rating.tmdb : null;
// Rating: highest first, then title; missing last (UI spec §2.2, plan 3 D5).
const byRating = (a, b) => {
  const ra = ratingOf(a), rb = ratingOf(b);
  if (ra === null || rb === null) return ra === rb ? byTitle(a, b) : ra === null ? 1 : -1;
  return rb - ra || byTitle(a, b);
};
// Length: longest first; shows by seasons then episodes, most first; missing last (plan 3 D4).
const byLength = (a, b) => {
  if (a.kind === 'show' || b.kind === 'show') {
    const sa = a.seasons || 0, sb = b.seasons || 0;
    if (sa !== sb) return sb - sa;
    const ea = epCount(a), eb = epCount(b);
    return ea !== eb ? eb - ea : byTitle(a, b);
  }
  const la = a.mins ?? null, lb = b.mins ?? null;
  if (la === null || lb === null) return la === lb ? byTitle(a, b) : la === null ? 1 : -1;
  return lb - la || byTitle(a, b);
};
function libItems(kind) {
  const s = libState[kind];
  if (prefs.empty) return [];
  let list = (kind === 'films' ? FILMS : SHOWS).slice();
  if (s.seg === 'synced') return [];
  if (s.show === 'unwatched') list = list.filter(x => x.progress === 0);
  if (s.show === 'progress') list = list.filter(inProgress);
  if (s.genre) list = list.filter(x => (x.genres || []).includes(s.genre));
  const by = {added: (a, b) => a.added - b.added, title: byTitle, year: (a, b) => b.year - a.year, rating: byRating, length: byLength};
  return list.sort(by[s.sort]);
}
function segHtml(id, opts, val) {
  return '<div class="seg" data-seg="' + id + '">' + opts.map(([v, l]) => '<button data-v="' + v + '" class="' + (v === val ? 'on' : '') + '">' + l + '</button>').join('') + '<span class="thumb"></span></div>';
}
function placeSegs(root) {
  $$('.seg', root).forEach(s => { const on = $('button.on', s), th = $('.thumb', s); if (!on) return; th.style.width = on.offsetWidth + 'px'; th.style.transform = 'translateX(' + (on.offsetLeft - 3) + 'px)'; th.style.left = '3px'; });
}
function titleListRow(x) {
  const len = fmtLen(x);
  const score = ratingOf(x) === null ? '' : ratingOf(x) + '%';
  const state = x.progress === 0 ? 'Unwatched' : x.progress === 1 ? 'Watched' : 'In progress';
  const desc = [(x.genres || []).join(', '), x.year ?? '', len, score, state].filter(Boolean).join(', ');
  const status = inProgress(x) ? bulbs(12, litBulbs(x.progress), 'sm', ' aria-hidden="true"')
    : x.progress === 0 ? '<span class="bulbs sm" aria-hidden="true"><i class="lit"></i><span class="muted" style="margin-left:6px;font-size:13px">Unwatched</span></span>'
    : '<span class="bulbs sm muted" style="font-size:13px" aria-hidden="true">Watched</span>';
  return '<button class="list-row" role="listitem" aria-label="' + esc(x.title) + '" aria-description="' + esc(desc) + '" data-open="' + x.kind + ':' + x.id + '" data-ctx="' + x.id + '">' + artBox(x, 48, 72, {k:'l'}) +
    '<span class="t"><b>' + esc(x.title) + '</b><span>' + esc((x.genres || []).join(', ')) + '</span></span>' +
    '<span class="c">' + esc(x.year ?? '') + '</span><span class="c">' + esc(len) + '</span>' +
    '<span class="c r">' + score + '</span>' + status + '</button>';
}
function libRoute(kind) {
  return pg => {
    // UI spec §2.2: "Looking…" only before the first list exists. The mock-up answers reads synchronously,
    // so a sort, filter or refresh keeps the previous grid and count without a visible loading step.
    const s = libState[kind], looking = prefs.looking;
    const items = looking ? [] : libItems(kind);
    pg.room = null;
    const label = kind === 'films' ? 'Films' : 'Shows';
    const showLabel = s.show === 'unwatched' ? 'Unwatched' : s.show === 'progress' ? 'In progress' : '';
    const filt = [s.genre, showLabel].filter(Boolean).join(', ');
    const low = label.toLowerCase();
    const noun = items.length === 1 ? (kind === 'films' ? 'film' : 'show') : low;
    const sortText = SORTS[s.sort] + (filt ? ', ' + filt : '');
    const head = '<div class="lib-head"><h1>' + label + '</h1>' + (looking ? '' : '<span class="count">' + items.length + ' ' + noun + (filt ? ', ' + esc(filt.toLowerCase()) : '') + '</span>') +
      '<div class="lib-tools">' + segHtml('seg', [['all','All'],['synced','Synced']], s.seg) +
      '<button class="select" role="combobox" aria-haspopup="listbox" aria-expanded="false" data-act="sort-menu" data-kind="' + kind + '" aria-label="' + esc(sortText) + '" aria-description="Sort and filter">' + esc(sortText) + '<i class="ph-bold ph-caret-down"></i></button>' +
      '<button class="round' + (s.view === 'grid' ? ' on' : '') + '" data-act="view" data-v="grid" aria-label="Grid view" aria-pressed="' + (s.view === 'grid') + '"><i class="ph ph-squares-four"></i></button>' +
      '<button class="round' + (s.view === 'list' ? ' on' : '') + '" data-act="view" data-v="list" aria-label="List view" aria-pressed="' + (s.view === 'list') + '"><i class="ph ph-list"></i></button></div></div>';
    let body;
    if (looking) body = '<div class="empty-note">Looking…</div>';
    else if (s.seg === 'synced' && items.length === 0) body = '<div class="empty-note"><b>Nothing synced yet</b>' + label + ' you sync from a media server for offline viewing appear here.</div>';
    else if (prefs.empty) body = '<div class="empty-note"><b>No ' + low + ' yet</b>Add a folder. Koma finds the films and shows in it and brings their artwork and details here.' +
      '<div class="cta"><button class="btn primary" data-act="add-share"><i class="ph-bold ph-plus"></i>Add files</button></div></div>';
    else if (items.length === 0) body = '<div class="empty-note"><b>No matches</b>No ' + low + ' match these filters.' +
      '<div class="cta"><button class="link" data-act="clear-filters" data-kind="' + kind + '">Clear filters</button></div></div>';
    else if (s.view === 'grid') body = '<div class="grid">' + items.map(x => posterCard(x, true)).join('') + '</div>';
    else body = '<div class="list" role="list">' + items.map(titleListRow).join('') + '</div>';
    pg.scroll.innerHTML = head + body;
    requestAnimationFrame(() => placeSegs(pg.el));
    $('[data-seg]', pg.el).onclick = e => { const b = e.target.closest('button'); if (!b) return; s.seg = b.dataset.v; refresh(); };
  };
}
ROUTES.films = libRoute('films');
ROUTES.shows = libRoute('shows');

// ----- Files and folders -----
const srcStatus = s => ({looking:'Looking…', scanning:'Scanning…', offline:'Not connected', empty:'No files found'})[s.state] || (s.items === 1 ? '1 video' : s.items ? s.items + ' videos' : 'No videos');
const srcTile = s => '<button class="src-tile' + (s.state === 'offline' ? ' off' : s.state === 'looking' || s.state === 'empty' ? ' dark' : '') + '" data-open="folder:' + s.id + '" data-src="' + s.id + '"><span class="tile"><i class="ph ' + s.icon + '"></i><span class="st"><em></em>' + srcStatus(s) + '</span></span><span class="card-t">' + esc(s.name) + '</span><span class="card-s">' + s.kind + '</span></button>';
const favourites = new Set(['nas/Concert films', 'nas/Animation', 'nas/Home video', 'local/Downloads']);
ROUTES.files = (pg, demo) => {
  pg.room = null;
  const list = demo === 'none' ? [] : demo === 'states' ? STATE_SOURCES : SOURCES;
  pg.scroll.innerHTML = '<div class="lib-head"><h1>Files</h1><span class="count">' + (list.length === 0 ? 'No sources' : list.length === 1 ? '1 source' : list.length + ' sources') + '</span><div class="lib-tools"><button class="btn primary sm" data-act="add-share"><i class="ph-bold ph-plus"></i>Add files</button></div></div>' +
    (list.length === 0 ? '<div class="empty-note">Add a folder. Koma finds the films and shows in it and brings their artwork and details here.</div>' :
    '<section class="row" style="margin-top:36px"><div class="row-head"><h2 class="h">Sources</h2></div><div class="strip">' + list.map(srcTile).join('') + '</div></section>' +
    row('Favourite folders', [...favourites].map(p => tileCard('ph-folder-star', p.split('/').pop(), 'folder:' + p, 'shelf')).join(''))) + '<div style="height:72px"></div>';
};
ROUTES.folder = (pg, path) => {
  pg.room = null;
  const [srcId, ...sub] = path.split('/');
  const src = SOURCES.concat(STATE_SOURCES).find(s => s.id === srcId), info = FOLDERS[srcId] || {folders: [], media: [], loose: []};
  const name = sub.length ? sub[sub.length - 1] : src.name;
  let parts = [src.name, ...sub].map((c, i) => ({text: c, open: 'folder:' + [srcId, ...sub.slice(0, i)].join('/')}));
  if (sub.length > 3) parts = [parts[0], {text: '…'}, ...parts.slice(-2)];
  const crumbs = '<div class="crumbs"><button data-act="tab-files">Files</button>' + parts.map((c, i) => '<i class="ph ph-caret-right"></i>' + (i === parts.length - 1 ? '<b>' + esc(c.text) + '</b>' : c.open ? '<button data-open="' + esc(c.open) + '">' + esc(c.text) + '</button>' : '<span>' + esc(c.text) + '</span>')).join('') + '</div>' +
    (src.hourly && !src.state.match(/offline|empty/) ? '<p class="hourly">Koma checks this folder every hour.</p>' : '');
  const star = favourites.has(path);
  const head = '<div class="lib-head folder-head"><h1>' + esc(name) + '</h1>' + (sub.length ? '<div class="lib-tools"><button class="round' + (star ? ' on' : '') + '" data-act="fav-folder" data-path="' + esc(path) + '" aria-label="' + (star ? 'Remove from favourites' : 'Add to favourites') + '"><i class="ph' + (star ? '-fill' : '') + ' ph-star"></i></button></div>' : '') + '</div>';
  if (src.state === 'offline' || src.state === 'empty') {
    pg.scroll.innerHTML = head + crumbs + '<div class="empty-note">' + (src.state === 'offline'
      ? '<b>' + esc(src.name) + ' isn’t connected</b>Connect the drive to this computer, then try again. Its films stay in your library while it’s away.'
      : '<b>No files found</b>Koma finds no files in ' + esc(src.name) + '. If it is on a drive, connect the drive and try again. Its titles stay in your library until you remove the source.') +
      '<div class="cta"><button class="btn primary" data-act="retry" data-src="' + src.id + '"><i class="ph-bold ph-arrow-clockwise"></i>Try again</button><button class="btn ghost" data-act="remove-src" data-src="' + src.id + '">Remove source</button></div></div>';
    return;
  }
  if (src.state === 'looking') { pg.scroll.innerHTML = head + crumbs + '<div class="empty-note">Looking…</div>'; return; }
  if (sub[0] === 'Camera card') {
    pg.scroll.innerHTML = head + crumbs + '<div class="empty-note"><b>No answer from the disk</b>Koma could not read this folder. Go back and open it again to try once more.</div>';
    return;
  }
  if (sub[0] === 'Home video') {
    pg.scroll.innerHTML = head + crumbs + '<div class="empty-note"><i class="ph ph-prohibit" style="font-size:64px;color:var(--dust-2)"></i><b>Empty folder</b>Videos you put in this folder appear here after the next scan.</div>';
    return;
  }
  const media = sub.length ? (sub[0] === 'Animation' ? ['orbit','kite','moons'] : sub[0] === 'Concert films' ? ['saltwater','atlas'] : FILMS.slice(0, 8).map(x => x.id)) : info.media;
  const folders = sub.length ? [] : info.folders.slice().sort((a, b) => a.localeCompare(b));
  const rows = (items, html) => '<div class="loose">' + items.map(html).join('') + '</div>';
  pg.scroll.innerHTML = head + crumbs +
    (folders.length ? '<h2 class="sub-h">Folders</h2><div class="grid">' + folders.map(f => '<button class="tile-card folder" data-open="folder:' + srcId + '/' + f + '"><span class="tile"><i class="ph ph-folder-simple"></i></span><span class="card-t">' + esc(f) + '</span><span class="card-s">Folder</span></button>').join('') + '</div>' : '') +
    (!media.length ? '' : '<h2 class="sub-h">Films and shows</h2><div class="grid">' + media.map(id => posterCard(byId(id), true)).join('') + '</div>') +
    (!sub.length && info.loose.length ? '<h2 class="sub-h">Other videos</h2>' + rows(info.loose, f => '<button class="list-row" data-play="file" data-name="' + esc(f) + '"><span class="ic"><i class="ph ph-file-video"></i></span><span class="t"><b>' + esc(f) + '</b><span>No clear title in the name</span></span>' + (prefs.noVideoSizes ? '' : '<span class="c">1080p</span><i class="ph ph-play muted"></i>') + '</button>') : '') + '<div style="height:72px"></div>';
};

// ----- Library management -----
ROUTES.library = pg => {
  pg.room = null;
  pg.scroll.innerHTML = '<div class="lib-head"><h1>Library</h1><span class="count">Last updated today at 09:12</span></div>' +
    '<div class="stats"><div class="stat"><b>' + FILMS.length + '</b><span>Films</span></div><div class="stat"><b>' + SHOWS.reduce((n, s) => n + Object.values(s.eps).flat().length, 0) + '</b><span>Episodes</span></div><div class="stat"><b>9</b><span>Other videos</span></div></div>' +
    (REVIEW.length ? '<div class="group"><button class="opt" data-open="review"><i class="ph ph-question lead"></i><span class="ot"><b>' + reviewCount() + '</b><span>Koma is not sure which titles these are</span></span><i class="ph ph-caret-right chev"></i></button></div>' : '') +
    SOURCES.map(s => '<div class="group"><div class="group-h">' + esc(s.name) + '</div>' + (s.id === 'nas' ? ['Films','Shows','Concert films','Animation'] : s.id === 'server' ? ['Films','Shows','Kids'] : s.id === 'local' ? ['Videos'] : ['Films']).map((f, i) =>
      '<button class="opt" data-act="toggle-check"><i class="ph ph-folder-simple lead"></i><span class="ot"><b>' + f + '</b><span>' + (s.state === 'offline' ? 'Not connected' : (12 + i * 7) + ' items') + '</span></span><span class="check" role="checkbox" aria-checked="' + (i < 3) + '"><i class="ph-bold ph-check"></i></span></button>').join('') + '</div>').join('') +
    '<div class="group"><button class="opt" data-act="toggle-check"><i class="ph ph-house lead"></i><span class="ot"><b>Show Library on Home</b><span>Adds a Library tile to Favourites</span></span><span class="check" role="checkbox" aria-checked="true"><i class="ph-bold ph-check"></i></span></button></div>' +
    '<div class="lib-actions"><button class="btn primary" data-act="scan"><i class="ph-bold ph-arrows-clockwise"></i>Scan for changes</button><button class="btn ghost" data-act="refresh-meta">Refresh metadata</button></div>';
};

// ----- Titles that need review -----
const reviewCount = () => REVIEW.length + (REVIEW.length === 1 ? ' title needs review' : ' titles need review');
ROUTES.review = pg => {
  pg.room = null;
  pg.scroll.innerHTML = '<div class="lib-head"><h1>Review</h1><span class="count">' + (REVIEW.length ? reviewCount() : '') + '</span></div>' +
    (REVIEW.length ? '<div class="loose" style="margin-top:28px">' + REVIEW.map((r, i) => '<button class="list-row" data-act="review" data-i="' + i + '"><span class="ic"><i class="ph ph-film-slate"></i></span><span class="t"><b>' + esc(r.title) + '</b><span>' + esc(r.name) + '</span></span><span class="c">' + r.year + '</span><i class="ph ph-caret-right muted"></i></button>').join('') + '</div>'
      : '<div class="empty-note"><b>Nothing to review</b>Koma lists a title here when it is not sure which one it is.</div>') + '<div style="height:72px"></div>';
};
function reviewed(r, none) {
  const at = REVIEW.indexOf(r);
  REVIEW.splice(at, 1);
  stack.filter(p => p.route === 'library' || p.route === 'review').forEach(p => p.render());
  toast(none ? 'Kept the file’s details for ' + r.title : 'Details saved for ' + r.title);
  // The next title takes the focus, else the one before, else the way back.
  const rows = $$('.list-row', topPage().el);
  (rows[Math.min(at, rows.length - 1)] || $('#backBtn')).focus({preventScroll: true});
}

// ----- Search -----
const PEOPLE = [...new Set(CATALOGUE.flatMap(x => x.cast.map(c => c[0]).concat(x.director.replace('Created by ', ''))))];
let recentSearches = ['lighthouse', 'Hal Corrigan', 'western'];
ROUTES.search = (pg, query = '') => {
  pg.room = null;
  pg.scroll.innerHTML = '<div class="search-top"><label class="search-box"><i class="ph ph-magnifying-glass"></i><input id="sq" placeholder="Films, shows, people" value="' + esc(query) + '" aria-label="Search"></label>' +
    '<div class="search-meta">' + segHtml('sseg', [['lib','Library'],['synced','Synced']], 'lib') + '<span class="muted" id="scount"></span></div></div><div id="sres"></div>';
  const input = $('#sq', pg.el), out = $('#sres', pg.el);
  const run = () => {
    const t = input.value.trim().toLowerCase();
    if (!t) {
      $('#scount', pg.el).textContent = '';
      out.innerHTML = '<div class="pad" style="margin-top:36px"><div class="label">Recent searches</div><div class="recent">' + recentSearches.map(r => '<button class="chip" data-act="recent" data-q="' + esc(r) + '"><i class="ph ph-clock-counter-clockwise"></i>' + esc(r) + '</button>').join('') + '</div></div>' +
        row('Try one of these', CATALOGUE.slice().sort((a, b) => b.rating.tmdb - a.rating.tmdb).slice(0, 8).map(x => posterCard(x)).join(''));
      hydrateArt(out); return;
    }
    const hit = x => (x.title + ' ' + x.genres.join(' ') + ' ' + x.year + ' ' + x.desc + ' ' + x.director + ' ' + x.cast.map(c => c[0]).join(' ')).toLowerCase().includes(t);
    const films = FILMS.filter(hit), shows = SHOWS.filter(hit), people = PEOPLE.filter(p => p.toLowerCase().includes(t));
    const eps = SHOWS.flatMap(s => Object.keys(s.eps).flatMap(se => episodes(s, +se).filter(e => e.title.toLowerCase().includes(t)).map(e => ({s, e}))));
    const n = films.length + shows.length + people.length + eps.length;
    $('#scount', pg.el).textContent = n ? n + ' results' : '';
    out.innerHTML = !n ? '<div class="empty-note"><b>Nothing matches “' + esc(input.value) + '”</b>Check the spelling, or search for a person, a genre or a year.</div>' :
      (films.length ? row('Films', films.map(x => posterCard(x)).join('')) : '') + (shows.length ? row('Shows', shows.map(x => posterCard(x)).join('')) : '') +
      (eps.length ? row('Episodes', eps.map(({s, e}) => '<button class="ep-card" data-open="show:' + s.id + '/' + e.s + ':' + e.e + '">' + artBox(s, 240, 135, {k:'e' + e.s + '_' + e.e, cx:.3}) + '<span class="card-t">' + esc(e.title) + '</span><span class="card-s">' + esc(s.title) + ', S' + e.s + ' E' + e.e + '</span></button>').join('')) : '') +
      (people.length ? row('People', people.map(p => personCard(p, CATALOGUE.filter(x => x.director.includes(p)).length ? 'Director' : 'Cast')).join('')) : '');
    hydrateArt(out);
  };
  input.addEventListener('input', run);
  input.addEventListener('keydown', e => { if (e.key === 'Enter' && input.value.trim()) { recentSearches = [input.value.trim(), ...recentSearches.filter(r => r !== input.value.trim())].slice(0, 6); } });
  pg.runSearch = v => { input.value = v; run(); };
  run();
  requestAnimationFrame(() => placeSegs(pg.el));
  if (!Q.has('shot')) setTimeout(() => input.focus(), ms(250));
};

// ----- Film and show detail (one-sheet) -----
function detailHead(x, title, mid) {
  return '<div class="d-bg">' + artBox(x, 1000, 600, {k:'bg', cx:.6}, 'fill') + '<div class="shade"></div><div class="shade3"></div></div>' +
    '<div class="one-sheet">' + artBox(x, 380, 570, {k:'p'}, 'poster', '<div class="t">' + esc(x.title) + '</div>') + '<div class="info"><h1' + (mid ? ' class="mid"' : '') + '>' + esc(title) + '</h1>';
}
const longDesc = x => x.desc + ' Directed by ' + x.director + (x.cast.length ? ', with ' + x.cast.slice(0, 3).map(c => c[0]).join(', ') + '.' : '.') + ' This copy is ' + x.res + ' with ' + x.audio + ' sound.';
function scoresHtml(x) { return '<div class="scores"><span><b>' + x.rating.tmdb + '%</b>TMDB</span><span><b>' + x.rating.imdb.toFixed(1) + '</b>IMDb</span><span><b>' + x.rating.rt + '%</b>Critics</span><span><b>' + x.rating.aud + '%</b>Audience</span></div>'; }
function billingHtml(x) {
  return '<p class="billing">A ' + esc(x.director.replace('Created by ', '').split(' ').pop()) + ' ' + (x.kind === 'show' ? 'series' : 'picture') + ' &nbsp; ' + x.cast.map((c, i) => i < 2 ? '<strong>' + esc(c[0]) + '</strong>' : esc(c[0])).join(' &nbsp; ') +
    (x.music ? ' &nbsp; music by ' + esc(x.music) : '') + (x.editor ? ' &nbsp; edited by ' + esc(x.editor) : '') + ' &nbsp; ' + (x.kind === 'show' ? 'created by' : 'directed by') + ' <strong>' + esc(x.director.replace('Created by ', '')) + '</strong></p>';
}
function techHtml(x) {
  const f = x.file || {source:'Living room NAS', name:x.title + ' (' + x.year + ')/' + x.title.replace(/[^A-Za-z0-9]+/g, '.') + '.' + x.year + '.mkv', size:'18.4 GB', video:'HEVC Main 10', dims:x.res.startsWith('4K') ? '3840 × 2160' : '1920 × 1080', audio:x.audio === 'Dolby Atmos' ? 'TrueHD Atmos 7.1' : x.audio === '5.1' ? 'E-AC-3 5.1' : 'AAC Stereo', bitrate:x.res.startsWith('4K') ? '42 Mbps' : '12 Mbps', fps:'23.976 fps'};
  return '<div class="tech"><b>' + esc(f.source) + '</b> &nbsp; ' + esc(f.name) + '<br>' + [f.size, f.video, f.dims, f.audio, f.bitrate, f.fps].map(esc).join(' &nbsp;&nbsp; ') + '</div>';
}
function actsHtml(x, playLabel, playArg) {
  return '<div class="acts"><button class="btn primary" data-play="' + x.id + '"' + (playArg ? ' data-ep2="' + playArg + '"' : '') + '><i class="ph-fill ph-play"></i>' + playLabel + '</button><button class="btn ghost" data-act="trailer" data-id="' + x.id + '"><i class="ph ph-film-strip"></i>Trailer</button>' +
    '<button class="round' + (x.progress === 1 ? ' on' : '') + '" data-act="watched" data-id="' + x.id + '" aria-label="' + (x.progress === 1 ? 'Mark as unwatched' : 'Mark as watched') + '"><i class="ph' + (x.progress === 1 ? '-fill' : '') + ' ph-check-circle"></i></button>' +
    '<button class="round' + (x.fav ? ' on' : '') + '" data-act="fav" data-id="' + x.id + '" aria-label="' + (x.fav ? 'Remove from favourites' : 'Add to favourites') + '"><i class="ph' + (x.fav ? '-fill' : '') + ' ph-heart"></i></button>' +
    '<button class="round" data-act="playlist" data-id="' + x.id + '" aria-label="Add to playlist"><i class="ph ph-list-plus"></i></button>' +
    '<button class="round" data-act="item-menu" data-id="' + x.id + '" aria-label="More"><i class="ph ph-dots-three"></i></button></div>';
}
ROUTES.film = (pg, id) => {
  const x = byId(id); pg.room = x;
  const play = inProgress(x) ? 'Resume from ' + fmtT(x.mins * 60 * x.progress) : x.progress === 1 ? 'Play again' : 'Play';
  pg.scroll.innerHTML = detailHead(x, x.title) + '<p class="tagline">' + esc(x.tagline) + '</p>' +
    '<dl class="spec"><div><dt>Released</dt><dd>' + x.year + '</dd></div><div><dt>Runtime</dt><dd>' + fmtLen(x) + '</dd></div><div><dt>Rated</dt><dd>' + x.cert + '</dd></div><div><dt>Picture</dt><dd>' + x.res + '</dd></div><div><dt>Sound</dt><dd>' + x.audio + '</dd></div></dl>' +
    scoresHtml(x) + '<p class="ov clamp" id="ov">' + esc(longDesc(x)) + '</p><button class="link more-btn" data-act="more">More</button>' + actsHtml(x, play) + billingHtml(x) + '</div></div>' +
    (x.cast.length ? '<section class="row section">' + '<div class="row-head"><h2 class="h">Cast and crew</h2></div><div class="strip">' + x.cast.map(c => personCard(c[0], c[1])).join('') + personCard(x.director, 'Director') + (x.music ? personCard(x.music, 'Music') : '') + '</div></section>' : '') +
    row('More like this', CATALOGUE.filter(o => o !== x && o.genres.some(g => x.genres.includes(g))).slice(0, 10).map(o => posterCard(o)).join('') || CATALOGUE.slice(0, 6).map(o => posterCard(o)).join('')) + techHtml(x);
};
ROUTES.show = (pg, arg) => {
  const [id, pick] = arg.split('/');
  const x = byId(id); pg.room = x;
  let [s, e] = pick ? pick.split(':').map(Number) : x.next ? [x.next.s, x.next.e] : [1, 1];
  const draw = () => {
    const eps = episodes(x, s), ep = eps[e - 1];
    const play = ep.progress > 0 && ep.progress < 1 ? 'Resume episode ' + e : ep.progress === 1 ? 'Play episode ' + e + ' again' : 'Play episode ' + e;
    pg.scroll.innerHTML = detailHead(x, x.title, true) + '<p class="tagline">Season ' + s + ', episode ' + e + ': ' + esc(ep.title) + '</p>' +
      '<dl class="spec"><div><dt>Runtime</dt><dd>' + ep.mins + ' min</dd></div><div><dt>Aired</dt><dd>' + ep.aired + '</dd></div><div><dt>Rated</dt><dd>' + x.cert + '</dd></div><div><dt>Picture</dt><dd>' + x.res + '</dd></div><div><dt>Genres</dt><dd>' + x.genres.join(', ') + '</dd></div></dl>' +
      scoresHtml(x) + '<p class="ov clamp" id="ov">' + esc(ep.desc) + '</p><button class="link more-btn" data-act="more">More</button>' + actsHtml(x, play, s + ':' + e) + billingHtml(x) + '</div></div>' +
      '<section class="row section"><div class="season-row"><h2 class="h">Episodes</h2><button class="select" data-act="season-menu" data-id="' + x.id + '" data-s="' + s + '">Season ' + s + '<i class="ph-bold ph-caret-down"></i></button></div><div class="strip" id="eps">' + eps.map(ep2 => epCard(x, ep2, ep2.e === e)).join('') + '</div></section>' +
      '<section class="row section"><div class="row-head"><h2 class="h">Cast and crew</h2></div><div class="strip">' + x.cast.map(c => personCard(c[0], c[1])).join('') + personCard(x.director.replace('Created by ', ''), 'Creator') + '</div></section>' + techHtml(x);
    pg.scroll.insertAdjacentHTML('afterbegin', '<div class="wash"></div>');
    hydrateArt(pg.el);
    $('#eps', pg.el).onclick = ev => {
      const c = ev.target.closest('.ep-card'); if (!c || ev.target.closest('[data-play]')) return;
      [s, e] = c.dataset.ep.split(':').map(Number); const y = pg.scroll.scrollTop; draw(); pg.scroll.scrollTop = y;
      const sel = $('.ep-card.sel', pg.el); sel && sel.focus({preventScroll: true});
    };
  };
  pg.setSeason = ns => { s = ns; e = 1; const y = pg.scroll.scrollTop; draw(); pg.scroll.scrollTop = y; };
  draw();
};

// ----- Settings -----
const CATS = [['general','General','ph-gear-six'],['appearance','Appearance','ph-paint-brush'],['playback','Playback','ph-play-circle'],['subtitles','Subtitles','ph-subtitles'],['audio','Audio','ph-speaker-high'],['library','Library','ph-books'],['metadata','Metadata','ph-database'],['controls','Keyboard and gamepad','ph-game-controller'],['about','About','ph-info']];
const optRow = (title, sub, control, act = '') => '<div class="opt"' + act + '><span class="ot"><b>' + title + '</b>' + (sub ? '<span>' + sub + '</span>' : '') + '</span>' + control + '</div>';
const sw = (key, on) => '<button class="switch" role="switch" aria-checked="' + on + '" data-act="pref-switch" data-key="' + key + '" aria-label="Toggle"></button>';
const sel = (val, key, opts) => '<button class="select" data-act="pref-select" data-key="' + key + '" data-opts="' + esc(opts.join('|')) + '">' + esc(val) + '<i class="ph-bold ph-caret-down"></i></button>';
const PANES = {
  general: () => '<div class="group">' + optRow('Language', 'Used for menus and labels', sel('English (UK)', 'lang', ['English (UK)','English (US)','Deutsch','Français','Español','日本語'])) + optRow('Start on', 'The tab Koma opens with', sel('Home', 'start', ['Home','Films','Shows','Files'])) + optRow('Check for updates', 'Looks for a new version once a day', sw('updates', true)) + '</div>',
  appearance: () => '<div class="group">' + optRow('Page colour', 'Tint pages with the featured film’s artwork, or keep Koma’s own colour', segHtml('bgseg', [['app','App colour'],['art','From artwork']], prefs.bg)) + optRow('Motion', 'Reduced turns animations off', segHtml('motionseg', [['full','Full'],['reduced','Reduced']], prefs.reduced ? 'reduced' : 'full')) + optRow('Rotate the featured film', 'Every 10 seconds on Home', sw('rotate', prefs.rotate)) + '</div>' +
    '<div class="group">' + optRow('Edit Home', 'Choose and order the rows on Home', '<button class="btn sm ghost" data-act="edit-home">Edit</button>') + '</div>',
  playback: () => '<div class="group">' + optRow('Skip back and forward', 'Arrow keys and the skip buttons', sel(prefs.skip + ' seconds', 'skip', ['5 seconds','10 seconds','15 seconds','30 seconds'])) + optRow('Play the next episode automatically', 'After a 10 second countdown', sw('autonext', true)) + optRow('Resume where you stopped', '', sel('Ask', 'resume', ['Ask','Always','Never'])) + optRow('Hardware decoding', 'Uses the graphics card to decode video', sw('hw', true)) + optRow('Match display frame rate', 'Switches the display to the film’s frame rate in full screen', sw('match', false)) + '</div>',
  subtitles: () => '<div class="sub-preview">' + artBox(byId('lantern'), 880, 220, {k:'sp', cx:.7}, 'fill') + '<div class="cue"><span id="subPrev">' + 'You kept it lit. All these years.' + '</span></div></div>' +
    '<div class="group">' + optRow('Default language', '', sel('English', 'sublang', ['English','Français','Español','Deutsch','Off'])) + optRow('Size', '', segHtml('subsize', [['Small','Small'],['Medium','Medium'],['Large','Large']], prefs.subSize)) + optRow('Colour', '', segHtml('subcol', [['White','White'],['Yellow','Yellow']], prefs.subColour)) + optRow('Background box', 'A dark box behind each line', sw('subBox', prefs.subBox)) + '</div>',
  audio: () => '<div class="group">' + optRow('Output device', '', sel('System default', 'out', ['System default','HDMI: Living room TV','USB headphones'])) + optRow('Preferred language', '', sel('Original', 'alang', ['Original','English','Français'])) + optRow('Passthrough (experimental)', 'Sends Dolby and DTS audio to your receiver unchanged', sw('pass', false)) + optRow('Night mode', 'Quieter loud scenes, clearer dialogue', sw('night', false)) + '</div>',
  library: () => '<div class="group">' + SOURCES.map(s => optRow(esc(s.name), s.kind + ', ' + s.path, s.state === 'offline' ? '<span class="val">Not connected</span>' : '<span class="val">' + s.items + ' items</span>')).join('') + '</div><div class="group">' + optRow('Scan for changes', 'When Koma starts and every hour', sel('Every hour', 'scan', ['When Koma starts','Every hour','Every day','Manually'])) + optRow('Use local artwork', 'Only files named poster, folder, fanart or backdrop', sw('localart', true)) + '</div><div class="lib-actions" style="padding:0"><button class="btn ghost" data-act="add-share"><i class="ph-bold ph-plus"></i>Add files</button><button class="btn ghost" data-open="library">Manage library</button></div>',
  metadata: () => '<div class="group">' + optRow('Metadata language', '', sel('Automatic', 'mlang', ['Automatic','English','Français','Español'])) + optRow('TMDB', 'Film and show details, artwork and ratings. Uses Koma’s built-in key unless you add your own.', '<button class="btn sm ghost" data-act="api-key">Add your key</button>') + optRow('Fanart.tv', 'More artwork. Uses Koma’s built-in key unless you add your own.', '<button class="btn sm ghost" data-act="api-key">Add your key</button>') + optRow('MDBList', 'IMDb, critics’ and audience scores. Needs your own free account.', '<button class="btn sm ghost" data-act="api-key">Add your key</button>') + '</div><div class="group">' + optRow('Offline mode', 'Stops every request to online services. Your own folders and servers keep working.', sw('offline', false)) + '</div>',
  controls: () => '<div class="group">' + [['Play or pause','Space'],['Skip back or forward','← →'],['Volume','↑ ↓'],['Full screen','F'],['Subtitles','C'],['Playback stats','I'],['Search','/'],['Back','Esc'],['Context menu','Menu key or Shift+F10']].map(([a, k]) => optRow(a, '', '<span class="chip">' + k + '</span>')).join('') + '</div><p class="muted" style="font-size:14px">A gamepad works too: the left stick or D-pad moves focus, A selects, B goes back.</p>',
  about: () => '<div class="group" style="padding:22px 20px"><div style="font:900 64px/1 var(--display);letter-spacing:.04em">KOMA</div><p class="muted" style="margin-top:8px">Version 0.1.0. Free software under the MIT licence.</p><p style="margin-top:14px;color:var(--ivory-2)">Koma never sends usage data anywhere. It only goes online to fetch artwork, details and subtitles you ask for.</p></div>' +
    '<div class="group"><div class="about-slint"><div class="box">AboutSlint widget<br>(drawn by Slint)</div><span class="muted" style="font-size:14px">Koma’s interface is built with Slint, used under the Slint Royalty-free licence.</span></div>' + optRow('Third-party notices', 'Licences for the fonts, icons and libraries in Koma', '<button class="btn sm ghost" data-act="notices">Open</button>') + '</div>',
};
ROUTES.settings = (pg, section = 'general') => {
  pg.room = null;
  const draw = () => {
    pg.scroll.innerHTML = '<div class="wash"></div><div class="settings"><nav class="cats"><h1>Settings</h1>' + CATS.map(([k, l, i]) => '<button class="cat' + (k === section ? ' on' : '') + '" data-cat="' + k + '"><i class="ph ' + i + '"></i>' + l + '</button>').join('') + '</nav><div class="panes"><h2 class="pane-title">' + CATS.find(c => c[0] === section)[1] + '</h2>' + PANES[section]() + '</div></div>';
    hydrateArt(pg.el);
    requestAnimationFrame(() => placeSegs(pg.el));
    $('.cats', pg.el).onclick = e => { const c = e.target.closest('[data-cat]'); if (!c) return; section = c.dataset.cat; draw(); $('.cat.on', pg.el).focus({preventScroll: true}); };
    $$('.seg', pg.el).forEach(s => s.onclick = e => {
      const b = e.target.closest('button'); if (!b) return; const v = b.dataset.v, id = s.dataset.seg;
      if (id === 'bgseg') { prefs.bg = v; setRoom(currentRoom); }
      if (id === 'motionseg') { prefs.reduced = v === 'reduced'; applyPrefs(); }
      if (id === 'subsize') prefs.subSize = v;
      if (id === 'subcol') prefs.subColour = v;
      $$('button', s).forEach(o => o.classList.toggle('on', o === b)); placeSegs(s.parentNode); styleSubPreview(pg.el); syncMock();
    });
    styleSubPreview(pg.el);
  };
  pg.redraw = draw;
  draw();
};
function subStyle(el) {
  const size = {Small: 24, Medium: 32, Large: 42}[prefs.subSize];
  el.style.fontSize = size + 'px';
  el.style.color = prefs.subColour === 'Yellow' ? 'var(--subtitle-yellow)' : 'var(--subtitle-white)';
  el.style.background = prefs.subBox ? 'var(--subtitle-box)' : 'transparent';
  el.style.padding = prefs.subBox ? '5px' : '0';
  el.style.webkitTextStroke = prefs.subBox ? '0' : '5px var(--subtitle-outline)';
}
function styleSubPreview(root) { const s = $('#subPrev', root); if (s) subStyle(s); }

// ===================== actions =====================
function setWatched(x, done) {
  const before = x.progress; x.progress = done ? 1 : 0; refresh();
  toast(done ? 'Marked as watched' : 'Marked as unwatched', () => { x.progress = before; refresh(); });
}
const PLAYLISTS = ['Weekend films', 'Rainy days', 'With the kids'];
function playlistMenu(anchor, x) {
  openMenu(anchor, [...PLAYLISTS.map(p => ({label: p, icon: 'ph-playlist', act: () => toast('Added to ' + p)})), {sep: true}, {label: 'New playlist…', icon: 'ph-plus', act: () => toast('Created “New playlist” with ' + x.title)}], {title: 'Add to playlist'});
}
function itemMenuItems(x) {
  const watched = x.progress === 1;
  return [
    {label: inProgress(x) ? 'Resume' : 'Play', icon: 'ph-play', act: () => openPlayer(x.id)},
    {label: watched ? 'Mark as unwatched' : 'Mark as watched', icon: 'ph-check-circle', act: () => setWatched(x, !watched)},
    {label: 'Add to playlist', icon: 'ph-list-plus', sub: PLAYLISTS.map(p => ({label: p, act: () => toast('Added to ' + p)}))},
    {label: 'Loop', icon: 'ph-repeat', tick: false, toggle: true, act: () => toast('Loop is on for ' + x.title)},
    {label: 'Rate', icon: 'ph-star', sub: [5, 4, 3, 2, 1].map(n => ({label: '★'.repeat(n), act: () => toast('Rated ' + n + ' out of 5')}))},
    {sep: true},
    {label: 'Edit metadata…', icon: 'ph-pencil-simple', act: () => editMetaSheet(x)},
    {label: 'Show in file manager', icon: 'ph-folder-open', act: () => toast('Opened the folder in your file manager')},
    ...(inProgress(x) ? [{sep: true}, {label: 'Remove from Continue watching', icon: 'ph-x-circle', danger: true, act: () => { const p = x.progress; x.progress = 0; refresh(); toast('Removed from Continue watching', () => { x.progress = p; refresh(); }); }}] : []),
  ];
}
function appMenu(anchor) {
  openMenu(anchor, [
    {label: 'Settings', icon: 'ph-gear-six', hint: 'Ctrl+,', act: () => go('settings', 'general')},
    {label: 'Manage library', icon: 'ph-books', act: () => go('library')},
    {label: 'Edit Home', icon: 'ph-sliders-horizontal', act: () => editHomeSheet()},
    {label: 'Add files…', icon: 'ph-plus', act: () => addShareSheet()},
    {sep: true},
    {label: 'Keyboard shortcuts', icon: 'ph-keyboard', act: () => go('settings', 'controls')},
    {label: 'About Koma', icon: 'ph-info', act: () => aboutSheet()},
  ], {alignRight: true});
}
function sortMenu(anchor, kind) {
  const s = libState[kind];
  const items = () => [
    ...Object.entries(SORTS).map(([k, l]) => ({label: l, tick: s.sort === k, keep: true, act: () => { s.sort = k; refresh(); }})),
    {sep: true},
    {label: 'Show', icon: 'ph-funnel', sub: () => [['all','All'],['unwatched','Unwatched'],['progress','In progress']].map(([k, l]) => ({label: l, tick: s.show === k, act: () => { s.show = k; refresh(); }}))},
    {label: 'Genre', icon: 'ph-tag', sub: () => [{label: 'Any genre', tick: !s.genre, act: () => { s.genre = ''; refresh(); }}, ...(prefs.empty ? [] : [...new Set((kind === 'films' ? FILMS : SHOWS).flatMap(x => x.genres || []))]).sort().map(g => ({label: g, tick: s.genre === g, act: () => { s.genre = g; refresh(); }}))]},
  ];
  openMenu(anchor, items(), {items, alignRight: true, find: () => $('[data-act=sort-menu]', topPage().el)});
}
function seasonMenu(anchor, x, cur) {
  openMenu(anchor, Object.keys(x.eps).map(Number).map(n => ({label: 'Season ' + n, hint: x.eps[n].length + ' episodes', tick: n === cur, act: () => topPage().setSeason(n)})), {title: 'Select season'});
}
function selectMenu(anchor) {
  const opts = anchor.dataset.opts.split('|');
  openMenu(anchor, opts.map(o => ({label: o, tick: anchor.firstChild.textContent === o, act: () => { anchor.firstChild.textContent = o; if (anchor.dataset.key === 'skip') prefs.skip = parseInt(o); }})));
}

document.addEventListener('click', e => {
  const t = e.target.closest('[data-open],[data-play],[data-act],[data-tab]');
  if (!t || t.closest('.menu')) return;
  if (t.dataset.tab) return tab(t.dataset.tab);
  if (t.dataset.play) { e.stopPropagation(); return openPlayer(t.dataset.play, t.dataset.ep2, t.dataset.name); }
  if (t.dataset.open) return open(t.dataset.open);
  const a = t.dataset.act, x = t.dataset.id && byId(t.dataset.id);
  switch (a) {
    case 'back': return back();
    case 'search': return topPage().route === 'search' ? null : go('search');
    case 'app-menu': return appMenu(t);
    case 'sort-menu': return sortMenu(t, t.dataset.kind);
    case 'view': libState[topPage().route].view = t.dataset.v; return refresh();
    case 'clear-filters': {
      libState[t.dataset.kind] = {...libState[t.dataset.kind], show: 'all', genre: '', seg: 'all'};
      refresh();
      const sortBtn = $('[data-act=sort-menu]', topPage().el);
      if (sortBtn) sortBtn.focus({preventScroll: true});
      return;
    }
    case 'season-menu': return seasonMenu(t, byId(t.dataset.id), +t.dataset.s);
    case 'watched': return setWatched(x, x.progress !== 1);
    case 'fav': x.fav = !x.fav; refresh(); return toast(x.fav ? 'Added to favourites' : 'Removed from favourites');
    case 'playlist': return playlistMenu(t, x);
    case 'item-menu': return openMenu(t, itemMenuItems(x));
    case 'trailer': return openPlayer(x.id, null, null, true);
    case 'more': { const o = $('#ov', topPage().el); o.classList.toggle('clamp'); t.textContent = o.classList.contains('clamp') ? 'More' : 'Less'; return; }
    case 'person': { go('search'); return setTimeout(() => topPage().runSearch(t.dataset.name), 30); }
    case 'recent': return topPage().runSearch(t.dataset.q);
    case 'add-share': return addShareSheet();
    case 'edit-home': return editHomeSheet();
    case 'tab-files': return tab('files');
    case 'fav-folder': favourites.has(t.dataset.path) ? favourites.delete(t.dataset.path) : favourites.add(t.dataset.path); return refresh();
    case 'retry': { const s = SOURCES.concat(STATE_SOURCES).find(s => s.id === t.dataset.src); return void setTimeout(() => toast(s.state === 'empty' ? 'Koma still finds no files in ' + s.name : s.name + ' is still not connected'), 3000); }
    case 'remove-src': { const s = SOURCES.concat(STATE_SOURCES).find(s => s.id === t.dataset.src); return confirmSheet('Remove ' + s.name + '?', 'Its films and shows leave your library. The files on the drive are not touched, and Koma remembers what you watched. Its favourite folders and your choice of folders are forgotten.', 'Remove', () => { back(); toast('Removed ' + s.name); }); }
    case 'toggle-check': { const c = $('.check', t); c.setAttribute('aria-checked', c.getAttribute('aria-checked') !== 'true'); return; }
    case 'scan': return scanFeedback(t);
    case 'refresh-meta': return refreshSheet(() => toast('Refreshing metadata for ' + CATALOGUE.length + ' titles'));
    case 'notices': return noticesSheet();
    case 'api-key': return apiKeySheet();
    case 'review': return editMetaSheet(null, REVIEW[+t.dataset.i]);
    case 'online-settings': sheets[sheets.length - 1].close(); return go('settings', 'metadata');
    case 'pref-switch': { const on = t.getAttribute('aria-checked') !== 'true'; t.setAttribute('aria-checked', on); if (t.dataset.key in prefs) prefs[t.dataset.key] = on; styleSubPreview(topPage().el); return; }
    case 'pref-select': return selectMenu(t);
  }
});
document.addEventListener('contextmenu', e => {
  const c = e.target.closest('[data-ctx]'); if (!c) return;
  e.preventDefault(); openMenu({x: e.clientX, y: e.clientY}, itemMenuItems(byId(c.dataset.ctx)));
});
function scanFeedback(btn) {
  const html = btn.innerHTML; btn.innerHTML = '<span class="spinner"><i></i><i></i><i></i><i></i><i></i></span>Scanning';
  setTimeout(() => { btn.innerHTML = html; toast('Scan finished: 3 new files, 1 missing'); }, 2200);
}

// ===================== sheet contents =====================
function confirmSheet(title, text, okLabel, ok) {
  const s = openSheet({title, width: 480, body: '<p style="color:var(--ivory-2);line-height:calc(var(--nlh-u) * 1.27)">' + esc(text) + '</p>', foot: '<button class="btn sm ghost" data-close>Cancel</button><button class="btn sm primary" id="okb">' + esc(okLabel) + '</button>'});
  $('#okb', s.el).onclick = () => { s.close(); ok(); };
}
function refreshSheet(ok) {
  confirmSheet('Refresh all metadata?', 'Koma asks again for the details of the films and shows it found online, and gets artwork that is missing or new. What you see now stays until the answers arrive, and your watch history is kept.', 'Refresh', ok);
}
function aboutSheet() {
  openSheet({title: 'About', width: 560, body: '<div style="font:900 72px/1 var(--display);letter-spacing:.04em">KOMA</div><p class="muted" style="margin-top:6px">Version 0.1.0, free software under the MIT licence.</p><p style="margin:16px 0;color:var(--ivory-2);line-height:calc(var(--nlh-u) * 1.27)">Koma never sends usage data anywhere.</p><div class="group" style="margin:0"><div class="about-slint" style="border-top:0"><div class="box">AboutSlint widget<br>(drawn by Slint)</div><span class="muted" style="font-size:14px">Built with Slint, used under the Slint Royalty-free licence.</span></div></div>',
    foot: '<button class="btn sm ghost" data-act="notices">Third-party notices</button><button class="btn sm primary" data-close>Done</button>'});
}
function noticesSheet() {
  const L = [['Slint','Royalty-free 2.0'],['Big Shoulders Display','SIL Open Font License 1.1'],['Instrument Sans','SIL Open Font License 1.1'],['Phosphor Icons','MIT'],['FFmpeg (decoding libraries)','LGPL 2.1 or later'],['SQLite','Public domain']];
  openSheet({title: 'Third-party notices', width: 600, height: 560, body: '<div class="group" style="margin:0">' + L.map(([n, l]) => optRow(n, l, '<i class="ph ph-caret-right muted"></i>')).join('') + '</div><p class="muted" style="font-size:13px;margin-top:14px">Excerpt for the mock-up. The app lists every bundled component and its full licence text.</p>'});
}
function apiKeySheet() {
  openSheet({title: 'Add your key', width: 520, body: '<div class="label">API key</div><label class="field"><i class="ph ph-key"></i><input type="password" value="0000000000000000" aria-label="API key"></label><p class="muted" style="font-size:13px;margin-top:10px">Stored in your system keychain, never in Koma’s settings file.</p>',
    foot: '<button class="btn sm ghost" data-close>Cancel</button><button class="btn sm primary" data-close>Save</button>'});
}
// Shown once, at the first start (UI spec §3).
function onlineSheet() {
  openSheet({title: 'Titles are looked up online', width: 480, body: '<p style="color:var(--ivory-2);line-height:calc(var(--nlh-u) * 1.27)">Koma looks up your films and shows at TMDB and gets more artwork from Fanart.tv. It sends titles, years, catalogue ids and your language, never your files. To stop this, turn on Offline mode in Settings, Metadata.</p>',
    foot: '<button class="btn sm ghost" data-act="online-settings">Open Settings</button><button class="btn sm primary" data-close>OK</button>'});
}
// Shown at start-up when user.db is damaged or missing with backups (UI spec §3).
function restoreSheet() {
  openSheet({title: 'Your Koma data is damaged', width: 480, body: '<p style="color:var(--ivory-2);line-height:calc(var(--nlh-u) * 1.27)">Koma could not read your watch history, sources and settings. You can restore the newest backup, start with empty data, or quit without changing anything.</p>',
    foot: '<button class="btn sm ghost" data-close>Quit</button><button class="btn sm ghost" data-close>Start empty</button><button class="btn sm primary" data-close>Restore backup</button>'});
}
// For a title that needs review there is no current match; any choice settles it.
function editMetaSheet(x, review) {
  const cands = review ? review.ids.map(byId) : [x, ...CATALOGUE.filter(o => o !== x && o.motif === x.motif).slice(0, 2)];
  const name = review ? review.name : (x.file || {}).name || x.title.replace(/ /g, '.') + '.' + x.year + '.mkv';
  openSheet({title: 'Search metadata', width: 680, height: 720, onMount: el => { if (review) $$('.cand', el).forEach((b, i) => b.addEventListener('click', () => reviewed(review, i === 0))); }, body:
    '<div class="label">File</div><p style="margin-bottom:16px;font-size:14px;color:var(--ivory-2)">' + esc(name) + '</p>' +
    '<div style="display:flex;gap:10px"><label class="field" style="flex:1"><i class="ph ph-magnifying-glass"></i><input value="' + esc((review || x).title) + '" aria-label="Search title"></label><button class="select" data-act="pref-select" data-key="mlang" data-opts="Automatic|English|Français|Español">Automatic<i class="ph-bold ph-caret-down"></i></button></div>' +
    '<button class="cand" style="margin-top:14px" data-close><span class="ic" style="width:72px;display:grid;place-items:center;color:var(--dust)"><i class="ph ph-prohibit" style="font-size:28px"></i></span><span><b>None</b><p>Use the details embedded in the file</p></span></button>' +
    cands.map((c, i) => '<button class="cand" data-close>' + artBox(c, 72, 108, {k:'cd'}) + '<span style="min-width:0"><b>' + esc(c.title) + '</b><span class="muted" style="font-size:13px;margin-left:8px">' + c.year + '</span><p>' + esc(c.desc) + '</p></span>' + (i === 0 && !review ? '<i class="ph-fill ph-check-circle ok"></i>' : '') + '</button>').join('')});
}
function editHomeSheet() {
  const draw = el => {
    const avail = Object.keys(ROW_NAMES).filter(k => !homeRows.some(r => r.id === k));
    $('.sheet-b', el).innerHTML = '<div class="label">On Home</div><div class="group" style="margin:0 0 22px" id="erows">' + homeRows.map((r, i) => '<div class="erow" draggable="true" data-i="' + i + '"><button class="pm rem" data-rem="' + i + '" aria-label="Remove ' + ROW_NAMES[r.id] + '"><i class="ph-bold ph-minus"></i></button><b>' + ROW_NAMES[r.id] + '</b><button class="switch" role="switch" aria-checked="' + r.on + '" data-tog="' + i + '" aria-label="Show ' + ROW_NAMES[r.id] + '"></button><i class="ph ph-dots-six-vertical grip" aria-hidden="true"></i></div>').join('') + '</div>' +
      '<div class="label">More rows</div><div class="group" style="margin:0">' + (avail.length ? avail.map(k => '<div class="erow"><button class="pm add" data-add="' + k + '" aria-label="Add ' + ROW_NAMES[k] + '"><i class="ph-bold ph-plus"></i></button><b>' + ROW_NAMES[k] + '</b></div>').join('') : '<div class="erow"><b class="muted">Every row is on Home</b></div>') + '</div>';
  };
  const apply = () => { const h = stack.find(p => p.route === 'home'); if (h) { const y = h.scroll.scrollTop; h.render(); h.scroll.scrollTop = y; } };
  openSheet({title: 'Edit Home', width: 560, height: 720, foot: '<button class="btn sm ghost wide" id="reset">Reset to default</button>', onMount: el => {
    draw(el);
    el.addEventListener('click', e => {
      const b = e.target.closest('[data-rem],[data-tog],[data-add]'); if (b) {
        if (b.dataset.rem) homeRows.splice(+b.dataset.rem, 1);
        if (b.dataset.tog) homeRows[+b.dataset.tog].on = !homeRows[+b.dataset.tog].on;
        if (b.dataset.add) homeRows.push({id: b.dataset.add, on: true});
        draw(el); apply();
      }
      if (e.target.closest('#reset')) { homeRows = ['continue','favourites','recent','genres','unwatched'].map(id => ({id, on: true})); draw(el); apply(); }
    });
    let from = -1;
    el.addEventListener('dragstart', e => { const r = e.target.closest('.erow[data-i]'); if (!r) return; from = +r.dataset.i; r.classList.add('dragging'); });
    el.addEventListener('dragover', e => { if (from >= 0 && e.target.closest('.erow[data-i]')) e.preventDefault(); });
    el.addEventListener('drop', e => { const r = e.target.closest('.erow[data-i]'); if (!r || from < 0) return; e.preventDefault(); const [m] = homeRows.splice(from, 1); homeRows.splice(+r.dataset.i, 0, m); from = -1; draw(el); apply(); });
    el.addEventListener('dragend', () => { from = -1; draw(el); });
  }});
}
function addShareSheet(startAt) {
  const groups = [
    ['On this computer', [['ph-folder-simple','Folder'],['ph-usb','External drive']]],
    ['Network shares', [['ph-hard-drives','SMB (Windows share)'],['ph-hard-drives','NFS'],['ph-globe','WebDAV'],['ph-lock-key','SFTP'],['ph-swap','FTP']]],
    ['Media servers', [['ph-broadcast','Jellyfin'],['ph-broadcast','Emby'],['ph-broadcast','Plex'],['ph-share-network','UPnP / DLNA']]],
    ['Cloud services', [['ph-cloud','WebDAV cloud storage'],['ph-cloud','S3-compatible storage']]],
  ];
  const list = groups.map(([g, rows]) => '<div class="label" style="margin-top:14px">' + g + '</div><div class="group" style="margin:0">' + rows.map(([i, l]) => '<button class="opt" data-kind="' + esc(l) + '"><i class="ph ' + i + ' lead"></i><span class="ot"><b>' + esc(l) + '</b></span><i class="ph ph-caret-right chev"></i></button>').join('') + '</div>').join('');
  const folderForm = () => '<button class="link" data-up style="display:inline-flex;align-items:center;gap:6px;margin-bottom:12px"><i class="ph-bold ph-caret-left"></i>All sources</button><h3 style="font:700 30px var(--display);margin-bottom:18px">Folder</h3>' +
    '<div class="label">Name</div><label class="field"><input id="folder-name" value="Films" aria-label="Name"></label>' +
    '<div class="label" style="margin-top:14px">Path</div><div class="muted" style="font-size:14px;padding:6px 0">/media/Films</div>' +
    '<div style="display:flex;gap:10px;justify-content:flex-end;margin-top:22px"><button class="btn sm ghost" data-up>Cancel</button><button class="btn sm primary" id="add-folder">Add</button></div>';
  const form = kind => kind === 'Folder' ? folderForm() : '<button class="link" data-up style="display:inline-flex;align-items:center;gap:6px;margin-bottom:12px"><i class="ph-bold ph-caret-left"></i>All sources</button><h3 style="font:700 30px var(--display);margin-bottom:18px">' + esc(kind) + '</h3>' +
    '<div class="label">Name</div><label class="field"><input value="Living room NAS" aria-label="Name"></label>' +
    '<div class="label" style="margin-top:14px">Address</div><label class="field"><i class="ph ph-link"></i><input value="smb://nas.local/media" aria-label="Address"></label>' +
    '<div style="display:flex;gap:12px;margin-top:14px"><div style="flex:1"><div class="label">User name</div><label class="field"><i class="ph ph-user"></i><input value="family" aria-label="User name"></label></div><div style="flex:1"><div class="label">Password</div><label class="field"><i class="ph ph-lock"></i><input type="password" value="password" aria-label="Password"></label></div></div>' +
    '<div class="opt" style="padding:16px 0 0;border:0"><span class="ot"><b>Remember password</b><span>Kept in your system keychain</span></span><button class="switch" role="switch" aria-checked="true" data-act="pref-switch" aria-label="Remember password"></button></div>' +
    '<div style="display:flex;gap:10px;justify-content:flex-end;margin-top:22px" id="cbar"><button class="btn sm ghost" data-up>Cancel</button><button class="btn sm primary" id="connect">Connect</button></div>';
  openSheet({width: 920, height: 640, raw: '<div class="two"><div class="left"><div style="display:flex;justify-content:space-between;align-items:center;padding:4px 6px 12px"><b style="font:700 26px var(--display)">Add files</b><button class="x" data-close aria-label="Close"><i class="ph-bold ph-x"></i></button></div>' +
    '<button class="cat"><i class="ph ph-link"></i>From a URL</button><button class="cat"><i class="ph ph-download-simple"></i>Downloads</button><div class="left-h">Saved shares</div>' +
    SOURCES.map(s => '<button class="cat"><i class="ph ' + s.icon + '"></i>' + esc(s.name) + '</button>').join('') + '<button class="cat on"><i class="ph ph-plus"></i>Add a source</button>' +
    '<div class="storage"><span>412 GB available on this computer</span><div class="bar"><i></i></div></div></div>' +
    '<div class="right stack"><div class="lvl" id="lvl"></div></div></div>', onMount: (el, s) => {
      const lvl = $('#lvl', el);
      const show = (html, dir) => {
        lvl.classList.add(dir > 0 ? 'off-r' : 'off-l'); lvl.innerHTML = html; lvl.getBoundingClientRect(); lvl.classList.remove('off-r', 'off-l');
        focusFirst(lvl);
      };
      const home = '<h3 style="font:700 30px var(--display);margin-bottom:4px">Add a source</h3><p class="muted" style="font-size:14px">Koma reads your videos where they are. Nothing is copied.</p>' + list;
      lvl.innerHTML = startAt ? form(startAt) : home;
      lvl.onclick = e => {
        const k = e.target.closest('[data-kind]'); if (k) return show(form(k.dataset.kind), 1);
        if (e.target.closest('[data-up]')) return show(home, -1);
        if (e.target.closest('#add-folder')) {
          const name = ($('#folder-name', el).value || '').trim();
          if (!name) return;
          s.close();
          return toast(name + ' added. Looking for videos.');
        }
        if (e.target.closest('#connect')) {
          $('#cbar', el).innerHTML = '<span class="spinner"><i></i><i></i><i></i><i></i><i></i></span><span class="muted">Connecting to nas.local…</span>';
          setTimeout(() => { s.close(); toast('Living room NAS added. Looking for videos.'); }, Q.has('shot') ? 99999 : 1800);
        }
      };
      if (Q.get('screen') === 'sheet:add-smb-connecting') setTimeout(() => $('#connect', el).click(), 50);
    }});
}
function subsSearchSheet() {
  const R = [['English','The.Lantern.Keeper.2024.2160p','Matches this file',4.8,'12 k'],['English (SDH)','The.Lantern.Keeper.2024.1080p','Same release, different resolution',4.6,'5 k'],['Français','The.Lantern.Keeper.2024','Title and year match',4.1,'2 k'],['Español','Lantern.Keeper.2024','Title match',3.9,'1 k']];
  openSheet({title: 'Get more subtitles', width: 680, glass: true, body: '<div style="display:flex;gap:10px;margin-bottom:12px"><label class="field" style="flex:1"><i class="ph ph-magnifying-glass"></i><input value="The Lantern Keeper 2024" aria-label="Search subtitles"></label><button class="select" data-act="pref-select" data-key="sl" data-opts="Any language|English|Français|Español">Any language<i class="ph-bold ph-caret-down"></i></button></div>' +
    '<div class="group" style="margin:0">' + R.map(([l, n, m, r, d]) => '<div class="opt"><i class="ph ph-subtitles lead"></i><span class="ot"><b>' + l + '</b><span>' + n + ', ' + m + ', rated ' + r + ', ' + d + ' downloads</span></span><button class="btn sm ghost" data-close>Use</button></div>').join('') + '</div>'});
}

// ===================== player =====================
const player = {open: false, item: null, ep: null, sub: 'English', audio: 'English, Dolby Atmos 7.1', speed: 1, vol: .8, muted: false, zoom: 'Normal', ambient: 'Balanced', stats: 'Off', upnextDismissed: false};
const PEL = $('#player'), V = $('#pv'), PV = $('#pvPrev');
const FILE = 'media/views-from-space-1080p.webm';
function openPlayer(id, ep, fileName, trailer) {
  const x = id === 'file' ? null : byId(id);
  player.item = x; player.ep = null; player.upnextDismissed = false;
  if (x && x.kind === 'show') { const [s, e] = ep ? ep.split(':').map(Number) : x.next ? [x.next.s, x.next.e] : [1, 1]; player.ep = episodes(x, s)[e - 1]; }
  $('#pTitle').textContent = trailer ? x.title + ': trailer' : x ? x.title : fileName;
  $('#pSub').textContent = !x ? 'Living room NAS' : player.ep ? 'Season ' + player.ep.s + ', episode ' + player.ep.e + ': ' + player.ep.title : x.year + ', ' + x.genres.join(', ');
  closeMenu(true);
  PEL.classList.remove('basic', 'loading');
  PEL.hidden = false; player.open = true; document.body.classList.add('player-open');
  V.src = FILE; PV.src = FILE; V.muted = true; V.playbackRate = player.speed;
  const t0 = +(Q.get('t') || 0);
  V.currentTime = t0 || (x && inProgress(x) && !trailer ? 3 : 0);
  if (!Q.has('pause')) V.play().catch(() => {});
  PEL.getBoundingClientRect(); PEL.classList.add('in');
  buildChapterMarks(); wake(); ambientLoop();
  setTimeout(() => focusFirst($('.p-bottom', PEL)), ms(460));
}
function closePlayer() {
  if (!player.open) return;
  player.open = false; V.pause(); PEL.classList.remove('in', 'idle'); document.body.classList.remove('player-open', 'player-idle');
  closeDrawer(); $('#upnext').classList.remove('in'); $('#pauseCard').classList.remove('in');
  if (document.fullscreenElement) document.exitFullscreen();
  setTimeout(() => { if (!player.open) PEL.hidden = true; }, ms(460));
  if (stack.length && topPage().route !== 'film' && topPage().route !== 'show') refresh();
}
function buildChapterMarks() {
  const sc = $('#scrub'); $$('.chap', sc).forEach(c => c.remove());
  const d = V.duration || 160.45;
  CHAPTERS.slice(1).forEach(([t]) => { const c = document.createElement('i'); c.className = 'chap'; c.style.left = (t / d * 100) + '%'; c.dataset.t = t; sc.insertBefore(c, $('.knob', sc)); });
}
V.addEventListener('loadedmetadata', buildChapterMarks);
function syncTime() {
  const d = V.duration || 160.45, t = V.currentTime, p = t / d;
  $('#scrub .done').style.width = p * 100 + '%'; $('#scrub .knob').style.left = p * 100 + '%';
  if (V.buffered.length) $('#scrub .buf').style.width = V.buffered.end(V.buffered.length - 1) / d * 100 + '%';
  $$('#scrub .chap').forEach(c => c.classList.toggle('lit', +c.dataset.t <= t));
  $('#tNow').textContent = fmtT(t); $('#tLeft').textContent = '−' + fmtT(d - t);
  const cue = player.sub === 'Off' ? null : CUES.find(([a, b]) => t >= a && t < b);
  const ce = $('#cueText'); ce.textContent = cue ? cue[2] : ''; ce.hidden = !cue; subStyle(ce);
  // Up next: a show's next episode, in the last 15 seconds; ten bulbs count down.
  const un = $('#upnext');
  if (player.item && player.item.kind === 'show' && !player.upnextDismissed && d - t < 22) {
    if (!un.classList.contains('in')) fillUpNext();
    $('#unBulbs').innerHTML = bulbs(10, Math.min(10, Math.ceil((d - t) / 2.2))).replace(/^<span class="bulbs ">|<\/span>$/g, '');
    un.classList.add('in');
  } else un.classList.remove('in');
  if (player.stats !== 'Off') drawStats();
  const cur = [...CHAPTERS].reverse().find(c => c[0] <= t);
  $$('#chapList .chap-row').forEach(r => r.classList.toggle('on', cur && +r.dataset.t === cur[0]));
}
V.addEventListener('timeupdate', syncTime);
V.addEventListener('play', () => { $('#ppIcon').className = 'ph-fill ph-pause'; $('#pp').setAttribute('aria-label', 'Pause'); $('#pauseCard').classList.remove('in'); clearTimeout(player.pauseT); wake(); });
V.addEventListener('pause', () => { $('#ppIcon').className = 'ph-fill ph-play'; $('#pp').setAttribute('aria-label', 'Play'); wake(); clearTimeout(player.pauseT); player.pauseT = setTimeout(showPauseCard, Q.has('shot') ? 0 : 3000); });
V.addEventListener('ended', () => { if (player.item && player.item.kind === 'show' && !player.upnextDismissed) playNext(); });
function showPauseCard() {
  if (!player.open || !V.paused) return;
  const x = player.item; if (!x) return;
  $('#pauseCard').innerHTML = '<div class="k">Paused</div><h2>' + esc(player.ep ? player.ep.title : x.title) + '</h2><p>' + esc(player.ep ? player.ep.desc : x.desc) + '</p><p class="muted" style="font-size:14px">' + fmtT(V.duration - V.currentTime) + ' left, ends at ' + new Date(Date.now() + (V.duration - V.currentTime) * 1000).toTimeString().slice(0, 5) + '</p>';
  $('#pauseCard').classList.add('in');
}
function fillUpNext() {
  const x = player.item, ep = player.ep, eps = episodes(x, ep.s), nx = eps[ep.e] || episodes(x, ep.s + 1)[0];
  if (!nx) { player.upnextDismissed = true; return; }
  $('#unArt').innerHTML = art(x, 150, 84, {k: 'un' + (artSeq++), cx: .4});
  $('#unTitle').textContent = 'S' + nx.s + ' E' + nx.e + ', ' + nx.title;
  player.nextEp = nx;
}
function playNext() { const nx = player.nextEp; if (!nx) return; player.ep = nx; player.upnextDismissed = false; $('#pSub').textContent = 'Season ' + nx.s + ', episode ' + nx.e + ': ' + nx.title; V.currentTime = 0; V.play(); toast('Playing episode ' + nx.e); }
// Wake the controls; hide them after 3 s without input while playing.
function wake() {
  PEL.classList.remove('idle'); document.body.classList.remove('player-idle'); clearTimeout(player.idleT);
  if (!Q.has('shot')) player.idleT = setTimeout(() => { if (player.open && !V.paused && !menu && !sheets.length && !$('#drawer').classList.contains('in')) { PEL.classList.add('idle'); document.body.classList.add('player-idle'); if (PEL.classList.contains('basic') && PEL.contains(document.activeElement)) $('#pp').focus({preventScroll: true}); } }, 3000);
}
PEL.addEventListener('pointermove', wake);
// Ambient light: a 48 x 24 copy of the current frame, scaled up smoothly behind the letterbox.
// (Slint: an Image filled from a small frame the decoder downsamples; image-fit: fill.)
const AMB = $('#amb'), actx = AMB.getContext('2d');
const AMB_LEVEL = {Off: 0, Subtle: .3, Balanced: .5, Vivid: .75, Max: 1};
function ambientLoop() {
  if (!player.open) return;
  AMB.style.opacity = AMB_LEVEL[player.ambient];
  if (player.ambient !== 'Off' && V.readyState >= 2) actx.drawImage(V, 0, 0, 48, 24);
  requestAnimationFrame(ambientLoop);
}
// Scrub preview and chapter thumbnails: a second decoder grabs frames off-screen
// (Slint: thumbnails decoded off the UI thread and handed over as Images).
let pvBusy = false, pvWant = null;
const pctx = $('#prevCanvas').getContext('2d');
function grab(t, draw) {
  let finished = false;
  const finish = () => { if (finished) return; finished = true; draw(); };
  PV.addEventListener('seeked', () => {
    if (PV.requestVideoFrameCallback) PV.requestVideoFrameCallback(finish);
    setTimeout(finish, 400);
  }, {once: true});
  PV.currentTime = t;
}
function previewAt(t) {
  pvWant = t; if (pvBusy) return;
  pvBusy = true;
  grab(t, () => { pctx.drawImage(PV, 0, 0, 256, 128); pvBusy = false; if (pvWant !== null && Math.abs(pvWant - t) > .5) previewAt(pvWant); });
}
const scrub = $('#scrub'), prev = $('#preview');
function scrubPos(e) { const r = scrub.getBoundingClientRect(); return Math.max(0, Math.min(1, (e.clientX - r.left) / r.width)); }
scrub.addEventListener('pointermove', e => {
  const p = scrubPos(e), d = V.duration || 160.45, t = p * d;
  prev.style.left = Math.max(128, Math.min(scrub.clientWidth - 128, p * scrub.clientWidth)) + 'px';
  const ch = [...CHAPTERS].reverse().find(c => c[0] <= t);
  $('#prevT').textContent = fmtT(t); $('#prevC').textContent = ch ? ch[1] : '';
  prev.classList.add('in'); previewAt(t);
  if (scrub.classList.contains('drag')) V.currentTime = t;
});
scrub.addEventListener('pointerleave', () => { if (!scrub.classList.contains('drag')) prev.classList.remove('in'); });
scrub.addEventListener('pointerdown', e => { scrub.setPointerCapture(e.pointerId); scrub.classList.add('drag'); V.currentTime = scrubPos(e) * (V.duration || 160.45); });
scrub.addEventListener('pointerup', () => { scrub.classList.remove('drag'); prev.classList.remove('in'); });
function hudChip(side, html) {
  const c = $('#chip' + side); c.innerHTML = html; c.classList.add('in'); clearTimeout(c._t); c._t = setTimeout(() => c.classList.remove('in'), 700);
}
function seek(d) { V.currentTime = Math.max(0, Math.min(V.duration || 160, V.currentTime + d)); hudChip(d < 0 ? 'L' : 'R', '<i class="ph-bold ph-arrow-' + (d < 0 ? 'counter-' : '') + 'clockwise"></i>' + (d < 0 ? '−' : '+') + Math.abs(d) + ' s'); wake(); }
function setVol(v) {
  player.vol = Math.max(0, Math.min(1, v)); player.muted = player.vol === 0;
  $('#volFill').style.width = player.vol * 100 + '%'; $('#volKnob').style.left = player.vol * 100 + '%';
  $('#volIcon').className = 'ph-fill ph-speaker-' + (player.muted ? 'x' : player.vol < .5 ? 'low' : 'high');
  hudChip('C', '<i class="ph-fill ph-speaker-high"></i>' + bulbs(10, Math.round(player.vol * 10)) + '<span style="width:40px;text-align:right">' + Math.round(player.vol * 100) + '</span>');
}
function chapterJump(dir) {
  const t = V.currentTime, list = CHAPTERS.map(c => c[0]);
  const next = dir > 0 ? list.find(c => c > t + .5) : [...list].reverse().find(c => c < t - 2);
  if (next !== undefined) V.currentTime = next; else if (dir < 0) V.currentTime = 0;
  wake();
}
// Chapters drawer with thumbnails decoded one after another.
let chapQ = [];
function openDrawer() {
  const d = $('#drawer'); d.classList.add('in'); PEL.classList.add('drawer-open'); wake();
  const list = $('#chapList');
  if (!list.children.length) {
    list.innerHTML = CHAPTERS.map(([t, n], i) => '<button class="chap-row" data-t="' + t + '"><canvas width="128" height="64"></canvas><span><b>' + (i + 1) + '. ' + n + '</b><span>' + fmtT(t) + '</span></span></button>').join('');
    chapQ = CHAPTERS.map(c => c[0]); nextChap();
  }
  if (!Q.has('shot')) setTimeout(() => { const on = $('.chap-row.on', list) || $('.chap-row', list); on && on.focus({preventScroll: true}); }, ms(300));
}
// Thumbnails come from the footage between its opening title card and closing logo (0:24–2:18).
function nextChap() { if (!chapQ.length || pvBusy) return; const t = chapQ.shift(); pvBusy = true; grab(Math.min(Math.max(t + 2, 24), 138), () => { const cv = $('#chapList .chap-row[data-t="' + t + '"] canvas'); cv && cv.getContext('2d').drawImage(PV, 0, 0, 128, 64); pvBusy = false; nextChap(); }); }
function closeDrawer() { $('#drawer').classList.remove('in'); PEL.classList.remove('drawer-open'); }
$('#chapList').addEventListener('click', e => { const r = e.target.closest('.chap-row'); if (r) { V.currentTime = +r.dataset.t; V.play(); closeDrawer(); } });
function drawStats() {
  const q = V.getVideoPlaybackQuality ? V.getVideoPlaybackQuality() : {droppedVideoFrames: 0, totalVideoFrames: 0};
  const rows = [['Container','WebM'],['Video','VP9, SDR, 1920 × 960, 23.976 fps, 8-bit'],['Audio','none in this file'],['Position',fmtT(V.currentTime) + ' / ' + fmtT(V.duration || 0)]];
  if (player.stats === 'Full') rows.push(['Display','60 Hz, frame rate matching off'], ['Decoder','Software (mock-up)'], ['Buffer', (V.buffered.length ? (V.buffered.end(V.buffered.length - 1) - V.currentTime).toFixed(1) : '0') + ' s ahead'], ['Dropped', q.droppedVideoFrames + ' of ' + q.totalVideoFrames + ' frames']);
  $('#stats').innerHTML = rows.map(([k, v]) => '<div><b>' + k + '</b>' + v + '</div>').join('');
  $('#stats').hidden = false;
}
const tick = v => ({tick: v});
function gearMenu(anchor) {
  const items = () => [
    {label: 'Subtitles', icon: 'ph-subtitles', hint: player.sub, sub: () => subsItems()},
    {label: 'Audio', icon: 'ph-speaker-high', hint: player.audio.split(',')[0], sub: () => audioItems()},
    {label: 'Playback speed', icon: 'ph-gauge', hint: player.speed === 1 ? 'Normal' : player.speed + '×', sub: () => [2, 1.75, 1.5, 1.25, 1, .75, .5, .25].map(s => ({label: s === 1 ? 'Normal' : s + '×', tick: player.speed === s, act: () => { player.speed = s; V.playbackRate = s; }}))},
    {label: 'Volume boost', icon: 'ph-speaker-simple-high', hint: 'Off', sub: () => ['+300%', '+200%', '+150%', '+100%', '+50%', 'Off'].map(v => ({label: v, tick: v === 'Off', act: () => toast('Volume boost ' + v)}))},
    {label: 'Ambient light', icon: 'ph-sun-dim', hint: player.ambient, sub: () => Object.keys(AMB_LEVEL).map(v => ({label: v, tick: player.ambient === v, act: () => { player.ambient = v; }}))},
    {label: 'Playback stats', icon: 'ph-chart-bar', hint: player.stats, sub: () => ['Off', 'Compact', 'Full'].map(v => ({label: v, tick: player.stats === v, act: () => { player.stats = v; $('#stats').hidden = v === 'Off'; if (v !== 'Off') drawStats(); }}))},
    {sep: true},
    {label: 'Advanced options…', icon: 'ph-sliders-horizontal', act: () => advSheet('Video')},
  ];
  openMenu(anchor, items(), {alignRight: true});
}
function subsItems() { return ['Off', 'English', 'English (SDH)', 'Français', 'Español'].map(s => ({label: s, tick: player.sub === s, act: () => { player.sub = s; syncTime(); }})).concat([{sep: true}, {label: 'Get more…', icon: 'ph-magnifying-glass', act: () => subsSearchSheet()}]); }
function audioItems() { return ['English, Dolby Atmos 7.1', 'English, commentary, stereo', 'Français, 5.1'].map(s => ({label: s, tick: player.audio === s, act: () => { player.audio = s; }})); }
function advSheet(section) {
  const chips = (key, opts, cur, fn) => '<div class="adv-opt" data-k="' + key + '">' + opts.map(o => '<button class="' + (o === cur ? 'on' : '') + '" data-v="' + esc(o) + '">' + esc(o) + '</button>').join('') + '</div>';
  const P = {
    Video: () => '<div class="label">Zoom</div>' + chips('zoom', ['Normal', 'Crop', 'Stretch'], player.zoom) + '<div class="label">Aspect ratio</div>' + chips('ar', ['Auto', '4:3', '16:10', '16:9', '1.85:1', '2.00:1', '2.35:1', '2.39:1', '2.40:1'], 'Auto') +
      '<div class="label">Vertical shift</div>' + chips('vs', ['Top', 'None', 'Bottom'], 'None') + '<div class="label">Playback speed</div><div style="display:flex;align-items:center;gap:14px;margin:6px 0 18px"><button class="x" data-spd="-0.25" aria-label="Slower"><i class="ph-bold ph-minus"></i></button><div class="slider" id="spdS"><div class="rail"></div><div class="fill" style="width:' + ((player.speed - .25) / 1.75 * 100) + '%"></div><div class="knob" style="left:' + ((player.speed - .25) / 1.75 * 100) + '%"></div></div><button class="x" data-spd="0.25" aria-label="Faster"><i class="ph-bold ph-plus"></i></button><b id="spdV" style="width:56px;text-align:right">' + player.speed + '×</b></div>' +
      '<div class="label">Upscaling</div>' + chips('up', ['Auto', 'Max', 'High (4K)', 'Normal (HD)', 'Off'], 'Auto') + '<div class="label">Ambient light</div>' + chips('amb', Object.keys(AMB_LEVEL), player.ambient) + '<div class="label">Playback stats</div>' + chips('stats', ['Off', 'Compact', 'Full'], player.stats),
    Audio: () => '<div class="label">Track</div><div class="group" style="margin:0 0 18px">' + audioItems().map(a => '<button class="opt" data-aud="' + esc(a.label) + '"><span class="ot"><b>' + esc(a.label) + '</b></span>' + (a.tick ? '<i class="ph-bold ph-check" style="color:var(--brass)"></i>' : '') + '</button>').join('') + '</div><div class="label">Volume boost</div>' + chips('boost', ['Off', '+50%', '+100%', '+200%', '+300%'], 'Off') +
      '<div class="label">Audio delay</div><div style="display:flex;align-items:center;gap:14px"><button class="x" aria-label="Earlier"><i class="ph-bold ph-minus"></i></button><div class="slider"><div class="rail"></div><div class="fill" style="width:50%"></div><div class="knob" style="left:50%"></div></div><button class="x" aria-label="Later"><i class="ph-bold ph-plus"></i></button><b style="width:70px;text-align:right">0 ms</b></div>',
    Subtitles: () => '<div class="label">Track</div><div class="group" style="margin:0 0 18px">' + subsItems().filter(s => s.label && !s.icon).map(s => '<button class="opt" data-sub="' + esc(s.label) + '"><span class="ot"><b>' + esc(s.label) + '</b></span>' + (s.tick ? '<i class="ph-bold ph-check" style="color:var(--brass)"></i>' : '') + '</button>').join('') + '</div><button class="btn sm ghost" data-gm><i class="ph ph-magnifying-glass"></i>Get more…</button>' +
      '<div class="label" style="margin-top:18px">Size</div>' + chips('ssize', ['Small', 'Medium', 'Large'], prefs.subSize) + '<div class="label">Colour</div>' + chips('scol', ['White', 'Yellow'], prefs.subColour) + '<div class="label">Subtitle delay</div><div style="display:flex;align-items:center;gap:14px"><button class="x" aria-label="Earlier"><i class="ph-bold ph-minus"></i></button><div class="slider"><div class="rail"></div><div class="fill" style="width:50%"></div><div class="knob" style="left:50%"></div></div><button class="x" aria-label="Later"><i class="ph-bold ph-plus"></i></button><b style="width:70px;text-align:right">0 ms</b></div>',
  };
  const s = openSheet({width: 860, height: 600, glass: true, raw: '<div class="two"><div class="left"><div style="display:flex;justify-content:space-between;align-items:center;padding:4px 6px 12px"><b style="font:700 26px var(--display)">Options</b><button class="x" data-close aria-label="Close"><i class="ph-bold ph-x"></i></button></div>' + Object.keys(P).map(k => '<button class="cat" data-sec="' + k + '"><i class="ph ' + ({Video: 'ph-monitor-play', Audio: 'ph-speaker-high', Subtitles: 'ph-subtitles'})[k] + '"></i>' + k + '</button>').join('') + '</div><div class="right" id="advR"></div></div>', onMount: el => {
    const draw = sec => { section = sec; $$('[data-sec]', el).forEach(b => b.classList.toggle('on', b.dataset.sec === sec)); $('#advR', el).innerHTML = '<h3 style="font:700 30px var(--display);margin-bottom:14px">' + sec + '</h3>' + P[sec](); };
    draw(section);
    el.addEventListener('click', e => {
      const sec = e.target.closest('[data-sec]'); if (sec) return draw(sec.dataset.sec);
      const c = e.target.closest('.adv-opt button');
      if (c) { const k = c.parentNode.dataset.k, v = c.dataset.v;
        if (k === 'zoom') { player.zoom = v; V.style.objectFit = {Normal: 'contain', Crop: 'cover', Stretch: 'fill'}[v]; }
        if (k === 'amb') player.ambient = v;
        if (k === 'stats') { player.stats = v; $('#stats').hidden = v === 'Off'; if (v !== 'Off') drawStats(); }
        if (k === 'ssize') prefs.subSize = v; if (k === 'scol') prefs.subColour = v;
        $$('button', c.parentNode).forEach(b => b.classList.toggle('on', b === c)); syncTime(); }
      const sp = e.target.closest('[data-spd]'); if (sp) { player.speed = Math.max(.25, Math.min(2, player.speed + +sp.dataset.spd)); V.playbackRate = player.speed; draw('Video'); }
      const a = e.target.closest('[data-aud]'); if (a) { player.audio = a.dataset.aud; draw('Audio'); }
      const sb = e.target.closest('[data-sub]'); if (sb) { player.sub = sb.dataset.sub; draw('Subtitles'); syncTime(); }
      if (e.target.closest('[data-gm]')) subsSearchSheet();
    });
  }});
  return s;
}
function togglePip(on) {
  player.pip = on;
  $('#pipPh').hidden = !on; $('#pipWin').hidden = !on;
  if (on) { const w = $('#pipV'); w.src = FILE; w.muted = true; w.currentTime = V.currentTime; w.play().catch(() => {}); V.pause(); }
  else { const w = $('#pipV'); V.currentTime = w.currentTime; w.pause(); V.play(); }
}
function toggleFull() { if (document.fullscreenElement) document.exitFullscreen(); else document.documentElement.requestFullscreen().catch(() => {}); }
document.addEventListener('fullscreenchange', () => { $('#fsIcon').className = 'ph ' + (document.fullscreenElement ? 'ph-corners-in' : 'ph-corners-out'); document.body.classList.toggle('fullscreen', !!document.fullscreenElement); });
PEL.addEventListener('click', e => {
  const b = e.target.closest('[data-p]'); 
  if (!b) {
    // The top 68 px are the title bar (the app moves the window there): a click does nothing.
    const onPicture = e.clientY - PEL.getBoundingClientRect().top >= 68 &&
      (e.target === V || e.target.classList.contains('p-ui') || e.target.classList.contains('p-shade'));
    // A click on the picture closes the chapters panel first; otherwise it plays or pauses.
    if (onPicture && $('#drawer').classList.contains('in')) closeDrawer();
    else if (onPicture) V.paused ? V.play() : V.pause();
    return;
  }
  const a = b.dataset.p;
  if (a === 'close') closePlayer();
  if (a === 'pp') V.paused ? V.play() : V.pause();
  if (a === 'back10') seek(-prefs.skip); if (a === 'fwd10') seek(prefs.skip);
  if (a === 'prev') chapterJump(-1); if (a === 'next') chapterJump(1);
  if (a === 'mute') setVol(player.muted ? .8 : 0);
  if (a === 'subs') openMenu(b, subsItems(), {alignRight: true, title: 'Subtitles'});
  if (a === 'audio') openMenu(b, audioItems(), {alignRight: true, title: 'Audio'});
  if (a === 'gear') gearMenu(b);
  if (a === 'chapters') $('#drawer').classList.contains('in') ? closeDrawer() : openDrawer();
  if (a === 'chapters-close') { closeDrawer(); $('[data-p=chapters]').focus({preventScroll: true}); }
  if (a === 'pip') togglePip(true);
  if (a === 'unpip') togglePip(false);
  if (a === 'full') toggleFull();
  if (a === 'un-play') playNext();
  if (a === 'un-cancel') { player.upnextDismissed = true; $('#upnext').classList.remove('in'); }
});
// volume slider drag
(() => { const s = $('#volS'); const set = e => { const r = s.getBoundingClientRect(); setVol((e.clientX - r.left) / r.width); };
  s.addEventListener('pointerdown', e => { s.setPointerCapture(e.pointerId); set(e); s.onpointermove = set; });
  s.addEventListener('pointerup', () => { s.onpointermove = null; }); })();

// ===================== keyboard =====================
document.addEventListener('keydown', e => {
  const inInput = e.target.tagName === 'INPUT';
  // A held Back goes back once from the player; a held Space or K acts once (UI spec 2.9).
  if (!e.repeat) player.keyOnPlayer = player.open;
  const heldBack = e.repeat && (player.open || player.keyOnPlayer);
  if (e.key === 'Escape') {
    e.preventDefault();
    if (heldBack) return;
    if (menu) { if (!menu.back()) closeMenu(); return; }
    if (sheets.length) return sheets[sheets.length - 1].close();
    if (player.open && $('#drawer').classList.contains('in')) return closeDrawer();
    if (player.open) return closePlayer();
    return back();
  }
  if (menu && ['ArrowUp', 'ArrowDown'].includes(e.key)) {
    e.preventDefault(); const items = $$('.mi', menu.el), i = items.indexOf(document.activeElement);
    const n = items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]; n && n.focus(); return;
  }
  if (menu && e.key === 'ArrowLeft') { e.preventDefault(); menu.back(); return; }
  if (menu && e.key === 'ArrowRight') { const a = document.activeElement; if (a && a.querySelector('.ph-caret-right')) { e.preventDefault(); a.click(); } return; }
  if (player.open && !sheets.length && !menu) {
    wake();
    const k = e.key.toLowerCase();
    // The player of phase 1 has only play/pause and skip; ↑ and ↓ move the focus (UI spec 2.9).
    const basic = PEL.classList.contains('basic');
    if (basic && e.key === 'Backspace') { e.preventDefault(); if (!heldBack) closePlayer(); return; }
    if (e.key === ' ' || k === 'k') { e.preventDefault(); if (!e.repeat) V.paused ? V.play() : V.pause(); return; }
    if (e.key === 'ArrowLeft' && !$('#drawer').classList.contains('in')) { e.preventDefault(); return seek(-prefs.skip); }
    if (e.key === 'ArrowRight' && !$('#drawer').classList.contains('in')) { e.preventDefault(); return seek(prefs.skip); }
    if (!basic) {
      if (e.key === 'ArrowUp' && !$('#drawer').classList.contains('in')) { e.preventDefault(); return setVol(player.vol + .1); }
      if (e.key === 'ArrowDown' && !$('#drawer').classList.contains('in')) { e.preventDefault(); return setVol(player.vol - .1); }
      if (k === 'f') return toggleFull();
      if (k === 'm') return setVol(player.muted ? .8 : 0);
      if (k === 'c') return openMenu($('[data-p=subs]'), subsItems(), {alignRight: true});
      if (k === 'i') { player.stats = player.stats === 'Off' ? 'Compact' : player.stats === 'Compact' ? 'Full' : 'Off'; $('#stats').hidden = player.stats === 'Off'; if (player.stats !== 'Off') drawStats(); return; }
    }
  }
  if (['ArrowUp', 'ArrowDown', 'ArrowLeft', 'ArrowRight'].includes(e.key)) {
    if (inInput && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) return;
    e.preventDefault(); spatial(e.key); return;
  }
  if (inInput) return;
  if (e.key === '/' && !player.open) { e.preventDefault(); go('search'); return; }
  if (e.key === 'Backspace' && !player.open) { if (!heldBack) back(); return; }
  if ((e.key === 'ContextMenu' || (e.shiftKey && e.key === 'F10'))) {
    const c = document.activeElement && document.activeElement.closest('[data-ctx]');
    if (c) { e.preventDefault(); const r = c.getBoundingClientRect(); openMenu({x: r.left + 20, y: r.top + 40}, itemMenuItems(byId(c.dataset.ctx))); }
  }
  if (e.ctrlKey && e.key === ',') { e.preventDefault(); go('settings', 'general'); }
});

// ===================== mock-only panel =====================
const MOCK = [
  ['Screens', [['Splash', 'splash'], ['Home', 'home'], ['Home, empty library', 'home-empty'], ['Films (grid)', 'films'], ['Films (list)', 'films-list'], ['Films, looking', 'films-looking'], ['Films, empty library', 'films-empty'], ['Films, no matches', 'films-no-match'], ['Shows', 'shows'], ['Shows, looking', 'shows-looking'], ['Shows, empty library', 'shows-empty'], ['Shows, no matches', 'shows-no-match'], ['Files', 'files'], ['Folder', 'folder:nas'], ['Folder, no picture sizes yet', 'folder-no-sizes:nas'], ['Folder, checked every hour', 'folder:local'], ['Folder, deep down', 'folder:nas/Films/Noir/Restored/1950s'], ['Folder, not looked at yet', 'folder:new'], ['Folder, no answer from the disk', 'folder:nas/Camera card'], ['Drive not connected', 'folder:travel'], ['No files found', 'folder:films'], ['Empty folder', 'folder:nas/Home video'], ['Files, every status', 'files:states'], ['Files, no source', 'files:none'], ['Library', 'library'], ['Titles that need review', 'review'], ['Search', 'search'], ['Search results', 'search:lan'], ['No results', 'search:zzz'], ['Film detail', 'film:lantern'], ['Show detail', 'show:static'], ['Settings', 'settings:appearance'], ['Settings, subtitles', 'settings:subtitles']]],
  ['Player', [['Player', 'player:lantern'], ['Player, phase 1', 'player-basic'], ['Player, phase 1, loading', 'player-basic-loading'], ['Player, phase 1, error', 'player-basic-error'], ['Paused', 'player-paused'], ['Gear menu', 'player-menu'], ['Advanced options', 'player-adv'], ['Chapters', 'player-chapters'], ['Playback stats', 'player-stats'], ['Up next', 'player-upnext'], ['Picture in picture', 'player-pip']]],
  ['Sheets and menus', [['Add files', 'sheet:add-share'], ['Add an SMB share', 'sheet:add-smb'], ['Connecting', 'sheet:add-smb-connecting'], ['Edit Home', 'sheet:edit-home'], ['Search metadata', 'sheet:edit-meta'], ['Confirm', 'sheet:confirm'], ['First start notice', 'sheet:online'], ['Database recovery', 'sheet:restore'], ['About Koma', 'sheet:about'], ['Get more subtitles', 'sheet:subs'], ['App menu', 'menu:app'], ['Sort and filter', 'menu:sort'], ['Card context menu', 'menu:ctx'], ['Season picker', 'menu:season'], ['Toast', 'toast']]],
];
function syncMock() { $$('#mock [data-pref]').forEach(b => b.classList.toggle('on', ({bg: prefs.bg, m: prefs.reduced ? 'reduced' : 'full', os})[b.dataset.pref] === b.dataset.v)); }
function buildMock() {
  const m = $('#mock');
  m.innerHTML = '<button id="mockBtn">Mock-up</button><div class="mp" hidden>' +
    '<h6>Page colour</h6><div class="pair"><button data-pref="bg" data-v="app">App colour</button><button data-pref="bg" data-v="art">From artwork</button></div>' +
    '<h6>Motion</h6><div class="pair"><button data-pref="m" data-v="full">Full</button><button data-pref="m" data-v="reduced">Reduced</button></div>' +
    '<h6>Window buttons</h6><div class="pair"><button data-pref="os" data-v="windows">Windows</button><button data-pref="os" data-v="linux">Linux</button><button data-pref="os" data-v="macos">macOS</button></div>' +
    MOCK.map(([h, list]) => '<h6>' + h + '</h6>' + list.map(([l, k]) => '<button data-scr="' + k + '">' + l + '</button>').join('')).join('') + '</div>';
  $('#mockBtn').onclick = () => { $('.mp', m).hidden = !$('.mp', m).hidden; };
  m.addEventListener('click', e => {
    const p = e.target.closest('[data-pref]'); if (p) { if (p.dataset.pref === 'bg') { prefs.bg = p.dataset.v; setRoom(currentRoom); } else if (p.dataset.pref === 'os') { os = p.dataset.v; renderChrome(); } else { prefs.reduced = p.dataset.v === 'reduced'; applyPrefs(); } syncMock(); if (topPage().route === 'settings') topPage().redraw(); return; }
    const s = e.target.closest('[data-scr]'); if (s) { location.search = '?screen=' + encodeURIComponent(s.dataset.scr) + (prefs.bg === 'app' ? '&bg=app' : '') + (prefs.reduced ? '&reduced' : '') + '&os=' + os; }
  });
  syncMock();
}

// ===================== boot =====================
function splash(done) {
  const sp = $('#splash'); sp.hidden = false;
  const bs = $$('.bulbs i', sp);
  bs.forEach((b, i) => setTimeout(() => b.classList.add('lit'), 150 + i * 70));
  if (Q.get('screen') === 'splash') { bs.forEach(b => b.classList.add('lit')); return; }
  setTimeout(() => { sp.classList.add('out'); done && done(); setTimeout(() => sp.hidden = true, 450); }, 150 + bs.length * 70 + 350);
}
function runScreen(s) {
  const [k, ...r] = s.split(':'); const arg = r.join(':');
  const after = (fn, t = 80) => setTimeout(fn, t);
  switch (k) {
    case 'home': return tab('home');
    case 'home-empty': prefs.empty = true; return tab('home');
    case 'films': return tab('films');
    case 'films-list': libState.films.view = 'list'; return tab('films');
    case 'films-looking': prefs.looking = true; return tab('films');
    case 'films-empty': prefs.empty = true; return tab('films');
    case 'films-no-match': libState.films = {...libState.films, show: 'unwatched', genre: 'Western'}; return tab('films');
    case 'shows': return tab('shows');
    case 'shows-looking': prefs.looking = true; return tab('shows');
    case 'shows-empty': prefs.empty = true; return tab('shows');
    case 'shows-no-match': libState.shows = {...libState.shows, show: 'unwatched', genre: 'Mystery'}; return tab('shows');
    case 'files': return tab('files', arg);
    case 'folder': tab('files'); return go('folder', arg);
    case 'folder-no-sizes': prefs.noVideoSizes = true; tab('files'); return go('folder', arg);
    case 'library': tab('home'); return go('library');
    case 'review': tab('home'); go('library'); return go('review');
    case 'search': tab('home'); go('search'); if (arg) after(() => topPage().runSearch(arg)); return;
    case 'film': tab('films'); return go('film', arg);
    case 'show': tab('shows'); return go('show', arg);
    case 'settings': tab('home'); return go('settings', arg || 'general');
    case 'player': tab('home'); return openPlayer(arg || 'lantern');
    case 'player-basic': tab('home'); openPlayer('lantern'); PEL.classList.add('basic'); return after(() => $('#pp').focus({preventScroll: true}), 600);
    case 'player-basic-loading': tab('home'); openPlayer('lantern'); PEL.classList.add('basic', 'loading'); return after(() => V.pause(), 300);
    case 'player-basic-error': tab('home'); return after(() => toast('This video cannot be played'), 300);
    case 'player-paused': tab('home'); openPlayer('lantern'); return after(() => { V.pause(); }, 300);
    case 'player-menu': tab('home'); openPlayer('lantern'); return after(() => gearMenu($('[data-p=gear]')), 600);
    case 'player-adv': tab('home'); openPlayer('lantern'); return after(() => advSheet('Video'), 600);
    case 'player-chapters': tab('home'); openPlayer('lantern'); return after(openDrawer, 600);
    case 'player-stats': tab('home'); player.stats = 'Full'; openPlayer('lantern'); return;
    case 'player-upnext': tab('home'); openPlayer('static'); return after(() => { V.currentTime = (V.duration || 160.45) - 19; syncTime(); }, 700);
    case 'player-pip': tab('home'); openPlayer('lantern'); return after(() => togglePip(true), 600);
    case 'sheet': if (arg === 'online') prefs.empty = true; tab('home');
      return after(() => ({'add-share': () => addShareSheet(), 'add-smb': () => addShareSheet('SMB (Windows share)'), 'add-smb-connecting': () => addShareSheet('SMB (Windows share)'), 'edit-home': editHomeSheet, 'edit-meta': () => editMetaSheet(byId('lantern')), confirm: () => refreshSheet(() => {}), online: onlineSheet, restore: restoreSheet, about: aboutSheet, subs: subsSearchSheet})[arg](), 300);
    case 'menu': {
      if (arg === 'app') { tab('home'); return after(() => appMenu($('[data-act=app-menu]')), 300); }
      if (arg === 'sort') { tab('films'); return after(() => sortMenu($('[data-act=sort-menu]', topPage().el), 'films'), 300); }
      if (arg === 'ctx') { tab('home'); return after(() => { const c = $('.still', topPage().el); const r = c.getBoundingClientRect(); topPage().scroll.scrollTop = 520; setTimeout(() => { const r2 = c.getBoundingClientRect(); openMenu({x: r2.left + 120, y: r2.top + 60}, itemMenuItems(byId(c.dataset.ctx))); }, 100); }, 300); }
      if (arg === 'season') { tab('shows'); go('show', 'static'); return after(() => { topPage().scroll.scrollTop = 560; setTimeout(() => seasonMenu($('[data-act=season-menu]', topPage().el), byId('static'), 2), 100); }, 400); }
      return;
    }
    case 'toast': tab('home'); return after(() => toast('Marked as watched', () => {}), 300);
  }
}
topbar.addEventListener('click', e => { const b = e.target.closest('#backBtn'); if (b) back(); });
if (Q.has('shot')) document.body.classList.add('shot');
applyPrefs();
renderChrome();
buildMock();
const scr = Q.get('screen');
if (scr && scr !== 'splash') { $('#splash').hidden = true; runScreen(scr); }
else { tab('home'); splash(); }

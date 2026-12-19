/* RedCast Studio - interactive design lab. Vanilla JS, no build. Synthetic scene only: no camera frames. */
(() => {
const $ = (s, r = document) => r.querySelector(s);
const $$ = (s, r = document) => [...r.querySelectorAll(s)];
const clamp = (v, a, b) => Math.max(a, Math.min(b, v));
const ICON = {
  chev: '<path d="M6 9l6 6 6-6"/>', plus: '<path d="M12 5v14M5 12h14"/>', gear: '<circle cx="12" cy="12" r="3"/><path d="M19.4 15a1.7 1.7 0 0 0 .3 1.8l.1.1a2 2 0 1 1-2.8 2.8l-.1-.1a1.7 1.7 0 0 0-1.8-.3 1.7 1.7 0 0 0-1 1.5V21a2 2 0 1 1-4 0v-.1a1.7 1.7 0 0 0-1.1-1.5 1.7 1.7 0 0 0-1.8.3l-.1.1a2 2 0 1 1-2.8-2.8l.1-.1a1.7 1.7 0 0 0 .3-1.8 1.7 1.7 0 0 0-1.5-1H3a2 2 0 1 1 0-4h.1a1.7 1.7 0 0 0 1.5-1.1 1.7 1.7 0 0 0-.3-1.8l-.1-.1a2 2 0 1 1 2.8-2.8l.1.1a1.7 1.7 0 0 0 1.8.3H9a1.7 1.7 0 0 0 1-1.5V3a2 2 0 1 1 4 0v.1a1.7 1.7 0 0 0 1 1.5 1.7 1.7 0 0 0 1.8-.3l.1-.1a2 2 0 1 1 2.8 2.8l-.1.1a1.7 1.7 0 0 0-.3 1.8V9a1.7 1.7 0 0 0 1.5 1H21a2 2 0 1 1 0 4h-.1a1.7 1.7 0 0 0-1.5 1z"/>',
  info: '<circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 8h.01"/>', check: '<path d="M5 12.5l4.2 4.2L19 7"/>', x: '<path d="M6 6l12 12M18 6L6 18"/>',
  split: '<rect x="3" y="5" width="18" height="14" rx="2"/><path d="M12 5v14"/>', gpu: '<rect x="3" y="7" width="18" height="10" rx="2"/><path d="M7 21v-4M17 21v-4M8 7V4M16 7V4"/>',
  cam: '<path d="M4 8h3l1.5-2h7L17 8h3v11H4z"/><circle cx="12" cy="13" r="3.5"/>', phone: '<rect x="7" y="2.5" width="10" height="19" rx="2.2"/><path d="M11 18.5h2"/>',
  warn: '<path d="M12 4l9 16H3z"/><path d="M12 10v4M12 17h.01"/>', mirror: '<path d="M12 3v18M8 7L3 12l5 5zM16 7l5 5-5 5z"/>', full: '<path d="M4 9V4h5M20 9V4h-5M4 15v5h5M20 15v5h-5"/>',
  grid: '<rect x="4" y="4" width="16" height="16" rx="2"/><path d="M9.3 4v16M14.7 4v16M4 9.3h16M4 14.7h16"/>', ebg: '<rect x="3" y="4" width="18" height="16" rx="2" stroke-dasharray="2 2.4"/><circle cx="12" cy="10" r="2.6"/><path d="M6.8 19c.6-3 2.7-4.6 5.2-4.6s4.6 1.6 5.2 4.6"/>',
  elens: '<circle cx="12" cy="12" r="8.5"/><circle cx="12" cy="12" r="4.6"/><circle cx="12" cy="12" r="1.2"/>',
  eframe: '<path d="M4 9V5h4M20 9V5h-4M4 15v4h4M20 15v4h-4"/><circle cx="12" cy="12" r="2.4"/>',
  eeye: '<path d="M2.5 12s3.6-6.5 9.5-6.5S21.5 12 21.5 12s-3.6 6.5-9.5 6.5S2.5 12 2.5 12z"/><circle cx="12" cy="12" r="3"/>',
  erelight: '<path d="M9 18h6M10 21h4M12 3a6 6 0 0 0-3.5 10.9c.6.5 1 1.2 1 2V16h5v-.1c0-.8.4-1.5 1-2A6 6 0 0 0 12 3z"/>',
  ebeauty: '<path d="M11 3l1.9 5.1L18 10l-5.1 1.9L11 17l-1.9-5.1L4 10l5.1-1.9z"/><path d="M19 15l.8 2.2L22 18l-2.2.8L19 21l-.8-2.2L16 18l2.2-.8z"/>',
  enoise: '<path d="M3 12h2M7 8v8M11 5v14M15 8v8M19 10v4"/>',
  efx: '<path d="M4 7h10M18 7h2M4 17h2M10 17h10"/><circle cx="16" cy="7" r="2"/><circle cx="8" cy="17" r="2"/>',
  mic: '<rect x="9" y="3" width="6" height="11" rx="3"/><path d="M5 11a7 7 0 0 0 14 0M12 18v3"/>', refresh: '<path d="M20 11a8 8 0 1 0-1.6 5.1M20 4v7h-7"/>',
};
const ic = (n, c = '') => `<svg class="i ${c}" viewBox="0 0 24 24" aria-hidden="true">${ICON[n] || ''}</svg>`;

/* ---------------- state ---------------- */
const SKINS = {
  safelight: { name: 'Safelight', tag: 'Assigned by the roll', notes: {
    thesis: 'A darkroom, not a dashboard. The only light is a safelight: warm red-brown grounds, one vermilion accent, and the picture develops out of the dark when it appears.',
    sig: 'The preview develops (red monochrome to full colour) when it appears or an engine becomes ready. Sliders carry an exposure scale with a mark at zero. Engine preparation is "developing plates".',
    palette: 'Ground #0e0706, panel #160b09, accent vermilion #ff6a3d, live #ff3342. Type: Bricolage Grotesque for display, Geist for UI, Geist Mono for numbers.',
    risk: 'Red-tinted greys can make a red "live" or error state harder to read: state colours stay separate (green, amber, and a brighter red with a pulsing dot).' } },
  prime: { name: 'Prime', tag: 'Impeccable’s pick', notes: {
    thesis: 'A prime lens on a camera body: matte black anodising, silver engraving, one red index dot. It is the direct visual answer to the lens-correction feature.',
    sig: 'Every slider is an engraved lens ring: ticked scale, red triangular index. Segments click like detents. The Go Live button is a knurled ring with a red centre.',
    palette: 'Ground #09090a, engraved silver text, accent Leica-style red #e8392c. Type: Barlow Condensed engraved caps for labels and numerals, Barlow for body.',
    risk: 'Familiar to photographers, a little austere for casual streamers. Condensed caps cost some width in pt-BR.' } },
  signal: { name: 'Signal Line', tag: 'Challenger (transit map), competitive', notes: {
    thesis: 'The processing pipeline is a metro line: Source, Lens, Matting, Background, Output, with audio joining at the interchange. You see where time is spent and what is down at a glance.',
    sig: 'A live line strip under the top bar. Stations show per-stage milliseconds and state (open, arriving, delayed, suspended); clicking a station opens its settings.',
    palette: 'Midnight-blue enamel #060f1f, porcelain white, scarlet (video), cobalt (audio), amber (lens), green (face). Type: Hanken Grotesk, Geist Mono for readouts.',
    risk: 'Uses vertical space for the strip; needs a collapsed form under 700 px height. Line colours must not be the only status carrier (labels and shapes back them up).' } },
  canon: { name: 'Canon', tag: 'Chosen: the standard, with physical controls', notes: {
    thesis: 'What an expert already expects from a webcam-effects tool, in the language of a camera viewfinder: flat graphite panels, solid white value labels, corner brackets, tick rulers, a ring record button. One red accent.',
    sig: 'Hairline-outlined rectangles with 2-4 px softening, status as plain text, depth only as a whisper on buttons. Sliders are exposure-style scales (index marker above, ticks, numbers below). The picture sits in viewfinder brackets with an optional thirds grid. Help appears after a short pause and says what really changes.',
    palette: 'Graphite #0e0f11 to #2a2d32, red #e5484d. Type: Geist, Geist Mono for numbers.',
    risk: 'Flat white labels are loud next to the picture; keep them small. Rulers need a larger hit area than their drawn height.' } },
};
const STATES = { ready: 'Normal', preparing: 'Engines preparing', reconnecting: 'Engine reconnecting', phone: 'Phone dropped', cpu: 'CPU mode (no GPU)', nocam: 'No camera' };
const LENS_PRESETS = {
  off: { label: 'Off', sub: 'No correction', v: { dist: 0, zoom: 100, vig: 0, sharp: 0 } },
  webcam: { label: 'Webcam wide-angle fix', sub: 'Mild barrel correction, light sharpen', v: { dist: 45, zoom: 100, vig: -20, sharp: 25 } },
  phone: { label: 'Phone ultra-wide fix', sub: 'Strong barrel correction', v: { dist: 85, zoom: 105, vig: -30, sharp: 30 } },
  portrait: { label: 'DSLR portrait (85 mm crop)', sub: 'Flatter perspective, soft vignette', v: { dist: 50, zoom: 145, vig: 20, sharp: 30 } },
  custom: { label: 'Custom', sub: 'Your own values', v: null },
};
const S = {
  skin: 'canon', tab: 'effects', live: true, compare: false, grid: false, split: 0.5, mirror: true, state: 'ready',
  cam: 'c922', size: '720p30', popup: null, dialog: null, toast: null, notes: false, reduced: false,
  bgOn: true, mode: 'blur', blur: 70, soft: 9, dim: 0, quality: 'quality', precision: 'fp16',
  tiles: { frame: false, eye: false, relight: false, beauty: false },
  lens: { on: true, preset: 'webcam', dist: 45, zoom: 100, vig: -20, sharp: 25 },
  audio: { mic: 'fifine', noise: true, amt: 100, engine: 'auto', fx: false, fxPreset: 'Studio' },
  prep: { done: 7, total: 12, bg: false }, phone: { step: 1, app: 0, ip: '192.168.1.50', name: 'My phone', test: 'idle', msg: '' },
  fps: 29.7, lat: 38, gpu: 41, cpu: 96,
};
const CAMS = [
  { id: 'c922', name: 'Logitech C922', kind: 'USB', sub: '1280×720 · up to 30 fps', icon: 'cam' },
  { id: 'phone', name: 'Pixel 8 (phone)', kind: 'Network', sub: 'IP Webcam · 192.168.1.50', icon: 'phone' },
];
const SIZES = { c922: [['720p30', '720p · 30 fps'], ['720p15', '720p · 15 fps'], ['480p30', '480p · 30 fps']], phone: [['1080p30', '1080p · 30 fps (scaled to 720p)'], ['720p30', '720p · 30 fps'], ['480p30', '480p · 30 fps']] };
const PHONE_APPS = [['IP Webcam (Android)', 'http://{ip}:8080/video'], ['DroidCam (Android / iOS)', 'http://{ip}:4747/video'], ['RTSP camera', 'rtsp://{ip}:8554/live']];
const camById = (id) => CAMS.find((c) => c.id === id);
const lensLabel = () => LENS_PRESETS[S.lens.preset].label;

/* ---------------- synthetic scene + lens math (same model as video/lens.py) ---------------- */
const W = 640, H = 360, HALF = Math.hypot(W, H) / 2;
const mk = () => { const c = document.createElement('canvas'); c.width = W; c.height = H; return c; };
const bgI = mk(), pI = mk(), bgO = mk(), pO = mk(), bgR = mk(), pR = mk();
const g2 = (c) => c.getContext('2d', { willReadFrequently: true });
const cBgI = g2(bgI), cPI = g2(pI), cBgO = g2(bgO), cPO = g2(pO), cBgR = g2(bgR), cPR = g2(pR);
const CAM_D = 0.5; // the simulated webcam's real barrel distortion, in lens-slider units
const brown = (d) => [-0.30 * d, 0.08 * d];
let camX, camY, lensX, lensY, rawX, rawY, mapsKey = '';
function buildCamMap() {
  const [k1, k2] = brown(CAM_D); camX = new Float32Array(W * H); camY = new Float32Array(W * H);
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
    const dx = (x + .5 - W / 2) / HALF, dy = (y + .5 - H / 2) / HALF, rd = Math.hypot(dx, dy);
    let ru = rd; for (let i = 0; i < 12; i++) { const f = ru * (1 + k1 * ru * ru + k2 * ru ** 4) - rd, df = 1 + 3 * k1 * ru * ru + 5 * k2 * ru ** 4; ru -= f / df; }
    const s = rd > 1e-9 ? ru / rd : 1; const i = y * W + x;
    camX[i] = clamp(dx * s * HALF + W / 2 - .5, 0, W - 1); camY[i] = clamp(dy * s * HALF + H / 2 - .5, 0, H - 1);
  }
  rawX = camX; rawY = camY;
}
function bil(arr, x, y) { const x0 = x | 0, y0 = y | 0, x1 = Math.min(x0 + 1, W - 1), y1 = Math.min(y0 + 1, H - 1), tx = x - x0, ty = y - y0;
  const a = arr[y0 * W + x0], b = arr[y0 * W + x1], c = arr[y1 * W + x0], d = arr[y1 * W + x1]; return (a + (b - a) * tx) * (1 - ty) + (c + (d - c) * tx) * ty; }
function buildLensMap() {
  const L = S.lens, key = L.on ? [L.dist, L.zoom].join() : 'off'; if (key === mapsKey) return; mapsKey = key;
  lensX = new Float32Array(W * H); lensY = new Float32Array(W * H);
  if (!L.on) { lensX = camX; lensY = camY; return; }
  const [k1, k2] = brown(L.dist / 100), z = Math.max(1, L.zoom / 100) * Math.max(1, 1 + k1 + k2);
  for (let y = 0; y < H; y++) for (let x = 0; x < W; x++) {
    const dx = (x + .5 - W / 2) / HALF, dy = (y + .5 - H / 2) / HALF, r2 = dx * dx + dy * dy, s = (1 + k1 * r2 + k2 * r2 * r2) / z;
    const cx = clamp(dx * s * HALF + W / 2 - .5, 0, W - 1), cy = clamp(dy * s * HALF + H / 2 - .5, 0, H - 1), i = y * W + x;
    lensX[i] = bil(camX, cx, cy); lensY[i] = bil(camY, cx, cy);
  }
}
function remap(srcCtx, dstCtx, mx, my) {
  const s = srcCtx.getImageData(0, 0, W, H).data, out = dstCtx.createImageData(W, H), d = out.data;
  for (let i = 0; i < W * H; i++) {
    const x = mx[i], y = my[i], x0 = x | 0, y0 = y | 0, x1 = Math.min(x0 + 1, W - 1), y1 = Math.min(y0 + 1, H - 1), tx = x - x0, ty = y - y0;
    const w00 = (1 - tx) * (1 - ty), w01 = tx * (1 - ty), w10 = (1 - tx) * ty, w11 = tx * ty;
    const p00 = (y0 * W + x0) * 4, p01 = (y0 * W + x1) * 4, p10 = (y1 * W + x0) * 4, p11 = (y1 * W + x1) * 4;
    const a = s[p00 + 3] * w00 + s[p01 + 3] * w01 + s[p10 + 3] * w10 + s[p11 + 3] * w11, o = i * 4;
    if (a < 0.5) { d[o + 3] = 0; continue; }
    for (let k = 0; k < 3; k++) d[o + k] = (s[p00 + k] * s[p00 + 3] * w00 + s[p01 + k] * s[p01 + 3] * w01 + s[p10 + k] * s[p10 + 3] * w10 + s[p11 + k] * s[p11 + 3] * w11) / a;
    d[o + 3] = a;
  }
  dstCtx.putImageData(out, 0, 0);
}
function drawBackground(c, t) {
  let g = c.createLinearGradient(0, 0, 0, H); g.addColorStop(0, '#3a2c36'); g.addColorStop(1, '#1d2a35'); c.fillStyle = g; c.fillRect(0, 0, W, H);
  c.fillStyle = '#10161c'; c.fillRect(0, 300, W, 60);                                   // floor
  c.strokeStyle = '#6a5a64'; c.lineWidth = 3; c.strokeRect(36, 14, 104, 292);            // door frame
  c.lineWidth = 1.5; c.strokeStyle = '#54454f'; c.strokeRect(50, 30, 76, 110); c.strokeRect(50, 160, 76, 130);
  g = c.createLinearGradient(0, 40, 0, 200); g.addColorStop(0, '#f3b98a'); g.addColorStop(1, '#a56b58'); c.fillStyle = g; c.fillRect(372, 46, 136, 150); // window
  c.strokeStyle = '#2a1f26'; c.lineWidth = 4; c.strokeRect(372, 46, 136, 150); c.beginPath(); c.moveTo(440, 46); c.lineTo(440, 196); c.moveTo(372, 121); c.lineTo(508, 121); c.stroke();
  c.strokeStyle = '#7b6a74'; c.lineWidth = 3; for (const y of [210, 262]) { c.beginPath(); c.moveTo(528, y); c.lineTo(626, y); c.stroke(); }  // shelves
  const books = ['#c0504d', '#4f81bd', '#d9a441', '#6a9a6a', '#8064a2', '#c07b4d'];
  for (let r = 0; r < 2; r++) for (let i = 0; i < 6; i++) { c.fillStyle = books[(i + r * 2) % 6]; c.fillRect(534 + i * 15, (r ? 262 : 210) - 30 - (i % 3) * 5, 11, 30 + (i % 3) * 5); }
  c.strokeStyle = '#8a7a84'; c.lineWidth = 2; c.strokeRect(170, 54, 70, 50); c.strokeRect(250, 40, 56, 76);                  // frames
  c.fillStyle = '#c9a15a'; c.fillRect(176, 60, 58, 38); c.fillStyle = '#5a7ea6'; c.fillRect(256, 46, 44, 64);
  for (let i = 0; i < 9; i++) { const x = 30 + i * 72 + Math.sin(t / 1800 + i) * 4, y = 26 + Math.sin(i * 1.7) * 8;           // string lights
    const rg = c.createRadialGradient(x, y, 0, x, y, 15); rg.addColorStop(0, 'rgba(255,224,160,.95)'); rg.addColorStop(1, 'rgba(255,190,90,0)'); c.fillStyle = rg; c.fillRect(x - 16, y - 16, 32, 32); }
}
function drawPerson(c, t) {
  c.clearRect(0, 0, W, H); const sw = Math.sin(t / 1100) * 5, cx = 318 + sw;
  c.fillStyle = '#3b4560'; c.beginPath(); c.moveTo(cx - 150, H); c.bezierCurveTo(cx - 146, 300, cx - 84, 262, cx, 256); c.bezierCurveTo(cx + 84, 262, cx + 146, 300, cx + 150, H); c.closePath(); c.fill();
  c.fillStyle = '#2f3850'; c.beginPath(); c.moveTo(cx - 40, 258); c.lineTo(cx, 330); c.lineTo(cx + 40, 258); c.closePath(); c.fill();
  c.fillStyle = '#c99578'; c.fillRect(cx - 17, 205, 34, 58);
  c.fillStyle = '#d9a98c'; c.beginPath(); c.ellipse(cx, 160, 45, 56, 0, 0, 7); c.fill();
  c.fillStyle = '#2a1d1a'; c.beginPath(); c.ellipse(cx, 130, 48, 42, 0, Math.PI, 7); c.fill(); c.fillRect(cx - 48, 128, 12, 34); c.fillRect(cx + 36, 128, 12, 34);
  c.strokeStyle = '#15171b'; c.lineWidth = 6; c.beginPath(); c.arc(cx, 150, 56, Math.PI * 1.05, Math.PI * 1.95); c.stroke();                      // headset
  c.fillStyle = '#15171b'; c.fillRect(cx - 62, 150, 14, 34); c.fillRect(cx + 48, 150, 14, 34);
}
let lastFrame = 0, develop = 0;
const mctx = () => $('#cv') && $('#cv').getContext('2d');
function frame(ts) {
  requestAnimationFrame(frame);
  const cv = $('#cv'); if (!cv || ts - lastFrame < 33) return; lastFrame = ts;
  const t = S.reduced ? 0 : ts;
  if (!camX) buildCamMap(); buildLensMap();
  const ctx = cv.getContext('2d'), nocam = S.state === 'nocam';
  drawBackground(cBgI, t); drawPerson(cPI, t);
  remap(cBgI, cBgO, lensX, lensY); remap(cPI, cPO, lensX, lensY);
  const engineBlank = S.state === 'preparing';
  ctx.clearRect(0, 0, W, H);
  if (engineBlank || nocam) { ctx.fillStyle = '#050607'; ctx.fillRect(0, 0, W, H); return; }
  if (!S.bgOn) ctx.drawImage(bgO, 0, 0);
  else if (S.mode === 'blur') { const px = 1 + 15 * Math.pow(S.blur / 100, 1.5); ctx.save(); ctx.filter = `blur(${px}px)`; ctx.drawImage(bgO, -14, -9, W + 28, H + 18); ctx.restore();
    if (S.dim > 0) { ctx.fillStyle = `rgba(0,0,0,${S.dim / 100 * .5})`; ctx.fillRect(0, 0, W, H); } }
  else if (S.mode === 'replace') { const g = ctx.createLinearGradient(0, 0, W, H); g.addColorStop(0, '#1b2a41'); g.addColorStop(1, '#5a3b57'); ctx.fillStyle = g; ctx.fillRect(0, 0, W, H);
    ctx.fillStyle = 'rgba(255,255,255,.06)'; for (let i = 0; i < 6; i++) { ctx.beginPath(); ctx.arc(80 + i * 110, 90 + (i % 2) * 120, 60 + i * 8, 0, 7); ctx.fill(); } }
  else { ctx.fillStyle = '#00b140'; ctx.fillRect(0, 0, W, H); }
  ctx.drawImage(pO, 0, 0);
  if (S.compare) {
    remap(cBgI, cBgR, rawX, rawY); remap(cPI, cPR, rawX, rawY);
    const sx = S.split * W; ctx.save(); ctx.beginPath(); ctx.rect(0, 0, sx, H); ctx.clip(); ctx.drawImage(bgR, 0, 0); ctx.drawImage(pR, 0, 0); ctx.restore();
  }
  // live FPS jitter
  if (S.live && S.state !== 'preparing') { const base = S.state === 'cpu' ? 11 : (S.cam === 'c922' ? 29.7 : 29.9); S.fps = clamp(S.fps + (Math.random() - .5) * .5, base - 1.2, base + .3); S.lat = Math.round(S.state === 'cpu' ? 120 : 36 + Math.random() * 4); }
}
function paintVignette() {
  const v = $('.vig'); if (!v) return; const x = S.lens.on ? S.lens.vig / 100 : 0;
  v.style.background = x > 0 ? `radial-gradient(ellipse at center,transparent 52%,rgba(0,0,0,${(x * .6).toFixed(2)}) 100%)` : x < 0 ? `radial-gradient(ellipse at center,transparent 52%,rgba(255,255,255,${(-x * .10).toFixed(3)}) 100%)` : 'none';
  const a = S.lens.on ? S.lens.sharp / 100 * 0.9 : 0, k = $('#kern'); if (k) k.setAttribute('kernelMatrix', `0 ${-a} 0 ${-a} ${1 + 4 * a} ${-a} 0 ${-a} 0`);
  const w = $('.cvwrap'); if (w) w.style.filter = a > 0.01 ? 'url(#sharp)' : 'none';
}

/* ---------------- rendering ---------------- */
const root = () => $('#root');
function fmtState() { return S.state; }
function lineStates() {
  const st = S.state, lensOn = S.lens.on, bg = S.bgOn;
  return {
    source: st === 'nocam' ? 'susp' : st === 'phone' ? 'delay' : 'ok', lens: !lensOn ? 'susp' : 'ok',
    matting: st === 'preparing' ? 'arrive' : st === 'cpu' ? 'delay' : st === 'reconnecting' ? 'susp' : 'ok', bg: !bg ? 'susp' : 'ok',
    out: !S.live ? 'susp' : st === 'reconnecting' ? 'delay' : 'ok', mic: 'ok', den: S.audio.noise ? 'ok' : 'susp', fx: S.audio.fx ? 'ok' : 'susp',
  };
}
function signalStrip() {
  const w = Math.max(700, ($('.viewport') || { clientWidth: 1280 }).clientWidth - 36), L = lineStates();
  const xs = [0.06, 0.24, 0.44, 0.64, 0.86].map((p) => Math.round(p * w)), ya = 38, yb = 88;
  const ms = { source: '33 ms', lens: S.lens.on ? '0.9 ms' : 'off', matting: S.state === 'cpu' ? '88 ms' : '24 ms', bg: S.bgOn ? (S.mode === 'blur' ? '1.1 ms' : S.mode) : 'off', out: S.live ? 'live' : 'idle' };
  const st = (k, x, y, lab, sub, tab, up = true) => `<g class="st ${L[k]} ${S.tab === tab ? 'sel' : ''}" data-act="station" data-tab="${tab}" data-k="${k}" role="button" tabindex="0" aria-label="${lab} ${sub}"><circle class="stdot" cx="${x}" cy="${y}" r="9"/><text class="stlab" x="${x}" y="${up ? y - 26 : y + 26}" text-anchor="middle">${lab}</text><text class="stsub" x="${x}" y="${up ? y - 14 : y + 38}" text-anchor="middle">${sub}</text></g>`;
  const ax = [xs[0] + 40, xs[1] + 20, xs[2] + 10];
  return `<svg viewBox="0 0 ${w} 126" role="group" aria-label="Processing pipeline">
    <path class="ln" stroke="var(--accent)" d="M${xs[0]} ${ya}H${xs[4]}"/>
    <path class="ln" stroke="var(--cobalt)" d="M${ax[0]} ${yb}H${xs[4] - 40}L${xs[4]} ${ya}"/>
    ${st('source', xs[0], ya, 'Source', ms.source, 'effects')}${st('lens', xs[1], ya, 'Lens', ms.lens, 'lens')}${st('matting', xs[2], ya, 'Matting', ms.matting, 'engine')}${st('bg', xs[3], ya, 'Background', ms.bg, 'effects')}
    <g class="st ${L.out} ${S.tab === 'engine' ? '' : ''}" data-act="station" data-tab="effects" data-k="out" role="button" tabindex="0" aria-label="Output"><circle class="stdot" cx="${xs[4]}" cy="${ya}" r="12"/><circle cx="${xs[4]}" cy="${ya}" r="5" fill="#f4f7fc"/><text class="stlab" x="${xs[4]}" y="${ya - 28}" text-anchor="middle">RedCast Camera</text><text class="stsub" x="${xs[4]}" y="${ya - 16}" text-anchor="middle">${ms.out}</text></g>
    ${st('mic', ax[0], yb, 'Mic', camLabelMic(), 'audio', false)}${st('den', ax[1] + 60, yb, 'Denoise', S.audio.noise ? 'on' : 'off', 'audio', false)}${st('fx', ax[2] + 150, yb, 'Voice FX', S.audio.fx ? S.audio.fxPreset : 'off', 'audio', false)}
  </svg>`;
}
const camLabelMic = () => ({ fifine: 'fifine', c922: 'C922', def: 'default' }[S.audio.mic]);

function topbar() {
  const cam = camById(S.cam), phoneDrop = S.state === 'phone', gpuWarn = S.state === 'cpu';
  const eng = { preparing: ['warn', `Preparing ${S.prep.done}/${S.prep.total}`], reconnecting: ['warn', 'Engine reconnecting…'] }[S.state];
  return `<div class="top"><div class="logo"><span class="mark"><i></i></span>RedCast</div>
   <button class="chip" data-act="open-source" aria-haspopup="listbox"><span class="dot ${S.state === 'nocam' ? 'off' : phoneDrop ? 'warn' : ''}"></span><b>${S.state === 'nocam' ? 'No camera' : cam.name}</b>${phoneDrop ? '<span>Reconnecting 3/30</span>' : S.state === 'nocam' ? '' : `<span class="num">${sizeLabel()}</span>`}</button>
   <button class="chip" data-act="tab" data-tab="engine">${ic('gpu')}<b>${gpuWarn ? 'No GPU' : 'RX 7700 XT'}</b><span>${gpuWarn ? 'CPU mode' : S.precision + ' · 3.1 GB'}</span></button>
   ${eng ? `<span class="chip"><span class="dot warn"></span><b>${eng[1]}</b></span>` : ''}
   <div class="sp"></div>
   <span class="chip"><span class="dot ${S.live && S.state !== 'preparing' ? 'live' : 'off'}"></span><b>RedCast Camera</b><span>${S.live ? 'live' : 'idle'}</span></span>
   <span class="chip num"><span id="fpsv">${S.fps.toFixed(1)}</span> fps · <span id="latv">${S.lat}</span> ms</span>
   <button class="ibtn" data-act="dialog" data-d="settings" aria-label="Settings" title="Settings">${ic('gear')}</button>
   <button class="ibtn" data-act="dialog" data-d="about" aria-label="About" title="About">${ic('info')}</button></div>`;
}
const sizeLabel = () => ({ '720p30': '1280×720 · 30 fps', '720p15': '1280×720 · 15 fps', '480p30': '854×480 · 30 fps', '1080p30': '1920×1080 → 720p' }[S.size]);

function preview() {
  const fx = [];
  if (S.bgOn) fx.push(`Background ${S.mode}`); if (S.lens.on) fx.push(`Lens: ${lensLabel()}`);
  for (const [k, n] of [['frame', 'Auto-frame'], ['eye', 'Eye contact'], ['relight', 'Relight'], ['beauty', 'Beauty']]) if (S.tiles[k]) fx.push(n);
  const nocam = S.state === 'nocam', prep = S.state === 'preparing', drop = S.state === 'phone';
  return `<div class="pwrap"><div class="preview ${S.mirror ? 'mirror' : ''} ${S.skin === 'safelight' && devNow ? 'develop' : ''}" id="pv">
    <div class="cvwrap" style="position:absolute;inset:0"><canvas id="cv" width="${W}" height="${H}" aria-label="Synthetic preview illustration"></canvas></div><div class="vig"></div><div class="vf"><i></i><i></i><i></i><i></i></div>${S.grid ? '<div class="grid3"></div>' : ''}
    <div class="ov tl">${S.live ? '<span class="tag live">● LIVE</span>' : '<span class="tag">Idle</span>'}${fx.slice(0, 3).map((f) => `<span class="tag">${f}</span>`).join('')}${fx.length > 3 ? `<span class="tag">+${fx.length - 3}</span>` : ''}</div>
    <div class="ov tr">${S.mirror ? '<span class="tag">Mirror</span>' : ''}</div>
    <div class="ov br"><span class="tag num">${sizeLabel()}</span></div>
    ${S.compare && !nocam && !prep ? `<div class="split" id="split" style="left:${S.split * 100}%" role="slider" aria-label="Compare split" aria-valuenow="${Math.round(S.split * 100)}" tabindex="0"></div><div class="ov tl" style="top:44px"><span class="tag">Original</span></div><div class="ov tr" style="top:44px"><span class="tag">RedCast</span></div>` : ''}
    <div class="synthetic">design illustration — the real preview shows your camera</div>
    ${nocam ? `<div class="cover"><div><h3>No camera found</h3><p>Plug in a webcam, close apps that are using it, or add a phone as a camera.</p><div style="display:flex;gap:8px;justify-content:center;margin-top:14px"><button class="btn" data-act="refresh">${ic('refresh')}Refresh</button><button class="btn primary" data-act="dialog" data-d="phone">${ic('phone')}Add a phone</button></div></div></div>` : ''}
    ${prep ? `<div class="cover"><div><h3>Preparing your GPU</h3><p>The preview stays hidden until the engines are ready, so your real background is never shown by accident.</p><button class="btn" style="margin-top:14px" data-act="dialog" data-d="prepare">Show progress</button></div></div>` : ''}
    ${drop ? `<div class="cover" style="background:rgba(6,7,9,.55)"><div><h3>Phone connection lost</h3><p>Reconnecting to 192.168.1.50 — attempt <b class="num">3</b> of <b class="num">30</b>. Make sure the phone is awake and on the same Wi-Fi.</p></div></div>` : ''}
  </div></div>`;
}
function bar() {
  const cam = camById(S.cam);
  return `<div class="bar">
   <button class="select" data-act="open-source" aria-haspopup="listbox" id="b-source"><span><small>Source</small><span class="v">${S.state === 'nocam' ? 'None' : cam.name}</span></span>${ic('chev')}</button>
   <button class="select" style="min-width:170px" data-act="open-size" aria-haspopup="listbox" id="b-size"><span><small>Size</small><span class="v">${(SIZES[S.cam].find((s) => s[0] === S.size) || SIZES[S.cam][0])[1].replace(' (scaled to 720p)', '')}</span></span>${ic('chev')}</button>
   <button class="ibtn" data-act="dialog" data-d="phone" title="Add a phone or network camera" aria-label="Add a phone or network camera" style="border-color:var(--border);background:var(--raised)">${ic('plus')}</button>
   <button class="btn ghost" data-act="compare" aria-pressed="${S.compare}" title="Compare original and processed (C)">${ic('split')}Compare</button>
   <button class="btn ghost" data-act="grid" aria-pressed="${S.grid}" title="Rule-of-thirds grid">${ic('grid')}Grid</button>
   <button class="btn ghost" data-act="mirror" aria-pressed="${S.mirror}" title="Mirror (M)">${ic('mirror')}Mirror</button>
   <div class="go"><div class="golabel"><b>${S.live ? 'Broadcasting' : 'Not broadcasting'}</b>${S.live ? 'to RedCast Camera' : 'Start to publish RedCast Camera'}</div><button class="golive ${S.live ? 'on' : ''}" data-act="live" aria-label="${S.live ? 'Stop broadcast' : 'Start broadcast'}" title="Space"><i></i></button></div></div>`;
}
const slider = (id, label, hint, min, max, val, fmt) => `<div class="sl"><div class="lbl"><label for="${id}">${label}</label><span class="hint">${hint || ''}</span></div><div class="srow"><span class="rng" style="--pn:${(val - min) / (max - min)}"><input type="range" id="${id}" data-bind="${id}" min="${min}" max="${max}" value="${val}" style="--p:${(val - min) / (max - min) * 100}%"><span class="rl" aria-hidden="true"><i>${fmt(min)}</i><i>${fmt(Math.round((min + max) / 2))}</i><i>${fmt(max)}</i></span></span><output id="${id}-o">${fmt(val)}</output></div></div>`;
const seg = (id, opts, val) => `<div class="seg" role="radiogroup" aria-label="${id}">${opts.map(([v, l]) => `<button role="radio" aria-checked="${v === val}" data-act="seg" data-id="${id}" data-v="${v}">${l}</button>`).join('')}</div>`;
const tile = (k, line, label, value, on, icon) => `<button class="tile" aria-pressed="${on}" data-act="tile" data-k="${k}" data-line="${line}"><span class="ti">${ic(icon)}</span><span class="tl">${label}</span><span class="tv">${value}</span></button>`;
function banners() {
  const b = [];
  if (S.state === 'reconnecting') b.push(`<div class="banner"><span>${ic('warn')}</span><div><b>Engine is restarting.</b> Controls keep their values and apply when it is back.</div></div>`);
  if (S.state === 'cpu') b.push(`<div class="banner"><span>${ic('warn')}</span><div><b>No supported GPU found.</b> Running on the CPU at about 11 fps. Matting and post-processing need a GPU.</div><button class="btn act" data-act="tab" data-tab="engine">Details</button></div>`);
  if (S.state === 'phone') b.push(`<div class="banner err"><span>${ic('warn')}</span><div><b>Phone dropped.</b> RedCast keeps trying. Your virtual camera shows black until it returns.</div><button class="btn act" data-act="cam-local">Use C922</button></div>`);
  return b.join('');
}
function panel() {
  const T = (id, l) => `<button class="tab" role="tab" id="t-${id}" aria-selected="${S.tab === id}" data-act="tab" data-tab="${id}">${l}</button>`;
  const dimCls = S.state === 'reconnecting' ? 'dim' : '';
  let body = '';
  if (S.tab === 'effects') body = `${banners()}<div class="${dimCls}" style="display:flex;flex-direction:column;gap:20px">
    <div class="sec"><h4>Quick effects</h4><div class="tiles" id="tiles">${tilesHTML()}</div></div>
    <div class="sec"><h4>Background</h4><div class="field"><label>Mode</label>${seg('mode', [['blur', 'Blur'], ['replace', 'Replace'], ['remove', 'Remove']], S.mode)}</div>
      <div style="height:14px"></div>${slider('blur', 'Blur strength', '', 0, 100, S.blur, (v) => v + '%')}<div style="height:12px"></div>${slider('soft', 'Edge softness', '1–25', 1, 25, S.soft, (v) => v)}</div>
    <div class="sec"><h4>Quality</h4><div class="field"><label>Mode</label>${seg('quality', [['quality', 'Quality'], ['balanced', 'Balanced'], ['fast', 'Fast'], ['auto', 'Auto']], S.quality)}</div>
      <p class="note" style="margin-top:8px">Matting runs on your GPU (MIGraphX, ${S.precision}). Engines prepared: ${S.state === 'preparing' ? S.prep.done : 12} of 12.</p></div>
    <div class="stats"><div class="stat"><small>FPS</small><b id="s-fps">${S.fps.toFixed(1)}</b></div><div class="stat"><small>Latency</small><b id="s-lat">${S.lat} ms</b></div><div class="stat"><small>GPU</small><b>${S.state === 'cpu' ? '—' : S.gpu + '%'}</b></div><div class="stat"><small>CPU</small><b>${S.state === 'cpu' ? '100%' : S.cpu + '%'}</b></div></div></div>`;
  if (S.tab === 'lens') body = `${banners()}<div class="${dimCls}" style="display:flex;flex-direction:column;gap:20px">
    <div class="sec"><div style="display:flex;justify-content:space-between;align-items:center"><b style="font:600 15px var(--font-display)">Lens correction</b><button class="sw ${S.lens.on ? 'on' : ''}" data-act="lens-toggle" role="switch" aria-checked="${S.lens.on}" aria-label="Lens correction" style="border:0"></button></div></div>
    <div class="field"><label>Look</label><button class="select" style="width:100%" data-act="open-lens" aria-haspopup="listbox" id="b-lens"><span><span class="v">${lensLabel()}</span></span>${ic('chev')}</button></div>
    <div class="${S.lens.on ? '' : 'dim'}" style="display:flex;flex-direction:column;gap:16px">
      ${slider('dist', 'Distortion fix', 'straightens wide-angle edges', -100, 100, S.lens.dist, (v) => (v / 100).toFixed(2))}
      ${slider('zoom', 'Zoom (focal crop)', '1.0× = native view', 100, 250, S.lens.zoom, (v) => (v / 100).toFixed(2) + '×')}
      ${slider('vig', 'Vignette', '− lifts corners, + darkens', -100, 100, S.lens.vig, (v) => (v > 0 ? '+' : '') + (v / 100).toFixed(2))}
      ${slider('sharp', 'Sharpen', '', 0, 100, S.lens.sharp, (v) => (v / 100).toFixed(2))}</div>
    <div class="banner info"><span>${ic('info')}</span><div>Zoom is a crop, not real optics. For the sharpest result send 1080p from the phone: RedCast scales it down to 720p without losing detail.</div></div></div>`;
  if (S.tab === 'audio') body = `${banners()}<div class="sec"><h4>Microphone</h4><div class="field"><button class="select" style="width:100%" data-act="open-mic" aria-haspopup="listbox" id="b-mic"><span><span class="v">${({ fifine: 'Logitech USB Microphone (fifine)', c922: 'C922 Pro Stream Webcam', def: 'System default' })[S.audio.mic]}</span></span>${ic('chev')}</button></div>
      <div style="height:10px"></div><div class="meter" role="meter" aria-label="Input level"><i id="meter"></i></div><p class="note" style="margin-top:6px">Speak normally: the bar should reach the yellow zone, not the red.</p></div>
    <div class="sec"><h4>Noise removal</h4><div class="tiles">${tile('noise', 'audio', 'Noise removal', S.audio.noise ? S.audio.amt + '%' : 'Off', S.audio.noise, 'enoise')}${tile('fx', 'audio', 'Voice FX', S.audio.fx ? S.audio.fxPreset : 'Off', S.audio.fx, 'efx')}</div>
      <div style="height:14px"></div><div class="${S.audio.noise ? '' : 'dim'}" style="display:flex;flex-direction:column;gap:14px">${slider('amt', 'Strength', '', 0, 100, S.audio.amt, (v) => v + '%')}<div class="field"><label>Engine</label>${seg('aengine', [['auto', 'Auto'], ['rnnoise', 'RNNoise'], ['deepfilter', 'DeepFilterNet']], S.audio.engine)}</div></div></div>`;
  if (S.tab === 'engine') body = `${banners()}<div class="sec"><h4>GPU</h4><div class="card">${ic('gpu')}<div style="flex:1"><b>${S.state === 'cpu' ? 'No supported GPU' : 'AMD Radeon RX 7700 XT'}</b><div class="note">${S.state === 'cpu' ? 'ROCm/MIGraphX not found. Using the CPU.' : 'ROCm 7.2 · MIGraphX · gfx1101 · 12 GB'}</div></div><span class="pill ${S.state === 'cpu' ? 'warn' : 'ok'}">${S.state === 'cpu' ? 'CPU mode' : 'GPU'}</span></div></div>
    <div class="sec"><h4>Precision</h4>${seg('precision', [['fp16', 'fp16 (faster)'], ['fp32', 'fp32 (exact)']], S.precision)}</div>
    <div class="sec"><h4>Prepared engines <span class="num">${S.state === 'preparing' ? S.prep.done : 12}/12</span></h4>
      ${[['Matting Quality 1280×720', 1], ['Matting Balanced 1280×720', 1], ['Matting Fast 1280×720', S.state === 'preparing' ? 0 : 1], ['GPU post-processing kernels', S.state === 'preparing' ? 0 : 1], ['Lens correction kernels', S.state === 'preparing' ? 0 : 1]].map(([n, d]) => `<div class="erow"><span>${d ? `<span style="color:var(--ok)">${ic('check')}</span>` : '<span class="dot warn"></span>'}</span><span>${n}</span><span class="note">${d ? 'ready' : 'waiting'}</span></div>`).join('')}
      <div style="display:flex;gap:8px;margin-top:12px;align-items:center"><button class="btn" data-act="dialog" data-d="prepare">Prepare now</button><span class="note">Compilations while live: <b class="num" style="color:var(--text)">0</b></span></div></div>`;
  return `<aside class="side"><div class="tabs" role="tablist">${T('effects', 'Effects')}${T('lens', 'Lens')}${T('audio', 'Audio')}${T('engine', 'Engine')}</div><div class="scroll" role="tabpanel">${body}</div></aside>`;
}
const LENS_SHORT = { webcam: 'Webcam fix', phone: 'Phone fix', portrait: 'Portrait', custom: 'Custom', off: 'Off' };
function tileSpecs() {
  return [
    ['bg', 'bg', 'Background', S.bgOn ? ({ blur: 'Blur', replace: 'Replace', remove: 'Remove' })[S.mode] + (S.mode === 'blur' ? ' ' + S.blur + '%' : '') : 'Off', S.bgOn, 'ebg'],
    ['lens', 'lens', 'Lens', S.lens.on ? LENS_SHORT[S.lens.preset] : 'Off', S.lens.on, 'elens'],
    ['frame', 'face', 'Auto-frame', S.tiles.frame ? 'On' : 'Off', S.tiles.frame, 'eframe'],
    ['eye', 'face', 'Eye contact', S.tiles.eye ? 'On' : 'Off', S.tiles.eye, 'eeye'],
    ['relight', 'face', 'Relight', S.tiles.relight ? 'On' : 'Off', S.tiles.relight, 'erelight'],
    ['beauty', 'face', 'Beauty', S.tiles.beauty ? 'On' : 'Off', S.tiles.beauty, 'ebeauty'],
  ];
}
function tilesHTML() { return tileSpecs().map((s) => tile(...s)).join(''); }
function patchTiles() { // update the cells in place: no rebuild, no flash, focus stays on the pressed cell
  for (const [k, , , value, on] of tileSpecs()) { const el = $(`.tile[data-k="${k}"]`); if (!el) continue; el.setAttribute('aria-pressed', on); const v = $('.tv', el); if (v && v.textContent !== value) v.textContent = value; }
}

/* ---------------- dialogs and popups ---------------- */
function dialogHTML() {
  const d = S.dialog; if (!d) return '';
  const close = `<button class="ibtn" data-act="close-dialog" aria-label="Close">${ic('x')}</button>`;
  if (d === 'phone') {
    const P = S.phone, url = PHONE_APPS[P.app][1].replace('{ip}', P.ip || '…');
    const result = P.test === 'ok' ? `<div class="card"><span style="color:var(--ok)">${ic('check')}</span><div style="flex:1"><b>Connected</b><div class="note">Video is arriving: 1920×1080 → 1280×720</div></div><span class="pill ok">OK</span></div>`
      : P.test === 'fail' ? `<div class="banner err"><span>${ic('warn')}</span><div><b>No video arrived.</b> Check the address, that the app is streaming, and that both devices share the same Wi-Fi.</div></div>`
      : P.test === 'run' ? `<div class="card"><div class="skel" style="width:100%;height:34px"></div></div>` : '';
    return `<div class="scrim" data-act="scrim"><div class="dialog" role="dialog" aria-modal="true" aria-label="Add a phone or network camera"><header><h3>Add a phone or network camera</h3>${close}</header>
      <div class="content"><div class="steps"><span class="on"><span class="n">1</span>App</span>›<span class="on"><span class="n">2</span>Address</span>›<span class="${P.test === 'ok' ? 'on' : ''}"><span class="n">3</span>Test</span></div>
      <div class="field"><label>Camera app on the phone</label><button class="select" style="width:100%" data-act="open-phoneapp" id="b-app"><span><span class="v">${PHONE_APPS[P.app][0]}</span></span>${ic('chev')}</button></div>
      <div style="display:grid;grid-template-columns:1fr 1fr;gap:12px"><div class="field"><label for="ph-ip">Phone IP address</label><input class="input mono" id="ph-ip" value="${P.ip}" inputmode="decimal"></div><div class="field"><label for="ph-name">Name</label><input class="input" id="ph-name" value="${P.name}"></div></div>
      <div class="field"><label>Address (filled in for you)</label><input class="input mono" id="ph-url" value="${url}" readonly></div>
      <div class="banner info"><span>${ic('info')}</span><div>Phone and PC must be on the same Wi-Fi. RedCast connects to the phone; nothing is opened on this computer. The address may contain a password and is never written to logs. Try 192.168.1.99 to see a failed test.</div></div>${result}</div>
      <footer><button class="btn ghost" data-act="close-dialog">Cancel</button><button class="btn" data-act="phone-test" ${P.test === 'run' ? 'disabled' : ''}>Test connection</button><button class="btn primary" data-act="phone-add" ${P.test === 'ok' ? '' : 'disabled'}>Add camera</button></footer></div></div>`;
  }
  if (d === 'prepare') {
    const pct = Math.round(S.prep.done / S.prep.total * 100), done = S.prep.done >= S.prep.total;
    const rows = ['Matting · Quality 1280×720 fp16', 'Matting · Balanced 1280×720 fp16', 'Matting · Fast 1280×720 fp16', 'Matting · Quality 854×480 fp16', 'GPU post-processing kernels', 'Lens correction kernels'];
    return `<div class="scrim"><div class="dialog" style="width:min(640px,94vw)" role="dialog" aria-modal="true" aria-label="Preparing your GPU"><header><h3>${done ? 'Your GPU is ready' : 'Preparing your GPU'}</h3><span class="pill">${done ? 'done' : 'first start · one time'}</span></header>
      <div class="content"><div class="card">${ic('gpu')}<div style="flex:1"><b>AMD Radeon RX 7700 XT</b><div class="note">ROCm 7.2 · MIGraphX · gfx1101 · 12 GB</div></div></div>
      <div class="prog" role="progressbar" aria-valuenow="${pct}" aria-valuemin="0" aria-valuemax="100"><i style="width:${pct}%"></i></div>
      <div style="display:flex;justify-content:space-between"><span><b class="num">${S.prep.done}</b> of ${S.prep.total} engines</span><span class="note">${done ? 'Nothing is compiled while you are live.' : `about ${Math.max(1, Math.round((S.prep.total - S.prep.done) * .9))} min left — you can keep using the PC`}</span></div>
      <div>${rows.map((n, i) => { const d2 = i < Math.floor(S.prep.done / 2); const run = i === Math.floor(S.prep.done / 2) && !done; return `<div class="erow"><span>${d2 || done ? `<span style="color:var(--ok)">${ic('check')}</span>` : run ? '<span class="dot warn"></span>' : '<span style="color:var(--faint)">○</span>'}</span><span>${n}</span><span class="note">${d2 || done ? 'done' : run ? 'compiling…' : 'waiting'}</span></div>`; }).join('')}</div></div>
      <footer>${done ? '<button class="btn primary" data-act="prep-finish">Open RedCast</button>' : '<button class="btn ghost" data-act="prep-bg">Run in background</button><button class="btn" data-act="prep-cancel">Cancel</button>'}</footer></div></div>`;
  }
  if (d === 'about') return `<div class="scrim" data-act="scrim"><div class="dialog" role="dialog" aria-modal="true" aria-label="About"><header><h3>About RedCast</h3>${close}</header><div class="content"><div class="card"><span class="mark" style="width:44px;height:44px;border-radius:12px"><i style="width:14px;height:14px"></i></span><div><b style="font-size:16px">RedCast</b><div class="note">Version 1.5.5 · GPL-3.0-or-later</div></div></div><p>An AI virtual camera and microphone for AMD GPUs.</p><p class="note"><b style="color:var(--text)">Based on NV Broadcast by doczeus</b> (GPL-3.0), used under its licence. Upstream credit is kept in the licence files and in this dialog.</p><p class="note">Third-party notices, licences and source: see the Licences page.</p></div><footer><span class="note" style="margin-right:auto">RedCast by willzmkv</span><button class="btn primary" data-act="close-dialog">Close</button></footer></div></div>`;
  if (d === 'settings') return `<div class="scrim" data-act="scrim"><div class="dialog" role="dialog" aria-modal="true" aria-label="Settings"><header><h3>Settings</h3>${close}</header><div class="content"><div class="field"><label>Language</label>${seg('lang', [['en', 'English'], ['pt', 'Português (Brasil)']], S.lang || 'en')}</div><div class="field"><label>Start with the computer</label>${seg('autostart', [['on', 'On'], ['off', 'Off']], 'on')}</div><div class="field"><label>Keep running in the tray when closed</label>${seg('tray', [['on', 'On'], ['off', 'Off']], 'on')}</div><div class="field"><label>Reduce motion</label>${seg('reduce', [['off', 'Follow system'], ['on', 'Always']], S.reduced ? 'on' : 'off')}</div><p class="note">Privacy: camera frames are never saved. Logs hide network-camera addresses.</p></div><footer><button class="btn primary" data-act="close-dialog">Done</button></footer></div></div>`;
  return '';
}
function openPopup(anchor, items, selected, onPick, opts = {}) {
  closePopup(); const vp = $('.viewport'), vr = vp.getBoundingClientRect(), ar = anchor.getBoundingClientRect();
  const el = document.createElement('div'); el.className = 'popup'; el.setAttribute('role', 'listbox'); el.tabIndex = -1;
  el.innerHTML = items.map((it, i) => `<button class="opt ${it.id === selected ? 'hl' : ''}" role="option" aria-selected="${it.id === selected}" data-i="${i}"><span class="k">${it.label}${it.sub ? `<small>${it.sub}</small>` : ''}</span>${it.badge ? `<span class="pill ${it.badgeCls || ''}">${it.badge}</span>` : ''}<span class="ck">${it.id === selected ? ic('check') : ''}</span></button>`).join('');
  vp.appendChild(el);
  const w = Math.max(opts.width || 0, ar.width, 250), h = el.offsetHeight; let left = ar.left - vr.left, top = ar.bottom - vr.top + 6;
  if (top + h > vr.height - 8) top = ar.top - vr.top - h - 6; left = clamp(left, 8, vr.width - w - 8);
  Object.assign(el.style, { left: left + 'px', top: Math.max(8, top) + 'px', minWidth: w + 'px' });
  let hl = Math.max(0, items.findIndex((i) => i.id === selected)); const opt = () => $$('.opt', el);
  const mark = () => opt().forEach((o, i) => { o.classList.toggle('hl', i === hl); }); mark();
  el.addEventListener('click', (e) => { const b = e.target.closest('.opt'); if (!b) return; const it = items[+b.dataset.i]; closePopup(); onPick(it); });
  el.addEventListener('keydown', (e) => { if (e.key === 'ArrowDown') { hl = (hl + 1) % items.length; mark(); e.preventDefault(); } else if (e.key === 'ArrowUp') { hl = (hl - 1 + items.length) % items.length; mark(); e.preventDefault(); } else if (e.key === 'Enter') { const it = items[hl]; closePopup(); onPick(it); e.preventDefault(); } else if (e.key === 'Escape') { closePopup(); anchor.focus(); e.stopPropagation(); } });
  anchor.setAttribute('aria-expanded', 'true'); S.popup = { el, anchor }; el.focus();
}
function closePopup() { if (S.popup) { S.popup.anchor.setAttribute('aria-expanded', 'false'); S.popup.el.remove(); S.popup = null; } }
function toast(msg) { $$('.toast').forEach((t) => t.remove()); const t = document.createElement('div'); t.className = 'toast'; t.textContent = msg; $('.viewport').appendChild(t); setTimeout(() => t.remove(), 2600); }

/* ---------------- main render + events ---------------- */
let devNow = 0;
function render() {
  devNow = develop; develop = 0; closePopup(); const a = document.activeElement && document.activeElement.id;
  const sig = S.skin === 'signal';
  const keepCv = $('.cvwrap');
  root().innerHTML = `<div class="app ${sig ? '' : 'no-signal'}" data-skin="${S.skin}" id="appframe">${topbar()}${sig ? `<div class="signal" id="signal">${signalStrip()}</div>` : ''}<div class="body"><div class="stage">${preview()}${bar()}</div>${panel()}</div>${dialogHTML()}</div>`;
  document.documentElement.dataset.skin = S.skin; $('.viewport').dataset.skin = S.skin;
  if (keepCv && $('.cvwrap')) $('.cvwrap').replaceWith(keepCv);
  paintVignette(); bindSplit();
  if (a) { const e = document.getElementById(a); if (e && e.focus) e.focus({ preventScroll: true }); }
}
function refreshLight() { // update things that change while dragging sliders, without losing focus
  patchTiles();
  const tl = $('.ov.tl'); if (tl) { const fx = []; if (S.bgOn) fx.push(`Background ${S.mode}`); if (S.lens.on) fx.push(`Lens: ${lensLabel()}`); for (const [k, n] of [['frame', 'Auto-frame'], ['eye', 'Eye contact'], ['relight', 'Relight'], ['beauty', 'Beauty']]) if (S.tiles[k]) fx.push(n); tl.innerHTML = (S.live ? '<span class="tag live">● LIVE</span>' : '<span class="tag">Idle</span>') + fx.slice(0, 3).map((f) => `<span class="tag">${f}</span>`).join('') + (fx.length > 3 ? `<span class="tag">+${fx.length - 3}</span>` : ''); }
  paintVignette(); const sg = $('#signal'); if (sg) sg.innerHTML = signalStrip();
}
function bindSplit() {
  const sp = $('#split'); if (!sp) return; const pv = $('#pv');
  const move = (x) => { const r = pv.getBoundingClientRect(); S.split = clamp((x - r.left) / r.width, 0.04, 0.96); sp.style.left = S.split * 100 + '%'; };
  sp.addEventListener('pointerdown', (e) => { sp.setPointerCapture(e.pointerId); const m = (ev) => move(ev.clientX); const u = () => { sp.removeEventListener('pointermove', m); sp.removeEventListener('pointerup', u); }; sp.addEventListener('pointermove', m); sp.addEventListener('pointerup', u); });
  sp.addEventListener('dblclick', () => { S.split = .5; sp.style.left = '50%'; });
  sp.addEventListener('keydown', (e) => { if (e.key === 'ArrowLeft') { S.split = clamp(S.split - .03, .04, .96); sp.style.left = S.split * 100 + '%'; } if (e.key === 'ArrowRight') { S.split = clamp(S.split + .03, .04, .96); sp.style.left = S.split * 100 + '%'; } });
}
const lensFromPreset = (k) => { const p = LENS_PRESETS[k]; S.lens.preset = k; if (p.v) { Object.assign(S.lens, p.v); S.lens.on = k !== 'off'; } };
const ACT = {
  tab(el) { S.tab = el.dataset.tab; render(); },
  station(el) { if (el.dataset.k === 'source') return ACT['open-source'](el); S.tab = el.dataset.tab; render(); },
  tile(el) { const k = el.dataset.k;
    if (k === 'bg') S.bgOn = !S.bgOn; else if (k === 'lens') { S.lens.on = !S.lens.on; if (S.lens.on && S.lens.preset === 'off') lensFromPreset('webcam'); }
    else if (k === 'noise') S.audio.noise = !S.audio.noise; else if (k === 'fx') S.audio.fx = !S.audio.fx; else S.tiles[k] = !S.tiles[k];
    if (S.tab === 'effects') { patchTiles(); refreshLight(); } else render(); },
  seg(el) { const { id, v } = el.dataset; if (id === 'mode') S.mode = v; if (id === 'quality') S.quality = v; if (id === 'precision') S.precision = v; if (id === 'aengine') S.audio.engine = v;
    if (id === 'lang') S.lang = v; if (id === 'reduce') { S.reduced = v === 'on'; document.body.classList.toggle('reduced', S.reduced); } render(); },
  live() { S.live = !S.live; render(); toast(S.live ? 'Broadcasting to RedCast Camera' : 'Broadcast stopped'); },
  compare() { S.compare = !S.compare; render(); },
  mirror() { S.mirror = !S.mirror; render(); },
  grid() { S.grid = !S.grid; render(); },
  dialog(el) { S.dialog = el.dataset.d; if (S.dialog === 'phone') S.phone = { ...S.phone, test: 'idle' }; render(); },
  'close-dialog'() { S.dialog = null; render(); },
  scrim(el, e) { if (e.target === el) { S.dialog = null; render(); } },
  refresh() { toast('Camera list refreshed'); if (S.state === 'nocam') { S.state = 'ready'; setState('ready'); } },
  'cam-local'() { S.cam = 'c922'; S.size = '720p30'; S.state = 'ready'; setState('ready'); },
  'lens-toggle'() { S.lens.on = !S.lens.on; if (S.lens.on && S.lens.preset === 'off') lensFromPreset('webcam'); render(); },
  'open-source'(el) { const items = CAMS.map((c) => ({ id: c.id, label: c.name, sub: c.sub, badge: c.id === 'phone' ? (S.state === 'phone' ? 'Reconnecting' : 'Network') : 'USB', badgeCls: c.id === 'phone' && S.state === 'phone' ? 'warn' : 'ok' })).concat([{ id: '__add', label: 'Add a phone or network camera…', sub: 'Pull model: nothing is opened on this PC' }]);
    openPopup(el, items, S.cam, (it) => { if (it.id === '__add') { S.dialog = 'phone'; S.phone.test = 'idle'; render(); return; } S.cam = it.id; S.size = SIZES[it.id][0][0]; S.state = S.state === 'nocam' || S.state === 'phone' ? 'ready' : S.state; render(); toast(`Source: ${camById(it.id).name}`); }, { width: 320 }); },
  'open-size'(el) { openPopup(el, SIZES[S.cam].map(([id, label]) => ({ id, label })), S.size, (it) => { S.size = it.id; render(); }); },
  'open-lens'(el) { openPopup(el, Object.entries(LENS_PRESETS).map(([id, p]) => ({ id, label: p.label, sub: p.sub })), S.lens.preset, (it) => { if (it.id === 'custom') S.lens.preset = 'custom'; else lensFromPreset(it.id); render(); }, { width: 332 }); },
  'open-mic'(el) { openPopup(el, [['fifine', 'Logitech USB Microphone (fifine)'], ['c922', 'C922 Pro Stream Webcam'], ['def', 'System default']].map(([id, label]) => ({ id, label })), S.audio.mic, (it) => { S.audio.mic = it.id; render(); }, { width: 330 }); },
  'open-phoneapp'(el) { openPopup(el, PHONE_APPS.map(([label], id) => ({ id, label })), S.phone.app, (it) => { S.phone.app = it.id; S.phone.test = 'idle'; render(); }, { width: 360 }); },
  'phone-test'() { S.phone.ip = $('#ph-ip').value; S.phone.name = $('#ph-name').value; S.phone.test = 'run'; render(); setTimeout(() => { S.phone.test = S.phone.ip.trim() === '192.168.1.99' ? 'fail' : 'ok'; render(); }, 1100); },
  'phone-add'() { S.dialog = null; S.cam = 'phone'; S.size = '1080p30'; render(); toast('Camera added and selected'); },
  'prep-bg'() { S.dialog = null; render(); }, 'prep-cancel'() { S.dialog = null; setState('ready'); },
  'prep-finish'() { S.dialog = null; setState('ready'); },
};
function setState(s) { const sim = $('#sim'); if (sim) sim.value = s; S.state = s; if (s === 'preparing') { S.prep.done = 7; S.dialog = 'prepare'; } else if (S.dialog === 'prepare') S.dialog = null; if (s === 'phone') { S.cam = 'phone'; S.size = '1080p30'; } if (s === 'ready' && !S.dialog) develop = 1; render(); $$('.review [data-state]').forEach((b) => b.classList.toggle('on', b.dataset.state === s)); }
document.addEventListener('click', (e) => { const el = e.target.closest('[data-act]'); if (el && ACT[el.dataset.act]) { if (el.dataset.act === 'scrim' && e.target !== el) return; ACT[el.dataset.act](el, e); return; } if (S.popup && !e.target.closest('.popup')) closePopup(); });
document.addEventListener('input', (e) => { const el = e.target; if (!el.matches('input[type=range]')) return; const id = el.dataset.bind, v = +el.value; el.style.setProperty('--p', ((v - el.min) / (el.max - el.min) * 100) + '%'); if (el.parentElement) el.parentElement.style.setProperty('--pn', (v - el.min) / (el.max - el.min));
  const o = $('#' + id + '-o'), fmt = { blur: (x) => x + '%', soft: (x) => x, dist: (x) => (x / 100).toFixed(2), zoom: (x) => (x / 100).toFixed(2) + '×', vig: (x) => (x > 0 ? '+' : '') + (x / 100).toFixed(2), sharp: (x) => (x / 100).toFixed(2), amt: (x) => x + '%' }[id]; if (o) o.textContent = fmt(v);
  if (id === 'blur') S.blur = v; if (id === 'soft') S.soft = v; if (id === 'amt') S.audio.amt = v;
  if (['dist', 'zoom', 'vig', 'sharp'].includes(id)) { S.lens[id] = v; S.lens.preset = 'custom'; const b = $('#b-lens .v'); if (b) b.textContent = 'Custom'; }
  refreshLight(); });
document.addEventListener('dblclick', (e) => { const el = e.target; if (!el.matches('input[type=range]')) return; const d = { blur: 70, soft: 9, dist: 45, zoom: 100, vig: 0, sharp: 0, amt: 100 }[el.dataset.bind]; el.value = d; el.dispatchEvent(new Event('input', { bubbles: true })); });
document.addEventListener('keydown', (e) => { if (e.target.matches('input,textarea,select') && e.key !== 'Escape') return;
  if (e.key === 'Escape') { if (S.popup) closePopup(); else if (S.dialog && S.dialog !== 'prepare') ACT['close-dialog'](); return; }
  if (e.key === ' ' && !e.target.closest('button')) { e.preventDefault(); ACT.live(); }
  else if (e.key === 'c' || e.key === 'C') ACT.compare(); else if (e.key === 'm' || e.key === 'M') ACT.mirror();
  else if ('1234'.includes(e.key) && e.key) { S.tab = ['effects', 'lens', 'audio', 'engine'][+e.key - 1]; render(); }
  else if ((e.key === 'Enter') && e.target.closest('.st')) e.target.closest('.st').dispatchEvent(new MouseEvent('click', { bubbles: true })); });

/* ---------------- review bar ---------------- */
function buildReview() {
  $('.review').innerHTML = `<b>RedCast Studio</b><span>design lab</span><div class="grp" id="skins">${Object.entries(SKINS).filter(([k]) => k === 'canon' || new URLSearchParams(location.search).get('all')).map(([k, v]) => `<button data-skin="${k}" title="${v.tag}">${v.name}</button>`).join('')}</div>
  <button id="notes-btn" style="border:1px solid #2a2a30;border-radius:6px">About this direction</button><div class="sp"></div>
  <label>Simulate <select id="sim">${Object.entries(STATES).map(([k, v]) => `<option value="${k}">${v}</option>`).join('')}</select></label>
  <label><input type="checkbox" id="rm"> Reduce motion</label><span style="color:#8a8a96">Keys: Space live · C compare · M mirror · 1–4 tabs · Esc</span>`;
  const mark = () => { $$('#skins button').forEach((b) => b.classList.toggle('on', b.dataset.skin === S.skin)); };
  $('#skins').addEventListener('click', (e) => { const b = e.target.closest('button'); if (!b) return; S.skin = b.dataset.skin; mark(); renderNotes(); develop = 1; render(); const u = new URL(location); u.searchParams.set('skin', S.skin); history.replaceState(null, '', u); });
  $('#sim').addEventListener('change', (e) => setState(e.target.value));
  $('#rm').addEventListener('change', (e) => { S.reduced = e.target.checked; document.body.classList.toggle('reduced', S.reduced); });
  $('#notes-btn').addEventListener('click', () => { S.notes = !S.notes; $('.notes').classList.toggle('open', S.notes); });
  mark(); renderNotes();
}
function renderNotes() { const k = SKINS[S.skin], n = k.notes; $('.notes').innerHTML = `<h3>${k.name}</h3><div style="color:#8a8a96;font-size:12px">${k.tag}</div><h4>Thesis</h4>${n.thesis}<h4>Signature move</h4>${n.sig}<h4>Palette and type</h4>${n.palette}<h4>Honest risk</h4>${n.risk}`; }
function tickMeter() { const m = $('#meter'); if (m) m.style.width = (S.audio.noise ? 22 + Math.random() * 38 : 30 + Math.random() * 50) + '%'; const f = $('#fpsv'), l = $('#latv'), a = $('#s-fps'), b = $('#s-lat'); if (f) f.textContent = S.fps.toFixed(1); if (l) l.textContent = S.lat; if (a) a.textContent = S.fps.toFixed(1); if (b) b.textContent = S.lat + ' ms'; if (S.dialog === 'prepare' && S.state === 'preparing' && S.prep.done < S.prep.total) { S.prep.done += 1; render(); } }
function init() {
  const q = new URLSearchParams(location.search); if (SKINS[q.get('skin')]) S.skin = q.get('skin'); if (['effects', 'lens', 'audio', 'engine'].includes(q.get('tab'))) S.tab = q.get('tab');
  if (q.get('compare') === '1') S.compare = true; if (q.get('live') === '0') S.live = false; if (q.get('dialog')) S.dialog = q.get('dialog'); if (q.get('open') === 'lens') S.tab = 'lens';
  if (STATES[q.get('state')]) { S.state = q.get('state'); if (S.state === 'preparing') { S.dialog = 'prepare'; } if (S.state === 'phone') { S.cam = 'phone'; S.size = '1080p30'; } }
  if (q.get('cam') === 'phone') { S.cam = 'phone'; S.size = '1080p30'; } if (q.get('reduced') === '1') { S.reduced = true; document.body.classList.add('reduced'); }
  buildReview(); develop = 1; render(); $('#sim').value = S.state; requestAnimationFrame(frame); setInterval(tickMeter, 900);
  const o = q.get('popup'); if (o) setTimeout(() => { const a = { source: '#b-source', size: '#b-size', lens: '#b-lens', mic: '#b-mic' }[o]; if (a && $(a)) $(a).click(); }, 300);
  if (q.get('notes') === '1') { S.notes = true; $('.notes').classList.add('open'); }
  window.addEventListener('resize', () => { const sg = $('#signal'); if (sg) sg.innerHTML = signalStrip(); });
}
document.addEventListener('DOMContentLoaded', init);
})();

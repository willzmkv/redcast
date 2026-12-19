/* Contextual help for every control. Shows after a short pause on hover (or keyboard focus) and says what REALLY changes:
   the effect on the picture, the cost, the shortcut. Copy describes the engine as it behaves today. */
(() => {
const TIPS = {
  /* quick effects */
  'tile:bg': { t: 'Background', b: 'Separates you from the room with a neural matte computed on the GPU, then blurs, replaces or removes what is behind you.', c: 'GPU time on every frame (about 24 ms at 720p in Quality mode).' },
  'tile:lens': { t: 'Lens', b: 'Straightens wide-angle distortion, crops to a longer focal length and adjusts vignette and sharpness before any other effect sees the picture.', c: 'Under 1 ms on the GPU. A crop trades resolution for framing.' },
  'tile:frame': { t: 'Auto-frame', b: 'Finds your face and pans and zooms the picture to keep you centered. The output size does not change.', c: 'Face detection runs on the CPU for now. Zoomed framing is a digital crop, so it looks softer.' },
  'tile:eye': { t: 'Eye contact', b: 'Redirects your gaze toward the lens using face landmarks. Natural keeps blinks and glances; Gaze lock holds your eyes on the camera.', c: 'CPU for now, and it turns off frame pipelining: delay drops a little, frame rate may drop too.' },
  'tile:relight': { t: 'Relight', b: 'Adds a soft key light on your face using landmarks. The room is not changed.', c: 'CPU for now, and it turns off frame pipelining.' },
  'tile:beauty': { t: 'Beauty', b: 'Skin smoothing, denoise, enhance and edge darkening on the face area, with Natural, Broadcast and Glamour presets.', c: 'CPU for now, and it turns off frame pipelining.' },
  'tile:noise': { t: 'Noise removal', b: 'Cleans fans, keyboard and room noise from your microphone before it reaches RedCast Mic.', c: 'High strength can make a voice sound thin.' },
  'tile:fx': { t: 'Voice FX', b: 'EQ, compression and gate presets (Studio and others). Runs after noise removal and changes the tone of your voice, not what you say.' },
  /* background + quality */
  'seg:mode:blur': { t: 'Blur', b: 'Keeps your room, softened. The strength slider sets how far it blurs.', c: 'Cheapest mode: it runs entirely on the GPU.' },
  'seg:mode:replace': { t: 'Replace', b: 'Puts an image behind you. Edges around hair need a finer matte.', c: 'Part of the matte work is on the CPU today, so expect fewer frames per second (about 21 in our tests).' },
  'seg:mode:remove': { t: 'Remove', b: 'Fills the background with solid green so OBS or another app can key it out.', c: 'Matte edge cleanup is on the CPU today.' },
  'seg:quality:quality': { t: 'Quality', b: 'The largest matting network (ResNet-50). Cleanest hair and fingers.', c: 'About 24 ms per frame at 720p on an RX 7700 XT. Uses the most GPU.' },
  'seg:quality:balanced': { t: 'Balanced', b: 'A mid-size network at a higher internal resolution. Edges a little softer than Quality.', c: 'Noticeably lighter on the GPU.' },
  'seg:quality:fast': { t: 'Fast', b: 'The smallest network at low internal resolution. Best while a game runs at the same time; hair edges are soft.', c: 'Least GPU of the four.' },
  'seg:quality:auto': { t: 'Auto', b: 'Starts at Quality and steps down only while a session runs, if the frame rate falls below target.', c: 'Never changes the mode you saved.' },
  'seg:precision:fp16': { t: 'fp16 (half precision)', b: 'About 1.3 times faster on RDNA GPUs; differences from fp32 stay below what you can see in our tests.' },
  'seg:precision:fp32': { t: 'fp32 (full precision)', b: 'Exact reference output.', c: 'Slower and uses more video memory. Use it to check a suspected artifact.' },
  'seg:aengine:auto': { t: 'Auto', b: 'Uses DeepFilterNet when it is installed and RNNoise otherwise.' },
  'seg:aengine:rnnoise': { t: 'RNNoise', b: 'Light and fast. Good for steady noise like fans.', c: 'Less effective on voices in the background.' },
  'seg:aengine:deepfilter': { t: 'DeepFilterNet', b: 'Neural denoiser. Handles speech-like noise better.', c: 'Uses more CPU.' },
  /* sliders */
  'sl:blur': { t: 'Blur strength', b: 'Sets how many pixels the background is softened (a Gaussian sigma from 1.5 to 60). Large values are computed at quarter resolution, so they cost less than they look.', d: 'Double-click to reset (70%).' },
  'sl:soft': { t: 'Edge softness', b: 'Feathers the border between you and the background. Low is a crisp cut-out. High hides matte jitter around hair, and very high looks like a halo.', d: 'Range 1 to 25. Double-click resets to 9.' },
  'sl:dist': { t: 'Distortion fix', b: 'Pulls the edges of the frame toward the centre so straight lines stay straight. Positive values correct barrel (wide-angle) distortion; negative adds it. The picture is zoomed just enough to avoid empty corners.', d: 'Double-click resets to the preset value.' },
  'sl:zoom': { t: 'Zoom (focal crop)', b: 'A digital crop around the centre, like a longer lens: 1.45x shows what a lens about 1.45 times longer would. It is not optics, so detail comes from fewer pixels.', c: 'Send 1080p from a phone to keep it sharp at 720p output.' },
  'sl:vig': { t: 'Vignette', b: 'Darkens the corners (+) or lifts them (-). Many webcams fall off at the corners; a slightly negative value evens that out.' },
  'sl:sharp': { t: 'Sharpen', b: 'A 3x3 unsharp mask that brings back detail lost to the lens and to MJPEG compression.', c: 'Above about 0.5 it starts to show halos and noise.' },
  'sl:amt': { t: 'Noise removal strength', b: 'How hard the denoiser cuts.', c: 'Above about 80% voices can sound thin.' },
  /* bottom bar and chips */
  'source': { t: 'Source', b: 'The camera RedCast reads. Switching restarts capture for about a second and keeps your effects.' },
  'size': { t: 'Size and frame rate', b: 'What the camera is asked to deliver. Phones can send more than the output and are scaled down to it.', c: 'Engines are prepared per size; a size without prepared engines shows the preparing screen first.' },
  'plus': { t: 'Add a phone or network camera', b: 'RedCast connects to a camera app on the phone (IP Webcam, DroidCam or any RTSP app). Nothing is opened on this PC.' },
  'compare': { t: 'Compare', b: 'Splits the preview: the original camera on the left, the RedCast result on the right. Drag the line to move it.', c: 'Only changes what you see here. Apps still receive the processed picture.', k: 'C' },
  'grid': { t: 'Grid', b: 'Draws rule-of-thirds lines over the preview to help you frame yourself.', c: 'Only on this preview. The lines are never sent to the virtual camera.' },
  'mirror': { t: 'Mirror', b: 'Flips the picture left to right, like looking in a mirror.', c: 'It is applied to what you broadcast too, so on-screen text and whiteboards read backwards for viewers.', k: 'M' },
  'live': { t: 'Broadcast', b: 'Starts or stops publishing "RedCast Camera". Zoom, Meet, Discord and OBS can pick it in their camera list.', c: 'When stopped, apps that use it receive a black picture.', k: 'Space' },
  'lens-look': { t: 'Lens look', b: 'Presets that set all four lens sliders at once. Moving any slider afterwards switches to Custom without losing your values.' },
  'lens-toggle': { t: 'Lens correction', b: 'Turns the whole lens stage on or off. Off bypasses it; your slider values are kept.' },
  'mic': { t: 'Microphone', b: 'The input RedCast cleans and publishes as "RedCast Mic".' },
  /* tabs, chips, readouts */
  'prepare': { t: 'Prepare engines now', b: 'Compiles the matting engines and GPU kernels for your camera sizes ahead of time. Takes a few minutes once; results are cached on disk.', c: 'Nothing is ever compiled during a live session; until engines are ready the preview stays hidden.' },
  'tab:effects': { t: 'Effects', b: 'Quick effect switches, background mode and quality.', k: '1' },
  'tab:lens': { t: 'Lens', b: 'Distortion, focal crop, vignette and sharpness.', k: '2' },
  'tab:audio': { t: 'Audio', b: 'Microphone, noise removal and voice effects.', k: '3' },
  'tab:engine': { t: 'Engine', b: 'GPU, precision and the engines prepared for your camera sizes.', k: '4' },
  'chip-cam': { t: 'Camera', b: 'The active camera and its mode. Click to switch source.' },
  'chip-gpu': { t: 'GPU', b: 'The GPU running the matting engines. Click for engine details.' },
  'chip-vcam': { t: 'RedCast Camera', b: 'The virtual camera other apps see. A red lamp means it is live.' },
  'chip-fps': { t: 'Output rate and delay', b: 'Frames per second leaving RedCast and the delay from camera to output. A webcam in low light may deliver fewer than 30 frames itself.' },
  'stat:fps': { t: 'FPS', b: 'Frames per second delivered to the virtual camera.' },
  'stat:latency': { t: 'Latency', b: 'Time from the camera frame to the output frame. Lower is better for calls.' },
  'stat:gpu': { t: 'GPU', b: 'GPU load caused by RedCast: matting and post-processing.' },
  'stat:cpu': { t: 'CPU', b: 'CPU used by RedCast.', c: 'Includes the GPU runtime’s wait threads, so it can look high even when the GPU does the work.' },
  'settings': { t: 'Settings', b: 'Language, startup, tray and motion preferences.' },
  'about': { t: 'About', b: 'Version, licence and credits.' },
  'split': { t: 'Compare divider', b: 'Drag to move, arrow keys to nudge, double-click to centre.' },
};
const $ = (s, r = document) => r.querySelector(s);
function keyFor(el) {
  let n;
  if ((n = el.closest('.tile[data-k]'))) return 'tile:' + n.dataset.k;
  if ((n = el.closest('.seg button[data-act=seg]'))) return `seg:${n.dataset.id}:${n.dataset.v}`;
  if ((n = el.closest('.sl'))) { const i = n.querySelector('input[data-bind]'); return i ? 'sl:' + i.dataset.bind : null; }
  if ((n = el.closest('#b-source,[data-act=open-source]'))) return n.classList.contains('chip') ? 'chip-cam' : 'source';
  if (el.closest('#b-size')) return 'size'; if (el.closest('#b-lens')) return 'lens-look'; if (el.closest('#b-mic')) return 'mic';
  if (el.closest('[data-act=compare]')) return 'compare'; if (el.closest('[data-act=mirror]')) return 'mirror'; if (el.closest('[data-act=grid]')) return 'grid'; if (el.closest('[data-act=live]')) return 'live';
  if (el.closest('.bar [data-act=dialog][data-d=phone]')) return 'plus';
  if (el.closest('.top [data-act=dialog][data-d=settings]')) return 'settings'; if (el.closest('.top [data-act=dialog][data-d=about]')) return 'about';
  if (el.closest('[data-act=dialog][data-d=prepare]')) return 'prepare';
  if (el.closest('[data-act=lens-toggle]')) return 'lens-toggle'; if (el.closest('#split')) return 'split';
  if ((n = el.closest('.tab[data-tab]'))) return 'tab:' + n.dataset.tab;
  if ((n = el.closest('.chip'))) { const x = n.textContent; if (n.dataset.act === 'tab') return 'chip-gpu'; if (/RedCast Camera/.test(x)) return 'chip-vcam'; if (/fps/i.test(x) && /ms/.test(x)) return 'chip-fps'; return null; }
  if ((n = el.closest('.stat'))) return 'stat:' + n.querySelector('small').textContent.trim().toLowerCase();
  return null;
}
let tipEl = null, tipFor = null, timer = 0, warm = 0;
function hide() { clearTimeout(timer); timer = 0; if (tipEl) { tipEl.remove(); tipEl = null; } tipFor = null; }
function show(target, key) {
  const d = TIPS[key]; if (!d || !document.contains(target)) return;
  const vp = $('.viewport'), el = document.createElement('div'); el.className = 'tip'; el.setAttribute('role', 'tooltip'); el.id = 'tip';
  el.innerHTML = `<b>${d.t}${d.k ? ` <kbd>${d.k}</kbd>` : ''}</b><p>${d.b}</p>${d.c ? `<div class="tx"><i>Cost</i><span>${d.c}</span></div>` : ''}${d.d ? `<div class="tx"><i>Tip</i><span>${d.d}</span></div>` : ''}`;
  vp.appendChild(el);
  const vr = vp.getBoundingClientRect(), tr = target.getBoundingClientRect(), w = el.offsetWidth, h = el.offsetHeight;
  let left = tr.left - vr.left + Math.min(24, tr.width / 2) - 24, top = tr.bottom - vr.top + 10, up = false;
  if (top + h > vr.height - 8) { top = tr.top - vr.top - h - 10; up = true; }
  left = Math.max(8, Math.min(left, vr.width - w - 8));
  el.style.left = left + 'px'; el.style.top = Math.max(8, top) + 'px'; el.style.setProperty('--ax', Math.max(12, Math.min(w - 24, tr.left - vr.left + Math.min(24, tr.width / 2) - left - 5)) + 'px');
  if (up) el.classList.add('up');
  target.setAttribute('aria-describedby', 'tip'); tipEl = el; warm = Date.now();
}
function arm(target) {
  const key = keyFor(target); if (!key || !TIPS[key] || $('.popup') || $('.scrim')) return;
  if (tipFor === target) return; hide(); tipFor = target;
  const delay = Date.now() - warm < 1600 ? 140 : 650;            // after the first tip, neighbours answer quickly
  timer = setTimeout(() => show(target, key), delay);
}
document.addEventListener('pointerover', (e) => { const t = e.target.closest('.tile,.seg button,.sl,.select,.chip,[data-act=compare],[data-act=mirror],[data-act=grid],[data-act=live],.bar .ibtn,.top .ibtn,.tab,.stat,[data-act=lens-toggle],#split'); if (t) arm(t); else hide(); });
document.addEventListener('pointerout', (e) => { if (tipFor && !tipFor.contains(e.relatedTarget)) { if (tipEl) warm = Date.now(); hide(); } });
document.addEventListener('pointerdown', hide, true); document.addEventListener('wheel', hide, { passive: true }); document.addEventListener('keydown', (e) => { if (e.key === 'Escape' || e.key === 'Tab') hide(); }, true);
document.addEventListener('focusin', (e) => { if (e.target.matches(':focus-visible')) { const t = e.target.closest('.tile,.seg button,.sl,.select,.chip,[data-act],.tab,#split'); if (t) arm(t); } });
document.addEventListener('focusout', hide);
new MutationObserver(() => { if (tipFor && !document.contains(tipFor)) hide(); }).observe(document.body, { childList: true, subtree: true });
window.__tips = { TIPS, keyFor, show, hide };
/* ?selftest=1: clicking an effect cell must not rebuild the picture or lose focus (no flash/pulse) */
if (new URLSearchParams(location.search).get('selftest')) setTimeout(() => {
  const cv = document.querySelector('#cv'), btn = document.querySelector('.tile[data-k=eye]'); btn.focus();
  const before = btn.getAttribute('aria-pressed'); btn.click();
  const sameCanvasAfterTile = document.querySelector('#cv') === cv, sameButton = document.querySelector('.tile[data-k=eye]') === btn, focusKept = document.activeElement === btn, toggled = btn.getAttribute('aria-pressed') !== before;
  document.querySelector('.tab[data-tab=lens]').click(); const sameCanvasAfterTab = document.querySelector('#cv') === cv;
  const pre = document.createElement('pre'); pre.id = 'selftest'; pre.textContent = `SELFTEST tile:canvasKept=${sameCanvasAfterTile} buttonKept=${sameButton} focusKept=${focusKept} toggled=${toggled} | tab:canvasKept=${sameCanvasAfterTab}`; document.body.appendChild(pre);
}, 900);
/* review helpers: ?tip=<key> pins a tip on load; ?audit=1 lists controls that have no help text */
const q = new URLSearchParams(location.search);
if (q.get('tip')) setTimeout(() => { const want = q.get('tip'); const el = [...document.querySelectorAll('button,.sl,.tile,.stat,.chip,.tab,#split')].find((e) => keyFor(e) === want); if (el) show(el, want); }, 500);
if (q.get('audit')) setTimeout(() => {
  const missing = new Set(), seen = new Set();
  for (const tab of ['effects', 'lens', 'audio', 'engine']) {
    document.querySelector(`.tab[data-tab=${tab}]`).click();
    document.querySelectorAll('.app button, .app .sl, .app .stat, .app #split').forEach((e) => {
      if (e.closest('.review') || e.matches('.sw:not(.tile .sw)') && !e.matches('[data-act=lens-toggle]')) return;
      const k = keyFor(e); const label = (e.getAttribute('aria-label') || e.textContent || e.className).trim().slice(0, 40).replace(/\s+/g, ' ');
      if (!k) missing.add(`${tab}: ${e.tagName.toLowerCase()} "${label}" [${e.dataset.act || ''}]`); else if (!TIPS[k]) missing.add(`${tab}: key without text ${k}`); else seen.add(k);
    });
  }
  const unused = Object.keys(TIPS).filter((k) => !seen.has(k));
  const pre = document.createElement('pre'); pre.id = 'audit'; pre.textContent = `AUDIT missing(${missing.size}):\n${[...missing].join('\n')}\nunused tips(${unused.length}): ${unused.join(', ')}`; document.body.appendChild(pre);
}, 600);
})();

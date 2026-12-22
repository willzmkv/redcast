//! Post-processing on the GPU (wgpu, Direct3D 12): matte refinement, blurred background and compositing, in compute
//! shaders. The CPU versions in `effects.rs` are the reference; the tests here run both on the same input and require
//! the pictures to agree.

use crate::depth::{DepthMap, DEPTH_SIZE};
use crate::effects::{self, BlurKind, Effects, Mode};
use redcast_server::Frame;
use std::sync::Arc;

const SHADER: &str = r#"
struct Params {
  a: vec4<u32>,   // w, h, sw, sh
  b: vec4<u32>,   // mode, mirror, dilate radius, blur radius
  c: vec4<u32>,   // small blur radius, downscale factor, no matte (1 = the whole picture is the person), lens on
  d: vec4<f32>,   // sigmoid k, midpoint, s0, scale
  e: vec4<f32>,   // keep (1 - dim), desaturate, use fgimg (1 = yes), sharp background (blur 0)
  f: vec4<f32>,   // lens k1, k2, zoom, half diagonal
  g: vec4<f32>,   // lens vignette (already x 0.45), sharpen amount, background blur radius fraction, blur fade-in (0..1)
  h: vec4<f32>,   // lens blur: on (1), focus depth, largest radius in pixels, highlight gain
  i: vec4<u32>,   // lens blur: depth map side, half-resolution width, half-resolution height, 0
};
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> frame: array<u32>;
@group(0) @binding(2) var<storage, read_write> alpha_a: array<f32>;
@group(0) @binding(3) var<storage, read_write> alpha_b: array<f32>;
@group(0) @binding(4) var<storage, read_write> small_a: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> small_b: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> image: array<u32>;
@group(0) @binding(7) var<storage, read_write> outp: array<u32>;
@group(0) @binding(9) var<storage, read_write> depth: array<f32>;       // 0 far .. 1 near, square
@group(0) @binding(10) var<storage, read_write> bokeh: array<vec4<f32>>; // lens blur result at half resolution
@group(0) @binding(8) var<storage, read_write> fgimg: array<u32>;   // the person's colour at the edge (when e.z = 1)

fn unpack(p: u32) -> vec3<f32> {
  return vec3<f32>(f32(p & 255u), f32((p >> 8u) & 255u), f32((p >> 16u) & 255u));
}

// ---- spikes: thin slivers of matte that run along a line of the room (`effects::remove_spikes`) ----

fn alpha_at(x: i32, y: i32) -> f32 {
  return alpha_a[u32(clamp(y, 0, i32(P.a.y) - 1)) * P.a.x + u32(clamp(x, 0, i32(P.a.x) - 1))];
}

fn eroded(x: i32, y: i32) -> f32 {
  var m = 1.0;
  for (var dy = -2; dy <= 2; dy = dy + 1) {
    for (var dx = -2; dx <= 2; dx = dx + 1) { m = min(m, alpha_at(x + dx, y + dy)); }
  }
  return m;
}

fn apart(p: u32, q: u32) -> i32 {
  let d = abs(vec3<i32>(unpack(p)) - vec3<i32>(unpack(q)));
  return max(d.x, max(d.y, d.z));
}

fn runs_on(x: i32, y: i32) -> bool {
  let w = i32(P.a.x); let h = i32(P.a.y);
  let me = frame[u32(y * w + x)];
  for (var dy = -4; dy <= 4; dy = dy + 1) {
    for (var dx = -4; dx <= 4; dx = dx + 1) {
      if (max(abs(dx), abs(dy)) != 4) { continue; }
      let flat_line = abs(dx) == 4;
      var outside = 0;
      for (var s = 1; s <= 24; s = s + 1) {
        let cx = x + ((dx * s + 2) >> 2u);
        let cy = y + ((dy * s + 2) >> 2u);
        var best = 256;
        var a = 1.0;
        for (var o = -1; o <= 1; o = o + 1) {
          let qx = select(cx + o, cx, flat_line);
          let qy = select(cy, cy + o, flat_line);
          if (qx < 0 || qy < 0 || qx >= w || qy >= h) { continue; }
          let q = u32(qy * w + qx);
          let d = apart(me, frame[q]);
          if (d < best) { best = d; a = alpha_a[q]; }
        }
        if (best >= 24) { break; }
        outside = select(0, outside + 1, a < 0.02);
        if (outside == 4) { return true; }
      }
    }
  }
  return false;
}

@compute @workgroup_size(8, 8, 1)
fn despike(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let i = g.y * P.a.x + g.x;
  let x = i32(g.x); let y = i32(g.y);
  var a = alpha_a[i];
  if (a > 0.1 && a - eroded(x, y) > 0.1) {
    var opened = 0.0;
    for (var dy = -2; dy <= 2; dy = dy + 1) {
      for (var dx = -2; dx <= 2; dx = dx + 1) {
        let qx = x + dx; let qy = y + dy;
        if (qx < 0 || qy < 0 || qx >= i32(P.a.x) || qy >= i32(P.a.y)) { continue; }
        opened = max(opened, eroded(qx, qy));
      }
    }
    if (a - opened > 0.1 && runs_on(x, y)) { a = opened; }
  }
  alpha_b[i] = a;
}

// reads what `despike` wrote
@compute @workgroup_size(8, 8, 1)
fn sigmoid(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let i = g.y * P.a.x + g.x;
  let s = 1.0 / (1.0 + exp(-(P.d.x * (alpha_b[i] - P.d.y))));
  alpha_a[i] = clamp((s - P.d.z) * P.d.w, 0.0, 1.0);
}

@compute @workgroup_size(8, 8, 1)
fn dilate_h(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let r = i32(P.b.z);
  var m = 0.0;
  for (var d = -r; d <= r; d = d + 1) {
    let x = clamp(i32(g.x) + d, 0, i32(P.a.x) - 1);
    m = max(m, alpha_a[g.y * P.a.x + u32(x)]);
  }
  alpha_b[g.y * P.a.x + g.x] = m;
}

@compute @workgroup_size(8, 8, 1)
fn dilate_v(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let r = i32(P.b.z);
  var m = 0.0;
  for (var d = -r; d <= r; d = d + 1) {
    let y = clamp(i32(g.y) + d, 0, i32(P.a.y) - 1);
    m = max(m, alpha_b[u32(y) * P.a.x + g.x]);
  }
  alpha_a[g.y * P.a.x + g.x] = m;
}

@compute @workgroup_size(8, 8, 1)
fn blur_h(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let r = i32(P.b.w);
  var s = 0.0;
  for (var d = -r; d <= r; d = d + 1) {
    let x = clamp(i32(g.x) + d, 0, i32(P.a.x) - 1);
    s = s + alpha_a[g.y * P.a.x + u32(x)];
  }
  alpha_b[g.y * P.a.x + g.x] = s / f32(2 * r + 1);
}

@compute @workgroup_size(8, 8, 1)
fn blur_v(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let r = i32(P.b.w);
  var s = 0.0;
  for (var d = -r; d <= r; d = d + 1) {
    let y = clamp(i32(g.y) + d, 0, i32(P.a.y) - 1);
    s = s + alpha_b[u32(y) * P.a.x + g.x];
  }
  alpha_a[g.y * P.a.x + g.x] = s / f32(2 * r + 1);
}

@compute @workgroup_size(8, 8, 1)
fn downscale(@builtin(global_invocation_id) g: vec3<u32>) {
  let w = P.a.x; let h = P.a.y; let sw = P.a.z; let sh = P.a.w;
  if (g.x >= sw || g.y >= sh) { return; }
  let y0 = g.y * h / sh;
  let y1 = min(max((g.y + 1u) * h / sh, y0 + 1u), h);
  let x0 = g.x * w / sw;
  let x1 = min(max((g.x + 1u) * w / sw, x0 + 1u), w);
  var acc = vec4<f32>(0.0);
  for (var y = y0; y < y1; y = y + 1u) {
    for (var x = x0; x < x1; x = x + 1u) {
      let t = 1.0 - alpha_a[y * w + x];
      let wt = t * t;                       // how much this pixel counts as background
      acc = acc + vec4<f32>(unpack(frame[y * w + x]) * wt, wt);
    }
  }
  small_a[g.y * sw + g.x] = acc / f32((y1 - y0) * (x1 - x0));
}

@compute @workgroup_size(8, 8, 1)
fn sblur_h(@builtin(global_invocation_id) g: vec3<u32>) {
  let sw = P.a.z; let sh = P.a.w;
  if (g.x >= sw || g.y >= sh) { return; }
  let r = i32(P.c.x);
  let fr = P.g.z;                              // fractional part of the radius: the two outer taps count that much
  var s = vec4<f32>(0.0);
  for (var d = -r; d <= r; d = d + 1) {
    let x = clamp(i32(g.x) + d, 0, i32(sw) - 1);
    s = s + small_a[g.y * sw + u32(x)];
  }
  let xl = clamp(i32(g.x) - r - 1, 0, i32(sw) - 1);
  let xr = clamp(i32(g.x) + r + 1, 0, i32(sw) - 1);
  s = s + (small_a[g.y * sw + u32(xl)] + small_a[g.y * sw + u32(xr)]) * fr;
  small_b[g.y * sw + g.x] = s / (f32(2 * r + 1) + 2.0 * fr);
}

@compute @workgroup_size(8, 8, 1)
fn sblur_v(@builtin(global_invocation_id) g: vec3<u32>) {
  let sw = P.a.z; let sh = P.a.w;
  if (g.x >= sw || g.y >= sh) { return; }
  let r = i32(P.c.x);
  let fr = P.g.z;
  var s = vec4<f32>(0.0);
  for (var d = -r; d <= r; d = d + 1) {
    let y = clamp(i32(g.y) + d, 0, i32(sh) - 1);
    s = s + small_b[u32(y) * sw + g.x];
  }
  let yl = clamp(i32(g.y) - r - 1, 0, i32(sh) - 1);
  let yr = clamp(i32(g.y) + r + 1, 0, i32(sh) - 1);
  s = s + (small_b[u32(yl) * sw + g.x] + small_b[u32(yr) * sw + g.x]) * fr;
  small_a[g.y * sw + g.x] = s / (f32(2 * r + 1) + 2.0 * fr);
}

// ---- lens blur: the blur grows with the distance from the focus plane, with disc-shaped bokeh ----

fn depth_at(px: vec2<f32>) -> f32 {
  let n = P.i.x;
  let size = f32(n);
  let u = clamp(px.x / f32(P.a.x) * size - 0.5, 0.0, size - 1.0);
  let v = clamp(px.y / f32(P.a.y) * size - 0.5, 0.0, size - 1.0);
  let x0 = u32(floor(u)); let y0 = u32(floor(v));
  let x1 = min(x0 + 1u, n - 1u); let y1 = min(y0 + 1u, n - 1u);
  let fx = u - floor(u); let fy = v - floor(v);
  let top = depth[y0 * n + x0] * (1.0 - fx) + depth[y0 * n + x1] * fx;
  let bot = depth[y1 * n + x0] * (1.0 - fx) + depth[y1 * n + x1] * fx;
  return top * (1.0 - fy) + bot * fy;
}

// radius of the circle of confusion, in full-size pixels, for something at depth d
fn coc_of(d: f32) -> f32 {
  return clamp(abs(P.h.y - d) / 0.4, 0.0, 1.0) * P.h.z;
}

@compute @workgroup_size(8, 8, 1)
fn lens_bokeh(@builtin(global_invocation_id) g: vec3<u32>) {
  let w = P.a.x; let h = P.a.y;
  let hw = P.i.y; let hh = P.i.z;
  if (g.x >= hw || g.y >= hh) { return; }
  let p = vec2<f32>(f32(g.x * 2u) + 1.0, f32(g.y * 2u) + 1.0);
  let own_i = min(u32(p.y), h - 1u) * w + min(u32(p.x), w - 1u);
  let own = unpack(frame[own_i]);
  let r = coc_of(depth_at(p));
  var acc = vec4<f32>(0.0);
  // every pixel turns the sample pattern by its own angle, so the few samples scatter as fine noise instead of a grid
  let spin = 6.2831853 * fract(52.9829189 * fract(dot(vec2<f32>(g.xy), vec2<f32>(0.06711056, 0.00583715))));
  for (var k = 0u; k < 96u; k = k + 1u) {
    let rr = sqrt((f32(k) + 0.5) / 96.0);
    let th = f32(k) * 2.3999632 + spin;
    let off = vec2<f32>(cos(th), sin(th)) * rr * r;
    let sp = p + off;
    let sx = u32(clamp(sp.x, 0.0, f32(w) - 1.0));
    let sy = u32(clamp(sp.y, 0.0, f32(h) - 1.0));
    let si = sy * w + sx;
    let t = 1.0 - alpha_a[si];
    let bgw = t * t;                              // the person never lends colour to the blur
    let sc = unpack(frame[si]);
    let dist = length(off);
    // a sample only reaches this pixel if its own circle of confusion is wide enough: something sharp and close
    // does not smear over what is behind it
    let cover = clamp((coc_of(depth_at(sp)) - dist) / 1.5 + 1.0, 0.0, 1.0);
    let luma = 0.2126 * sc.r + 0.7152 * sc.g + 0.0722 * sc.b;
    let bright = 1.0 + P.h.w * max(0.0, luma - 190.0) / 65.0;   // highlights bloom into discs, as in a lens
    let wt = bgw * cover * bright;
    acc = acc + vec4<f32>(sc * wt, wt);
  }
  if (acc.a < 1e-4) {
    bokeh[g.y * hw + g.x] = vec4<f32>(own, 0.0);
  } else {
    bokeh[g.y * hw + g.x] = vec4<f32>(acc.rgb / acc.a, 1.0);
  }
}

@compute @workgroup_size(8, 8, 1)
fn composite(@builtin(global_invocation_id) g: vec3<u32>) {
  let w = P.a.x; let h = P.a.y; let sw = P.a.z; let sh = P.a.w;
  if (g.x >= w || g.y >= h) { return; }
  let sx = select(g.x, w - 1u - g.x, P.b.y == 1u);   // mirror: the picture is composed, then flipped
  let i = g.y * w + sx;
  let a = select(alpha_a[i], 1.0, P.c.z == 1u);
  let fg = unpack(frame[i]);
  var rgb = fg;
  if (a < 0.999) {
    var bg = vec3<f32>(0.0);
    if (P.b.x == 0u && P.h.x > 0.5) {
      // lens blur: bilinear from the half-resolution result
      let hw = P.i.y; let hh = P.i.z;
      let fx = clamp((f32(sx) + 0.5) / 2.0 - 0.5, 0.0, f32(hw - 1u));
      let fy = clamp((f32(g.y) + 0.5) / 2.0 - 0.5, 0.0, f32(hh - 1u));
      let x0 = u32(floor(fx)); let y0 = u32(floor(fy));
      let x1 = min(x0 + 1u, hw - 1u); let y1 = min(y0 + 1u, hh - 1u);
      let wx = fx - f32(x0); let wy = fy - f32(y0);
      let top = bokeh[y0 * hw + x0].rgb * (1.0 - wx) + bokeh[y0 * hw + x1].rgb * wx;
      let bot = bokeh[y1 * hw + x0].rgb * (1.0 - wx) + bokeh[y1 * hw + x1].rgb * wx;
      let blurred = top * (1.0 - wy) + bot * wy;
      // the result is half size: where the blur is small the full-size pixel keeps the detail (what is at the focus stays sharp)
      let r = coc_of(depth_at(vec2<f32>(f32(sx) + 0.5, f32(g.y) + 0.5)));
      let c = mix(fg, blurred, clamp(r / 3.0, 0.0, 1.0));
      let luma = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
      bg = (c + (vec3<f32>(luma) - c) * P.e.y) * P.e.x;
    } else if (P.b.x == 0u && P.e.w > 0.5) {
      let luma = 0.2126 * fg.r + 0.7152 * fg.g + 0.0722 * fg.b;
      bg = (fg + (vec3<f32>(luma) - fg) * P.e.y) * P.e.x;   // blur strength 0: the room as it is
    } else if (P.b.x == 0u) {
      let f = f32(P.c.y);
      let fx = clamp((f32(sx) + 0.5) / f - 0.5, 0.0, f32(sw - 1u));
      let fy = clamp((f32(g.y) + 0.5) / f - 0.5, 0.0, f32(sh - 1u));
      let x0 = u32(floor(fx)); let y0 = u32(floor(fy));
      let x1 = min(x0 + 1u, sw - 1u); let y1 = min(y0 + 1u, sh - 1u);
      let wx = fx - f32(x0); let wy = fy - f32(y0);
      let top = small_a[y0 * sw + x0] * (1.0 - wx) + small_a[y0 * sw + x1] * wx;
      let bot = small_a[y1 * sw + x0] * (1.0 - wx) + small_a[y1 * sw + x1] * wx;
      let v = top * (1.0 - wy) + bot * wy;
      if (v.a < 0.001) {
        bg = fg;                              // no background anywhere near: keep the picture
      } else {
        let c = v.rgb / v.a;                  // only background was counted
        let luma = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
        let blurred = (c + (vec3<f32>(luma) - c) * P.e.y) * P.e.x;
        let lf = 0.2126 * fg.r + 0.7152 * fg.g + 0.0722 * fg.b;
        let sharp = (fg + (vec3<f32>(lf) - fg) * P.e.y) * P.e.x;
        bg = sharp + (blurred - sharp) * P.g.w;   // the first percent fade in from the sharp room
      }
    } else if (P.b.x == 1u) {
      bg = unpack(image[i]);
    } else if (P.b.x == 2u) {
      bg = vec3<f32>(0.0, 255.0, 0.0);          // Remove: a green screen
    } else if (P.b.x == 3u) {
      bg = vec3<f32>(128.0);                    // Replace with no picture yet: flat grey
    }
    let person = select(fg, unpack(fgimg[i]), P.e.z > 0.5);
    rgb = clamp(round(person * a + bg * (1.0 - a)), vec3<f32>(0.0), vec3<f32>(255.0));
  }
  outp[g.y * w + g.x] = u32(rgb.r) | (u32(rgb.g) << 8u) | (u32(rgb.b) << 16u) | (255u << 24u);
}

// Lens, step 1: remap the composed picture (outp) with the radial model, apply the vignette gain, store in `frame`.
@compute @workgroup_size(8, 8, 1)
fn lens_remap(@builtin(global_invocation_id) g: vec3<u32>) {
  let w = P.a.x; let h = P.a.y;
  if (g.x >= w || g.y >= h) { return; }
  let wf = f32(w); let hf = f32(h);
  let hd = P.f.w;
  let dx = (f32(g.x) + 0.5 - wf * 0.5) / hd;
  let dy = (f32(g.y) + 0.5 - hf * 0.5) / hd;
  let r2 = dx * dx + dy * dy;
  let scale = (1.0 + P.f.x * r2 + P.f.y * r2 * r2) / P.f.z;
  let mx = clamp(dx * scale * hd + wf * 0.5 - 0.5, 0.0, wf - 1.0);
  let my = clamp(dy * scale * hd + hf * 0.5 - 0.5, 0.0, hf - 1.0);
  let x0 = u32(mx); let y0 = u32(my);
  let x1 = min(x0 + 1u, w - 1u); let y1 = min(y0 + 1u, h - 1u);
  let tx = mx - f32(x0); let ty = my - f32(y0);
  let top = unpack(outp[y0 * w + x0]) * (1.0 - tx) + unpack(outp[y0 * w + x1]) * tx;
  let bot = unpack(outp[y1 * w + x0]) * (1.0 - tx) + unpack(outp[y1 * w + x1]) * tx;
  let gain = clamp(1.0 - P.g.x * r2, 0.0, 2.0);
  let v = clamp(floor((top * (1.0 - ty) + bot * ty) * gain + 0.5), vec3<f32>(0.0), vec3<f32>(255.0));
  frame[g.y * w + g.x] = u32(v.r) | (u32(v.g) << 8u) | (u32(v.b) << 16u) | (255u << 24u);
}

// Lens, step 2: 3x3 unsharp mask from `frame` back into `outp`.
@compute @workgroup_size(8, 8, 1)
fn lens_sharpen(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let w = i32(P.a.x); let h = i32(P.a.y);
  let x = i32(g.x); let y = i32(g.y);
  var blur = vec3<f32>(0.0);
  for (var dy = -1; dy <= 1; dy = dy + 1) {
    for (var dx = -1; dx <= 1; dx = dx + 1) {
      let sx = clamp(x + dx, 0, w - 1); let sy = clamp(y + dy, 0, h - 1);
      var k = 1.0;
      if (dx == 0 || dy == 0) { k = 2.0; }
      if (dx == 0 && dy == 0) { k = 4.0; }
      blur = blur + unpack(frame[u32(sy * w + sx)]) * k;
    }
  }
  blur = blur / 16.0;
  let center = unpack(frame[g.y * P.a.x + g.x]);
  let v = clamp(floor(center + P.g.y * (center - blur) + 0.5), vec3<f32>(0.0), vec3<f32>(255.0));
  outp[g.y * P.a.x + g.x] = u32(v.r) | (u32(v.g) << 8u) | (u32(v.b) << 16u) | (255u << 24u);
}
"#;

const ENTRY_POINTS: [&str; 13] = [
    "despike",
    "lens_bokeh",
    "sigmoid",
    "dilate_h",
    "dilate_v",
    "blur_h",
    "blur_v",
    "downscale",
    "sblur_h",
    "sblur_v",
    "composite",
    "lens_remap",
    "lens_sharpen",
];
/// The blurred background is computed at 1/F of the frame size.
const F: u32 = 4;

struct Resources {
    w: u32,
    h: u32,
    sw: u32,
    sh: u32,
    params: wgpu::Buffer,
    frame: wgpu::Buffer,
    alpha_a: wgpu::Buffer,
    image: wgpu::Buffer,
    out: wgpu::Buffer,
    fg: wgpu::Buffer,
    depth: wgpu::Buffer,
    hw: u32,
    hh: u32,
    staging: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

pub struct GpuPost {
    device: wgpu::Device,
    queue: wgpu::Queue,
    bgl: wgpu::BindGroupLayout,
    pipelines: Vec<(&'static str, wgpu::ComputePipeline)>,
    res: Option<Resources>,
    image_ptr: usize,
    /// version of the depth map the GPU holds
    depth_version: u64,
    pub adapter: String,
}

fn buf(device: &wgpu::Device, label: &str, size: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage,
        mapped_at_creation: false,
    })
}

impl GpuPost {
    pub fn new() -> Result<GpuPost, String> {
        let instance = wgpu::Instance::default();
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| format!("no GPU adapter: {e}"))?;
        let name = adapter.get_info().name;
        // the post pass binds ten storage buffers: refuse an adapter that cannot, instead of failing later
        let storage = adapter.limits().max_storage_buffers_per_shader_stage;
        if storage < 10 {
            return Err(format!(
                "{name}: allows {storage} storage buffers per shader, the post pass needs 10"
            ));
        }
        let (device, queue) = pollster::block_on(
            adapter.request_device(&wgpu::DeviceDescriptor {
                // the post pass binds ten storage buffers; the default limit is eight
                required_limits: wgpu::Limits {
                    max_storage_buffers_per_shader_stage: adapter
                        .limits()
                        .max_storage_buffers_per_shader_stage
                        .min(12),
                    ..wgpu::Limits::default()
                },
                ..Default::default()
            }),
        )
        .map_err(|e| format!("GPU device: {e}"))?;
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("redcast post"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let storage = |binding: u32| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: false },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let mut entries = vec![wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }];
        entries.extend((1..=10).map(storage));
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("post bindings"),
            entries: &entries,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("post layout"),
            bind_group_layouts: &[Some(&bgl)],
            immediate_size: 0,
        });
        let pipelines = ENTRY_POINTS
            .iter()
            .map(|name| {
                let p = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some(name),
                    layout: Some(&layout),
                    module: &module,
                    entry_point: Some(name),
                    compilation_options: Default::default(),
                    cache: None,
                });
                (*name, p)
            })
            .collect();
        Ok(GpuPost {
            device,
            queue,
            bgl,
            pipelines,
            res: None,
            image_ptr: 0,
            depth_version: 0,
            adapter: name,
        })
    }

    fn ensure(&mut self, w: u32, h: u32) {
        if self.res.as_ref().is_some_and(|r| r.w == w && r.h == h) {
            return;
        }
        let (sw, sh) = ((w / F).max(1), (h / F).max(1));
        let px = (w * h) as u64;
        let st = wgpu::BufferUsages::STORAGE;
        let d = &self.device;
        let params = buf(
            d,
            "params",
            144,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let frame = buf(d, "frame", px * 4, st | wgpu::BufferUsages::COPY_DST);
        let alpha_a = buf(d, "alpha a", px * 4, st | wgpu::BufferUsages::COPY_DST);
        let alpha_b = buf(d, "alpha b", px * 4, st);
        let small_a = buf(d, "small a", (sw * sh) as u64 * 16, st);
        let small_b = buf(d, "small b", (sw * sh) as u64 * 16, st);
        let image = buf(d, "image", px * 4, st | wgpu::BufferUsages::COPY_DST);
        let out = buf(d, "out", px * 4, st | wgpu::BufferUsages::COPY_SRC);
        let fg = buf(d, "foreground", px * 4, st | wgpu::BufferUsages::COPY_DST);
        let (hw, hh) = (w.div_ceil(2), h.div_ceil(2));
        let depth = buf(
            d,
            "depth",
            (DEPTH_SIZE * DEPTH_SIZE * 4) as u64,
            st | wgpu::BufferUsages::COPY_DST,
        );
        let bokeh = buf(d, "bokeh", (hw * hh) as u64 * 16, st);
        let staging = buf(
            d,
            "staging",
            px * 4,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let all = [
            &params, &frame, &alpha_a, &alpha_b, &small_a, &small_b, &image, &out, &fg, &depth,
            &bokeh,
        ];
        let entries: Vec<wgpu::BindGroupEntry> = all
            .iter()
            .enumerate()
            .map(|(i, b)| wgpu::BindGroupEntry {
                binding: i as u32,
                resource: b.as_entire_binding(),
            })
            .collect();
        let bind_group = d.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("post"),
            layout: &self.bgl,
            entries: &entries,
        });
        self.res = Some(Resources {
            w,
            h,
            sw,
            sh,
            params,
            frame,
            alpha_a,
            image,
            out,
            fg,
            depth,
            hw,
            hh,
            staging,
            bind_group,
        });
        self.image_ptr = 0;
        self.depth_version = 0;
    }

    /// Refine the matte, build the background, compose and (if asked) mirror: the GPU equivalent of
    /// `effects::refine_alpha` + `effects::compose` + `effects::mirror`.
    #[cfg(test)]
    pub fn process(
        &mut self,
        frame: &Frame,
        alpha: Option<&[f32]>,
        fx: &Effects,
    ) -> Result<Frame, String> {
        self.process_with(frame, alpha, None, fx, None)
    }

    /// [`process`](Self::process) with the network's foreground colour (RGBA8) for the person at the edge.
    pub fn process_with(
        &mut self,
        frame: &Frame,
        alpha: Option<&[f32]>,
        fg: Option<&[u8]>,
        fx: &Effects,
        depth: Option<(&DepthMap, f32)>,
    ) -> Result<Frame, String> {
        let (w, h) = (frame.width, frame.height);
        self.ensure(w, h);
        if let Some((map, _)) = depth {
            if self.depth_version != map.version {
                let res = self.res.as_ref().expect("resources");
                self.queue
                    .write_buffer(&res.depth, 0, bytemuck::cast_slice(&map.near));
                self.depth_version = map.version;
            }
        }
        let image = match (&fx.mode, &fx.image) {
            (Mode::Replace, Some(img)) => Some(img.clone()),
            _ => None,
        };
        if let Some(img) = &image {
            let ptr = Arc::as_ptr(img) as usize;
            if ptr != self.image_ptr {
                let cover = effects::cover(img, w as usize, h as usize);
                self.queue
                    .write_buffer(&self.res.as_ref().expect("resources").image, 0, &cover);
                self.image_ptr = ptr;
            }
        }
        let r = self.res.as_ref().expect("resources");
        let e = &fx.edge;
        let (k, mid) = (e.strength, e.midpoint);
        let sig = |x: f32| 1.0 / (1.0 + (-x).exp());
        let (s0, s1) = (sig(k * (0.0 - mid)), sig(k * (1.0 - mid)));
        let dilate_r = if e.dilate > 0 {
            (e.dilate / 2).max(1)
        } else {
            0
        };
        let blur_r = if e.blur > 0 { (e.blur / 2).max(1) } else { 0 };
        let blur_radius = effects::bg_blur_radius(fx.blur, F as usize);
        let sblur_r = blur_radius.floor() as u32;
        let sblur_frac = blur_radius - sblur_r as f32;
        let mode = match (fx.mode, image.is_some()) {
            (Mode::Blur, _) => 0u32,
            (Mode::Replace, true) => 1,
            (Mode::Replace, false) => 3,
            _ => 2,
        };
        let no_matte = alpha.is_none();
        let sharp = mode == 0 && fx.blur <= 0.0;
        // the lens blur needs a depth map and a matte; until then the soft blur stands in
        let lens_blur =
            mode == 0 && !no_matte && !sharp && fx.kind == BlurKind::Lens && depth.is_some();
        let focus = depth.map(|(_, f)| f).unwrap_or(0.5);
        let lens_on = fx.lens.active();
        let (k1, k2, z) = fx.lens.coefficients();
        let half_diag = ((w * w + h * h) as f32).sqrt() / 2.0;
        let mut p: Vec<u8> = Vec::with_capacity(144);
        for v in [
            w,
            h,
            r.sw,
            r.sh,
            mode,
            fx.mirror as u32,
            dilate_r,
            blur_r,
            sblur_r,
            F,
            no_matte as u32,
            lens_on as u32,
        ] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        for v in [
            k,
            mid,
            s0,
            1.0 / (s1 - s0).max(1e-6),
            1.0 - fx.dim * effects::DIM_SCALE,
            fx.desaturate,
            fg.is_some() as u32 as f32,
            sharp as u32 as f32,
            k1,
            k2,
            z,
            half_diag,
            effects::VIGNETTE_AT_FULL * fx.lens.vignette,
            fx.lens.sharpen,
            sblur_frac,
            effects::soft_start(fx.blur),
            // lens blur: on, focus depth, largest radius in pixels, highlight gain
            lens_blur as u32 as f32,
            focus,
            fx.blur * effects::LENS_MAX_RADIUS,
            effects::LENS_HIGHLIGHT_GAIN,
        ] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        for v in [DEPTH_SIZE as u32, r.hw, r.hh, 0u32] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        self.queue.write_buffer(&r.params, 0, &p);
        self.queue.write_buffer(&r.frame, 0, &frame.rgba);
        if let Some(alpha) = alpha {
            self.queue
                .write_buffer(&r.alpha_a, 0, bytemuck::cast_slice(alpha));
        }
        if let Some(fg) = fg {
            self.queue.write_buffer(&r.fg, 0, fg);
        }

        let mut order: Vec<&str> = Vec::new();
        if !no_matte {
            order.extend(["despike", "sigmoid"]);
            if dilate_r > 0 {
                order.extend(["dilate_h", "dilate_v"]);
            }
            if blur_r > 0 {
                order.extend(["blur_h", "blur_v"]);
            }
        }
        if lens_blur {
            order.push("lens_bokeh");
        } else if mode == 0 && !no_matte && !sharp {
            order.push("downscale");
            for _ in 0..3 {
                order.extend(["sblur_h", "sblur_v"]);
            }
        }
        order.push("composite");
        if lens_on {
            order.extend(["lens_remap", "lens_sharpen"]);
        }

        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        {
            let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_bind_group(0, &r.bind_group, &[]);
            for name in order {
                let pipe = &self
                    .pipelines
                    .iter()
                    .find(|(n, _)| *n == name)
                    .expect("pipeline")
                    .1;
                pass.set_pipeline(pipe);
                let small = matches!(name, "downscale" | "sblur_h" | "sblur_v");
                let (gw, gh) = match name {
                    "lens_bokeh" => (r.hw, r.hh),
                    _ if small => (r.sw, r.sh),
                    _ => (w, h),
                };
                pass.dispatch_workgroups(gw.div_ceil(8), gh.div_ceil(8), 1);
            }
        }
        enc.copy_buffer_to_buffer(&r.out, 0, &r.staging, 0, (w * h) as u64 * 4);
        self.queue.submit([enc.finish()]);
        let slice = r.staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |res| {
            let _ = tx.send(res);
        });
        self.device
            .poll(wgpu::PollType::wait_indefinitely())
            .map_err(|e| format!("GPU wait: {e}"))?;
        rx.recv()
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("GPU readback: {e}"))?;
        let rgba = slice
            .get_mapped_range()
            .map_err(|e| format!("GPU readback: {e}"))?
            .to_vec();
        r.staging.unmap();
        Ok(Frame {
            width: w,
            height: h,
            rgba,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::effects::{Edge, Image};
    use redcast_proto::state::EngineState;

    fn scene(w: u32, h: u32) -> Frame {
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let i = ((y * w + x) * 4) as usize;
                let checker = ((x / 7 + y / 5) % 2) as u8 * 60;
                rgba[i] = (x * 255 / w) as u8 / 2 + checker;
                rgba[i + 1] = (y * 255 / h) as u8 / 2 + checker;
                rgba[i + 2] = ((x + y) * 255 / (w + h)) as u8;
            }
        }
        Frame {
            width: w,
            height: h,
            rgba,
        }
    }

    /// A soft-edged blob, like a person.
    fn blob(w: u32, h: u32) -> Vec<f32> {
        (0..w * h)
            .map(|i| {
                let (x, y) = ((i % w) as f32 / w as f32, (i / w) as f32 / h as f32);
                let d = ((x - 0.5).powi(2) / 0.05 + (y - 0.55).powi(2) / 0.12).sqrt();
                (1.4 - d * 1.6).clamp(0.0, 1.0)
            })
            .collect()
    }

    fn cpu(frame: &Frame, alpha: &[f32], fx: &Effects) -> Frame {
        cpu_with(frame, &frame.rgba, alpha, fx)
    }

    fn cpu_with(frame: &Frame, fg: &[u8], alpha: &[f32], fx: &Effects) -> Frame {
        let mut a = alpha.to_vec();
        let (w, h) = (frame.width as usize, frame.height as usize);
        effects::remove_spikes(&mut a, &frame.rgba, w, h);
        effects::refine_alpha(
            &mut a,
            frame.width as usize,
            frame.height as usize,
            &fx.edge,
        );
        let mut out = effects::compose_with(frame, fg, &a, fx);
        if fx.mirror {
            effects::mirror(&mut out);
        }
        if fx.lens.active() {
            out = effects::lens(&out, &fx.lens);
        }
        out
    }

    fn diff(a: &Frame, b: &Frame) -> (u8, f64) {
        let mut max = 0u8;
        let mut sum = 0u64;
        for (x, y) in a.rgba.chunks(4).zip(b.rgba.chunks(4)) {
            for c in 0..3 {
                let d = x[c].abs_diff(y[c]);
                max = max.max(d);
                sum += d as u64;
            }
        }
        (max, sum as f64 / (a.rgba.len() / 4 * 3) as f64)
    }

    fn effects_for(mode: Mode, mirror: bool) -> Effects {
        let mut fx = Effects::from_state(&EngineState::config_defaults(), None);
        fx.background = true;
        fx.mode = mode;
        fx.mirror = mirror;
        fx.blur = 0.7;
        fx.dim = 0.2;
        fx.desaturate = 0.3;
        fx.edge = Edge {
            dilate: 3,
            blur: 5,
            strength: 14.0,
            midpoint: 0.45,
        };
        fx
    }

    #[test]
    fn the_gpu_matches_the_cpu_reference_for_every_background_mode() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        println!("GPU: {}", gpu.adapter);
        let (w, h) = (320u32, 180u32);
        let (frame, alpha) = (scene(w, h), blob(w, h));
        let image = Arc::new(Image {
            width: 4,
            height: 2,
            rgba: (0..8)
                .flat_map(|i| [i * 30, 200 - i * 20, 90, 255])
                .collect(),
        });
        for (mode, mirror) in [
            (Mode::Blur, false),
            (Mode::Blur, true),
            (Mode::Remove, false),
            (Mode::Replace, true),
        ] {
            let mut fx = effects_for(mode, mirror);
            if mode == Mode::Replace {
                fx.image = Some(image.clone());
            }
            let (c, g) = (
                cpu(&frame, &alpha, &fx),
                gpu.process(&frame, Some(&alpha), &fx).expect("gpu runs"),
            );
            let (max, mean) = diff(&c, &g);
            println!("{mode:?} mirror={mirror}: max diff {max}, mean diff {mean:.3}");
            assert!(
                max <= 3 && mean < 0.2,
                "{mode:?} mirror={mirror}: GPU and CPU pictures differ (max {max}, mean {mean:.3})"
            );
        }
    }

    #[test]
    fn the_gpu_removes_the_same_spikes_as_the_cpu() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let (rgba, alpha, w, h) = effects::spike_scene();
        let frame = Frame {
            width: w as u32,
            height: h as u32,
            rgba,
        };
        let fx = effects_for(Mode::Remove, false);
        let g = gpu.process(&frame, Some(&alpha), &fx).expect("gpu runs");
        let (max, mean) = diff(&cpu(&frame, &alpha, &fx), &g);
        assert!(
            max <= 3 && mean < 0.2,
            "GPU and CPU differ (max {max}, mean {mean:.3})"
        );
    }

    #[test]
    fn the_gpu_matches_the_cpu_for_the_weakest_blur_strengths() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let (w, h) = (320u32, 180u32);
        let (frame, alpha) = (scene(w, h), blob(w, h));
        for blur in [0.0, 0.02, 0.06] {
            let mut fx = effects_for(Mode::Blur, false);
            fx.blur = blur;
            let (c, g) = (
                cpu(&frame, &alpha, &fx),
                gpu.process(&frame, Some(&alpha), &fx).expect("gpu runs"),
            );
            let (max, mean) = diff(&c, &g);
            println!("blur {blur}: max diff {max}, mean diff {mean:.3}");
            assert!(max <= 3 && mean < 0.2, "blur {blur}: GPU and CPU differ");
        }
    }

    #[test]
    fn the_gpu_matches_the_cpu_for_replace_without_a_picture_and_for_dimmed_blur() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let (w, h) = (320u32, 180u32);
        let (frame, alpha) = (scene(w, h), blob(w, h));
        let plain = effects_for(Mode::Replace, false);
        let mut dimmed = effects_for(Mode::Blur, false);
        dimmed.dim = 0.7;
        dimmed.desaturate = 0.5;
        for (name, fx) in [("replace, no picture", plain), ("blur, dim 0.7", dimmed)] {
            let (c, g) = (
                cpu(&frame, &alpha, &fx),
                gpu.process(&frame, Some(&alpha), &fx).expect("gpu runs"),
            );
            let (max, mean) = diff(&c, &g);
            println!("{name}: max diff {max}, mean diff {mean:.3}");
            assert!(max <= 3 && mean < 0.2, "{name}: GPU and CPU differ");
        }
    }

    #[test]
    fn the_lens_blur_softens_what_is_far_and_keeps_what_is_at_the_focus_sharp() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let (w, h) = (320u32, 180u32);
        // vertical stripes everywhere; nobody in the picture (alpha 0), so the whole frame is "room"
        let mut rgba = vec![255u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let v = if (x / 3) % 2 == 0 { 230u8 } else { 25u8 };
                let o = ((y * w + x) * 4) as usize;
                rgba[o] = v;
                rgba[o + 1] = v;
                rgba[o + 2] = v;
            }
        }
        let frame = Frame {
            width: w,
            height: h,
            rgba,
        };
        let alpha = vec![0.0f32; (w * h) as usize];
        // depth: the left half is at the focus (0.8), the right half is far (0.1)
        let n = DEPTH_SIZE;
        let near: Vec<f32> = (0..n * n)
            .map(|i| if (i % n) < n / 2 { 0.8 } else { 0.1 })
            .collect();
        let map = DepthMap {
            near,
            focus: Some(0.8),
            version: 1,
        };
        let mut fx = effects_for(Mode::Blur, false);
        fx.kind = BlurKind::Lens;
        fx.blur = 0.8;
        fx.dim = 0.0;
        fx.desaturate = 0.0;
        let out = gpu
            .process_with(&frame, Some(&alpha), None, &fx, Some((&map, 0.8)))
            .expect("gpu runs");
        // how much of the stripe contrast is left on each side (mean absolute step between neighbours)
        let contrast = |x0: u32, x1: u32| {
            let mut s = 0.0f64;
            let mut k = 0u32;
            for y in 20..h - 20 {
                for x in x0..x1 {
                    let a = out.rgba[((y * w + x) * 4) as usize] as f64;
                    let b = out.rgba[((y * w + x + 1) * 4) as usize] as f64;
                    s += (a - b).abs();
                    k += 1;
                }
            }
            s / k as f64
        };
        let (sharp, far) = (contrast(10, 140), contrast(180, 300));
        println!("stripe contrast: at the focus {sharp:.1}, far {far:.1}");
        assert!(
            sharp > 60.0,
            "the focus plane should stay sharp: {sharp:.1}"
        );
        assert!(
            far < sharp / 5.0,
            "the far side should be blurred: {far:.1} vs {sharp:.1}"
        );
    }

    /// The depth map is older and coarser than the picture: the person in it is a little bigger and beside the matte.
    /// The room next to the outline must be blurred all the same (it used to stay sharp, as thin lines above a cap).
    #[test]
    fn the_lens_blur_leaves_no_sharp_room_around_the_person() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let (w, h) = (640usize, 360usize);
        let mut frame = scene(w as u32, h as u32);
        for (i, px) in frame.rgba.chunks_mut(4).enumerate() {
            let v = if (i % w / 3) % 2 == 0 { 230 } else { 25 };
            px[..3].fill(v);
        }
        let dist = |x: f32, y: f32| ((x - 320.0).powi(2) + (y - 180.0).powi(2)).sqrt();
        let alpha: Vec<f32> = (0..w * h)
            .map(|i| (dist((i % w) as f32, (i / w) as f32) < 80.0) as u8 as f32)
            .collect();
        let n = DEPTH_SIZE;
        let stale: Vec<f32> = (0..n * n)
            .map(|i| {
                let (x, y) = (
                    (i % n) as f32 * w as f32 / n as f32,
                    (i / n) as f32 * h as f32 / n as f32,
                );
                if dist(x - 5.0, y) < 87.0 {
                    0.8
                } else {
                    0.1
                }
            })
            .collect();
        let mut fx = effects_for(Mode::Blur, false);
        fx.kind = BlurKind::Lens;
        (fx.blur, fx.dim, fx.desaturate) = (0.5, 0.0, 0.0);
        let mut around = |near: Vec<f32>, version: u64| {
            let map = DepthMap {
                near,
                focus: Some(0.8),
                version,
            };
            let out = gpu
                .process_with(&frame, Some(&alpha), None, &fx, Some((&map, 0.8)))
                .expect("gpu runs");
            let (mut s, mut k) = (0.0, 0);
            for i in 0..w * h - 1 {
                if (84.0..90.0).contains(&dist((i % w) as f32, (i / w) as f32)) {
                    s += out.rgba[i * 4].abs_diff(out.rgba[i * 4 + 4]) as f64;
                    k += 1;
                }
            }
            s / k as f64
        };
        let before = around(stale.clone(), 1);
        let mut near = stale;
        crate::depth::remove_person(&mut near, n, &alpha, w, h);
        assert!(
            near.iter().all(|v| (*v - 0.1).abs() < 0.01),
            "the person is gone"
        );
        let after = around(near, 2);
        println!(
            "stripes next to the person: {before:.1} with them in the map, {after:.1} without"
        );
        assert!(
            before > 30.0,
            "the test no longer shows the problem: {before:.1}"
        );
        assert!(after < 10.0, "sharp room next to the person: {after:.1}");
    }

    #[test]
    fn the_gpu_composes_the_edge_with_the_foreground_colour_like_the_cpu_does() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let (w, h) = (320u32, 180u32);
        let (frame, alpha) = (scene(w, h), blob(w, h));
        // a foreground that is clearly not the camera colour
        let mut fg = frame.rgba.clone();
        for px in fg.chunks_mut(4) {
            px[0] = px[0].saturating_add(60);
            px[2] /= 2;
        }
        for (mode, mirror) in [(Mode::Blur, false), (Mode::Remove, true)] {
            let fx = effects_for(mode, mirror);
            let (c, g) = (
                cpu_with(&frame, &fg, &alpha, &fx),
                gpu.process_with(&frame, Some(&alpha), Some(&fg), &fx, None)
                    .expect("gpu runs"),
            );
            let (max, mean) = diff(&c, &g);
            println!("foreground {mode:?} mirror={mirror}: max diff {max}, mean diff {mean:.3}");
            assert!(
                max <= 3 && mean < 0.2,
                "{mode:?} mirror={mirror}: GPU and CPU differ with a foreground (max {max}, mean {mean:.3})"
            );
            // and it really is used: the picture differs from the one made with the camera colour
            let plain = cpu(&frame, &alpha, &fx);
            assert!(
                diff(&c, &plain).1 > 0.5,
                "the foreground colour was ignored"
            );
        }
    }

    #[test]
    fn the_gpu_lens_matches_the_cpu_reference_alone_and_after_the_background() {
        let mut gpu = match GpuPost::new() {
            Ok(g) => g,
            Err(e) => {
                eprintln!("skipped: {e}");
                return;
            }
        };
        let (w, h) = (320u32, 180u32);
        let (frame, alpha) = (scene(w, h), blob(w, h));
        let lens = |d: f32, z: f32, v: f32, s: f32| effects::Lens {
            enabled: true,
            distortion: d,
            zoom: z,
            vignette: v,
            sharpen: s,
        };
        let cases = [
            lens(0.45, 1.0, -0.2, 0.25),
            lens(0.85, 1.05, -0.3, 0.30),
            lens(0.5, 1.45, 0.2, 0.30),
            lens(-0.6, 1.0, 0.0, 0.0),
        ];
        for (n, l) in cases.into_iter().enumerate() {
            // lens only: no matte, the picture goes straight through
            let mut fx = effects_for(Mode::Blur, n % 2 == 1);
            fx.background = false;
            fx.lens = l;
            let cpu_out = {
                let mut f = frame.clone();
                if fx.mirror {
                    effects::mirror(&mut f);
                }
                effects::lens(&f, &l)
            };
            let g = gpu.process(&frame, None, &fx).expect("gpu runs");
            let (max, mean) = diff(&cpu_out, &g);
            println!("lens only #{n}: max diff {max}, mean diff {mean:.3}");
            assert!(
                max <= 2 && mean < 0.1,
                "lens #{n} alone: GPU and CPU differ (max {max}, mean {mean:.3})"
            );
            // lens after the background effect
            let mut fx2 = effects_for(Mode::Blur, false);
            fx2.lens = l;
            let (c, g) = (
                cpu(&frame, &alpha, &fx2),
                gpu.process(&frame, Some(&alpha), &fx2).expect("gpu runs"),
            );
            let (max, mean) = diff(&c, &g);
            println!("lens + blur #{n}: max diff {max}, mean diff {mean:.3}");
            assert!(
                max <= 4 && mean < 0.2,
                "lens #{n} + blur: GPU and CPU differ (max {max}, mean {mean:.3})"
            );
        }
    }
}

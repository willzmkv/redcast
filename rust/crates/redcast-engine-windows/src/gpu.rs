//! Post-processing on the GPU (wgpu, Direct3D 12): matte refinement, blurred background and compositing, in compute
//! shaders. The CPU versions in `effects.rs` are the reference; the tests here run both on the same input and require
//! the pictures to agree.

use crate::effects::{self, Effects, Mode};
use redcast_server::Frame;
use std::sync::Arc;

const SHADER: &str = r#"
struct Params {
  a: vec4<u32>,   // w, h, sw, sh
  b: vec4<u32>,   // mode, mirror, dilate radius, blur radius
  c: vec4<u32>,   // small blur radius, downscale factor, 0, 0
  d: vec4<f32>,   // sigmoid k, midpoint, s0, scale
  e: vec4<f32>,   // keep (1 - dim), desaturate, 0, 0
};
@group(0) @binding(0) var<uniform> P: Params;
@group(0) @binding(1) var<storage, read_write> frame: array<u32>;
@group(0) @binding(2) var<storage, read_write> alpha_a: array<f32>;
@group(0) @binding(3) var<storage, read_write> alpha_b: array<f32>;
@group(0) @binding(4) var<storage, read_write> small_a: array<vec4<f32>>;
@group(0) @binding(5) var<storage, read_write> small_b: array<vec4<f32>>;
@group(0) @binding(6) var<storage, read_write> image: array<u32>;
@group(0) @binding(7) var<storage, read_write> outp: array<u32>;

fn unpack(p: u32) -> vec3<f32> {
  return vec3<f32>(f32(p & 255u), f32((p >> 8u) & 255u), f32((p >> 16u) & 255u));
}

@compute @workgroup_size(8, 8, 1)
fn sigmoid(@builtin(global_invocation_id) g: vec3<u32>) {
  if (g.x >= P.a.x || g.y >= P.a.y) { return; }
  let i = g.y * P.a.x + g.x;
  let s = 1.0 / (1.0 + exp(-(P.d.x * (alpha_a[i] - P.d.y))));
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
  var acc = vec3<f32>(0.0);
  for (var y = y0; y < y1; y = y + 1u) {
    for (var x = x0; x < x1; x = x + 1u) {
      acc = acc + unpack(frame[y * w + x]);
    }
  }
  small_a[g.y * sw + g.x] = vec4<f32>(acc / f32((y1 - y0) * (x1 - x0)), 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn sblur_h(@builtin(global_invocation_id) g: vec3<u32>) {
  let sw = P.a.z; let sh = P.a.w;
  if (g.x >= sw || g.y >= sh) { return; }
  let r = i32(P.c.x);
  var s = vec4<f32>(0.0);
  for (var d = -r; d <= r; d = d + 1) {
    let x = clamp(i32(g.x) + d, 0, i32(sw) - 1);
    s = s + small_a[g.y * sw + u32(x)];
  }
  small_b[g.y * sw + g.x] = s / f32(2 * r + 1);
}

@compute @workgroup_size(8, 8, 1)
fn sblur_v(@builtin(global_invocation_id) g: vec3<u32>) {
  let sw = P.a.z; let sh = P.a.w;
  if (g.x >= sw || g.y >= sh) { return; }
  let r = i32(P.c.x);
  var s = vec4<f32>(0.0);
  for (var d = -r; d <= r; d = d + 1) {
    let y = clamp(i32(g.y) + d, 0, i32(sh) - 1);
    s = s + small_b[u32(y) * sw + g.x];
  }
  small_a[g.y * sw + g.x] = s / f32(2 * r + 1);
}

@compute @workgroup_size(8, 8, 1)
fn finalize_small(@builtin(global_invocation_id) g: vec3<u32>) {
  let sw = P.a.z; let sh = P.a.w;
  if (g.x >= sw || g.y >= sh) { return; }
  let i = g.y * sw + g.x;
  let c = small_a[i].rgb;
  let luma = 0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b;
  small_a[i] = vec4<f32>((c + (vec3<f32>(luma) - c) * P.e.y) * P.e.x, 0.0);
}

@compute @workgroup_size(8, 8, 1)
fn composite(@builtin(global_invocation_id) g: vec3<u32>) {
  let w = P.a.x; let h = P.a.y; let sw = P.a.z; let sh = P.a.w;
  if (g.x >= w || g.y >= h) { return; }
  let sx = select(g.x, w - 1u - g.x, P.b.y == 1u);   // mirror: the picture is composed, then flipped
  let i = g.y * w + sx;
  let a = alpha_a[i];
  let fg = unpack(frame[i]);
  var rgb = fg;
  if (a < 0.999) {
    var bg = vec3<f32>(0.0);
    if (P.b.x == 0u) {
      let f = f32(P.c.y);
      let fx = clamp((f32(sx) + 0.5) / f - 0.5, 0.0, f32(sw - 1u));
      let fy = clamp((f32(g.y) + 0.5) / f - 0.5, 0.0, f32(sh - 1u));
      let x0 = u32(floor(fx)); let y0 = u32(floor(fy));
      let x1 = min(x0 + 1u, sw - 1u); let y1 = min(y0 + 1u, sh - 1u);
      let wx = fx - f32(x0); let wy = fy - f32(y0);
      let top = small_a[y0 * sw + x0].rgb * (1.0 - wx) + small_a[y0 * sw + x1].rgb * wx;
      let bot = small_a[y1 * sw + x0].rgb * (1.0 - wx) + small_a[y1 * sw + x1].rgb * wx;
      bg = top * (1.0 - wy) + bot * wy;
    } else if (P.b.x == 1u) {
      bg = unpack(image[i]);
    }
    rgb = clamp(round(fg * a + bg * (1.0 - a)), vec3<f32>(0.0), vec3<f32>(255.0));
  }
  outp[g.y * w + g.x] = u32(rgb.r) | (u32(rgb.g) << 8u) | (u32(rgb.b) << 16u) | (255u << 24u);
}
"#;

const ENTRY_POINTS: [&str; 10] = [
    "sigmoid",
    "dilate_h",
    "dilate_v",
    "blur_h",
    "blur_v",
    "downscale",
    "sblur_h",
    "sblur_v",
    "finalize_small",
    "composite",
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
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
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
        entries.extend((1..=7).map(storage));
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
            80,
            wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        );
        let frame = buf(d, "frame", px * 4, st | wgpu::BufferUsages::COPY_DST);
        let alpha_a = buf(d, "alpha a", px * 4, st | wgpu::BufferUsages::COPY_DST);
        let alpha_b = buf(d, "alpha b", px * 4, st);
        let small_a = buf(d, "small a", (sw * sh) as u64 * 16, st);
        let small_b = buf(d, "small b", (sw * sh) as u64 * 16, st);
        let image = buf(d, "image", px * 4, st | wgpu::BufferUsages::COPY_DST);
        let out = buf(d, "out", px * 4, st | wgpu::BufferUsages::COPY_SRC);
        let staging = buf(
            d,
            "staging",
            px * 4,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        );
        let all = [
            &params, &frame, &alpha_a, &alpha_b, &small_a, &small_b, &image, &out,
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
            staging,
            bind_group,
        });
        self.image_ptr = 0;
    }

    /// Refine the matte, build the background, compose and (if asked) mirror: the GPU equivalent of
    /// `effects::refine_alpha` + `effects::compose` + `effects::mirror`.
    pub fn process(&mut self, frame: &Frame, alpha: &[f32], fx: &Effects) -> Result<Frame, String> {
        let (w, h) = (frame.width, frame.height);
        self.ensure(w, h);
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
        let sblur_r = (((2.0 + fx.blur * 38.0) / F as f32).round().max(1.0)) as u32;
        let mode = match (fx.mode, image.is_some()) {
            (Mode::Blur, _) => 0u32,
            (Mode::Replace, true) => 1,
            _ => 2,
        };
        let mut p: Vec<u8> = Vec::with_capacity(80);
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
            0,
            0,
        ] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        for v in [
            k,
            mid,
            s0,
            1.0 / (s1 - s0).max(1e-6),
            1.0 - fx.dim * 0.8,
            fx.desaturate,
            0.0,
            0.0,
        ] {
            p.extend_from_slice(&v.to_le_bytes());
        }
        self.queue.write_buffer(&r.params, 0, &p);
        self.queue.write_buffer(&r.frame, 0, &frame.rgba);
        self.queue
            .write_buffer(&r.alpha_a, 0, bytemuck::cast_slice(alpha));

        let mut order: Vec<&str> = vec!["sigmoid"];
        if dilate_r > 0 {
            order.extend(["dilate_h", "dilate_v"]);
        }
        if blur_r > 0 {
            order.extend(["blur_h", "blur_v"]);
        }
        if mode == 0 {
            order.push("downscale");
            for _ in 0..3 {
                order.extend(["sblur_h", "sblur_v"]);
            }
            order.push("finalize_small");
        }
        order.push("composite");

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
                let small = matches!(name, "downscale" | "sblur_h" | "sblur_v" | "finalize_small");
                let (gw, gh) = if small { (r.sw, r.sh) } else { (w, h) };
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
        let mut a = alpha.to_vec();
        effects::refine_alpha(
            &mut a,
            frame.width as usize,
            frame.height as usize,
            &fx.edge,
        );
        let mut out = effects::compose(frame, &a, fx);
        if fx.mirror {
            effects::mirror(&mut out);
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
                gpu.process(&frame, &alpha, &fx).expect("gpu runs"),
            );
            let (max, mean) = diff(&c, &g);
            println!("{mode:?} mirror={mirror}: max diff {max}, mean diff {mean:.3}");
            assert!(
                max <= 3 && mean < 0.2,
                "{mode:?} mirror={mirror}: GPU and CPU pictures differ (max {max}, mean {mean:.3})"
            );
        }
    }
}

//! s2-single MODEL.onnx [HEIGHT [WIDTH [FRAMES]]]: run a single-frame model on the GPU through DirectML with
//! synthetic input and time it. Input is generated noise, never a camera frame.

use ort::ep;
use ort::session::{OutputSelector, RunOptions, Session};
use ort::value::Tensor;
use std::time::Instant;

fn main() -> ort::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let model = a.get(1).expect("model path").clone();
    let h: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(1024);
    let w: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(h);
    let frames: usize = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(30);
    let env = ort::init().build()?;
    let t0 = Instant::now();
    let mut session = Session::builder(&env)?
        .with_execution_providers([ep::DirectML::default()
            .with_device_id(0)
            .build()
            .error_on_failure()])?
        .with_memory_pattern(false)?
        .commit_from_file(&model)?;
    println!(
        "session created in {:.2} s (DirectML, error_on_failure)",
        t0.elapsed().as_secs_f32()
    );
    for i in session.inputs() {
        println!("input  {} {:?}", i.name(), i.dtype());
    }
    for o in session.outputs() {
        println!("output {} {:?}", o.name(), o.dtype());
    }
    let input_name = session.inputs()[0].name().to_string();
    let mut x: u32 = 0x1234_5678;
    let src: Vec<f32> = (0..3 * h * w)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            (x >> 8) as f32 / (1u32 << 24) as f32
        })
        .collect();
    // only the final matte: the model also exports side outputs and feature maps we never use
    let out_name = session.outputs()[0].name().to_string();
    let options =
        RunOptions::new()?.with_outputs(OutputSelector::no_default().with(out_name.as_str()));
    let mut times = Vec::new();
    for i in 0..frames + 3 {
        let t = Instant::now();
        let out = session.run_with_options(ort::inputs![input_name.as_str() => Tensor::from_array(([1usize, 3, h, w], src.clone()))?], &options)?;
        let (shape, data) = out[out_name.as_str()].try_extract_tensor::<f32>()?;
        if i == 0 {
            let (mn, mx) = data
                .iter()
                .fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(*v), b.max(*v)));
            println!("first output shape {shape:?} range {mn:.3}..{mx:.3}");
        }
        if i >= 3 {
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!(
        "{w}x{h}: mean {mean:.1} ms  p50 {:.1}  p95 {:.1}  => {:.1} fps",
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        1000.0 / mean
    );
    Ok(())
}

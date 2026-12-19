//! s1-dml [MODEL.onnx HEIGHT WIDTH RATIO FRAMES]: run RVM on the GPU through DirectML with synthetic input and time it.
//! Input is generated noise, never a camera frame.

use ort::ep;
use ort::session::Session;
use ort::value::Tensor;
use std::time::Instant;

fn main() -> ort::Result<()> {
    let a: Vec<String> = std::env::args().collect();
    let model = a.get(1).cloned().unwrap_or_else(|| {
        std::path::PathBuf::from(std::env::var("LOCALAPPDATA").unwrap_or_default())
            .join("RedCast")
            .join("models")
            .join("rvm_mobilenetv3_fp32.onnx")
            .to_string_lossy()
            .into_owned()
    });
    let h: usize = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(720);
    let w: usize = a.get(3).and_then(|s| s.parse().ok()).unwrap_or(1280);
    let ratio: f32 = a.get(4).and_then(|s| s.parse().ok()).unwrap_or(0.5);
    let frames: usize = a.get(5).and_then(|s| s.parse().ok()).unwrap_or(150);

    let env = ort::init().build()?;
    let t0 = Instant::now();
    let mut session = Session::builder(&env)?
        .with_execution_providers([ep::DirectML::default()
            .with_device_id(0)
            .build()
            .error_on_failure()])?
        .with_memory_pattern(false)? // DirectML requirement
        .commit_from_file(&model)?;
    println!(
        "session created in {:.2} s (DirectML with error_on_failure: it did not fall back to CPU)",
        t0.elapsed().as_secs_f32()
    );
    println!(
        "inputs: {:?}",
        session
            .inputs()
            .iter()
            .map(|i| i.name().to_string())
            .collect::<Vec<_>>()
    );
    println!(
        "outputs: {:?}",
        session
            .outputs()
            .iter()
            .map(|o| o.name().to_string())
            .collect::<Vec<_>>()
    );

    // synthetic picture: deterministic noise in 0..1
    let mut x: u32 = 0x1234_5678;
    let src: Vec<f32> = (0..3 * h * w)
        .map(|_| {
            x = x.wrapping_mul(1664525).wrapping_add(1013904223);
            (x >> 8) as f32 / (1u32 << 24) as f32
        })
        .collect();
    let mut state: Vec<Vec<f32>> = vec![vec![0.0]; 4];
    let mut shapes: Vec<Vec<usize>> = vec![vec![1, 1, 1, 1]; 4];
    let mut times = Vec::with_capacity(frames);
    let mut alpha_mean = 0.0f32;

    for i in 0..frames + 10 {
        let t = Instant::now();
        let inputs = ort::inputs![
            "src" => Tensor::from_array(([1usize, 3, h, w], src.clone()))?,
            "downsample_ratio" => Tensor::from_array(([1usize], vec![ratio]))?,
            "r1i" => Tensor::from_array((shapes[0].clone(), state[0].clone()))?,
            "r2i" => Tensor::from_array((shapes[1].clone(), state[1].clone()))?,
            "r3i" => Tensor::from_array((shapes[2].clone(), state[2].clone()))?,
            "r4i" => Tensor::from_array((shapes[3].clone(), state[3].clone()))?,
        ];
        let out = session.run(inputs)?;
        for k in 0..4 {
            let (shape, data) = out[format!("r{}o", k + 1).as_str()].try_extract_tensor::<f32>()?;
            shapes[k] = shape.iter().map(|d| *d as usize).collect();
            state[k] = data.to_vec();
        }
        let (_, pha) = out["pha"].try_extract_tensor::<f32>()?;
        alpha_mean = pha.iter().step_by(97).sum::<f32>() / (pha.len() / 97) as f32;
        if i >= 10 {
            times.push(t.elapsed().as_secs_f64() * 1000.0);
        }
    }
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    println!(
        "{w}x{h} ratio {ratio}: mean {mean:.1} ms  p50 {:.1}  p95 {:.1}  => {:.1} fps (fp32, synthetic input, inputs copied each frame)  [alpha mean {alpha_mean:.3}]",
        times[times.len() / 2],
        times[times.len() * 95 / 100],
        1000.0 / mean
    );
    Ok(())
}

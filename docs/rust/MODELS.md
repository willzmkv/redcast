# Models

Neural-network weights are **not** stored in this repository. The engine downloads each file from its publisher, checks the
SHA-256 against the value compiled into `crates/redcast-engine-windows/src/models.rs`, and moves it into place only when it
matches. All run through ONNX Runtime with the DirectML provider (`error_on_failure`: no silent CPU fallback).

Costs are **measured in the real engine on an RX 7700 XT at 1280×720** (inference plus edge colour plus compositing unless
noted). Your numbers will differ.

| Model | Role | File (in `%LOCALAPPDATA%\RedCast\models`) | Size | SHA-256 (start) | Fetched | Source | License of the weights |
|---|---|---|---|---|---|---|---|
| RVM MobileNetV3 fp32 | people matting, per frame, with memory | `rvm_mobilenetv3_fp32.onnx` | 15 MB | `88d45312…2828` | first start | [PeterL1n/RobustVideoMatting v1.0.0](https://github.com/PeterL1n/RobustVideoMatting/releases/tag/v1.0.0) | GPL-3.0 (**decision pending**, see below) |
| RVM ResNet50 fp32 | same, more precise edges | `rvm_resnet50_fp32.onnx` | 107 MB | `25db300f…a85c` | first start | same | GPL-3.0 (**pending**) |
| MODNet | portrait matting, single frame | `modnet.onnx` | 26 MB | `07c308cf…84df9` | when chosen | [Xenova/modnet](https://huggingface.co/Xenova/modnet) (ONNX of [ZHKKKe/MODNet](https://github.com/ZHKKKe/MODNet)) | Apache-2.0 per the Hugging Face card; older copies of the MODNet repo said CC BY-NC-SA, **verify before commercial use** |
| IS-Net general | "any foreground object", single frame | `isnet-general-use.onnx` | 179 MB | `60920e99…964a` | when chosen | [rembg releases v0.0.0](https://github.com/danielgatis/rembg/releases/tag/v0.0.0) | Apache-2.0 |
| Depth Anything V2 Small | distance of everything, for the Lens blur | `depth_anything_v2_small.onnx` | 99 MB | `afb6a5c2…df10c` | when Lens blur is chosen | [onnx-community/depth-anything-v2-small](https://huggingface.co/onnx-community/depth-anything-v2-small) | Apache-2.0 (the *Small* size only; Base/Large/Giant are CC BY-NC) |
| ~~BiRefNet lite~~ | best edges, single frame | not offered | 224 MB | `56000243…3333` | never | rembg v0.0.0 | MIT |

## How each is used

**RVM** (`matting.rs`). Inputs `src` (planar RGB 0–1), `downsample_ratio`, four recurrent states; outputs `pha` (matte),
`fgr` (foreground colour) and the states. Quality modes use the original application's pairs:

| Mode | Network @ ratio | Frame cost at 720p |
|---|---|---|
| Ultra | ResNet50 @ 0.5 | ~38 ms |
| Quality | ResNet50 @ 0.375 | ~29 ms |
| Balanced | MobileNetV3 @ 0.5 | ~26 ms |
| Fast | MobileNetV3 @ 0.25 | ~20 ms |
| Auto | = Balanced for now (does not adapt yet) | |

On our frames Ultra, Quality and Fast were visually very close; Ultra shows slightly more flyaway hair.

**`fgr`** is used for the person's *edge* pixels: a camera pixel on the edge is a mix of you and the room, and composing it
as-is leaves a light fringe. Measured: `fgr` differs from the camera by 0.3/255 inside the person (so no seam) and 14–35/255 on
the edge. Cost about +5 ms (read-back, packing, release).

**MODNet** (`single.rs`). Shortest side 512, both sides rounded down to a multiple of 32 (896×512 at 720p), mean/std 0.5.
~22 ms, in step with the camera. It was built for head-and-shoulders portraits: with an arm held away from the body it cuts the
arm into blocks, and it has no memory between frames (more flicker). On our frames its edge had a dark rim.

**IS-Net** (`single.rs`). Squeezed to 1024×1024, ~50 ms per matte, so it runs on its own thread and the picture uses the
newest matte (it trails by one inference). It segments *any* salient object: a fan or a chair behind you is kept sharp. A guided
filter (not in the original app) closes the soft band around the person. On our frames it was the worst of the three.

**Depth Anything V2 Small** (`depth.rs`). 518×518 squeezed, ~39 ms per map on its own thread, one map every 250 ms or more;
output is relative inverse depth, normalised per update between its 2nd and 98th percentile and smoothed. The person's own depth
is the focus, and the person is then taken out of the map (`DECISIONS.md` D21); the Lens blur grows with the distance from it.

**BiRefNet** took 3.5 s per matte on DirectML (a Swin transformer at 1024² in fp32), useless for live video, so it was
removed from the Windows engine (a saved choice of it falls back to RVM).

## Licensing notes (open items)

* **RVM weights are GPL-3.0.** RedCast is GPL-3.0-or-later and does not bundle them (they are downloaded), which is the
  conservative arrangement; the owner has not yet decided whether to keep that or to look for another matting network.
* **MODNet**: confirm the license of the exact files before any commercial distribution.
* Anything new must be GPL-3.0-compatible or be downloaded, never bundled, with its license shown here.

## Candidates looked at and not adopted

Same frames, all five settings (backlit dummy, dark clothes, 2026-12-22): RVM was clearly the best. MODNet kept the bed and a chair,
IS-Net left a soft halo and parts of the wall.

* **MatAnyone / MatAnyone 2** (CVPR 2025, memory-based video matting): promising quality; a community ONNX export exists, but
  published speeds are on datacenter GPUs and it needs a first-frame mask. Worth a benchmark on a consumer GPU (see the roadmap).
* **MediaPipe selfie segmentation, PP-HumanSeg, SINet**: lighter and lower quality; the OBS background-removal plugin uses them.
* **NVIDIA Maxine / AR SDK**: NVIDIA only.

# Models

Neural-network weights are **not** stored in this repository. The engine downloads each file from its publisher, checks the
SHA-256 against the value compiled into `crates/redcast-engine-windows/src/models.rs`, and moves it into place only when it
matches. All run through ONNX Runtime with the DirectML provider (`error_on_failure`: no silent CPU fallback).

Costs are **measured in the real engine on an RX 7700 XT at 1280×720** (inference plus edge colour plus compositing unless
noted). Your numbers will differ.

| Model | Role | File (in `%LOCALAPPDATA%\RedCast\models`) | Size | SHA-256 (start) | Fetched | Source | License of the weights |
|---|---|---|---|---|---|---|---|
| RVM MobileNetV3 fp16 | people matting, per frame, with memory | `rvm_mobilenetv3_fp16.onnx` | 8 MB | `6a0d5ce6…6f64` | first start | [PeterL1n/RobustVideoMatting v1.0.0](https://github.com/PeterL1n/RobustVideoMatting/releases/tag/v1.0.0) | GPL-3.0 (**decision pending**, see below) |
| RVM ResNet50 fp16 | same, more precise edges | `rvm_resnet50_fp16.onnx` | 54 MB | `a9266f50…2738` | first start | same | GPL-3.0 (**pending**) |
| MODNet | portrait matting, single frame | `modnet.onnx` | 26 MB | `07c308cf…84df9` | when chosen | [Xenova/modnet](https://huggingface.co/Xenova/modnet) (ONNX of [ZHKKKe/MODNet](https://github.com/ZHKKKe/MODNet)) | Apache-2.0 per the Hugging Face card; older copies of the MODNet repo said CC BY-NC-SA, **verify before commercial use** |
| IS-Net general | "any foreground object", single frame | `isnet-general-use.onnx` | 179 MB | `60920e99…964a` | when chosen | [rembg releases v0.0.0](https://github.com/danielgatis/rembg/releases/tag/v0.0.0) | Apache-2.0 |
| Depth Anything V2 Small | distance of everything, for the Lens blur | `depth_anything_v2_small.onnx` | 99 MB | `afb6a5c2…df10c` | when Lens blur is chosen | [onnx-community/depth-anything-v2-small](https://huggingface.co/onnx-community/depth-anything-v2-small) | Apache-2.0 (the *Small* size only; Base/Large/Giant are CC BY-NC) |
| BiRefNet lite, 512×512 fp16 | any subject, most reliable shape, single frame | `birefnet_lite_512_fp16.onnx` | 98 MB | `cdcc278a…f4a81` | when chosen | [shozebDev/birefnet-lite-512-onnx](https://huggingface.co/shozebDev/birefnet-lite-512-onnx) (export of [ZhengPeng7/BiRefNet_lite](https://huggingface.co/ZhengPeng7/BiRefNet_lite)) | MIT |
| Longpipe XL landscape | people in video calls, single frame | `longpipe_xl_landscape.onnx` | 29 MB | `9ee02f5a…56daa` | when chosen | [Longpipe/longpipe](https://huggingface.co/Longpipe/longpipe) | MIT, code and weights (per its card) |

## How each is used

**RVM** (`matting.rs`). Inputs `src` (planar RGB 0–1), `downsample_ratio`, four recurrent states; outputs `pha` (matte),
`fgr` (foreground colour) and the states. Quality modes use the original application's pairs:

| Mode | Network @ ratio | Frame cost at 720p |
|---|---|---|
| Ultra | ResNet50 @ 0.5 | ~21 ms |
| Quality | ResNet50 @ 0.375 | ~18 ms |
| Balanced | MobileNetV3 @ 0.5 | ~17 ms |
| Fast | MobileNetV3 @ 0.25 | ~13 ms |
| Auto | = Balanced for now (does not adapt yet) | |

On our frames Ultra, Quality and Fast were visually very close at first (a later bench, below, found Ultra worse on a person close to the camera); Ultra shows slightly more flyaway hair.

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

**BiRefNet lite** at 512×512 takes ~110 ms per matte, so it does not cut the picture itself: RVM cuts every frame and BiRefNet fills what
RVM lost while the picture is still (D24). The bench table below shows BiRefNet alone.
(The original app's 1024² fp32 file took 3.5 s.) No guided filter: it follows brightness and would open a white cap in front of a
white wall. **Longpipe XL** takes ~21 ms, in step with the camera. It looks for a face: with the face hidden by a cap it found nobody.

For all networks that give only a matte, `estimate_foreground` works out the person's own colour at the edge (blur fusion,
[Forte, ICIP 2021](https://github.com/Photoroom/fast-foreground-estimation)), so that no rim of the old room is left.

## Licensing notes (open items)

* **RVM weights are GPL-3.0.** RedCast is GPL-3.0-or-later and does not bundle them (they are downloaded), which is the
  conservative arrangement; the owner has not yet decided whether to keep that or to look for another matting network.
* **MODNet**: confirm the license of the exact files before any commercial distribution.
* Anything new must be GPL-3.0-compatible or be downloaded, never bundled, with its license shown here.

## Candidates looked at and not adopted

### Bench of 2026-12-22 (RX 7700 XT, DirectML, 1280×720)

Five pictures: a backlit dummy, and four screenshots of a person with a white cap in front of a light wall. The screenshots already had
their room blurred, and each picture was judged as a still, so this says little about flicker. "Whole" = no part of the subject missing.

| Network | ms | Whole | Notes |
|---|---|---|---|
| **BiRefNet lite 512** | 113 | 5 of 5 | clean outline; now offered |
| BiRefNet 512 (full) | 116 | 4 of 5 | lost the shoulders once |
| BEN2 | 388 | 5 of 5 | too slow; one scrap of the room |
| BiRefNet portrait 1024 | 753 | 5 of 5 | too slow; a reference for the others |
| Longpipe XL / large | 21 / 6.5 | 3 / 4 of 5 | nobody found with the face hidden; XL had holes in black clothes; XL now offered |
| RVM Ultra | 35 | 2 of 5 | white cap or a shoulder went missing |
| RVM Quality | 29 | 3 of 5 | better than Ultra here: its working size suits a person close to the camera |
| MediaPipe selfie | 3.4 | 0 of 5 | ragged, let the room through |
| BackgroundMattingV2 HD | 29 | not judged | MIT; needs a photo of the empty room |

Not run: MatAnyone 2 and MatAnyone-E (first-frame mask, S-Lab licence), SnapMat (no weights found), Generative Video Matting,
SAM2Matting, StreamMatte, μMatting (CVPR 2026), VideoMaMa++ (the last two were only seen in a search on 2026-12-22). RMBG-2.0 is non-commercial.

* **MatAnyone / MatAnyone 2** (CVPR 2025, memory-based video matting): promising quality; a community ONNX export exists, but
  published speeds are on datacenter GPUs and it needs a first-frame mask. Worth a benchmark on a consumer GPU (see the roadmap).
* **MediaPipe selfie segmentation, PP-HumanSeg, SINet**: lighter and lower quality; the OBS background-removal plugin uses them.
* **NVIDIA Maxine / AR SDK**: NVIDIA only.

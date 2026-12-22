# Handoff (2026-12-22)

Where the work stopped, how to pick it up, and what to do next. [`STATE.md`](STATE.md) says what works,
[`DECISIONS.md`](DECISIONS.md) why; this page is replaced at the next handoff.

## Para retomar (resumo em português)

1. Ligue o PC, abra o OBS se for usar, e inicie o RedCast (comandos em "Start the app").
2. Use **RVM + Ultra (ou Quality) + Steady**. O app abre com a última escolha salva (hoje: RVM + Ultra, obturador **Auto**; troque para Steady).
3. Teste: vire de lado, volte, fique parado; depois mexa as mãos rápido, sentado de frente.
4. Se algo falhar, grave a janela no OBS e mande o caminho do vídeo com o segundo do problema.
5. Para o agente: "leia `docs/rust/HANDOFF.md` e continue".

## Where things are

| | |
|---|---|
| Branch | `redcast/obs-bridge-preview`, everything pushed |
| Pull request | [#42](https://github.com/willzmkv/redcast/pull/42) into `redcast/amd-backends`, open, **not merged**: merging needs the owner's yes |
| Last code commit | `a1d7b73`; formatting, clippy and all workspace tests passed on the owner's PC. The matting is the one of `97a54d3` |
| Models | `%LOCALAPPDATA%\RedCast\models`, downloaded by the engine and checked by SHA-256 |
| Settings | `%APPDATA%\RedCast\settings.json` |

## Start the app

From `rust/`:

```powershell
cargo build --release --workspace                      # fails while the app runs: the .exe files are locked
Start-Process .\target\release\redcastd.exe -WorkingDirectory .\target\release -WindowStyle Hidden
Start-Sleep 3
Start-Process .\target\release\redcast-ui.exe -ArgumentList "--engine" -WorkingDirectory .\target\release
```

* Without `--engine` the window shows the design prototype, not the camera.
* Closing the window leaves the engine running, with the camera open. To stop it cleanly, close the window first (one full
  client only), then send `hello` and `shutdown` over the API (`API.md`).
* The OBS address is in the Engine tab. If OBS was opened before the engine, press Refresh on the source once.

## What this branch contains

| Commit | What | Decision |
|---|---|---|
| `736e7b2` | preview separate from publishing, OBS bridge, Compare | D19, D20 |
| `ad1756b` | Lens blur: the person is taken out of the depth map | D21 |
| `d4e4f9d` | spikes above the head removed | D22 |
| `c5316d5`, `beba792` | BiRefNet lite and Longpipe XL; BiRefNet fills what RVM lost | D23, D24 |
| `e1a0b87` | Shutter setting: Auto, Steady, Fast | D25 |
| `ef66434` | Lens tab: picking a look or moving a slider turns the correction on | |
| `5e080d8` | memory of the room (`room.rs`); RVM works one picture ahead | D26 |
| `7b75d2b` | network reopened on a quality switch; dark rooms; plain walls; warning for Fast | D27 |
| `6b7fd67` | RVM in fp16: Ultra 35 → 21 ms, Quality 28.5 → 18 ms | D28 |
| `97a54d3` | pieces of the room no longer float beside the person (22 % → 7 % of the pictures, steady shutter) | D28 |
| `a1d7b73` | a message when the camera, on Auto shutter, gives fewer pictures than asked | D29 |

## Known defects, in the order I would take them

1. **Loose pieces that stay for about ten seconds** beside a person who sits still (seen by the owner with RVM + Fast, *before* `97a54d3`).
   Not reproduced on raw pictures. `loose_room` in `room.rs` is meant for it and has a unit test only. First step: ask the owner
   whether it still happens; if so, record raw pictures of it and run each stage separately.
2. **Skin blown out to white** in front of a white wall loses small bites (shoulder, thumb). The room memory takes it for wall. Idea: colour
   proves nothing where the remembered room is itself blown out.
3. **The other 7 %**: small pieces next to the hands, and a rest at the picture's edge when the person leaves.
4. **Fast hands in Auto shutter** are smeared: the C922 gives 15 pictures/s in this light. Steady gives 30, but in the evening
   a third darker (94 → 63 of 255). The window now says when the camera limits the rate (D29); gain, white balance and focus are open (issue #14).
5. **IS-Net and MODNet keep chairs and furniture.** The room memory does not run for them. Improve or remove: issues #22 and #36.
6. **A nearly black arm in front of a black desk** still breaks up in some pictures.

## Next steps worth more than polishing

* The time saved by fp16 is unused. Candidates: RVM at a larger working size, 1080p, or BiRefNet lite beside RVM more often. Measure on the same pictures.
* fp16 for Longpipe, MODNet, IS-Net and Depth Anything, which still run in fp32.
* Whether MIGraphX (Windows ML) beats DirectML on this card: no published comparison for RX 7000 was found; it has to be measured.
* The virtual camera ([`ROADMAP.md`](ROADMAP.md) item 1) is still the biggest gap to NVIDIA Broadcast.

## Waiting for the owner

* Test `97a54d3` by eye. The Lens tab fix (`ef66434`) has no feedback either.
* Does "problems when switching models" mean the Lens looks or the AI models?
* Merge #42, and close the issues it settles.
* The decisions in `ROADMAP.md` §12.

## Not verified

fp16 on any other graphics card; the slow-camera message by eye in the window (the engine sent it, a probe received it); the room memory
together with the BiRefNet option; 1080p; a real white cap with the plain-wall rule; fast hands of a seated person with `97a54d3`; a side by side with NVIDIA Broadcast.

## How picture defects were found (repeat this)

1. **Record raw camera pictures.** An OBS video of the window is already cut out and cannot be run again. Close the app first (the camera opens
   once) and have the person's permission. A temporary test in `offline.rs` was enough: `Capture::start(link, 1280, 720, 30)`, then
   write every new `latest()` frame and its time in ms to a file (110 MB per second).
2. **Run each stage alone** on the same pictures and store its matte: RVM, RVM with the brighter copy off, after `Room::clean`. This is how
   the floating pieces were traced to the memory and not to the network.
3. **Count, then look.** Counting pixels outside the largest connected piece (matte after the edge curve > 0.15) finds the bad pictures;
   a sheet with raw, before and after shows what they are.
4. **Measure speed in Rust, end to end.** The network alone in Python hid 6 ms of conversions. Say whether another program used the GPU.
5. Use a separate `--target-dir` while the app runs. **Delete the pictures and the temporary code** at the end.

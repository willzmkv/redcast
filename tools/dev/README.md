# Development tools (kept from the WSL2 bring-up, 2026-12)

Small scripts used to measure and debug the Python engine. They are not part of the product.
Paths inside the `wsl_*.sh` scripts point at the old WSL2 layout (`~/redcast-wsl`) and need editing (`wsl_prep.sh` reads the Windows checkout from `REDCAST_WIN_REPO`);
on native Linux run the Python ones directly with `PYTHONPATH=src`.

| File | Purpose |
|---|---|
| `mjpeg_server.py` | fake phone: serves a synthetic MJPEG stream on localhost (tests the network camera) |
| `net_probe_test.py` | headless check of `video/network_camera.py` against the fake phone |
| `post_bench.py` | times each GPU post-processing stage at 720p |
| `hsa_probe.py`, `coexist_thread.py`, `cupy_probe.py`, `sync_probe.py` | ROCm: engine + CuPy coexistence, spin-wait and CPU use |
| `hole_dbg.py`, `app_dbg.py` | find CuPy kernels that compile at run time (set `CUPY_CACHE_DIR` before importing cupy!) |
| `lens_visual.py` | synthetic grid before/after lens correction (writes a PNG) |
| `gpu_guard.ps1` | Windows: pauses WSL work while a named program (a game, say) runs: `-Process name` (obsolete with the native Windows engine) |
| `wsl_prep.sh`, `wsl_check.sh`, `wsl_t.sh` | WSL2 helpers (sync source, run engine_prep, run tests) |

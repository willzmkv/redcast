import subprocess

from nvbroadcast.core import amd_gpu

_ROCMINFO = """\
*******
Agent 1
*******
  Name:                    AMD Ryzen 7 5800X 8-Core Processor
  Marketing Name:          AMD Ryzen 7 5800X 8-Core Processor
  Device Type:             CPU
*******
Agent 2
*******
  Name:                    gfx1101
  Uuid:                    GPU-32a0965270c37a59
  Marketing Name:          AMD Radeon RX 7700 XT
  Device Type:             GPU
    Pool Info:
      Pool 1
        Segment:                 GLOBAL; FLAGS: COARSE GRAINED
        Size:                    12566528(0xbfe000) KB
"""


def test_rocminfo_gpu_parsing(monkeypatch):
    monkeypatch.setattr(amd_gpu.shutil, "which", lambda name: "/opt/rocm/bin/rocminfo")
    monkeypatch.setattr(
        amd_gpu.subprocess, "run",
        lambda *a, **k: subprocess.CompletedProcess(a, 0, stdout=_ROCMINFO))
    gpus = amd_gpu._rocminfo_gpus()
    assert gpus == [{"name": "AMD Radeon RX 7700 XT", "gfx": "gfx1101", "mb": 12272}]


def test_wsl_fallback_uses_rocminfo_when_no_drm_sysfs(monkeypatch):
    amd_gpu._detect_amd_gpus_cached.cache_clear()
    monkeypatch.setattr(amd_gpu, "_sysfs_cards", lambda: [])
    monkeypatch.setattr(amd_gpu, "_rocminfo_gpus",
                        lambda: [{"name": "AMD Radeon RX 7700 XT", "gfx": "gfx1101", "mb": 12272}])
    gpus = amd_gpu.detect_amd_gpus()
    assert (gpus[0].name, gpus[0].memory_total_mb, gpus[0].gfx) == (
        "AMD Radeon RX 7700 XT", 12272, "gfx1101")
    assert amd_gpu.read_amd_stats(gpus[0]) is None


def test_sysfs_stats_are_read(tmp_path):
    dev = tmp_path / "device"
    (dev / "hwmon" / "hwmon3").mkdir(parents=True)
    (dev / "gpu_busy_percent").write_text("37\n")
    (dev / "mem_info_vram_used").write_text(str(2048 << 20))
    (dev / "mem_info_vram_total").write_text(str(12288 << 20))
    (dev / "hwmon" / "hwmon3" / "temp1_input").write_text("61000\n")
    gpu = amd_gpu.AmdGpu(0, "x", 12288, "gfx1101", "amdgpu", str(tmp_path))
    assert amd_gpu.read_amd_stats(gpu) == (37, 2048, 12288, 61)


def test_detection_runs_once(monkeypatch):
    amd_gpu._detect_amd_gpus_cached.cache_clear()
    calls = []
    monkeypatch.setattr(amd_gpu, "_detect_amd_gpus", lambda: calls.append(1) or [])
    amd_gpu.detect_amd_gpus()
    amd_gpu.detect_amd_gpus()
    assert len(calls) == 1
    amd_gpu._detect_amd_gpus_cached.cache_clear()

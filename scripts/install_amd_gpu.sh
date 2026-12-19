#!/bin/bash
# RedCast: set up AMD GPU acceleration inside the app's virtual environment.
#
#   scripts/install_amd_gpu.sh [VENV_DIR]
#
# 1. Vulkan loader + Mesa driver and VA-API (system packages, needs sudo).
# 2. wgpu (Vulkan compute compositing) inside the venv.
# 3. If ROCm is present: points out how to get the MIGraphX-enabled ONNX Runtime
#    and prepares the GPU engines once, so the app never compiles while running.
# Every step is optional: without it RedCast falls back to the CPU.
set -u
VENV_DIR="${1:-${VENV_DIR:-/opt/nvbroadcast/.venv}}"
PY="$VENV_DIR/bin/python"

say() { echo "[RedCast/AMD] $*"; }

is_amd_gpu() {
    local v
    for v in /sys/class/drm/card[0-9]*/device/vendor; do
        [ -r "$v" ] && [ "$(cat "$v")" = "0x1002" ] && return 0
    done
    return 1
}

has_nvidia() { command -v nvidia-smi >/dev/null 2>&1 && nvidia-smi -L >/dev/null 2>&1; }

if ! is_amd_gpu; then say "no AMD GPU detected, nothing to do."; exit 0; fi
if has_nvidia; then say "NVIDIA GPU present; keeping the CUDA path."; exit 0; fi

say "AMD GPU detected."
if command -v apt >/dev/null 2>&1; then
    PKGS="libvulkan1 mesa-vulkan-drivers mesa-va-drivers"
    INSTALL="sudo apt install -y"
elif command -v dnf >/dev/null 2>&1; then
    PKGS="vulkan-loader mesa-vulkan-drivers mesa-va-drivers"
    INSTALL="sudo dnf install -y"
elif command -v pacman >/dev/null 2>&1; then
    PKGS="vulkan-icd-loader vulkan-radeon libva-mesa-driver"
    INSTALL="sudo pacman -S --noconfirm --needed"
else
    PKGS=""; INSTALL=""
    say "unknown package manager: install the Vulkan loader, Mesa Vulkan (RADV) and VA-API drivers manually."
fi
if [ -n "$PKGS" ]; then
    say "installing system packages: $PKGS"
    $INSTALL $PKGS || say "WARNING: could not install $PKGS (Vulkan compositing may be unavailable)."
fi

if [ -x "$PY" ]; then
    say "installing wgpu (Vulkan compositing) into $VENV_DIR"
    "$PY" -m pip install -q "wgpu>=0.33" || say "WARNING: wgpu install failed; compositing stays on the CPU."
else
    say "WARNING: $PY not found; skipped wgpu."
fi

for g in render video; do
    id -nG "$USER" 2>/dev/null | tr ' ' '\n' | grep -qx "$g" || \
        say "NOTE: add yourself to the '$g' group for GPU compute: sudo usermod -aG $g $USER (then log in again)."
done

if command -v rocminfo >/dev/null 2>&1 || [ -x /opt/rocm/bin/rocminfo ]; then
    say "ROCm found."
    if [ -x "$PY" ] && "$PY" - <<'PYCHECK'
import sys
import onnxruntime as ort
sys.exit(0 if "MIGraphXExecutionProvider" in ort.get_available_providers() else 1)
PYCHECK
    then
        say "ONNX Runtime has the MIGraphX provider: preparing GPU engines (one-time)."
        PYTHONPATH="${PYTHONPATH:-}" "$PY" -m nvbroadcast.video.engine_prep || \
            say "WARNING: engine preparation did not finish; RedCast will retry it at start-up."
    else
        say "ONNX Runtime here has no MIGraphX provider. For GPU matting install a ROCm build:"
        say "  Arch/CachyOS: sudo pacman -S python-onnxruntime-rocm (use a venv with --system-site-packages)"
        say "  Others: AMD's onnxruntime_migraphx wheel from https://repo.radeon.com/rocm/manylinux/"
        say "Without it RedCast still works: Vulkan compositing + CPU matting."
    fi
else
    say "ROCm not installed: RedCast uses Vulkan compositing + CPU matting (still fully working)."
fi

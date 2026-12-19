#!/bin/bash
# RedCast engine daemon inside WSL2, fed by the Windows webcam (see run_real_win.cmd).
# stdin = MJPEG from ffmpeg. camera_bridge relays it to the engine (REDCAST_CAMERA_BRIDGE).
# The engine writes engine.json into %LOCALAPPDATA%\RedCast so the Windows UI finds it.
# Needs ~/redcast-wsl with a venv (venvapp) that has the AMD/ROCm Python packages and `websockets`.
set -u
WINUSER_DIR=${REDCAST_WIN_LOCALAPPDATA:-$(wslpath "$(cmd.exe /c "echo %LOCALAPPDATA%" 2>/dev/null | tr -d '\r')")}
REPO=${REDCAST_REPO:-/mnt/c/Users/$(cmd.exe /c "echo %USERNAME%" 2>/dev/null | tr -d '\r')/redcast}
export LD_LIBRARY_PATH=/opt/rocm/lib:${LD_LIBRARY_PATH:-}
export PATH=/opt/rocm/bin:$PATH
export REDCAST_CAMERA_BRIDGE=${REDCAST_CAMERA_BRIDGE:-1280x720@30}
export GALLIUM_DRIVER=d3d12
export REDCAST_DEBUG_FPS=${REDCAST_DEBUG_FPS:-1}
cd ~/redcast-wsl || exit 1
rsync -a --delete --exclude __pycache__ "$REPO/src/" app/src/
exec 3<&0
PYTHONPATH=app/src ./venvapp/bin/python -u -m nvbroadcast.video.camera_bridge <&3 &
RELAY=$!
sleep 1
PYTHONPATH=app/src ./venvapp/bin/python -u -m nvbroadcast.api --engine-json "$WINUSER_DIR/RedCast" </dev/null >~/redcast-api.log 2>&1
kill "$RELAY" 2>/dev/null

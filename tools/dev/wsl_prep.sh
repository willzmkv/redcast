#!/bin/bash
export LD_LIBRARY_PATH=/opt/rocm/lib:$LD_LIBRARY_PATH PATH=/opt/rocm/bin:$PATH
cd ~/redcast-wsl; rm -rf app; mkdir app
tar --exclude=.git --exclude=__pycache__ -C "${REDCAST_WIN_REPO:-/mnt/c/Users/$USER/redcast}" -cf - . | tar -xf - -C app
[ "$1" = "cold" ] && rm -rf ~/.cache/redcast/cupy
cd ~/redcast-wsl
time PYTHONPATH=app/src ./venvapp/bin/python -u -m nvbroadcast.video.engine_prep 2>&1 | grep -v -E "ENV Override|^\s*$" | cut -c1-250 | tail -30
ls ~/.cache/redcast/cupy | wc -l; cat ~/.cache/redcast/cupy/prepared.json

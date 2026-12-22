#!/bin/bash
cd ~/redcast-wsl; rm -rf app; mkdir app
tar --exclude=.git --exclude=__pycache__ -C "${REDCAST_WIN_REPO:-/mnt/c/Users/$USER/redcast}" -cf - . | tar -xf - -C app
cd app
PYTHONPATH=src ../venvapp/bin/python -m pytest "$@" -q -p no:cacheprovider 2>&1 | grep -E "^E  |^FAILED|passed|failed|Error" | cut -c1-220 | head -40

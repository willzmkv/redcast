#!/bin/bash
echo "--- fps"; grep fps= ~/.local/state/redcast/redcast.log | tail -4 | cut -c1-45 | tr '\n' ' '; echo
echo "--- errors"; grep -E "GPU post|Fused|failed|rror|Traceback|hiprtc|comgr" ~/.local/state/redcast/redcast.log | grep -v "H.264\|libEGL" | tail -6 | cut -c1-220
echo "--- kernels newer than prepared.json: $(find ~/.cache/redcast/cupy -name '*.hsaco' -newer ~/.cache/redcast/cupy/prepared.json | wc -l)"

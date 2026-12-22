@rem Set WSL_USER (your WSL login) and WSL_REPO (the checkout as WSL sees it, e.g. /mnt/c/Users/you/redcast) first.
@echo off
rem Windows webcam (MJPEG 720p30, no re-encode) -> RedCast engine daemon in WSL2 (GPU through ROCm).
rem Then, in another window:   rust\target\release\redcast-ui.exe --engine
rem Check first that no game is using the GPU. Stop with Ctrl+C.
ffmpeg -hide_banner -loglevel error -f dshow -vcodec mjpeg -video_size 1280x720 -framerate 30 -i "video=c922 Pro Stream Webcam" -c:v copy -f mjpeg - | wsl -d Ubuntu-24.04 -u %WSL_USER% -- bash %WSL_REPO%/tools/dev/wsl_run_daemon.sh

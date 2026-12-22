# Privacy and security

## Privacy: what RedCast does with your camera

* **Camera frames never leave your PC.** The engine processes them in memory and shows them in the window. There is no cloud
  service, no account, no telemetry, no crash upload.
* **No frame is written to disk** during normal use. The only exceptions are developer tools you start yourself:
  `redcastd --grab` (saves frames to a folder you name) and `--compare`, described in
  [`docs/rust/VALIDATION.md`](docs/rust/VALIDATION.md). Their output is plain local files; delete the folder when you are done.
  The repository itself contains **no camera frames**: its screenshots use a synthetic picture.
* **Downloads:** on first use the engine downloads neural-network files from their publishers' addresses (GitHub releases and
  Hugging Face; see [`MODELS.md`](docs/rust/MODELS.md)). Each file is checked against a SHA-256 compiled into the program.
  Nothing about you is sent, only the file request.
* **Phone cameras:** the address of a phone camera can contain a password. It is stored encrypted with your Windows user key
  (DPAPI) in `%APPDATA%\RedCast\network_cameras.json`, and it is never written to logs or error messages.

## The local API

The engine (`redcastd`) serves API v1 on `127.0.0.1` only. A client must present a random token (written to
`%LOCALAPPDATA%\RedCast\engine.json`, readable by your Windows user); connections from a browser are refused by their `Origin`
header; only one client may change settings, any other is read-only. Details and the exact rules: [`docs/rust/API.md`](docs/rust/API.md).

## The OBS address

While you broadcast, the engine also serves the finished picture as motion JPEG on `127.0.0.1` (API port + 1), so that OBS can read it.
The address holds a random secret, requests with a foreign `Host` or coming from another web site are refused, and nothing but black
is sent unless you are broadcasting. Any program running as you that knows the address can watch, so treat it like a password. The
secret is stored encrypted (DPAPI) in `%APPDATA%\RedCast\bridge.json`.

## Reporting a problem

Please report security or privacy problems **privately** through GitHub's "Report a vulnerability" (Security tab of this
repository), or open an issue that does not include exploit details if the tab is unavailable. Do not post camera frames,
tokens or phone-camera addresses in issues.

## The upstream project

The Python application in `src/nvbroadcast/` comes from NV Broadcast by DocZeus; its own security notes and release
documents live under `docs/` and `docs/privacy/` and describe that application.

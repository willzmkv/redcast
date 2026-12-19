# RedCast - AMD fork of NV Broadcast
# Licensed under GPL-3.0-or-later - see LICENSE file
#
"""WebSocket server for API v1 (docs/rust/API.md sections 1 and 2).

Threads: one per connection. Every call into the app is marshalled to the GLib main thread through
``call_main`` and runs there, response and patch together, so a client always sees the response
before the patch it caused (API 2.1 rule 5).
"""

from __future__ import annotations

import hmac
import json
import queue
import threading
import time
from http import HTTPStatus
from urllib.parse import parse_qs, urlsplit

from nvbroadcast.api import API_VERSION, SUBPROTOCOL_PREFIX
from nvbroadcast.api.preview import PreviewHub, clamp_config
from nvbroadcast.api.validate import ApiError

READ_ONLY_METHODS = ("hello", "state.get", "logs.tail")
PING_EVERY = 5.0
IDLE_LIMIT = 15.0


class _Client:
    _ids = 0

    def __init__(self, readonly: bool):
        _Client._ids += 1
        self.id = _Client._ids
        self.readonly = readonly
        self.out: queue.Queue = queue.Queue()
        self.preview = None


class ApiServer:
    def __init__(self, engine, hub: PreviewHub, call_main, token: str, host: str = "127.0.0.1", port: int = 0,
                 features=None, on_shutdown=None):
        self.engine = engine
        self.hub = hub
        self.call_main = call_main
        self.token = token
        self.host, self.port = host, port
        self._clients: dict[int, _Client] = {}
        self._lock = threading.Lock()
        self._ui_taken = False
        self._server = None
        self._thread: threading.Thread | None = None
        self._stopping = False

    # -- lifecycle -----------------------------------------------------------
    def start(self) -> int:
        from websockets.sync.server import serve

        self._server = serve(
            self._handler, self.host, self.port,
            process_request=self._process_request,
            select_subprotocol=self._select_subprotocol,
            max_size=1 << 20, open_timeout=10, compression=None,
        )
        self.port = self._server.socket.getsockname()[1]
        self._thread = threading.Thread(target=self._server.serve_forever, name="api-server", daemon=True)
        self._thread.start()
        return self.port

    def stop(self) -> None:
        self._stopping = True
        if self._server is not None:
            self._server.shutdown()

    # -- fan-out (call on the GLib thread) -------------------------------------
    def broadcast(self, text: str) -> None:
        with self._lock:
            for c in self._clients.values():
                c.out.put(text)

    def broadcast_patch(self, ops: list[dict]) -> None:
        if ops:
            self.broadcast(json.dumps({"event": "state.patch", "data": ops}, separators=(",", ":")))

    def broadcast_event(self, event: str, data) -> None:
        self.broadcast(json.dumps({"event": event, "data": data}, separators=(",", ":")))

    # -- handshake -------------------------------------------------------------
    def _token_from_subprotocol(self, headers) -> str | None:
        value = headers.get("Sec-WebSocket-Protocol")
        if not value:
            return None
        for item in value.split(","):
            item = item.strip()
            if item.startswith(SUBPROTOCOL_PREFIX):
                return item[len(SUBPROTOCOL_PREFIX):]
        return None

    def _process_request(self, connection, request):
        parts = urlsplit(request.path)
        if parts.path != "/v1":
            return connection.respond(HTTPStatus.NOT_FOUND, "not found\n")
        # a browser, a file:// page or a sandboxed iframe sends Origin; native clients never do
        if "Origin" in request.headers:
            return connection.respond(HTTPStatus.FORBIDDEN, "forbidden\n")
        token = self._token_from_subprotocol(request.headers)
        if token is not None and not hmac.compare_digest(token, self.token):
            return connection.respond(HTTPStatus.UNAUTHORIZED, "unauthorized\n")
        return None

    def _select_subprotocol(self, connection, subprotocols):
        for p in subprotocols:
            if p.startswith(SUBPROTOCOL_PREFIX):
                return p
        return None

    # -- connection ------------------------------------------------------------
    def _handler(self, ws) -> None:
        from websockets.exceptions import ConnectionClosed

        parts = urlsplit(ws.request.path)
        readonly = parse_qs(parts.query).get("readonly") == ["1"]
        authed = self._token_from_subprotocol(ws.request.headers) is not None  # process_request checked it
        client = _Client(readonly)
        registered = False
        last_activity = time.monotonic()
        last_ping = time.monotonic()
        pending_pong = None
        try:
            while not self._stopping:
                try:
                    message = ws.recv(timeout=0.04)
                except TimeoutError:
                    message = None
                if message is not None:
                    last_activity = time.monotonic()
                    if isinstance(message, str):
                        if not registered:
                            registered = self._first_message(ws, client, message, authed)
                            if not registered:
                                return
                        else:
                            self._request(client, message)
                while True:
                    try:
                        ws.send(client.out.get_nowait())
                    except queue.Empty:
                        break
                if client.preview is not None:
                    frame = client.preview.take()
                    if frame is not None:
                        ws.send(frame)
                now = time.monotonic()
                if pending_pong is not None and pending_pong.is_set():
                    pending_pong, last_activity = None, now
                if now - last_ping >= PING_EVERY:
                    last_ping = now
                    if pending_pong is None:
                        pending_pong = ws.ping()
                if now - last_activity >= IDLE_LIMIT:
                    return
        except ConnectionClosed:
            pass
        finally:
            if registered:
                with self._lock:
                    self._clients.pop(client.id, None)
                    if not readonly:
                        self._ui_taken = False
                self.hub.remove(client.id)

    def _first_message(self, ws, client: _Client, text: str, authed: bool) -> bool:
        """The first message must be ``hello`` with the token. Returns True when registered."""
        def reply(req_id, error: ApiError) -> bool:
            ws.send(json.dumps({"id": req_id, "error": error.to_json()}, separators=(",", ":")))
            ws.close()
            return False

        try:
            req = json.loads(text)
            req_id = req["id"] if isinstance(req.get("id"), int) else 0
        except (ValueError, AttributeError):
            return reply(0, ApiError("unauthorized", "send hello with the token first"))
        params = req.get("params") if isinstance(req.get("params"), dict) else {}
        if req.get("method") != "hello":
            return reply(req_id, ApiError("unauthorized", "send hello with the token first"))
        token = params.get("token")
        if not authed and not (isinstance(token, str) and hmac.compare_digest(token, self.token)):
            return reply(req_id, ApiError("unauthorized", "missing or wrong token"))
        if params.get("api") != API_VERSION:
            return reply(req_id, ApiError("unsupported", f"this engine speaks api {API_VERSION}"))
        with self._lock:
            if not client.readonly and self._ui_taken:
                busy = True
            else:
                busy = False
                self._clients[client.id] = client
                if not client.readonly:
                    self._ui_taken = True
        if busy:
            return reply(req_id, ApiError("busy", "another UI is connected"))
        client.preview = self.hub.add(client.id)
        info = self.call_main(self.engine.snapshot)["engine"]
        result = {"api": API_VERSION, "engine": info["name"], "version": info["version"],
                  "features": info["features"], "platform": info["platform"]}
        client.out.put(json.dumps({"id": req_id, "result": result}, separators=(",", ":")))
        return True

    def _request(self, client: _Client, text: str) -> None:
        def respond(req_id, result=None, error: ApiError | None = None):
            body = {"id": req_id, "error": error.to_json()} if error else {"id": req_id, "result": result}
            client.out.put(json.dumps(body, separators=(",", ":")))

        try:
            req = json.loads(text)
            req_id, method, params = req["id"], req["method"], req.get("params")
            if isinstance(req_id, bool) or not isinstance(req_id, int) or not isinstance(method, str):
                raise ValueError
        except (ValueError, KeyError, TypeError, AttributeError):
            return respond(0, error=ApiError("invalid_params", "not a request"))
        if method == "hello":
            return respond(req_id, error=ApiError("invalid_params", "hello was already sent"))
        if client.readonly and method not in READ_ONLY_METHODS:
            return respond(req_id, error=ApiError("unsupported", "read-only connection"))
        if method == "preview.configure":
            try:
                cfg = clamp_config(params if isinstance(params, dict) else {})
            except ApiError as e:
                return respond(req_id, error=e)
            self.hub.configure(client.id, cfg)
            return respond(req_id, cfg)

        def run():
            try:
                result, ops = self.engine.handle(method, params)
            except ApiError as e:
                respond(req_id, error=e)
                return
            respond(req_id, result)          # response first ...
            self.broadcast_patch(ops)        # ... then one patch to everybody, the sender included

        try:
            self.call_main(run)
        except ApiError as e:
            respond(req_id, error=e)
        except Exception as exc:
            print(f"[RedCast][api] {method} failed: {type(exc).__name__}", flush=True)
            respond(req_id, error=ApiError("internal", "the engine failed to handle this request"))

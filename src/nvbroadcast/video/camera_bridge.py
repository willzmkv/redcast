"""Relay a host-side MJPEG webcam stream to local TCP clients (WSL2).

WSL2 has no /dev/video. A Windows process pipes the webcam's MJPEG stream
into this relay's stdin; the app reads it back over loopback. Unlike reading
stdin directly, a client can disconnect and reconnect (the app rebuilds its
capture pipeline on mode/camera changes) and always starts on a frame boundary.
"""

from __future__ import annotations

import socket
import sys
import threading

PORT = 17777
_SOI = b"\xff\xd8"
_EOI = b"\xff\xd9"


class _Hub:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self._clients: list[socket.socket] = []

    def add(self, conn: socket.socket) -> None:
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        conn.settimeout(0.5)
        with self._lock:
            self._clients.append(conn)

    def publish(self, frame: bytes) -> None:
        with self._lock:
            clients = list(self._clients)
        for conn in clients:
            try:
                conn.sendall(frame)
            except OSError:
                with self._lock:
                    if conn in self._clients:
                        self._clients.remove(conn)
                try:
                    conn.close()
                except OSError:
                    pass


def _accept_loop(server: socket.socket, hub: _Hub) -> None:
    while True:
        conn, _addr = server.accept()
        hub.add(conn)


def main(port: int = PORT) -> None:
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind(("127.0.0.1", port))
    server.listen(4)
    hub = _Hub()
    threading.Thread(target=_accept_loop, args=(server, hub), daemon=True).start()

    stream = sys.stdin.buffer
    buffer = bytearray()
    while True:
        chunk = stream.read1(1 << 16)
        if not chunk:
            return
        buffer += chunk
        while True:
            start = buffer.find(_SOI)
            if start < 0:
                buffer.clear()
                break
            end = buffer.find(_EOI, start + 2)
            if end < 0:
                if start:
                    del buffer[:start]
                break
            hub.publish(bytes(buffer[start:end + 2]))
            del buffer[:end + 2]


if __name__ == "__main__":
    main()

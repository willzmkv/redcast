"""Fake phone: serves a synthetic MJPEG stream (multipart/x-mixed-replace) on localhost.

Usage: mjpeg_server.py [port] [width] [height] [fps] [drop_after_seconds]
"""
import http.server
import socketserver
import sys
import time

import cv2
import numpy as np

PORT = int(sys.argv[1]) if len(sys.argv) > 1 else 8090
W = int(sys.argv[2]) if len(sys.argv) > 2 else 1920
H = int(sys.argv[3]) if len(sys.argv) > 3 else 1080
FPS = int(sys.argv[4]) if len(sys.argv) > 4 else 15
DROP_AFTER = float(sys.argv[5]) if len(sys.argv) > 5 else 0.0


def frame(n: int) -> bytes:
    img = np.zeros((H, W, 3), np.uint8)
    img[:] = (40 + (n * 3) % 80, 60, 90)
    cv2.circle(img, ((n * 17) % W, H // 2), H // 6, (30, 200, 240), -1)
    cv2.putText(img, f"fake phone {W}x{H} frame {n}", (40, 80),
                cv2.FONT_HERSHEY_SIMPLEX, 1.6, (255, 255, 255), 3)
    ok, buf = cv2.imencode(".jpg", img, [cv2.IMWRITE_JPEG_QUALITY, 80])
    return buf.tobytes()


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):          # keep logs quiet (no URLs)
        pass

    def do_GET(self):
        if not self.path.startswith("/video"):
            self.send_error(404)
            return
        self.send_response(200)
        self.send_header("Content-Type", "multipart/x-mixed-replace; boundary=frame")
        self.end_headers()
        start = time.time()
        n = 0
        try:
            while True:
                data = frame(n)
                self.wfile.write(b"--frame\r\nContent-Type: image/jpeg\r\n"
                                 + f"Content-Length: {len(data)}\r\n\r\n".encode()
                                 + data + b"\r\n")
                n += 1
                if DROP_AFTER and time.time() - start > DROP_AFTER:
                    return                 # simulate Wi-Fi drop: close the stream
                time.sleep(1.0 / FPS)
        except (BrokenPipeError, ConnectionResetError):
            pass


class Server(socketserver.ThreadingMixIn, http.server.HTTPServer):
    daemon_threads = True
    allow_reuse_address = True


if __name__ == "__main__":
    print(f"serving {W}x{H}@{FPS} on {PORT} drop_after={DROP_AFTER}", flush=True)
    Server(("127.0.0.1", PORT), Handler).serve_forever()

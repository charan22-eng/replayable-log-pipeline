"""CI-only metrics stand-in for both targets. Never connects to production."""
import os
from http.server import BaseHTTPRequestHandler, HTTPServer
from threading import Thread


class Handler(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path != "/metrics":
            return self.send_error(404)
        if self.server.server_port == 8080:
            if self.headers.get("Authorization") != "Bearer " + os.environ["ULPF_VIEWER_TOKEN"]:
                return self.send_error(401)
            payload = b"ulpf_archive_lag 17\nulpf_archive_healthy 1\n"
        else:
            if "Authorization" in self.headers:
                return self.send_error(400)
            payload = b"ulpf_udp_dropped_total 3\n"
        self.send_response(200)
        self.send_header("Content-Type", "text/plain; charset=utf-8")
        self.end_headers()
        self.wfile.write(payload)


Thread(target=HTTPServer(("", 8080), Handler).serve_forever, daemon=True).start()
HTTPServer(("", 9101), Handler).serve_forever()

"""Exercise the built custom element in a real headless browser.

Setup (once, by the human): pip install playwright; playwright install chromium.
"""
import functools
import http.server
import json
from pathlib import Path
import threading
from urllib.parse import parse_qs, urlsplit

ROOT = Path(__file__).resolve().parents[1]
REQUESTS = []
RESULT = threading.Event()
RESULT_VALUE = {}

class Handler(http.server.SimpleHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def reply(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        REQUESTS.append(self.path)
        if self.path.startswith("/__result?"):
            query = parse_qs(urlsplit(self.path).query)
            RESULT_VALUE.update({key: values[0] for key, values in query.items()})
            RESULT.set()
            self.reply({"ok": True})
        elif self.path == "/migration":
            self.reply({"state": "available", "top": "/work", "candidates": [
                {"dir": ".", "name": "app"}, {"dir": "web", "name": "web"}]})
        else:
            super().do_GET()

    def do_POST(self):
        REQUESTS.append(self.path)
        value = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/migration/start" and value == {"projects": ["web"], "smoke": ["gleam test"]}:
            self.reply({"code": "fixture", "message": "fixture accepted web / gleam test"})
        else:
            self.reply({"code": "fixture", "message": "unexpected request"})

def check_component(browser):
    server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), functools.partial(Handler, directory=str(ROOT)))
    threading.Thread(target=server.serve_forever, daemon=True).start()
    try:
        browser.new_page().goto(f"http://127.0.0.1:{server.server_port}/test/component.html", wait_until="commit")
        if not RESULT.wait(20):
            raise SystemExit("Browser fixture timed out. Requests: " + repr(REQUESTS))
        if RESULT_VALUE.get("status") != "passed":
            raise SystemExit("Component browser check failed: " + RESULT_VALUE.get("error", "")
                             + "\nRequests: " + repr(REQUESTS))
        print("Component browser check passed: standalone mount, registration, shadow CSS isolation, inputs, root POST, independent instances, disconnect and reconnect.")
    finally:
        server.shutdown()

def main():
    try:
        from playwright.sync_api import sync_playwright, Error as PlaywrightError
    except ImportError:
        raise SystemExit("Playwright is missing: run `pip install playwright`, then `playwright install chromium`.")
    with sync_playwright() as pw:
        try:
            browser = pw.chromium.launch(args=["--no-proxy-server"])
        except PlaywrightError as error:
            if "Executable doesn't exist" in str(error):
                raise SystemExit("Chromium for Playwright is missing: run `playwright install chromium`.")
            raise
        try:
            check_component(browser)
        finally:
            browser.close()

if __name__ == "__main__":
    main()

"""Opens the slider page from this computer. MIDI keyboards work there, which
claude.ai blocks, and Save WAV saves a WAV file without a zip around it.

  python3 serve.py [port]

Needs the data files of the page (build_explore.py, build_species.py).
"""

import functools
import http.server
import os
import sys
import webbrowser

page = os.path.join(os.path.dirname(os.path.abspath(__file__)), "page")
missing = [f for f in ("explore-data.js", "species-data.js", "noise.js") if not os.path.exists(f"{page}/{f}")]
if missing:
    sys.exit(f"Missing: {', '.join(missing)}. Run build_explore.py, then build_species.py.")


class Files(http.server.SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header("Cache-Control", "no-cache")
        super().end_headers()

    def log_message(self, *a):
        pass


port = int(sys.argv[1]) if len(sys.argv) > 1 else 21391
with http.server.ThreadingHTTPServer(("127.0.0.1", port), functools.partial(Files, directory=page)) as server:
    address = f"http://localhost:{port}/explore.html"
    print(f"{address}\nCtrl+C stops it.")
    webbrowser.open(address)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass

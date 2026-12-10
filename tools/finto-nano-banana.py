#!/usr/bin/env python3
"""A stand-in for Google's Gemini API, to try Trillo's stickers without a key
and without spending a cent.

    python3 tools/finto-nano-banana.py [--port 8791] [--picture FILE] [--wait 3]
    TRILLO_GEMINI_URL=http://127.0.0.1:8791/v1beta cargo run -p trillo-desktop

In Trillo, any text works as the key. Some words in it make this server
answer the way Google does when something is wrong:

    sbagliata   the key is not valid
    gratis      the key has no billing (image models are not in the free tier)
    piena       too many requests

A description that contains "vietato" gets words instead of a picture, like a
request Google refuses. The "Pro" model refuses the thinking level, as a
model that does not take a setting does: Trillo asks again without it.
Without --picture, the sticker is a face drawn here, on the flat green that
Trillo cuts out; its colour follows the description.
"""

import argparse
import base64
import hashlib
import json
import struct
import time
import zlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MODELS = [
    ("gemini-3.1-flash-image", "Nano Banana 2"),
    ("gemini-3.1-flash-lite-image", "Nano Banana 2 Lite"),
    ("gemini-nano-banana-2.1", "Nano Banana 2.1"),
    ("gemini-3-pro-image", "Nano Banana Pro"),
    ("gemini-3.1-flash", "Gemini 3.1 Flash"),  # not an image model: Trillo skips it
]
GREEN = (22, 232, 44)


def png(width, height, pixel):
    """A PNG from a function of (x, y) that gives (r, g, b)."""
    rows = bytearray()
    for y in range(height):
        rows.append(0)
        for x in range(width):
            rows.extend(pixel(x, y))

    def chunk(kind, data):
        body = kind + data
        return struct.pack(">I", len(data)) + body + struct.pack(">I", zlib.crc32(body))

    header = struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", header)
        + chunk(b"IDAT", zlib.compress(bytes(rows), 6))
        + chunk(b"IEND", b"")
    )


def face(prompt, size=512):
    """A round face with a white outline on flat green."""
    seed = hashlib.sha256(prompt.encode()).digest()
    skin = (150 + seed[0] % 100, 120 + seed[1] % 110, 60 + seed[2] % 150)
    dark = (40, 36, 48)
    c = size / 2

    def blend(a, b, t):
        t = max(0.0, min(1.0, t))
        return tuple(round(a[i] + (b[i] - a[i]) * t) for i in range(3))

    def pixel(x, y):
        dx, dy = x - c, y - c
        d = (dx * dx + dy * dy) ** 0.5
        # Soft edges, one pixel wide, as a real picture has.
        colour = blend((255, 255, 255), GREEN, d - size * 0.42)
        colour = blend(skin, colour, d - size * 0.36)
        for ex in (-0.13, 0.13):
            e = ((dx - ex * size) ** 2 + (dy + 0.07 * size) ** 2) ** 0.5
            colour = blend(dark, colour, e - size * 0.035)
        # A smile: the lower half of a ring.
        if dy > size * 0.04:
            ring = abs((dx * dx + (dy - size * 0.04) ** 2) ** 0.5 - size * 0.16)
            colour = blend(dark, colour, ring - size * 0.018)
        return colour

    return png(size, size, pixel)


class Handler(BaseHTTPRequestHandler):
    picture = None
    wait = 3.0

    def log_message(self, fmt, *args):
        print("finto-nano-banana:", fmt % args)

    def answer(self, status, body):
        data = json.dumps(body).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def refused(self):
        """Google's answers to a key it does not like, or None."""
        key = self.headers.get("x-goog-api-key", "")
        if not key or "sbagliata" in key:
            self.answer(400, {"error": {
                "code": 400,
                "message": "API key not valid. Please pass a valid API key.",
                "status": "INVALID_ARGUMENT",
                "details": [{"reason": "API_KEY_INVALID"}],
            }})
        elif "piena" in key:
            self.answer(429, {"error": {
                "code": 429, "message": "Resource has been exhausted.",
                "status": "RESOURCE_EXHAUSTED",
            }})
        else:
            return False
        return True

    def do_GET(self):
        if self.refused():
            return
        if self.path.split("?")[0].endswith("/models"):
            self.answer(200, {"models": [
                {"name": f"models/{model}", "displayName": name} for model, name in MODELS
            ]})
        else:
            self.answer(404, {"error": {"code": 404, "message": "not found"}})

    def do_POST(self):
        asked = json.loads(self.rfile.read(int(self.headers.get("Content-Length", 0)) or 0) or b"{}")
        if self.refused():
            return
        if not self.path.endswith("/interactions"):
            self.answer(404, {"error": {"code": 404, "message": "not found"}})
            return
        if "gratis" in self.headers.get("x-goog-api-key", ""):
            self.answer(429, {"error": {
                "code": 429,
                "message": "Quota exceeded for metric generate_content_free_tier_requests, limit: 0",
                "status": "RESOURCE_EXHAUSTED",
            }})
            return
        prompt = asked.get("input", "")
        prompt = prompt if isinstance(prompt, str) else json.dumps(prompt)
        settings = {k: asked[k] for k in ("response_format", "generation_config") if k in asked}
        print("finto-nano-banana: model", asked.get("model"), "-", prompt.splitlines()[0][:100])
        print("finto-nano-banana: settings", json.dumps(settings))
        if "pro" in str(asked.get("model")) and "thinking_level" in asked.get("generation_config", {}):
            self.answer(400, {"error": {
                "code": 400, "status": "INVALID_ARGUMENT",
                "message": "Thinking level is not supported for this model.",
            }})
            return
        time.sleep(self.wait)
        if "vietato" in prompt.lower():
            content = [{"type": "text", "text": "I can't create that image."}]
        else:
            picture = self.picture or face(prompt)
            content = [{
                "type": "image",
                "mime_type": "image/png",
                "data": base64.b64encode(picture).decode(),
            }]
        # As Google's models do, a thought comes first, with a draft in it:
        # a red square, which must never turn up as the sticker.
        draft = base64.b64encode(png(64, 64, lambda x, y: (200, 30, 30))).decode()
        thought = {"type": "thought", "signature": "finto", "summary": [
            {"type": "text", "text": "Planning the sticker."},
            {"type": "image", "mime_type": "image/png", "data": draft},
        ]}
        self.answer(200, {
            "id": "finto", "status": "completed", "model": asked.get("model"),
            "steps": [thought, {"type": "model_output", "content": content}],
        })


def main():
    args = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    args.add_argument("--port", type=int, default=8791)
    args.add_argument("--picture", help="a picture to answer with, instead of the drawn face")
    args.add_argument("--wait", type=float, default=3.0, help="seconds a picture takes")
    args = args.parse_args()
    if args.picture:
        with open(args.picture, "rb") as f:
            Handler.picture = f.read()
    Handler.wait = args.wait
    print(f"finto-nano-banana: TRILLO_GEMINI_URL=http://127.0.0.1:{args.port}/v1beta")
    ThreadingHTTPServer(("127.0.0.1", args.port), Handler).serve_forever()


if __name__ == "__main__":
    main()

"""One-off probe: does LiveKit's Analytics API answer for this project's plan?
Prints only the HTTP status and aggregate numbers (the repo and its logs are public)."""
import base64, hashlib, hmac, json, os, time, urllib.request, urllib.error, datetime

def b64(b): return base64.urlsafe_b64encode(b).rstrip(b"=").decode()
key, secret = os.environ["LIVEKIT_API_KEY"], os.environ["LIVEKIT_API_SECRET"]
now = int(time.time())
head = b64(json.dumps({"alg": "HS256", "typ": "JWT"}).encode())
body = b64(json.dumps({"iss": key, "sub": "trillo-consumo", "nbf": now - 10, "exp": now + 600,
                       "video": {"roomList": True}}).encode())
sig = b64(hmac.new(secret.encode(), f"{head}.{body}".encode(), hashlib.sha256).digest())
tok = f"{head}.{body}.{sig}"
start = (datetime.date.today() - datetime.timedelta(days=6)).isoformat()
url = f"https://cloud-api.livekit.io/api/project/{os.environ['LIVEKIT_PROJECT']}/sessions?limit=100&start={start}"
req = urllib.request.Request(url, headers={"Authorization": f"Bearer {tok}", "User-Agent": "trillo-consumo/1.0", "Accept": "application/json"})
try:
    with urllib.request.urlopen(req, timeout=30) as r:
        data = json.load(r)
        print("HTTP", r.status, "top-level keys:", list(data) if isinstance(data, dict) else type(data).__name__)
        sessions = data.get("sessions", []) if isinstance(data, dict) else data
        print("sessions:", len(sessions))
        if sessions: print("fields:", sorted(sessions[0].keys()))
        tin = sum(int(s.get("bandwidthIn", 0) or 0) for s in sessions)
        tout = sum(int(s.get("bandwidthOut", 0) or 0) for s in sessions)
        print(f"bandwidthIn {tin/1e9:.3f} GB, bandwidthOut {tout/1e9:.3f} GB")
except urllib.error.HTTPError as e:
    print("HTTP", e.code, e.read()[:300].decode(errors="replace"))

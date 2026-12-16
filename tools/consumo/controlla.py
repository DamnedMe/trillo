"""Daily check of the free plans Trillo runs on (see .github/workflows/consumo.yml).

Reads this month's totals from the team server (GET /api/v1/usage, with the
team code) and compares them with the limits that would stop the service:

- LiveKit Cloud, Build plan: 50 GB of data transfer and 5,000 participant
  minutes a month. LiveKit does not let the free plan read its own usage
  through its API, so the Trillo apps count what they receive in calls and
  the server adds it up (counted since app version 0.11).
- Cloudflare Durable Objects, free plan: the team's database (chats, files,
  installers). Cloudflare's page gives 5 GB per account and, in another
  place, 1 GB per object on the free plan: the lower one counts here.

Prints one line starting with CONSUMO (read by a scheduled check), writes
a table to the job summary and, when a threshold is crossed, writes the
warning text to the file named by $AVVISO for the workflow to open an issue.
"""
import json
import os
import sys
import urllib.request

GB = 1_000_000_000
LIMITS = [
    # key, label, limit, warn at, unit, scale, decimals
    ("call_bytes", "Traffico chiamate (LiveKit)", 50 * GB, 45 * GB, "GB", GB, 2),
    ("call_minutes", "Minuti in chiamata (LiveKit)", 5000, 4500, "min", 1, 0),
    ("storage_bytes", "Archivio del server (Cloudflare)", 1 * GB, 0.8 * GB, "GB", GB, 2),
]


def main() -> int:
    server = os.environ["TRILLO_SERVER"].rstrip("/")
    req = urllib.request.Request(
        f"{server}/api/v1/usage",
        headers={
            "x-trillo-team-secret": os.environ["TRILLO_TEAM_SECRET"],
            "User-Agent": "trillo-consumo/1.0",
        },
    )
    with urllib.request.urlopen(req, timeout=30) as r:
        totals = json.load(r)
    totals["call_minutes"] = totals["call_seconds"] / 60

    rows, crossed = [], []
    for key, label, limit, warn, unit, scale, dec in LIMITS:
        value = totals[key]
        rows.append(f"| {label} | {value / scale:.{dec}f} {unit} | {limit / scale:g} {unit} | {100 * value / limit:.0f}% |")
        if value >= warn:
            crossed.append(f"- **{label}**: {value / scale:.{dec}f} {unit} su {limit / scale:g} {unit} ({100 * value / limit:.0f}%)")

    month = totals["month"]
    print(
        f"CONSUMO mese={month} chiamate_gb={totals['call_bytes'] / GB:.2f} "
        f"minuti={totals['call_minutes']:.0f} archivio_gb={totals['storage_bytes'] / GB:.3f} "
        f"avviso={'si' if crossed else 'no'}"
    )
    table = "\n".join(
        [f"### Consumo di {month}", "", "| | Usato | Limite gratuito | |", "|---|---|---|---|", *rows, ""]
    )
    if summary := os.environ.get("GITHUB_STEP_SUMMARY"):
        with open(summary, "a") as f:
            f.write(table + "\n")
    if crossed and (output := os.environ.get("GITHUB_OUTPUT")):
        with open(output, "a") as f:
            f.write("avviso=si\n")
    if crossed and (avviso := os.environ.get("AVVISO")):
        with open(avviso, "w") as f:
            f.write(
                f"Il controllo giornaliero di {month} ha superato una soglia:\n\n"
                + "\n".join(crossed)
                + "\n\n" + table
                + "\nCosa succede al limite: LiveKit (piano Build) blocca le nuove chiamate fino al mese "
                "dopo, senza addebiti; Cloudflare rifiuta le scritture oltre lo spazio gratuito.\n"
            )
    return 0


if __name__ == "__main__":
    sys.exit(main())

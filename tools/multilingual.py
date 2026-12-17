"""Opt-in network regression for the release engine. No player or account needed.

Run with python3 tools/multilingual.py after the desktop build. Only the
public metadata below is submitted. The test never uses the user's cache.
"""
import argparse
import json
import os
from pathlib import Path
import subprocess
import tempfile


TRACKS = (
    ("Turtles", "Come On", 209373, ""),
    ("少女時代", "Gee", 202200, ""),
    ("少女時代", "Into the new world", 265822, ""),
    ("DaijimanBrotherBand", "それが大事", 322850, ""),
    ("ZUTOMAYO", "あいつら全員同窓会", 254533, ""),
    # Keep the session's shortened clock and actual credits intact.
    ("Charlie Puth", "We Don't Talk Anymore (feat. Selena Gomez)", 207707, "Nine Track Mind"),
    ("BOL4", "You(=I)", 159478, "Full Album RED PLANET"),
)


def lookup(engine, cache, query):
    result = subprocess.run(
        [engine],
        env={**os.environ, "SPOTILYRICS_LYRICS_CACHE": cache},
        input=json.dumps(query).encode(),
        capture_output=True,
        timeout=30,
    )
    reply = json.loads(result.stdout)
    if result.returncode or "error" in reply:
        raise RuntimeError(reply.get("error", f"engine exit {result.returncode}"))
    return reply


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    engine = Path(__file__).resolve().parents[1] / "target/release/spotilyrics-engine"
    parser.add_argument("--engine", type=Path, default=engine)
    parser.add_argument("--no-duration", action="store_true")
    parser.add_argument("--preferred", default="QQMusic")
    args = parser.parse_args()
    failed = 0
    with tempfile.TemporaryDirectory() as cache:
        for artist, title, duration, album in TRACKS:
            query = {"title": title, "artists": [artist], "album": album, "preferred": args.preferred}
            if not args.no_duration:
                query["duration"] = duration
            try:
                sheet = lookup(args.engine, cache, query)
                rows = sheet["rows"]
                words = sum(bool(row["timing"]) for row in rows)
                paired = sum(bool(row["timing"] and row["trans"].strip()) for row in rows)
                print(
                    artist, title, sheet["source"], sheet["match"],
                    f"{words}/{len(rows)} timed, {paired}/{len(rows)} timed and translated",
                    flush=True,
                )
                if sheet["match"] not in ("PrettyHigh", "High", "VeryHigh", "Perfect"):
                    raise RuntimeError("low recording confidence")
                if len(rows) < 10 or paired * 2 < len(rows):
                    raise RuntimeError("missing bilingual word timing")
                if lookup(args.engine, cache, dict(query, offline=True)) != sheet:
                    raise RuntimeError("offline replay differs")
            except (RuntimeError, subprocess.TimeoutExpired) as error:
                print(artist, title, error, flush=True)
                failed += 1
    if failed:
        raise SystemExit(f"{failed} lookup(s) failed")


if __name__ == "__main__":
    main()

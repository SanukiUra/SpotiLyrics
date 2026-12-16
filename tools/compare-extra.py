"""Check word-emphasis boundaries and a known TTML difference."""
from pathlib import Path
import argparse
import json
import subprocess

ROOT = Path(__file__).resolve().parents[1]
parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("reference", type=Path, help="Path to an external .NET reference engine DLL")
REFERENCE = ["dotnet", parser.parse_args().reference.resolve()]
RUST = [ROOT/"target/release/spotilyrics-engine"]
CASES = [
    "[0,3100](0,1500,0)你(1500,1600,0)好",
    "[500,5000](500,900,0)Sun(1400,1400,0)set (2800,1300,0)tonight",
    "[0,5000](0,500,0)Sun(500,900,0)set (1400,3600,0)tonight",
    "[0,3100](0,1500,0)A (1500,1600,0)B",
    "[0,3200](0,1200,0)か(1200,2000,0)な",
    "[0,3100](0,1500,0)你 (1500,1600,0)好",
    "[0,3100](0,1500,0)好想 (1500,1600,0)念你",
    "[1]He(120,800)llo (920,900)there(1820,1200)",
    "[00:00.10]a\n[00:00.20]b\n[00:02.00]c",
    "[1]我(0,1400)爱(1400,900)你(2300,1300)",
    "[0,11000](0,1100,0)Hello (1100,1300,0)there (2400,1100,0)good (3500,1900,0)night",
]
NESTED = ('<tt><body><div><p begin="00:00.000" end="00:03.000">'
          '<span begin="00:00.100" end="00:01.500">A</span> '
          '<span begin="00:01.500" end="00:03.000">B</span></p></div></body></tt>')

def query(exe, raw):
    p = subprocess.run(exe, input=json.dumps({"raw": raw}), capture_output=True,
                       text=True, timeout=15, cwd=ROOT)
    return p.returncode, json.loads(p.stdout)

for case in CASES:
    code, original = query(REFERENCE, case)
    assert code == 0 and original.get("rows"), case
    # Only the name of the two local formats changed. All timing, text
    # and language fields must still match the reference.
    if original["source"].endswith("Syllable"):
        original["source"] = "LYS"
    elif original["source"].endswith("Lines"):
        original["source"] = "LYL"
    assert query(RUST, case) == (0, original), case
print(len(CASES), "additional matching samples")
# Keep the accepted extension visible until the reference behavior is better understood.
ref_code, ref = query(REFERENCE, NESTED)
code, rust = query(RUST, NESTED)
assert ref.get("error") == "format" and code == 0 and rust["rows"][0]["text"] == "A B"
print("Known difference: unnamespaced nested TTML rejected by reference, accepted by Rust")

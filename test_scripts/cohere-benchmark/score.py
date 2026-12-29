"""Word errors per set. Usage: score.py manifest.json results.jsonl [...]

manifest: [{"set", "file", "ref"}]; results: one {"file", "text"} per line.
Accents, case, punctuation and the final sigma are ignored.
"""
import json
import re
import sys
import unicodedata


def words(text):
    text = unicodedata.normalize("NFD", text.lower())
    text = "".join(c for c in text if not unicodedata.combining(c)).replace("ς", "σ")
    return re.sub(r"[^\w]+", " ", text).split()


def distance(a, b):
    row = list(range(len(b) + 1))
    for i, x in enumerate(a, 1):
        new = [i]
        for j, y in enumerate(b, 1):
            new.append(min(row[j] + 1, new[-1] + 1, row[j - 1] + (x != y)))
        row = new
    return row[-1]


manifest = json.load(open(sys.argv[1]))
for name in sys.argv[2:]:
    results = {r["file"]: r for r in map(json.loads, open(name, errors="replace")) if "file" in r}
    line = []
    for part in dict.fromkeys(m["set"] for m in manifest):
        errors = total = 0
        for m in manifest:
            if m["set"] == part:
                ref = words(m["ref"])
                errors += distance(ref, words(results[m["file"]].get("text", "")))
                total += len(ref)
        line.append(f"{part} {100 * errors / total:.1f}%")
    print(name, *line)

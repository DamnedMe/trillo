#!/usr/bin/env python3
"""Builds apps/trillo-desktop/assets/emoji-it.tsv, the list behind the emoji picker.

Source: the `emojibase-data` npm package (MIT), which carries Unicode CLDR's
Italian names and keywords. Run after updating the bundled emoji font:

    npm pack emojibase-data && tar -xzf emojibase-data-*.tgz
    python3 tools/emoji-data.py package/it/data.json 16

The second argument is the newest Emoji version the bundled font draws
(Noto Color Emoji 2.047 = 16). One line per emoji, in keyboard order:

    emoji <TAB> group 0-8 <TAB> name <TAB> keywords separated by commas
"""
import json
import sys

# emojibase groups -> ours (2, "components", has no emoji of its own).
GROUPS = {0: 0, 1: 1, 3: 2, 4: 3, 5: 4, 6: 5, 7: 6, 8: 7, 9: 8}


def main() -> None:
    source, newest = sys.argv[1], float(sys.argv[2])
    rows = []
    for e in json.load(open(source, encoding="utf-8")):
        if e.get("group") not in GROUPS or e.get("version", 99) > newest or "order" not in e:
            continue
        tags = ",".join(t.replace("\t", " ").replace(",", " ") for t in e.get("tags", []))
        rows.append((e["order"], e["emoji"], GROUPS[e["group"]], e["label"].replace("\t", " "), tags))
    rows.sort()
    out = "apps/trillo-desktop/assets/emoji-it.tsv"
    with open(out, "w", encoding="utf-8", newline="\n") as f:
        for _, emoji, group, label, tags in rows:
            f.write(f"{emoji}\t{group}\t{label}\t{tags}\n")
    print(f"{len(rows)} emoji -> {out}")


if __name__ == "__main__":
    main()

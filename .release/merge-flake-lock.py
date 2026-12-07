#!/usr/bin/env python3
"""Add the inputs only the fork's flake.lock pins to upstream's flake.lock, keeping their revisions."""

import json
import sys

ours_path, theirs_path = sys.argv[1:3]
with open(ours_path, encoding="utf-8") as handle:
    ours = json.load(handle)
with open(theirs_path, encoding="utf-8") as handle:
    theirs = json.load(handle)

root = ours["root"]
for name, node in theirs["nodes"].items():
    if name != root and name not in ours["nodes"]:
        ours["nodes"][name] = node
for name, target in theirs["nodes"][theirs["root"]]["inputs"].items():
    ours["nodes"][root]["inputs"].setdefault(name, target)

with open(ours_path, "w", encoding="utf-8") as handle:
    json.dump(ours, handle, indent=2)
    handle.write("\n")

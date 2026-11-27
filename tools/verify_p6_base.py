#!/usr/bin/env python3
"""Verify exact P5 payload ancestry before overwriting any source file."""
import hashlib
import json
from pathlib import Path
root = Path(__file__).resolve().parents[1]
expected = json.loads((root / "docs/p6-base-sha256.json").read_text())
errors = []
for relative, digest in expected.items():
    p = root / relative
    if digest is None:
        if p.exists() or p.is_symlink(): errors.append(f"new path already exists: {relative}")
    elif not p.is_file() or p.is_symlink() or hashlib.sha256(p.read_bytes()).hexdigest() != digest:
        errors.append(f"source changed/missing: {relative}")
if errors:
    raise SystemExit("P6 source mismatch; stop, export actual HEAD and rebase patch:\n" + "\n".join(errors))
print(f"PASS: verified {len(expected)} P5 preimages/new paths before overlay")

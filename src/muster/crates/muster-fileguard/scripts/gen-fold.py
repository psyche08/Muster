#!/usr/bin/env python3
"""Writes src/fold.rs: Unicode full case folding (CaseFolding.txt statuses C
and F, which str.casefold implements) for every character above ASCII.

Run from crates/muster-fileguard with a Python whose unicodedata has the same
Unicode version as the unicode-normalization crate in Cargo.lock (the names
tests compare the two):

    python3 scripts/gen-fold.py > src/fold.rs
"""

import sys
import unicodedata


def main():
    single, multi = [], []
    for cp in range(0x80, 0x110000):
        if 0xD800 <= cp <= 0xDFFF:
            continue
        c = chr(cp)
        folded = c.casefold()
        if folded != c:
            (single if len(folded) == 1 else multi).append((cp, [ord(x) for x in folded]))
    # Runs of characters with the same delta, one or two apart.
    runs = []
    for cp, (to,) in single:
        delta = to - cp
        if runs:
            run = runs[-1]
            stride = run[2] or (cp - run[1])
            if run[3] == delta and cp - run[1] == stride and stride in (1, 2):
                run[1] = cp
                run[2] = stride
                continue
        runs.append([cp, cp, 0, delta])
    version = unicodedata.unidata_version
    out = [
        "// Generated from Unicode %s full case folding by scripts/gen-fold.py;" % version,
        "// do not edit.",
        "",
        "/// The Unicode version of these tables.",
        "pub(crate) const UNICODE: (u8, u8, u8) = (%s);" % ", ".join(version.split(".")),
        "",
        "/// Characters above ASCII that fold to one character: `(first, last,",
        "/// stride, delta)`; each `first + k * stride` up to `last` folds to itself",
        "/// plus `delta`. Sorted and disjoint.",
        "pub(crate) const RUNS: &[(u32, u32, u32, i32)] = &[",
    ]
    for first, last, stride, delta in runs:
        out.append("    (0x%04X, 0x%04X, %d, %d)," % (first, last, stride or 1, delta))
    out += [
        "];",
        "",
        "/// Characters that fold to two or three (status F); unused slots are 0.",
        "/// Sorted.",
        "pub(crate) const MULTI: &[(u32, [u32; 3])] = &[",
    ]
    for cp, to in multi:
        to = to + [0] * (3 - len(to))
        out.append("    (0x%04X, [0x%04X, 0x%04X, 0x%04X])," % (cp, to[0], to[1], to[2]))
    out.append("];")
    sys.stdout.write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()

"""Validate the generated SUIT envelopes against the drafts' CDDL.

Uses the reference `cddl` tool (Ruby gem), installed into the
project-local GEM_HOME set up by docs/suit/.envrc.  Run from there with the
direnv environment loaded:  python gen/validate.py

pycddl (Rust cddl-rs) was tried first and cannot be used: it rejects a
zero-occurrence `*` tail in arrays and unused `* $$socket` entries in
maps, so even manifest-38's Example 0 fails with it.

Controls run first, so a pass means something:
  * positive: the signed Example 0 envelope from manifest-38 B.1;
  * negative: mutated copies of a sample that the schema must reject.
"""

from __future__ import annotations

import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

import cbor2

import cddl_extract
import test_example0

SUIT_DIR = Path(__file__).resolve().parents[1]
SAMPLES = SUIT_DIR / "samples"


CDDL_TOOL = shutil.which("cddl")


def schema() -> Path:
    """Write the combined schema to a file the cddl tool can read."""
    path = SUIT_DIR / "cddl" / "combined.cddl"
    path.parent.mkdir(exist_ok=True)
    path.write_text(cddl_extract.combined())
    return path


def check(s: Path, data: bytes) -> str | None:
    """None if data matches the schema, else the tool's complaint."""
    with tempfile.NamedTemporaryFile(suffix=".cbor") as f:
        f.write(data)
        f.flush()
        r = subprocess.run([CDDL_TOOL, str(s), "validate", f.name],
                           capture_output=True, text=True)
    if r.returncode == 0:
        return None
    return (r.stdout + r.stderr).strip() or f"exit status {r.returncode}"


def mutate_manifest(env_bytes: bytes, fn) -> bytes:
    env = cbor2.loads(env_bytes)
    outer = dict(env.value)
    m = dict(cbor2.loads(outer[3]))
    fn(m)
    outer[3] = cbor2.dumps(m)
    return cbor2.dumps(cbor2.CBORTag(env.tag, outer))


def mutate_shared_params(env_bytes: bytes, fn) -> bytes:
    def f(m):
        common = dict(cbor2.loads(m[3]))
        seq = list(cbor2.loads(common[4]))
        i = next(i for i in range(0, len(seq), 2) if seq[i] == 20)
        params = dict(seq[i + 1])
        fn(params)
        seq[i + 1] = params
        common[4] = cbor2.dumps(seq)
        m[3] = cbor2.dumps(common)
    return mutate_manifest(env_bytes, f)


def negatives(base: bytes) -> list[tuple[str, bytes]]:
    return [
        ("manifest without sequence number",
         mutate_manifest(base, lambda m: m.pop(2))),
        ("unknown positive manifest key 99",
         mutate_manifest(base, lambda m: m.__setitem__(99, 0))),
        ("manifest-version 2",
         mutate_manifest(base, lambda m: m.__setitem__(1, 2))),
        ("image-size as text",
         mutate_shared_params(base, lambda p: p.__setitem__(14, "4096"))),
        ("image-digest not bstr-wrapped",
         mutate_shared_params(base, lambda p: p.__setitem__(
             3, cbor2.loads(p[3])))),
        ("envelope without tag 107",
         cbor2.dumps(cbor2.loads(base).value)),
    ]


def main() -> int:
    if CDDL_TOOL is None:
        print("cddl not found: run from docs/suit with direnv loaded and "
              "`gem install cddl` done (see .envrc there)")
        return 2
    s = schema()
    failures = 0

    print("Controls")
    err = check(s, test_example0.SIGNED)
    print(f"  {'ok ' if err is None else 'FAIL'} manifest-38 Example 0 "
          f"(signed) accepted")
    failures += err is not None

    base = (SAMPLES / "02-ecdsa-p256" / "suit.cbor").read_bytes()
    for what, data in negatives(base):
        err = check(s, data)
        ok = err is not None
        print(f"  {'ok ' if ok else 'FAIL'} rejected: {what}")
        failures += not ok

    print("\nSamples")
    for d in sorted(p for p in SAMPLES.iterdir() if p.is_dir()):
        f = d / "suit.cbor"
        if not f.exists():
            continue
        err = check(s, f.read_bytes())
        if err is None:
            print(f"  ok   {d.name}")
        else:
            failures += 1
            print(f"  FAIL {d.name}")
            for line in err.splitlines():
                print(f"         {line}")
    print(f"\n{failures} failure(s)")
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())

"""Assemble a combined CDDL schema for SUIT envelopes from the spec text.

Sources (all plain-text copies in the suit/ directory):
  * draft-ietf-suit-manifest-38           Appendix A
  * draft-ietf-suit-update-management-17  Appendix A
  * draft-ietf-suit-trust-domains-12      Appendix A
  * draft-ietf-suit-firmware-encryption-26 Appendix A
  * RFC 9052 (COSE)                       rule fragments named below
  * RFC 9393 (CoSWID)                     Section 2.10

The text is extracted mechanically (page breaks removed, 3-column
indent stripped).  Any hand edits needed to make the pieces combine
are applied afterwards in FIXUPS, each with a reason, so they stay
visible.
"""

from __future__ import annotations

import re
from pathlib import Path

SUIT_DIR = Path(__file__).resolve().parents[1]

PAGE_JUNK = re.compile(
    r"^(\f|.*\[Page \d+\]\s*$|Internet-Draft\s{2,}.*\s{2,}\w+ \d{4}\s*$"
    r"|RFC \d+\s{2,}.*\s{2,}\w+ \d{4}\s*$)")


def clean_lines(path: Path) -> list[str]:
    out = []
    for line in path.read_text().splitlines():
        line = line.replace("\f", "")
        if PAGE_JUNK.match(line) or line.strip() in ("<CODE BEGINS>",
                                                      "<CODE ENDS>"):
            continue
        out.append(line)
    return out


def dedent(lines: list[str]) -> list[str]:
    return [ln[3:] if ln.startswith("   ") else ln.lstrip() for ln in lines]


def looks_like_cddl(line: str) -> bool:
    s = line.strip()
    return bool(s) and (s.startswith(("$$", ";", "$")) or
                        re.match(r"^[A-Za-z_][\w.-]*\s*(/?/?=)", s) is not None)


def appendix(path: Path, start: str, end_patterns: tuple[str, ...]) -> str:
    """Everything from the first CDDL line after `start` to the next
    heading matching one of end_patterns."""
    lines = clean_lines(path)
    i = next(n for n, ln in enumerate(lines) if ln.startswith(start))
    j = next(n for n in range(i + 1, len(lines))
             if lines[n].startswith(end_patterns))
    body = dedent(lines[i + 1:j])
    k = next(n for n, ln in enumerate(body) if looks_like_cddl(ln))
    return "\n".join(body[k:]).strip() + "\n"


def _depth(s: str) -> int:
    s = s.split(";", 1)[0]
    s = re.sub(r'"[^"]*"', "", s)
    return sum(s.count(c) for c in "([{") - sum(s.count(c) for c in ")]}")


def rules(path: Path, names: list[str]) -> str:
    """Extract named rule definitions from prose (used for RFC 9052)."""
    lines = dedent(clean_lines(path))
    out = []
    for name in names:
        pat = re.compile(rf"^{re.escape(name)}\s*(/?=)")
        i = next(n for n, ln in enumerate(lines) if pat.match(ln))
        block, depth, n = [], 0, i
        while True:
            ln = lines[n]
            block.append(ln)
            depth += _depth(ln)
            nxt = lines[n + 1] if n + 1 < len(lines) else ""
            cont = (ln.rstrip().endswith(("/", "=", ","))
                    or nxt.startswith((" ", "/")))
            if depth <= 0 and not cont:
                break
            n += 1
        out.append("\n".join(block).rstrip())
    return "\n\n".join(out) + "\n"


COSE_RULES = [
    # RFC 9052's top-level rule, referenced by the manifest's SUIT_start,
    # and the rules it pulls in.
    "start", "Internal_Types", "COSE_Messages", "COSE_Untagged_Message",
    "COSE_Tagged_Message", "COSE_Encrypt0_Tagged", "COSE_Encrypt0",
    "Sig_structure", "Enc_structure", "MAC_structure", "COSE_KeySet",
    "label", "values", "Headers", "header_map", "empty_or_serialized_map",
    "Generic_Headers",
    "COSE_Sign_Tagged", "COSE_Sign", "COSE_Signature",
    "COSE_Sign1_Tagged", "COSE_Sign1",
    "COSE_Encrypt_Tagged", "COSE_Encrypt", "COSE_recipient",
    "COSE_Mac_Tagged", "COSE_Mac", "COSE_Mac0_Tagged", "COSE_Mac0",
    "COSE_Key",
]

# Per-part fixups: part -> [(reason, regex, replacement, expected count)].
# Each regex must match exactly the expected number of times.
FIXUPS: dict[str, list[tuple[str, str, str, int]]] = {
    "coswid": [
        ("update-management-17 Appendix A: rename the CoSWID-local rule "
         "`label` to `coswid-label` to avoid colliding with COSE's `label`",
         r"(?<![\w-])label(?![\w-])", "coswid-label", -1),
    ],
}


def build() -> dict[str, str]:
    d = SUIT_DIR
    parts = {
        "manifest": appendix(d / "draft-ietf-suit-manifest-38.txt",
                             "Appendix A.", ("Appendix B.",)),
        "update-management": appendix(
            d / "draft-ietf-suit-update-management-17.txt",
            "Appendix A.", ("Authors' Addresses",)),
        "trust-domains": appendix(d / "draft-ietf-suit-trust-domains-12.txt",
                                  "Appendix A.", ("Appendix B.",)),
        "firmware-encryption": appendix(
            d / "draft-ietf-suit-firmware-encryption-26.txt",
            "Appendix A.", ("Acknowledgements", "Authors' Addresses")),
        "cose": rules(d / "related" / "rfc9052.txt", COSE_RULES),
        "coswid": appendix(d / "related" / "rfc9393.txt",
                           "2.10.  Full CDDL Specification", ("3.  ",)),
    }
    return parts


def apply_fixups(parts: dict[str, str]) -> dict[str, str]:
    out = dict(parts)
    for part, fixes in FIXUPS.items():
        for why, pattern, repl, count in fixes:
            new, n = re.subn(pattern, repl, out[part])
            if n == 0 or (count >= 0 and n != count):
                raise ValueError(f"fixup '{why}' matched {n} times")
            out[part] = new
    return out


# Root used for validating the samples (cddl-rs validates against the
# first rule).  Not part of any spec.
ROOT = "; ---- sample root (not from any spec) ----\n" \
       "suit-sample-root = SUIT_Envelope_Tagged\n"


def combined() -> str:
    parts = apply_fixups(build())
    return ROOT + "\n".join(f"; ---- {k} ----\n{v}"
                             for k, v in parts.items())


if __name__ == "__main__":
    out = SUIT_DIR / "cddl"
    out.mkdir(exist_ok=True)
    for k, v in build().items():
        (out / f"{k}.cddl").write_text(v)
    (out / "combined.cddl").write_text(combined())
    print("wrote", out)

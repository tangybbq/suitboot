"""Annotated CBOR model: one tree that encodes to CBOR and prints as EDN.

The SUIT drafts present examples in CBOR extended diagnostic notation
(EDN) with comments such as ``/ manifest-version / 1:1``.  To produce
samples in the same style, values are built from a few wrapper types:

  K(n, name)        map key, printed as ``/ name / n:``
  C(v, comment)     any value, printed as ``v / comment /``
  BW(v)             a bstr holding the CBOR encoding of v, printed
                    as ``<< v >>``
  Seq(pairs)        a SUIT command sequence; encodes as a flat array
                    [cmd, arg, cmd, arg, ...] and prints one pair per
                    line
  cbor2.CBORTag     tagged value, printed as ``n(v)``

Plain ints, bytes, str, None, bool, list and dict are also accepted.
Maps are emitted in deterministic order (RFC 8949 4.2.1: bytewise
order of the encoded keys), and the printer uses the same order so the
EDN matches the bytes.
"""

from __future__ import annotations

from dataclasses import dataclass
from typing import Any

import cbor2


@dataclass(frozen=True)
class K:
    n: Any
    name: str


@dataclass(frozen=True)
class C:
    v: Any
    comment: str


@dataclass(frozen=True)
class BW:
    v: Any


@dataclass(frozen=True)
class Seq:
    pairs: list


def plain(x: Any) -> Any:
    """Strip annotations, producing a structure cbor2 can encode."""
    if isinstance(x, K):
        return plain(x.n)
    if isinstance(x, C):
        return plain(x.v)
    if isinstance(x, BW):
        return encode(x.v)
    if isinstance(x, Seq):
        out = []
        for cmd, arg in x.pairs:
            out.append(plain(cmd))
            out.append(plain(arg))
        return out
    if isinstance(x, cbor2.CBORTag):
        return cbor2.CBORTag(x.tag, plain(x.value))
    if isinstance(x, list):
        return [plain(v) for v in x]
    if isinstance(x, dict):
        items = [(plain(k), plain(v)) for k, v in x.items()]
        keys = [k for k, _ in items]
        if len(set(map(_key_bytes, keys))) != len(keys):
            raise ValueError(f"duplicate map key in {keys}")
        return dict(sorted(items, key=lambda kv: _key_bytes(kv[0])))
    return x


def encode(x: Any) -> bytes:
    return cbor2.dumps(plain(x))


def _key_bytes(k: Any) -> bytes:
    return cbor2.dumps(k)


def _sorted_items(d: dict) -> list:
    return sorted(d.items(), key=lambda kv: _key_bytes(plain(kv[0])))


INDENT = "    "
HEX_WIDTH = 64  # hex digits per line for long byte strings


def _bytes(b: bytes, ind: str) -> str:
    h = b.hex()
    if len(h) <= HEX_WIDTH:
        return f"h'{h}'"
    lines = [h[i:i + HEX_WIDTH] for i in range(0, len(h), HEX_WIDTH)]
    pad = ind + INDENT
    return "h'" + ("\n" + pad).join([""] + lines) + "'"


def _scalar(x: Any) -> str | None:
    if x is None:
        return "null"
    if x is True:
        return "true"
    if x is False:
        return "false"
    if isinstance(x, int):
        return str(x)
    if isinstance(x, str):
        return '"' + x.replace("\\", "\\\\").replace('"', '\\"') + '"'
    return None


def edn(x: Any, ind: str = "") -> str:
    """Render x as EDN; continuation lines are indented from ind."""
    s = _scalar(x)
    if s is not None:
        return s
    if isinstance(x, (bytes, bytearray)):
        return _bytes(bytes(x), ind)
    if isinstance(x, C):
        return f"{edn(x.v, ind)} / {x.comment} /"
    if isinstance(x, K):
        return f"/ {x.name} / {edn(x.n, ind)}"
    if isinstance(x, BW):
        inner = edn(x.v, ind)
        return f"<< {inner} >>"
    if isinstance(x, cbor2.CBORTag):
        return f"{x.tag}({edn(x.value, ind)})"
    if isinstance(x, Seq):
        if not x.pairs:
            return "[]"
        ii = ind + INDENT
        lines = []
        for cmd, arg in x.pairs:
            lines.append(f"{ii}{edn(cmd, ii)}, {edn(arg, ii)}")
        return "[\n" + ",\n".join(lines) + "\n" + ind + "]"
    if isinstance(x, list):
        if not x:
            return "[]"
        ii = ind + INDENT
        parts = [edn(v, ii) for v in x]
        flat = "[" + ", ".join(parts) + "]"
        if "\n" not in flat and len(flat) <= 60:
            return flat
        return ("[\n" + ",\n".join(ii + edn(v, ii) for v in x)
                + "\n" + ind + "]")
    if isinstance(x, dict):
        if not x:
            return "{}"
        ii = ind + INDENT
        lines = []
        for k, v in _sorted_items(x):
            lines.append(f"{ii}{edn(k, ii)}: {edn(v, ii)}")
        return "{\n" + ",\n".join(lines) + "\n" + ind + "}"
    raise TypeError(f"cannot render {type(x).__name__}")


def hexdump(b: bytes, width: int = 30) -> str:
    """Hex in fixed-width lines, the way the SUIT drafts print envelopes."""
    h = b.hex()
    w = width * 2
    return "\n".join(h[i:i + w] for i in range(0, len(h), w))

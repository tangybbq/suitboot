# SUIT design

This directory is part of suitboot's design. It covers how SUIT (Software
Updates for Internet of Things) manifests replace MCUboot's image metadata.
The overall design, with what is decided and what is open, is in
[../design.md](../design.md), which takes precedence if the two disagree.

It holds two kinds of material:

- **Design work**, which is ours and changes as the design does:
  `design-embedded-suit.md`, `cbor-decoders.md`, `samples/` and `gen/`. See
  [Design work](#design-work).
- **Specifications**, which are unmodified copies to design against: the
  drafts and RFCs, `related/` and `iana/`. Do not edit these. The files in
  `cddl/` are extracted from them.

The specifications are text copies of the IETF SUIT working group
documents, plus the RFCs they most directly build on. They were fetched on
2026-12-11 from rfc-editor.org and the IETF draft archive.

## SUIT working group output

Only the architecture and information model have been published as
RFCs. Every other WG document, including the manifest format itself,
has passed the IESG and is waiting in the RFC Editor queue as of the
fetch date. Their RFC numbers are not yet assigned, so these drafts
are the latest text.

| File | Status | Subject |
|------|--------|---------|
| `rfc9019.txt` | RFC 9019 (Informational) | Firmware update architecture for IoT |
| `rfc9124.txt` | RFC 9124 (Informational) | Manifest information model (requirements) |
| `draft-ietf-suit-manifest-38.txt` | RFC Ed Queue, PS | CBOR/COSE manifest format, command sequences |
| `draft-ietf-suit-firmware-encryption-26.txt` | RFC Ed Queue, PS | Encrypted payloads (AES-KW, ECDH-ES+HKDF) |
| `draft-ietf-suit-trust-domains-12.txt` | RFC Ed Queue, PS | Dependencies, multiple signers, delegation |
| `draft-ietf-suit-update-management-17.txt` | RFC Ed Queue, PS | Version matching, rollback, scheduling |
| `draft-ietf-suit-mti-23.txt` | RFC Ed Queue, PS | Mandatory-to-implement algorithm profiles |
| `draft-ietf-suit-report-23.txt` | RFC Ed Queue, PS | Signed update status reports (RATS/EAT) |
| `draft-ietf-suit-mud-11.txt` | RFC Ed Queue, PS | Binding MUD URLs to manifests |

## Related RFCs (`related/`)

| File | Subject | Why it matters here |
|------|---------|---------------------|
| `rfc8949.txt` | CBOR | Manifest encoding |
| `rfc8610.txt` | CDDL | Grammar the manifest is specified in |
| `rfc9052.txt` | COSE structures | Signing/MAC envelope for manifests |
| `rfc9053.txt` | COSE algorithms | ES256, EdDSA, AES-KW, etc. |
| `rfc8554.txt` | LMS/HSS hash-based signatures | One of the MTI profiles |
| `rfc8778.txt` | HSS/LMS in COSE | How SUIT carries LMS signatures |
| `rfc9393.txt` | CoSWID | Software identity, referenced by SUIT |
| `rfc9397.txt` | TEEP architecture | Main consumer of SUIT manifests |
| `rfc9334.txt` | RATS architecture | Context for SUIT reports |

Left out on purpose: the expired individual drafts (`draft-moran-*`,
`draft-birkholz-rats-suit-claims`, etc.), which are superseded or
abandoned, and `draft-padayachi-suit-audit`, which has "suit" in its
name but is an unrelated audit-log format.

## Design work

The samples compare each MCUboot metadata feature with an equivalent SUIT
manifest. They show what the manifests have to express. MCUboot's formats
and code are the baseline for that comparison, not a model for suitboot.

| Path | Contents |
|------|----------|
| `design-embedded-suit.md` | Design note: SUIT envelope in MCUboot slot images |
| `cbor-decoders.md` | Measurements of CBOR decoders, and why suitboot has its own |
| `samples/` | One directory per MCUboot TLV configuration; `samples/README.md` has the size table |
| `gen/generate.py` | Builds the samples: imgtool image, SUIT envelope, slot image |
| `gen/slotimage.py` | Proposed slot layout (locator header + envelope) |
| `gen/suit.py`, `gen/edn.py` | SUIT/COSE construction and EDN rendering |
| `gen/test_example0.py` | Known-answer test against manifest-38 Example 0 |
| `gen/cddl_extract.py` | Builds `cddl/combined.cddl` from the drafts' CDDL |
| `gen/validate.py` | Validates every sample with the reference `cddl` tool |
| `iana/` | IANA COSE algorithm and header-parameter registries (CSV) |

The scripts need an MCUboot checkout, for `imgtool` and the test keys. It
is expected next to the suitboot checkout. To use another one, set
`MCUBOOT_DIR`, and change the `imgtool` path in `pyproject.toml`.

Setup: `uv sync` creates the Python environment. `.envrc` (direnv)
activates it, puts Homebrew's Ruby first on PATH, and keeps gems in
`.direnv/ruby`. Once, after `direnv allow`, run `gem install cddl`. Then,
from this directory:

```
python gen/generate.py && python gen/test_example0.py \
    && python gen/validate.py
```

`related/` also holds RFC 9459 (AES-CTR in COSE) and RFC 9864
(fully-specified algorithm identifiers such as ESP256 and Ed25519),
which the SUIT MTI profiles use.

## License

The specifications are not covered by suitboot's license. The IETF
documents, and the CDDL extracted from them, are under the IETF Trust's
Legal Provisions (https://trustee.ietf.org/license-info). The registries in
`iana/` come from IANA.

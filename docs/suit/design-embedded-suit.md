# Embedding SUIT envelopes in MCUboot slot images

Status: design note, draft.  Magic values are placeholders.

This is a proposal within suitboot's design, not yet a decision.  It was
written as a change to MCUboot, before suitboot began, and has not been
reworked.  Where it differs from [../design.md](../design.md), that
document takes precedence.  In particular:

* It assumes that MCUboot's image trailer is unchanged.  suitboot drops
  the trailer, and will design its own boot state.
* Its references to MCUboot's code, and to the impact on its ports and
  tools, are background.  suitboot's design does not follow that code.

The samples in `samples/` show a SUIT envelope for each MCUboot TLV
configuration.  This note covers where that envelope lives in flash.
The proposal: keep MCUboot's slot model and the position of the
metadata after the image, replace both TLV areas with one SUIT
envelope, and shrink the header to an unsigned locator with a new
magic.  `gen/slotimage.py` implements the layout, and every sample
directory contains the resulting `suit-image.bin` with a layout table
in `compare.md`.

## Layout

```
slot start
+------------------------------+  0
| suit_image_header (12 bytes) |  unsigned locator
| padding to sh_hdr_size       |
+------------------------------+  sh_hdr_size
| image body                   |  the SUIT payload
+------------------------------+  sh_hdr_size + sh_img_size
| suit_envelope_info (8 bytes) |  unsigned locator
| SUIT_Envelope (se_len bytes) |  tag 107, replaces both TLV areas
+------------------------------+
| ... image trailer            |  unchanged
```

All fields are little-endian `uint32_t`.  The new magic means no
16-bit field has to be carried over for compatibility.

```c
#define IMAGE_MAGIC_SUIT     0x96f3b83e  /* placeholder */
#define ENVELOPE_INFO_MAGIC  0x54495553  /* "SUIT" in LE byte order */

struct suit_image_header {
    uint32_t sh_magic;     /* IMAGE_MAGIC_SUIT */
    uint32_t sh_hdr_size;  /* offset of the image body */
    uint32_t sh_img_size;  /* size of the image body */
};

struct suit_envelope_info {
    uint32_t se_magic;     /* ENVELOPE_INFO_MAGIC */
    uint32_t se_len;       /* size of the SUIT_Envelope that follows */
};
```

The header has no reserved fields.  A layout change gets a new magic.

## Design rules

### The header is an unsigned locator, and only that

The manifest's `image-digest` covers the image body only.  The header
is not covered by any signature, so it carries nothing but the two
values needed to find the body and the envelope.  Everything the
current header carries for other purposes has a signed home in the
manifest:

| Today (`image_header`) | Proposed |
|---|---|
| `ih_magic` | `sh_magic`, new value |
| `ih_hdr_size` | `sh_hdr_size` (locator) |
| `ih_img_size` | `sh_img_size` (locator), checked against `image-size` |
| `ih_protect_tlv_size` | gone |
| `ih_ver` | `set-version` (update-management) |
| `ih_load_addr` + `RAM_LOAD` | `load` sequence into a RAM component |
| `ih_load_addr` + `ROM_FIXED` | `slot` parameter, `condition-component-slot` |
| `ih_flags` `ENCRYPTED_*` | presence of `encryption-info` |
| `ih_flags` `COMPRESSED_*` | custom parameter (no SUIT standard yet) |
| `ih_flags` `NON_BOOTABLE` | no `invoke` sequence |

Using a separate struct, rather than `struct image_header` with fields
left unused, is deliberate.  bootutil has 24 uses of `ih_ver`, 15 of
`ih_load_addr` and 19 of `ih_flags`.  If those fields existed in an
unsigned header, every use not converted to read the manifest would
silently act on attacker-controlled data.  That is the
unprotected-TLV problem in another form.  With a struct that lacks the
fields, each one becomes a compile error.

Tampering with the remaining fields is detected:

* A wrong `sh_hdr_size` or `sh_img_size` moves the body or the
  envelope.  Either the envelope fails to parse or verify, or the
  body digest fails.
* After the envelope is verified, `sh_img_size` must equal the
  manifest's `image-size` for the component the slot holds.

This is the reasoning COSE applies to `kid` (RFC 9052 section 3.1).
The value is a hint, and changing it can only make verification fail.

### The envelope goes after the image

The image is linked to run at `slot + sh_hdr_size`, so anything in
front of it has a size fixed at link time.  Envelope size depends on
the algorithms and features.  In the samples it ranges from 130 bytes
(hash only) to 762 (RSA-OAEP with an RSA-2048 signature), and a
post-quantum signature adds several kilobytes (ML-DSA-87 is about
4.6 KB).  After the body, the size can vary freely.

This is also where the TLV areas are now.  The code that sizes an
image for copying and swapping, `boot_read_image_size()`
(`bootutil_misc.c:426-445`) and its swap-offset counterpart
(`swap_offset.c:859-884`), walks `ih_hdr_size + ih_img_size` and then
the TLV info headers.  It becomes
`sh_hdr_size + sh_img_size + 8 + se_len`.

### Framing the envelope

CBOR is self-delimiting, but finding its end means parsing data that
has not been verified, in code (sizing for swap) that has no other
reason to understand CBOR.  The 8-byte `suit_envelope_info` gives the
length directly, as `image_tlv_info` does today.  A 32-bit length
covers any post-quantum signature size.

## What is signed

| Region | Signed |
|---|---|
| `suit_image_header`, padding | no: locator |
| image body | yes: `image-digest` in the manifest |
| `suit_envelope_info` | no: locator |
| envelope: manifest | yes: its digest is what the COSE signature covers |
| envelope: COSE unprotected header (`kid`) | no: a hint |
| envelope: signature bytes | not applicable |

The unsigned region is small and closed: two locator records, a key
hint and the signature itself.  Unlike today's unprotected TLV area,
it has no extensible list of entries, so it needs no allow-list.  A
bootloader that reads semantic values only from the verified manifest
cannot be given an unsigned security counter, version, dependency or
identity.

## Processing order

1. Read the header.  Check the magic, that `sh_hdr_size >= 12`, and
   that `sh_hdr_size + sh_img_size + 8` lies inside the slot, short of
   the trailer.
2. Read `suit_envelope_info`.  Check the magic and that `se_len` fits
   the slot.
3. Parse the outer envelope: tag 107, the authentication wrapper and
   the manifest byte string.  Verify the COSE signature over the
   SUIT_Digest, then check that the digest matches the manifest bytes.
   Up to this point the only things parsed are the envelope map, the
   authentication wrapper and the COSE headers (manifest-38 section
   6.2).
4. Parse the manifest.  Check the sequence number against the stored
   security counter, then the vendor and class conditions if present.
5. Check `sh_img_size` against the manifest's `image-size` for this
   slot's component.
6. Run the sequences for the slot.  An image in the secondary slot
   follows the install path: check the candidate, then copy or swap,
   decrypting or decompressing.  An image in the primary slot runs
   `validate`, then `load` if present, then `invoke`.

## Images moving between slots

The envelope moves with the body, and one envelope is valid in either
slot.  Components are named `[image index, slot]` (slot 0 primary,
1 secondary, 2 a RAM region).  The bootloader picks which sequences to
run from the slot an image is in.  After a swap or a revert, the image
in the secondary slot is still checked as a candidate, and the image
in the primary slot is still validated as installed.  The image index
in the identifier keeps multi-image manifests unambiguous, as in
sample 16.

* **Encryption.**  Today `boot_enc_load()` (`encrypted.c:579`) reads
  the key TLV from whichever slot holds the image, or from the trailer
  under `MCUBOOT_SWAP_SAVE_ENCTLV`.  With SUIT, the wrapped key comes
  from `encryption-info`, which is in the envelope and travels the
  same way.  The digest the manifest checks is always the plaintext
  digest, as MCUboot's hash is today.
* **Compression.**  The bootloader writes the decompressed body into
  the primary slot, rewrites `sh_img_size`, and copies the envelope
  unchanged after the new body.  Rewriting the header is possible only
  because it is unsigned.  The manifest already holds both digests, so
  the same envelope validates the result.  This removes the need for
  MCUboot's second signature (`DECOMP_SIGNATURE`, sample 18).
* **Trailer.**  Swap status, image-ok and copy-done stay as they are.
  SUIT has no equivalent for test, confirm and revert, which remain
  device-local state.

## Size

Per sample, from `samples/README.md` (ECDSA DER signatures make the
MCUboot side vary by a byte or two between runs):

| Group | Envelope minus TLV metadata | Slot image delta |
|---|---:|---:|
| Signature | +28 .. +76 | +68 .. +116 |
| Encryption | +108 .. +134 | +148 .. +174 |
| Protected TLVs | +17 .. +117 | +57 .. +157 |
| Install mode | +61 .. +88 | +101 .. +128 |

The slot image delta is always the metadata delta plus 40 bytes, and
the 40 bytes are accounting, not new data.  The metadata column
counts MCUboot's 32-byte header struct, but in a slot image that
struct sits inside the `sh_hdr_size` padding either way, as does the
12-byte locator header.  That accounts for 32 bytes.  The other 8 are
`suit_envelope_info`, which the envelope column does not count (the
MCUboot TLV areas include their info headers).

The metadata overhead itself comes from:

* **Two digests:** one of the manifest in the authentication wrapper,
  and one of the image inside the manifest.
* **Command sequences:** compatibility checks, install and validate
  steps, and invoke.
* **Mandatory fields** with no MCUboot counterpart: manifest version
  and sequence number.

Some things save bytes on the SUIT side: raw `r||s` ECDSA signatures
(64 bytes, against 70-72 for DER), and a single signature for
compressed images.

## Impact outside the bootloader core

* **imgtool:** a new output format.  `gen/generate.py` plus
  `gen/slotimage.py` are a working sketch of the signing side.
* **Slot sizing and swap:** `boot_read_image_size()` and the
  swap-offset size handling change as described above.  The trailer
  does not change.
* **Ports and serial recovery:** the Zephyr port and boot_serial
  reference header fields and TLVs in about 33 places (a rough
  grep).  They have to learn the new magic and read versions from
  the manifest.
* **mcumgr image management** (out of tree, in Zephyr): it reads the
  header version and the image hash TLV to list images.  It needs a
  manifest reader, and the natural image identifier becomes the
  manifest digest.
* **Measured boot:** the measurement becomes the manifest digest, and
  CoSWID (`coswid`) carries the software identity (sample 17), rather
  than a boot record patched by the bootloader.
* **Simulator:** image construction in `sim/src/image.rs` and
  `sim/src/tlv.rs` would need a SUIT variant.

## Open questions

1. **A full SUIT interpreter or fixed templates.**  MCUboot could
   accept only manifests that match a small set of command-sequence
   templates: secure boot, overwrite, swap, direct-xip and RAM load,
   as in samples 02 and 20-23.  That keeps code size close to today's
   and makes the accepted set auditable.  A general interpreter
   supports more, at a cost in code size and attack surface.
2. **Algorithms.**  The SUIT MTI profiles cover ESP256, Ed25519 and
   HSS/LMS (the recommended one), with AES-KW or ECDH-ES + AES-KW
   for encryption.  RSA, P-384 and RSA-OAEP are valid COSE but in no
   profile.  MCUboot's ECIES construction is not COSE's ECDH-ES
   (samples 11-12), so encrypted images would change format either
   way.
3. **Key identification.**  Should `kid` keep MCUboot's KEYHASH value
   (a hash of the public key), or should it be left out when there is
   only one key?
4. **Version comparison.**  `set-version` cannot carry MCUboot's build
   number (update-management 4.4.1), so
   `MCUBOOT_VERSION_CMP_USE_BUILD_NUMBER` has no equivalent.  The
   sequence number would take over anti-rollback.
5. **Multi-image.**  Keep one envelope per image (this proposal), or
   move to one manifest covering several images in a manifest
   partition, the full SUIT model.
6. **Magic values.**  Both are placeholders.
7. **Draft codepoints.**  `suit-parameter-encryption-info` is still
   TBD19 in firmware-encryption-26; the samples use the proposed
   value, 19.

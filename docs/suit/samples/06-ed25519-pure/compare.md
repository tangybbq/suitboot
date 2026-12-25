# 06-ed25519-pure: Ed25519 pure (signs whole image)

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ed25519.pem --pure payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 245 | 273 |
| of which signed metadata | 32 (header + protected TLVs) | 84 (manifest bstr) |
| of which signature block | 141 | 143 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4821 | 4889 |
| SUIT MTI profile | | suit-sha256-ed25519-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `SHA512` TLV, emitted by imgtool but ignored by the bootloader under `MCUBOOT_SIGN_PURE` | `image-digest` (SHA-256 here, per the Ed25519 MTI profile) |
| `SIG_PURE` TLV (unprotected) | no equivalent |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ED25519` TLV over the whole image | COSE_Sign1, Ed25519, over the manifest digest |

## Notes

- MCUboot's pure mode signs the whole image (header, body and protected TLVs) with PureEdDSA. imgtool still emits a SHA-512 hash TLV (its comment says the hash TLV is not present), and the bootloader ignores it under MCUBOOT_SIGN_PURE, so it is 68 dead bytes. KEYHASH is SHA-512 of the key here (64 bytes). SUIT has no equivalent: the signature always covers the manifest digest, and the manifest binds the image by `image-digest`. So this envelope is identical in shape to the ed25519 one.

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 213 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 273 | no (locator only) |
| 0x1208 | 273 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 0
  ih_img_size         4096
  ih_flags            0x00000000
  ih_ver              1.2.3+4

Protected TLV area: absent

Unprotected TLV area: 213 bytes (info magic 0x6907, 4-byte info header)
  0x0012 SHA512             len  64  (+4 header)
      cb39fc8074d05ef8f01c67b517030d5b5661f7c41b719f7cd959d3d6df3926ae
      262e45a4b811aaf18b40bc88be64ba065b6ee854d2980216df289e7bd89d1257
  0x0025 SIG_PURE           len   1  (+4 header)
      01
  0x0001 KEYHASH            len  64  (+4 header)
      e3e129b49f1218e18e4614acb2523389c75852ebb98b4d2c6171a2fc65706ba3
      d1ddf85f52e71450c3e572e624695fafd41ce4d9354d6c2b19f7d6001a6ae8b0
  0x0024 ED25519            len  64  (+4 header)
      4775485b6d66370650c3b15c82e68d7345dcff436bd2cf90ca67892f0a2cd6d5
      87dbf36ca9099297bee5bf37a6c5843397d80109a80afc190342285d0970c107

Total metadata: 245 bytes (32 header + 0 protected + 213 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'd20cdc5217d2d8b4660d8232628d5c979a484bd0483547d80ee56d94488c1924'
        ] >>,
        / signature / << 18([
            / protected / << {
                / alg / 1: -19 / "Ed25519" /
            } >>,
            / unprotected / {
                / kid / 4: h'
                    e3e129b49f1218e18e4614acb2523389c75852ebb98b4d2c6171a2fc65706ba3
                    d1ddf85f52e71450c3e572e624695fafd41ce4d9354d6c2b19f7d6001a6ae8b0' / MCUboot KEYHASH value /
            },
            / payload / null,
            / signature / h'
                f659071ef2dd83c6199252c9b3e7801958748ad1919a4399a2522f3b164c94ef
                247bcee1aff558b9e59cac0355906edb5881f485fa3040e1da40b75f4ae3590e'
        ]) >>
    ] >>,
    / manifest / 3: << {
        / manifest-version / 1: 1,
        / manifest-sequence-number / 2: 0,
        / common / 3: << {
            / components / 2: [[h'00', h'00'] / image 0, primary slot /],
            / shared-sequence / 4: << [
                / directive-override-parameters / 20, {
                    / image-digest / 3: << [
                        / algorithm-id / -16 / "sha256" /,
                        / digest-bytes / h'49c8c2f454ff22a1bb741060486e0573dbe533be429d95cadc38d8a666c59bed'
                    ] >>,
                    / image-size / 14: 4096
                }
            ] >>
        } >>,
        / set-version / 6: << [1, 2, 3, 0] / 1.2.3 final; build +4 dropped / >>,
        / validate / 7: << [
            / condition-image-match / 3, 15
        ] >>,
        / invoke / 9: << [
            / directive-invoke / 23, 2
        ] >>
    } >>
})
```

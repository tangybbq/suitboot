# 17-boot-record: Measured boot record

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --boot-record app payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 282 | 399 |
| of which signed metadata | 131 (header + protected TLVs) | 242 (manifest bstr) |
| of which signature block | 111 | 111 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4858 | 5015 |
| SUIT MTI profile | | suit-sha256-esp256-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `BOOT_RECORD` TLV (protected, CBOR PSA claims) | `coswid` manifest member (update-management) |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `ECDSA_SIG` TLV | COSE_Sign1 |

## Notes

- MCUboot's BOOT_RECORD TLV is a CBOR map (PSA attestation software component claims) that imgtool builds with a zeroed measurement for the bootloader to fill in. The nearest SUIT element is `coswid` (update-management), a CoSWID tag inside the signed manifest. The bootloader would report the manifest digest, not a patched record, via suit-report / EAT.
- Decoded MCUboot boot record: {1: 'app', 4: '1.2.3', 5: b'\xe3\x04f\xf6\xb8G\x0c\x1f)\x07\x0b\x17\xf1\xe2\xd3\xe9MD^?`\x80\x87\xfd\xc7\x11\xe48+\xb58\xb6', 6: 'SHA256', 2: b'\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00'}

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 99 | protected TLV area | yes (in image hash) |
| 0x1263 | 151 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 399 | no (locator only) |
| 0x1208 | 399 | SUIT_Envelope | manifest signed; signature and kid not |

## MCUboot header and TLVs

```
MCUboot image metadata

Image header: 32 bytes (padded to hdr_size 0x200)
  ih_load_addr        0x00000000
  ih_hdr_size         0x200
  ih_protect_tlv_size 99
  ih_img_size         4096
  ih_flags            0x00000000
  ih_ver              1.2.3+4

Protected TLV area: 99 bytes (info magic 0x6908, 4-byte info header)
  0x0060 BOOT_RECORD        len  91  (+4 header)
      a501636170700465312e322e33055820e30466f6b8470c1f29070b17f1e2d3e9
      4d445e3f608087fdc711e4382bb538b606665348413235360258200000000000
      000000000000000000000000000000000000000000000000000000

Unprotected TLV area: 151 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      070c55b0cd40b6769b922a0bc26aeb9de9747c3551d5a24058c1b5a2c78d52e0
  0x0001 KEYHASH            len  32  (+4 header)
      e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6
  0x0022 ECDSA_SIG          len  71  (+4 header)
      3045022100cbefc84bd65af6c2df59e475fa5e51e28f2d2dc668674803478a19
      392279c92b02202e3800707783d16b0523603c83f2ab3b6960d260f42da6518c
      01247107f979d1

Total metadata: 282 bytes (32 header + 99 protected + 151 unprotected)
```

## SUIT envelope (EDN)

```
107({
    / authentication-wrapper / 2: << [
        / digest / << [
            / algorithm-id / -16 / "sha256" /,
            / digest-bytes / h'2b92594369d67b8ab78ffa6df284cccdbd80b606fa4275d4ad148e5c7fb12414'
        ] >>,
        / signature / << 18([
            / protected / << {
                / alg / 1: -9 / "ESP256" /
            } >>,
            / unprotected / {
                / kid / 4: h'e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6' / MCUboot KEYHASH value /
            },
            / payload / null,
            / signature / h'
                a89aa32e8a7d7e573d9b5d5a9922c5c29aef7ffcff7774b6b8458bde07475fbe
                d2426dfaf9772a0630a195bddc70940dfe59807d75d4f61075f19b692b3f33f0'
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
        ] >>,
        / coswid / 14: << {
            / tag-id / 0: h'38046ce11f5618502c4394f84740a489' / any unique id /,
            / software-name / 1: "app" / boot record sw_type /,
            / entity / 2: {
                / entity-name / 31: "Example signer",
                / role / 33: 1 / tag-creator /,
                / thumbprint / 34: [
                    1 / sha-256 /,
                    h'e30466f6b8470c1f29070b17f1e2d3e94d445e3f608087fdc711e4382bb538b6'
                ] / boot record signer-id /
            },
            / payload / 6: {
                / file / 17: {
                    / hash / 7: [
                        1 / sha-256 /,
                        h'49c8c2f454ff22a1bb741060486e0573dbe533be429d95cadc38d8a666c59bed'
                    ] / boot record measurement /,
                    / size / 20: 4096,
                    / fs-name / 24: "image0.bin"
                }
            },
            / tag-version / 12: 0,
            / software-version / 13: "1.2.3" / boot record version /,
            / version-scheme / 14: 16384 / semver /
        } >>
    } >>
})
```

# 03-ecdsa-p256-pubkey: ECDSA P-256, embedded public key

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-ec-p256.pem --public-key-format full payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 242 | 286 |
| of which signed metadata | 32 (header + protected TLVs) | 84 (manifest bstr) |
| of which signature block | 170 | 156 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 4818 | 4902 |
| SUIT MTI profile | | suit-sha256-esp256-* (auth part) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `PUBKEY` TLV (unprotected, DER SubjectPublicKeyInfo) | COSE `kccs` header (unprotected) holding a COSE_Key |
| `ECDSA_SIG` TLV | COSE_Sign1, ESP256 |

## Notes

- COSE has no plain "public key" header parameter. The closest registered one is `kccs` (14, RFC 9528): a CWT Claims Set whose `cnf` claim holds a COSE_Key. As with MCUboot's PUBKEY TLV, the recipient must still match the key against a provisioned trust anchor, so it can sit in the unprotected bucket (it is a hint, like `kid`).

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 210 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 286 | no (locator only) |
| 0x1208 | 286 | SUIT_Envelope | manifest signed; signature and kid not |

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

Unprotected TLV area: 210 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      40c6e4179809b2e7c03cd6000c8dbc64a06e3423f1dca318239ab58169a12aea
  0x0002 PUBKEY             len  91  (+4 header)
      3059301306072a8648ce3d020106082a8648ce3d030107034200042acb403ce8
      feed5ba44995a1a91daee8dbbe1937cd14fb2f245737e5953988d994b9d65aeb
      d7cdd5308ad6fe48b24a6a810ee5f07d8b6834cc3a6afc538efac1
  0x0022 ECDSA_SIG          len  71  (+4 header)
      3045022077ce3714d03d40f9a77e642cc6dd18ad21ed1ba7c1c930b67d70231b
      7e282149022100d886e6197b6f65599624e932331388aa4a33012e6a31c3c8d3
      84fc180f870323

Total metadata: 242 bytes (32 header + 0 protected + 210 unprotected)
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
                / alg / 1: -9 / "ESP256" /
            } >>,
            / unprotected / {
                / kccs / 14: {
                    / cnf / 8: {
                        / COSE_Key / 1: {
                            / kty / 1: 2 / EC2 /,
                            / crv / -1: 1 / P-256 /,
                            / x / -2: h'2acb403ce8feed5ba44995a1a91daee8dbbe1937cd14fb2f245737e5953988d9',
                            / y / -3: h'94b9d65aebd7cdd5308ad6fe48b24a6a810ee5f07d8b6834cc3a6afc538efac1'
                        }
                    }
                }
            },
            / payload / null,
            / signature / h'
                734385ebf5a065ca04d07fe6674b512f8418f1f03bc6d1a66ff4e6c41ef46717
                5ae1a3336e67f56ddf3e86737a793b9cad52e94c0b3175d44169f89261f4fa97'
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

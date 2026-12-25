# 08-rsa-3072: RSA-3072 PSS

MCUboot command: `imgtool sign --header-size 0x200 --pad-header --align 4 --slot-size 0x20000 --version 1.2.3+4 --key root-rsa-3072.pem payload.bin mcuboot-signed.bin`

| | MCUboot | SUIT |
|---|---:|---:|
| Metadata size (bytes) | 496 | 565 |
| of which signed metadata | 32 (header + protected TLVs) | 84 (manifest bstr) |
| of which signature block | 424 | 434 (COSE_Sign1 bstr) |
| Slot image, header padded to 0x200 | 5072 | 5181 |
| SUIT MTI profile | | none (not in MTI) |

## Mapping

| MCUboot | SUIT |
|---|---|
| header `ih_magic`, `ih_hdr_size`, `ih_protect_tlv_size` | none: CBOR is self-delimiting |
| header `ih_img_size` | `image-size` parameter |
| header `ih_ver` (major.minor.revision+build) | `set-version` (update-management), build number dropped |
| (none) | `manifest-sequence-number` (mandatory; 0 here) |
| `SHA256`/`SHA384` TLV over header+image+protected TLVs | `image-digest` over the image only; the authentication wrapper's digest covers the manifest |
| `KEYHASH` TLV (unprotected) | COSE `kid` in the unprotected header |
| `RSA3072_PSS` TLV | COSE_Sign1, PS256 (-37) |

## Slot image layout

MCUboot today (`mcuboot-signed.bin`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 32 | image_header: magic 0x96f3b83d, version 1.2.3+4, flags 0x0 | yes (in image hash) |
| 0x0020 | 480 | padding | yes (in image hash) |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 464 | unprotected TLV area | no |

Proposed: unsigned locator header plus SUIT envelope (`suit-image.bin`, see `../../design-embedded-suit.md`):

| Offset | Size | Contents | Signed |
|---:|---:|---|---|
| 0x0000 | 12 | suit_image_header: magic 0x96f3b83e, hdr_size 0x200, img_size 4096 | no (locator only) |
| 0x000c | 500 | padding | no |
| 0x0200 | 4096 | image body | yes (digest) |
| 0x1200 | 8 | suit_envelope_info: magic 0x54495553, len 565 | no (locator only) |
| 0x1208 | 565 | SUIT_Envelope | manifest signed; signature and kid not |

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

Unprotected TLV area: 464 bytes (info magic 0x6907, 4-byte info header)
  0x0010 SHA256             len  32  (+4 header)
      40c6e4179809b2e7c03cd6000c8dbc64a06e3423f1dca318239ab58169a12aea
  0x0001 KEYHASH            len  32  (+4 header)
      449793fb65cd7698753d5b3f35fab15f1e3a45111ff24e1d46741de5ae12d59e
  0x0023 RSA3072_PSS        len 384  (+4 header)
      40798ccfa18163676f959d1c8254183cef5c0e83d3f3158b06f0324ad3808517
      b6bb9cbfbd840f1c4948085c813161ab753c4cd5a22f392bfa56ea3faee49469
      6de9a14a66b60eb599cdc3ad5f5421dc16dba37ca8e22e451778c8cc855886e4
      b0a168ba69f1edb51fb1cba27eaee9ebf7855735dbd0e1ce83d4a20c709091ba
      30769e760393a0cc97318dea19426b14730a904f639482be45bae0ef3ebd989a
      1a133cb3f57b4797e69b0adebab185031681927cb1aeec94ac12426fa5483a0b
      4dc1488f61b89df366cac642b495ef63aaf3640f73a5321b638d6c390524aac6
      1e8efc418bee7b71bae95587c59c65980fb294290d4548b196f98b2c3e1e1be6
      e947f864cf01957eb5bca7331f7c50e1659167696fb676203158a12d21f9943a
      8198bbd0cd7e65e340a75e3b1a93bf940d78e50151f536d3ea2a5c56d5062847
      2fd0fda298598dad35b24e7aa5db5e43ff7183f876901b535b644745f625fb8a
      75490d25ebb5ae5e4768e92d1c7e88dda23d0bfe66c5bb041ec251566214f058

Total metadata: 496 bytes (32 header + 0 protected + 464 unprotected)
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
                / alg / 1: -37 / "PS256" /
            } >>,
            / unprotected / {
                / kid / 4: h'449793fb65cd7698753d5b3f35fab15f1e3a45111ff24e1d46741de5ae12d59e' / MCUboot KEYHASH value /
            },
            / payload / null,
            / signature / h'
                84a595e6bd38a78051518f1077688be156bfe653d54681fba54b01de40c249f7
                99a2db08bc957f2d474a14538317c453f262f9f0060636c0c3786b93a1f3de36
                336183c08afa023392c2464a5fd4b4c9ddcf342b2dd10679e6592a9e2b65e69c
                84da656690dc618bd21223555e0de5236c4dc00f337282ca6a57660b7bb84682
                8090a59441c7c20251020880e6768805d4be8581d81c657702bbeef315999cde
                b8e9a637752e313aa78c7644c1b8276446416c7aa8bac1767a1a4fdb90473e05
                14f5c2f3a57d289cd025a0f18198d9cbdf0178d42abbb037b84969f1c21174fd
                07758cd0561a9a547148ada6ffbe5ffb7ff873511b21dddcdf03c8f807a72d74
                dadf8af8aa3ad9ed8e3f4b6f8d6a5dfb78b5db90cb836453ba502e901721bf9b
                16534599b99d4d7db2d89da4a4807b1caf7f5d04a9038a718bcac12454b9dfb4
                821f5bb8ea0aee8f4263a759c15b202adb277e0299247e401f4dfcc086f5eb39
                87db4b65fd06430ffd75091a9dd13e294ed0e120213cff3144c995f071e34a9e'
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

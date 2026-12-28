# Images signed by suitsign

These are what the bootloader is given in practice. The tests also build
the same images themselves, and compare all of the bytes. So the ones that
the tests change, to make bad ones, are built in the same way.

suitsign was at commit `738258a`. Its signatures depend only on the key and
on what is signed, so this gives the same files again:

```
printf '%s\n' '-----BEGIN EC PRIVATE KEY-----' \
    'MDECAQEEIAEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBAQEBoAoGCCqGSM49' \
    'AwEH' '-----END EC PRIVATE KEY-----' > key.pem
seq 100 124 > firmware.bin

sign() {
    suitsign sign -k key.pem --version 1.2.3 --sequence-number 7 \
        --format attached --header-size 0x40 "$@"
}
sign firmware.bin swap.bin
sign --fetch-uri coap://example.com/fw firmware.bin fetch.bin
sign --manifest boot-only firmware.bin boot-only.bin
```

**The key is no secret, and must never be used for anything else.** The
private number is 32 bytes that are all 1. It is `Key::new(1)` in the
tests.

| File | Manifest | Size |
|---|---|---:|
| `swap.bin` | swap, as in sample 21 | 441 |
| `fetch.bin` | swap, with a `payload-fetch` | 476 |
| `boot-only.bin` | boot only, as in sample 02 | 412 |

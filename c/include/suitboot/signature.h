/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The algorithms that an image can be signed with.
 *
 * Each one has a macro, so a build only has those that its keys are for.  None
 * is the default.  To select one, define its macro as 1, such as
 * SUITBOOT_SIG_ECDSA_P256.  Everything has to be compiled with the same choice.
 *
 * To add one, add its macro here and to the check below, a value to
 * `enum sb_signature_algorithm`, its key to `struct sb_public_key`, its length
 * to SB_LONGEST_SIGNATURE, and then all that the compiler finds missing in
 * c/src/signature.c.
 */

#ifndef SUITBOOT_SIGNATURE_H
#define SUITBOOT_SIGNATURE_H

#include <stdint.h>

#include "suitboot/digest.h"

#ifndef SUITBOOT_SIG_ECDSA_P256
#define SUITBOOT_SIG_ECDSA_P256 0
#endif

#if !SUITBOOT_SIG_ECDSA_P256
#error "no signature algorithm is selected, such as SUITBOOT_SIG_ECDSA_P256"
#endif

#if SUITBOOT_SIG_ECDSA_P256 && !SUITBOOT_DIGEST_SHA256
#error "SUITBOOT_SIG_ECDSA_P256 needs SUITBOOT_DIGEST_SHA256"
#endif

/*
 * The size in bytes of an uncompressed point on P-256: a tag, and then both
 * coordinates.
 */
#define SB_P256_POINT_SIZE 65

/* An algorithm.  None of them is zero, so that is not a key. */
enum sb_signature_algorithm {
#if SUITBOOT_SIG_ECDSA_P256
	/* ECDSA with P-256, over a SHA-256 digest. */
	SB_SIGNATURE_ECDSA_P256 = 1,
#endif
};

/*
 * A public key, which is for exactly one algorithm.  This is part of `struct
 * sb_trust_anchor`, and is only used within the library.
 *
 * PSA only has the key while a signature is checked, so this holds nothing that
 * has to be given back.  A key that is kept in hardware would be another kind,
 * with the ID that PSA knows it by.
 */
struct sb_public_key {
	enum sb_signature_algorithm algorithm;
	union {
#if SUITBOOT_SIG_ECDSA_P256
		uint8_t ecdsa_p256[SB_P256_POINT_SIZE];
#endif
	};
};

#endif

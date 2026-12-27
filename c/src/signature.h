/* SPDX-License-Identifier: Apache-2.0 */

/*
 * Public keys, and the signatures that they verify.
 *
 * c/src/signature.c is only for a front end that has signatures, and is not to
 * be built with another.
 */

#ifndef SB_SRC_SIGNATURE_H
#define SB_SRC_SIGNATURE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "suitboot/digest.h"
#include "suitboot/error.h"
#include "suitboot/signature.h"

/*
 * The size in bytes of the longest signature that there can be.  For ECDSA with
 * P-256 that is DER with two numbers of 32 bytes, that each need a zero in
 * front.
 */
#define SB_LONGEST_SIGNATURE 72

/*
 * Read a key from the DER of its SPKI structure, which also says which
 * algorithm it is for.  If it is anything else, or not a point on the curve,
 * this sets `valid` to false, and there is no key.
 *
 * There is only one way to encode a key, so this compares all but the point
 * with what it has to be, and does not have to parse DER.
 *
 * This fails with SB_ERROR_CRYPTO if the point could not be checked.
 */
enum sb_error sb_public_key_from_spki(struct sb_public_key *key,
				      const uint8_t *der, size_t len,
				      bool *valid);

/*
 * Calculate a digest with the function that goes with the algorithm.  It is
 * used both for what is signed, and to identify the key.
 */
enum sb_error sb_public_key_digest(const struct sb_public_key *key,
				   const uint8_t *data, size_t len,
				   struct sb_digest *digest);

/*
 * Find whether `signature` is one that this key made for `digest`.  For ECDSA,
 * it is in DER.  It is not, if the digest is not from the function that goes
 * with the algorithm.
 *
 * This fails with SB_ERROR_CRYPTO if that is not known, which says nothing
 * about the signature.  `verified` is false whenever this does not succeed.
 */
enum sb_error sb_public_key_verifies(const struct sb_public_key *key,
				     const struct sb_digest *digest,
				     const uint8_t *signature, size_t len,
				     bool *verified);

/*
 * The same, for a signature as COSE has it.  For ECDSA, that is r and then s,
 * each with the size of the order.
 */
enum sb_error sb_public_key_verifies_raw(const struct sb_public_key *key,
					 const struct sb_digest *digest,
					 const uint8_t *signature, size_t len,
					 bool *verified);

#if SUITBOOT_SIG_ECDSA_P256
/* The size in bytes of a signature as PSA takes it: r, and then s. */
#define SB_P256_RAW_SIGNATURE_SIZE 64

/*
 * Convert a signature from DER to the form that PSA takes.  The result is false
 * if it is not one that could be valid for any key.  Then the contents of `raw`
 * are unspecified.
 *
 * There is exactly one encoding of each signature that this accepts.  Both
 * numbers are in range, as they are in a raw signature before PSA is given it.
 * So an error from PSA is not because of the signature.
 */
bool sb_p256_signature_from_der(uint8_t raw[SB_P256_RAW_SIGNATURE_SIZE],
				const uint8_t *der, size_t len);
#endif

#endif

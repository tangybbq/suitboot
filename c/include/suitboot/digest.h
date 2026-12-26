/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The digest of a whole image, as its metadata gives it.
 *
 * This is separate from the hash of the pages.  Which function to use comes
 * from the metadata, so a build can have more than one, each with a macro.
 * SHA-256 is the default, and is turned off by defining
 * SUITBOOT_DIGEST_SHA256 as 0.  Everything has to be compiled with the same
 * choice.
 *
 * As for the page hash, this uses the PSA Crypto API, and the caller has to
 * initialize that (see suitboot/hash.h).
 *
 * To add a function, add its macro here and to the check below, a value to
 * `enum sb_digest_function`, its bytes to `struct sb_digest`, and then all that
 * the compiler finds missing in c/src/digest.c.
 */

#ifndef SUITBOOT_DIGEST_H
#define SUITBOOT_DIGEST_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include <psa/crypto.h>

#include "suitboot/error.h"

#ifndef SUITBOOT_DIGEST_SHA256
#define SUITBOOT_DIGEST_SHA256 1
#endif

#if !SUITBOOT_DIGEST_SHA256
#error "no image digest is selected, such as SUITBOOT_DIGEST_SHA256"
#endif

#define SB_SHA256_SIZE 32

/* Which function a digest is from.  None of them is zero. */
enum sb_digest_function {
#if SUITBOOT_DIGEST_SHA256
	SB_DIGEST_SHA256 = 1,
#endif
};

/*
 * A digest, and which function it is from.  This is a plain value, which refers
 * to nothing.  It may be copied, and needs no deinit.
 */
struct sb_digest {
	enum sb_digest_function function;
	union {
#if SUITBOOT_DIGEST_SHA256
		uint8_t sha256[SB_SHA256_SIZE];
#endif
	};
};

#if SUITBOOT_DIGEST_SHA256
/* Use the result of SHA-256. */
void sb_digest_init_sha256(struct sb_digest *digest,
			   const uint8_t bytes[SB_SHA256_SIZE]);
#endif

/* The bytes of the digest, whichever function it is from. */
const uint8_t *sb_digest_bytes(const struct sb_digest *digest);

/* How many of them there are. */
size_t sb_digest_size(const struct sb_digest *digest);

/* Whether two digests are the same, and from the same function. */
bool sb_digest_equals(const struct sb_digest *digest,
		      const struct sb_digest *other);

/*
 * The calculation of one digest.  It must not be copied, as the state can be in
 * hardware.
 */
struct sb_digest_hasher {
	enum sb_digest_function function;
	psa_hash_operation_t operation;
};

/*
 * Start a digest with one of the functions.  This and the two functions below
 * fail with SB_ERROR_CRYPTO if PSA does.  That says nothing about the data.
 *
 * Success has to be paired with sb_digest_hasher_deinit(), which also gives up
 * a digest that was not finished.
 */
enum sb_error sb_digest_hasher_init(struct sb_digest_hasher *hasher,
				    enum sb_digest_function function);
void sb_digest_hasher_deinit(struct sb_digest_hasher *hasher);

/*
 * Add some data.  If this fails, the only thing left to do is
 * sb_digest_hasher_deinit().
 */
enum sb_error sb_digest_hasher_update(struct sb_digest_hasher *hasher,
				      const uint8_t *data, size_t len);

/*
 * Give the digest of all of the data.  Afterwards, the only thing left to do is
 * sb_digest_hasher_deinit(), whether or not this succeeded.
 */
enum sb_error sb_digest_hasher_finish(struct sb_digest_hasher *hasher,
				      struct sb_digest *digest);

#endif

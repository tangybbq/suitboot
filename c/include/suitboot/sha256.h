/* SPDX-License-Identifier: Apache-2.0 */

/* SHA-256, as FIPS 180-4 defines it.  This is small rather than fast. */

#ifndef SUITBOOT_SHA256_H
#define SUITBOOT_SHA256_H

#include <stddef.h>
#include <stdint.h>

/* The size of the result in bytes. */
#define SB_SHA256_SIZE 32

/* The calculation of one hash. */
struct sb_sha256 {
	uint32_t state[8];
	/* The words of the block that is being collected. */
	uint32_t block[16];
	/* How many bytes there have been, including those in the block. */
	uint64_t len;
};

/* Start a hash. */
void sb_sha256_init(struct sb_sha256 *sha256);
void sb_sha256_deinit(struct sb_sha256 *sha256);

/* Add some data. */
void sb_sha256_update(struct sb_sha256 *sha256, const uint8_t *data,
		      size_t len);

/*
 * Give the hash of all of the data.  Afterwards, the only thing left to do is
 * sb_sha256_deinit().
 */
void sb_sha256_finish(struct sb_sha256 *sha256,
		      uint8_t digest[SB_SHA256_SIZE]);

#endif

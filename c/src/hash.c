/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/hash.h"

#if SUITBOOT_HASH_SHA256

/* The size of the whole result of the function. */
#define WHOLE_SIZE SB_SHA256_SIZE

void sb_hasher_init(struct sb_hasher *hasher)
{
	sb_sha256_init(&hasher->sha256);
}

void sb_hasher_deinit(struct sb_hasher *hasher)
{
	sb_sha256_deinit(&hasher->sha256);
}

void sb_hasher_update(struct sb_hasher *hasher, const uint8_t *data,
		      size_t len)
{
	sb_sha256_update(&hasher->sha256, data, len);
}

static void finish_whole(struct sb_hasher *hasher, uint8_t whole[WHOLE_SIZE])
{
	sb_sha256_finish(&hasher->sha256, whole);
}

#endif

void sb_hasher_finish(struct sb_hasher *hasher,
		      uint8_t hash[SB_PAGE_HASH_SIZE])
{
	uint8_t whole[WHOLE_SIZE];
	finish_whole(hasher, whole);
	for (size_t i = 0; i < SB_PAGE_HASH_SIZE; i++) {
		hash[i] = whole[i];
	}
}

bool sb_page_hash_equals(const uint8_t hash[SB_PAGE_HASH_SIZE],
			 const uint8_t other[SB_PAGE_HASH_SIZE])
{
	for (size_t i = 0; i < SB_PAGE_HASH_SIZE; i++) {
		if (hash[i] != other[i]) {
			return false;
		}
	}
	return true;
}

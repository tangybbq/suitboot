/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/hash.h"

#if SUITBOOT_HASH_SHA256
#define ALGORITHM PSA_ALG_SHA_256
#endif

/* The size of the whole result of the function. */
#define WHOLE_SIZE PSA_HASH_LENGTH(ALGORITHM)

/* Which failure it was makes no difference to what can be done about it. */
static enum sb_error from_psa(psa_status_t status)
{
	return status == PSA_SUCCESS ? SB_OK : SB_ERROR_CRYPTO;
}

enum sb_error sb_hasher_init(struct sb_hasher *hasher)
{
	hasher->operation = psa_hash_operation_init();
	return from_psa(psa_hash_setup(&hasher->operation, ALGORITHM));
}

void sb_hasher_deinit(struct sb_hasher *hasher)
{
	/*
	 * This does nothing if the hash was finished.  If it fails, there is
	 * nothing more to do about it, and no result depends on it.
	 */
	(void)psa_hash_abort(&hasher->operation);
}

enum sb_error sb_hasher_update(struct sb_hasher *hasher, const uint8_t *data,
			       size_t len)
{
	return from_psa(psa_hash_update(&hasher->operation, data, len));
}

enum sb_error sb_hasher_finish(struct sb_hasher *hasher,
			       uint8_t hash[SB_PAGE_HASH_SIZE])
{
	uint8_t whole[WHOLE_SIZE];
	size_t len;
	enum sb_error error = from_psa(psa_hash_finish(
		&hasher->operation, whole, sizeof(whole), &len));
	if (error != SB_OK) {
		return error;
	}
	if (len != sizeof(whole)) {
		return SB_ERROR_CRYPTO;
	}
	for (size_t i = 0; i < SB_PAGE_HASH_SIZE; i++) {
		hash[i] = whole[i];
	}
	return SB_OK;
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

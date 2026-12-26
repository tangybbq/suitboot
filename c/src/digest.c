/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/digest.h"

#include "hash.h"

#if SUITBOOT_DIGEST_SHA256
void sb_digest_init_sha256(struct sb_digest *digest,
			   const uint8_t bytes[SB_SHA256_SIZE])
{
	digest->function = SB_DIGEST_SHA256;
	for (size_t i = 0; i < SB_SHA256_SIZE; i++) {
		digest->sha256[i] = bytes[i];
	}
}
#endif

const uint8_t *sb_digest_bytes(const struct sb_digest *digest)
{
	switch (digest->function) {
#if SUITBOOT_DIGEST_SHA256
	case SB_DIGEST_SHA256:
		return digest->sha256;
#endif
	}
	return NULL;
}

size_t sb_digest_size(const struct sb_digest *digest)
{
	switch (digest->function) {
#if SUITBOOT_DIGEST_SHA256
	case SB_DIGEST_SHA256:
		return sizeof(digest->sha256);
#endif
	}
	return 0;
}

bool sb_digest_equals(const struct sb_digest *digest,
		      const struct sb_digest *other)
{
	size_t size = sb_digest_size(digest);
	/* No digest is empty, so one that is was never initialized. */
	if (digest->function != other->function || size == 0) {
		return false;
	}
	const uint8_t *bytes = sb_digest_bytes(digest);
	const uint8_t *other_bytes = sb_digest_bytes(other);
	for (size_t i = 0; i < size; i++) {
		if (bytes[i] != other_bytes[i]) {
			return false;
		}
	}
	return true;
}

/* What PSA calls a function. */
static psa_algorithm_t algorithm_of(enum sb_digest_function function)
{
	switch (function) {
#if SUITBOOT_DIGEST_SHA256
	case SB_DIGEST_SHA256:
		return PSA_ALG_SHA_256;
#endif
	}
	/* This is not an algorithm, so PSA refuses it. */
	return PSA_ALG_NONE;
}

enum sb_error sb_digest_hasher_init(struct sb_digest_hasher *hasher,
				    enum sb_digest_function function)
{
	hasher->function = function;
	hasher->operation = psa_hash_operation_init();
	return sb_error_from_psa(
		psa_hash_setup(&hasher->operation, algorithm_of(function)));
}

void sb_digest_hasher_deinit(struct sb_digest_hasher *hasher)
{
	/* As for the page hash, there is nothing to do if this fails. */
	(void)psa_hash_abort(&hasher->operation);
}

enum sb_error sb_digest_hasher_update(struct sb_digest_hasher *hasher,
				      const uint8_t *data, size_t len)
{
	return sb_error_from_psa(
		psa_hash_update(&hasher->operation, data, len));
}

/* Finish into `bytes`, which has to be filled. */
static enum sb_error finish(struct sb_digest_hasher *hasher, uint8_t *bytes,
			    size_t size)
{
	size_t len;
	enum sb_error error = sb_error_from_psa(
		psa_hash_finish(&hasher->operation, bytes, size, &len));
	if (error == SB_OK && len != size) {
		error = SB_ERROR_CRYPTO;
	}
	return error;
}

enum sb_error sb_digest_hasher_finish(struct sb_digest_hasher *hasher,
				      struct sb_digest *digest)
{
	switch (hasher->function) {
#if SUITBOOT_DIGEST_SHA256
	case SB_DIGEST_SHA256: {
		uint8_t bytes[SB_SHA256_SIZE];
		enum sb_error error = finish(hasher, bytes, sizeof(bytes));
		if (error == SB_OK) {
			sb_digest_init_sha256(digest, bytes);
		}
		return error;
	}
#endif
	}
	return SB_ERROR_CRYPTO;
}

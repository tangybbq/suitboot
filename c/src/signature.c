/* SPDX-License-Identifier: Apache-2.0 */

#include "signature.h"

#include <psa/crypto.h>

#include "hash.h"

/* The size in bytes of a coordinate, and of each half of a signature. */
#define P256_SIZE 32

/* The tag of an uncompressed point. */
#define UNCOMPRESSED 0x04

/* The tags of the two types in the DER of a signature. */
#define DER_INTEGER 0x02
#define DER_SEQUENCE 0x30

/* The size in bytes of what is before the contents of either. */
#define DER_HEADER_SIZE 2

/*
 * What an SPKI structure has before the point, for an uncompressed point on
 * P-256.
 */
static const uint8_t p256_spki_prefix[] = {
	0x30, 0x59, 0x30, 0x13, 0x06, 0x07, 0x2a, 0x86, 0x48,
	0xce, 0x3d, 0x02, 0x01, 0x06, 0x08, 0x2a, 0x86, 0x48,
	0xce, 0x3d, 0x03, 0x01, 0x07, 0x03, 0x42, 0x00,
};

/* The order of the base point of P-256.  Both halves have to be less. */
static const uint8_t p256_order[P256_SIZE] = {
	0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff,
	0xff, 0xff, 0xff, 0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17,
	0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2, 0xfc, 0x63, 0x25, 0x51,
};

/*
 * Give a P-256 key to PSA, to verify signatures with.  Success has to be paired
 * with psa_destroy_key().
 */
static psa_status_t import_p256(const uint8_t point[SB_P256_POINT_SIZE],
				psa_key_id_t *id)
{
	psa_key_attributes_t attributes = psa_key_attributes_init();
	psa_set_key_type(&attributes,
			 PSA_KEY_TYPE_ECC_PUBLIC_KEY(PSA_ECC_FAMILY_SECP_R1));
	psa_set_key_bits(&attributes, 256);
	psa_set_key_usage_flags(&attributes, PSA_KEY_USAGE_VERIFY_HASH);
	psa_set_key_algorithm(&attributes, PSA_ALG_ECDSA(PSA_ALG_SHA_256));
	return psa_import_key(&attributes, point, SB_P256_POINT_SIZE, id);
}

enum sb_error sb_public_key_from_spki(struct sb_public_key *key,
				      const uint8_t *der, size_t len,
				      bool *valid)
{
	*valid = false;
	if (len != sizeof(p256_spki_prefix) + SB_P256_POINT_SIZE) {
		return SB_OK;
	}
	for (size_t i = 0; i < sizeof(p256_spki_prefix); i++) {
		if (der[i] != p256_spki_prefix[i]) {
			return SB_OK;
		}
	}
	const uint8_t *point = &der[sizeof(p256_spki_prefix)];
	/*
	 * There is another encoding of this length that is not standard.  PSA
	 * may not look at the tag until the key is used.
	 */
	if (point[0] != UNCOMPRESSED) {
		return SB_OK;
	}

	/* This is what checks that the point is on the curve. */
	psa_key_id_t id;
	psa_status_t status = import_p256(point, &id);
	if (status == PSA_ERROR_INVALID_ARGUMENT) {
		return SB_OK;
	}
	if (status == PSA_SUCCESS) {
		status = psa_destroy_key(id);
	}
	if (status != PSA_SUCCESS) {
		return sb_error_from_psa(status);
	}
	key->algorithm = SB_SIGNATURE_ECDSA_P256;
	for (size_t i = 0; i < SB_P256_POINT_SIZE; i++) {
		key->ecdsa_p256[i] = point[i];
	}
	*valid = true;
	return SB_OK;
}

static enum sb_error calculate(enum sb_digest_function function,
			       const uint8_t *data, size_t len,
			       struct sb_digest *digest)
{
	struct sb_digest_hasher hasher;
	enum sb_error error = sb_digest_hasher_init(&hasher, function);
	if (error != SB_OK) {
		return error;
	}
	error = sb_digest_hasher_update(&hasher, data, len);
	if (error == SB_OK) {
		error = sb_digest_hasher_finish(&hasher, digest);
	}
	sb_digest_hasher_deinit(&hasher);
	return error;
}

enum sb_error sb_public_key_digest(const struct sb_public_key *key,
				   const uint8_t *data, size_t len,
				   struct sb_digest *digest)
{
	switch (key->algorithm) {
	case SB_SIGNATURE_ECDSA_P256:
		return calculate(SB_DIGEST_SHA256, data, len, digest);
	}
	/* This is not a key. */
	return SB_ERROR_CRYPTO;
}

/* Whether a number is from 1 up to the order, but not that. */
static bool is_in_range(const uint8_t number[P256_SIZE])
{
	bool is_zero = true;
	for (size_t i = 0; i < P256_SIZE; i++) {
		is_zero = is_zero && number[i] == 0;
	}
	if (is_zero) {
		return false;
	}
	for (size_t i = 0; i < P256_SIZE; i++) {
		if (number[i] != p256_order[i]) {
			return number[i] < p256_order[i];
		}
	}
	return false;
}

/*
 * Read the DER integer at `at`, and move that to what comes after it.  The
 * result is false if it is not one of the right size and range.
 */
static bool read_number(uint8_t number[P256_SIZE], const uint8_t *der,
			size_t len, size_t *at)
{
	/* `at` is never after the end. */
	size_t left = len - *at;
	if (left < DER_HEADER_SIZE || der[*at] != DER_INTEGER) {
		return false;
	}
	size_t size = der[*at + 1];
	if (size == 0 || size > left - DER_HEADER_SIZE) {
		return false;
	}
	const uint8_t *value = &der[*at + DER_HEADER_SIZE];
	*at += DER_HEADER_SIZE + size;

	/* The first bit is the sign. */
	if ((value[0] & 0x80) != 0) {
		return false;
	}
	if (value[0] == 0 && size > 1) {
		/* It is only there if the number would be negative without. */
		if ((value[1] & 0x80) == 0) {
			return false;
		}
		value++;
		size--;
	}
	if (size > P256_SIZE) {
		return false;
	}
	size_t padding = P256_SIZE - size;
	for (size_t i = 0; i < P256_SIZE; i++) {
		number[i] = i < padding ? 0 : value[i - padding];
	}
	return is_in_range(number);
}

bool sb_p256_signature_from_der(uint8_t raw[SB_P256_RAW_SIGNATURE_SIZE],
				const uint8_t *der, size_t len)
{
	/*
	 * Nothing this short needs a length of more than one byte, so there is
	 * only one form of each to accept.
	 */
	if (len < DER_HEADER_SIZE || len > SB_LONGEST_SIGNATURE) {
		return false;
	}
	if (der[0] != DER_SEQUENCE || der[1] != len - DER_HEADER_SIZE) {
		return false;
	}
	size_t at = DER_HEADER_SIZE;
	return read_number(&raw[0], der, len, &at) &&
	       read_number(&raw[P256_SIZE], der, len, &at) && at == len;
}

/* Both numbers in `raw` have to be in range.  `verified` has to be false. */
static enum sb_error verify_p256(const uint8_t point[SB_P256_POINT_SIZE],
				 const uint8_t digest[SB_SHA256_SIZE],
				 const uint8_t raw[SB_P256_RAW_SIGNATURE_SIZE],
				 bool *verified)
{
	psa_key_id_t id;
	psa_status_t status = import_p256(point, &id);
	if (status != PSA_SUCCESS) {
		return sb_error_from_psa(status);
	}
	status = psa_verify_hash(id, PSA_ALG_ECDSA(PSA_ALG_SHA_256), digest,
				 SB_SHA256_SIZE, raw,
				 SB_P256_RAW_SIGNATURE_SIZE);
	psa_status_t destroyed = psa_destroy_key(id);
	if (destroyed != PSA_SUCCESS) {
		/* Something is wrong with PSA, so do not believe the rest. */
		return sb_error_from_psa(destroyed);
	}
	/* This is the only status that says that the signature is wrong. */
	if (status == PSA_ERROR_INVALID_SIGNATURE) {
		return SB_OK;
	}
	if (status != PSA_SUCCESS) {
		return sb_error_from_psa(status);
	}
	*verified = true;
	return SB_OK;
}

enum sb_error sb_public_key_verifies(const struct sb_public_key *key,
				     const struct sb_digest *digest,
				     const uint8_t *signature, size_t len,
				     bool *verified)
{
	*verified = false;
	switch (key->algorithm) {
	case SB_SIGNATURE_ECDSA_P256:
		if (digest->function != SB_DIGEST_SHA256) {
			return SB_OK;
		}
		uint8_t raw[SB_P256_RAW_SIGNATURE_SIZE];
		if (!sb_p256_signature_from_der(raw, signature, len)) {
			return SB_OK;
		}
		return verify_p256(key->ecdsa_p256, digest->sha256, raw,
				   verified);
	}
	return SB_OK;
}

enum sb_error sb_public_key_verifies_raw(const struct sb_public_key *key,
					 const struct sb_digest *digest,
					 const uint8_t *signature, size_t len,
					 bool *verified)
{
	*verified = false;
	switch (key->algorithm) {
	case SB_SIGNATURE_ECDSA_P256:
		if (digest->function != SB_DIGEST_SHA256) {
			return SB_OK;
		}
		if (len != SB_P256_RAW_SIGNATURE_SIZE ||
		    !is_in_range(&signature[0]) ||
		    !is_in_range(&signature[P256_SIZE])) {
			return SB_OK;
		}
		return verify_p256(key->ecdsa_p256, digest->sha256, signature,
				   verified);
	}
	return SB_OK;
}

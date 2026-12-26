/* SPDX-License-Identifier: Apache-2.0 */

/*
 * A signature check with PSA alone, to test that psa/psa_config.h has all that
 * it needs.
 */

#include <psa/crypto.h>

/*
 * Verify the ECDSA P-256 signature of a SHA-256 digest.  PSA takes the public
 * key as an uncompressed point, and the signature as r and then s, with no DER
 * in either.
 */
psa_status_t sim_verify_p256(const uint8_t *key, size_t key_len,
			     const uint8_t *digest, size_t digest_len,
			     const uint8_t *signature, size_t signature_len);
psa_status_t sim_verify_p256(const uint8_t *key, size_t key_len,
			     const uint8_t *digest, size_t digest_len,
			     const uint8_t *signature, size_t signature_len)
{
	const psa_algorithm_t algorithm = PSA_ALG_ECDSA(PSA_ALG_SHA_256);
	psa_key_attributes_t attributes = psa_key_attributes_init();
	psa_set_key_type(&attributes,
			 PSA_KEY_TYPE_ECC_PUBLIC_KEY(PSA_ECC_FAMILY_SECP_R1));
	psa_set_key_bits(&attributes, 256);
	psa_set_key_usage_flags(&attributes, PSA_KEY_USAGE_VERIFY_HASH);
	psa_set_key_algorithm(&attributes, algorithm);

	psa_key_id_t id;
	psa_status_t status = psa_import_key(&attributes, key, key_len, &id);
	if (status != PSA_SUCCESS) {
		return status;
	}
	status = psa_verify_hash(id, algorithm, digest, digest_len, signature,
				 signature_len);
	psa_status_t destroyed = psa_destroy_key(id);
	return status == PSA_SUCCESS ? destroyed : status;
}

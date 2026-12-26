/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The random numbers of TF-PSA-Crypto, which there are none of.
 *
 * Hashing and verifying need none, and neither does psa_crypto_init().  This
 * fails instead of giving numbers that can be guessed, so that nothing which
 * does need them can seem to work.
 */

#include <psa/crypto.h>

psa_status_t mbedtls_psa_external_get_random(
	mbedtls_psa_external_random_context_t *context, uint8_t *output,
	size_t output_size, size_t *output_length)
{
	(void)context;
	(void)output;
	(void)output_size;
	*output_length = 0;
	return PSA_ERROR_INSUFFICIENT_ENTROPY;
}

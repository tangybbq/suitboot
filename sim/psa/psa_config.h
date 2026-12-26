/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The configuration of TF-PSA-Crypto for the tests.  It replaces the library's
 * own psa/crypto_config.h.
 *
 * This has what a bootloader needs, so that the tests show it to be enough: to
 * hash with SHA-256, and to verify a signature with ECDSA P-256.  Only what is
 * marked below is there because of the tests.
 */

#ifndef SIM_PSA_CONFIG_H
#define SIM_PSA_CONFIG_H

/* The version of the configuration's format, and not of the library. */
#define TF_PSA_CRYPTO_CONFIG_VERSION 0x01000000

#define MBEDTLS_PSA_CRYPTO_C

#define PSA_WANT_ALG_SHA_256 1

/* There is no type for a key pair, so nothing can sign. */
#define PSA_WANT_ALG_ECDSA 1
#define PSA_WANT_ECC_SECP_R1_256 1
#define PSA_WANT_KEY_TYPE_ECC_PUBLIC_KEY 1

/* A P-256 that is much smaller than the general code, and needs no heap. */
#define MBEDTLS_PSA_P256M_DRIVER_ENABLED

/* Keys are kept in a fixed table, so that they need no heap either. */
#define MBEDTLS_PSA_STATIC_KEY_SLOTS

/*
 * Do not copy each buffer to the heap before using it.  That is only needed if
 * something hostile can change a buffer during a call.
 */
#define MBEDTLS_PSA_ASSUME_EXCLUSIVE_BUFFERS

/*
 * The library insists on a source of random numbers.  Nothing here needs one,
 * so the one in random.c always fails.
 */
#define MBEDTLS_PSA_CRYPTO_EXTERNAL_RNG

/*
 * Only for the tests, which run in many threads.  The table of keys is shared
 * between them, and each can have a key in it at the same time.
 */
#define MBEDTLS_THREADING_C
#define MBEDTLS_THREADING_PTHREAD
#define MBEDTLS_PSA_KEY_SLOT_COUNT 256

#endif

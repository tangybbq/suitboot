/* SPDX-License-Identifier: Apache-2.0 */

/* What the rest of the library needs to use the PSA Crypto API. */

#ifndef SB_SRC_HASH_H
#define SB_SRC_HASH_H

#include "suitboot/hash.h"

/*
 * The error for what a call to PSA returned.  Which failure it was makes no
 * difference to what can be done about it.
 */
enum sb_error sb_error_from_psa(psa_status_t status);

#endif

/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The hash of the pages of an image, and of the table that lists them.
 *
 * The function is chosen when this is compiled, by a macro for each one.
 * SHA-256 is the default, and is turned off by defining SUITBOOT_HASH_SHA256
 * as 0.  Everything has to be compiled with the same choice.
 *
 * To add a function, add its macro here, with a default of 0, and to
 * SB_HASHES_SELECTED.  Then add a number for it to SB_HASH_FUNCTION, its state
 * to `struct sb_hasher`, and its calls to c/src/hash.c.
 */

#ifndef SUITBOOT_HASH_H
#define SUITBOOT_HASH_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifndef SUITBOOT_HASH_SHA256
#define SUITBOOT_HASH_SHA256 1
#endif

/* How many functions are selected.  Add the macro of each new one. */
#define SB_HASHES_SELECTED ((SUITBOOT_HASH_SHA256) != 0)

#if SB_HASHES_SELECTED == 0
#error "no page hash is selected, such as SUITBOOT_HASH_SHA256"
#elif SB_HASHES_SELECTED > 1
#error "more than one page hash is selected"
#endif

#if SUITBOOT_HASH_SHA256
#include "suitboot/sha256.h"
#endif

/*
 * The size of a hash in bytes.  The result of the function is cut to this.  A
 * hash is an array of this many bytes.
 */
#define SB_PAGE_HASH_SIZE 8

/*
 * The number that stands for the function in the header of the table.  The
 * application and the bootloader have to use the same one.
 */
#if SUITBOOT_HASH_SHA256
#define SB_HASH_FUNCTION 1
#endif

/* The calculation of one hash. */
struct sb_hasher {
#if SUITBOOT_HASH_SHA256
	struct sb_sha256 sha256;
#endif
};

/* Start a hash. */
void sb_hasher_init(struct sb_hasher *hasher);
void sb_hasher_deinit(struct sb_hasher *hasher);

/* Add some data. */
void sb_hasher_update(struct sb_hasher *hasher, const uint8_t *data,
		      size_t len);

/*
 * Give the hash of all of the data.  Afterwards, the only thing left to do is
 * sb_hasher_deinit().
 */
void sb_hasher_finish(struct sb_hasher *hasher,
		      uint8_t hash[SB_PAGE_HASH_SIZE]);

/* Whether two hashes are the same. */
bool sb_page_hash_equals(const uint8_t hash[SB_PAGE_HASH_SIZE],
			 const uint8_t other[SB_PAGE_HASH_SIZE]);

#endif

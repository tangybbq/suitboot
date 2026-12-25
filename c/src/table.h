/* SPDX-License-Identifier: Apache-2.0 */

/* What the rest of the library needs from a table. */

#ifndef SB_SRC_TABLE_H
#define SB_SRC_TABLE_H

#include "suitboot/hash.h"
#include "suitboot/table.h"

/* The pages that the table describes. */
const struct sb_pages *sb_table_pages(const struct sb_table *table);

/*
 * The ID of the upgrade that the table is for, which is the hash of the table.
 * It has SB_PAGE_HASH_SIZE bytes.
 */
const uint8_t *sb_table_id(const struct sb_table *table);

/*
 * Read the hash of a page of the old or the new image, which must be less
 * than the number of pages in the table.  If this fails, the contents of
 * `hash` are unspecified.
 *
 * These are for a table that is known to be in use, and so to be stable.
 */
enum sb_error sb_table_old_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE]);
enum sb_error sb_table_new_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE]);

#endif

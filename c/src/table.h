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
 * These fail with SB_ERROR_INVALID_TABLE if it cannot be read.  The table may
 * be partly erased: "finished" may have been interrupted, and go bad once
 * cleaning up has started to erase the table.  If the table still reads as
 * valid, a revert is then done again from it.
 */
enum sb_error sb_table_old_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE]);
enum sb_error sb_table_new_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE]);

#endif

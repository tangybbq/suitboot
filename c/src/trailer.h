/* SPDX-License-Identifier: Apache-2.0 */

/* What the rest of the library needs to know about the trailer. */

#ifndef SB_SRC_TRAILER_H
#define SB_SRC_TRAILER_H

#include "suitboot/hash.h"
#include "suitboot/trailer.h"

/*
 * The start of the hash table: its version, the hash function, the number of
 * pages, and some reserved space.
 */
#define SB_TABLE_HEADER_SIZE UINT32_C(16)

/* The hash that covers the header and every entry of the table. */
#define SB_TABLE_HASH_SIZE ((uint32_t)SB_PAGE_HASH_SIZE)

/* What the table has for each page: a hash for each of the two images. */
#define SB_TABLE_ENTRY_SIZE (2 * (uint32_t)SB_PAGE_HASH_SIZE)

/* A mark: its state, some reserved space, and a hash. */
#define SB_MARK_SIZE UINT32_C(16)

/* The size of the unit that holds a mark in the sectored encoding. */
uint32_t sb_sectored_unit_size(const struct sb_layout *layout);

/* The size of the hash table for images of `count` pages. */
uint32_t sb_table_size(uint32_t count);

/* Round `size` up to a multiple of `unit`, which must not overflow. */
uint32_t sb_round_up(uint32_t size, uint32_t unit);

/*
 * How many pages the largest image has, including one that it only uses part
 * of.
 */
uint32_t sb_trailers_largest_count(const struct sb_trailers *trailers);

/*
 * The space for the hash table.  It has room for the table of the largest
 * image.  The table is always at its start, so it can be found before the size
 * of the images is known.
 */
const struct sb_table_space *
sb_trailers_table(const struct sb_trailers *trailers);

/* Where the table starts in the upgrade slot. */
uint32_t sb_table_space_offset(const struct sb_table_space *space);

/*
 * The size of the space, which is in whole pages if it has pages of its own,
 * and in whole write units if not.
 */
uint32_t sb_table_space_size(const struct sb_table_space *space);

/*
 * Whether it has pages of its own.  If not, the marks are in the last of its
 * pages, and the end of the old image can be in the first.
 */
bool sb_table_space_has_own_pages(const struct sb_table_space *space);

#endif

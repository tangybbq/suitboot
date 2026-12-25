/* SPDX-License-Identifier: Apache-2.0 */

#include "trailer.h"

/*
 * The sizes of the marks are provisional, until they are written.  All of
 * these, and those in trailer.h, have to be the same in
 * suitboot/src/trailer.rs.
 */

/* A mark: its state, some reserved space, and a hash. */
#define MARK_SIZE UINT32_C(16)

/* How many pages hold the marks in the paged encoding. */
#define MARK_PAGES UINT32_C(2)

/*
 * How many units hold the marks in the sectored encoding: two for each of
 * requested, started, testing, confirmed, revert and finished.
 */
#define MARK_UNITS (UINT32_C(6) * 2)

uint32_t sb_table_size(uint32_t count)
{
	return SB_TABLE_HEADER_SIZE + SB_TABLE_HASH_SIZE +
	       count * SB_TABLE_ENTRY_SIZE;
}

uint32_t sb_round_up(uint32_t size, uint32_t unit)
{
	uint32_t rest = size % unit;
	return rest == 0 ? size : size - rest + unit;
}

/*
 * Find how many pages the largest image can have, including one that it only
 * uses part of.
 *
 * `fixed` is the space in the upgrade slot that is needed whatever the size
 * of the image.  Each page of the image then needs its own space, and an
 * entry in the table.
 *
 * The table takes a whole number of write units or pages, which this can
 * ignore.  Everything else does too, so if there is room for the table, there
 * is also room to round it up.
 */
static enum sb_error largest_count(const struct sb_layout *layout,
				   uint64_t fixed, uint32_t *count)
{
	uint32_t size = sb_slot_size(sb_layout_upgrade(layout));
	uint32_t page_size = sb_layout_page_size(layout);

	/*
	 * Nothing is known to fit in the slot until this has been checked, so
	 * it needs the larger type.
	 */
	uint64_t one_page = fixed + page_size + sb_table_size(1);
	if (one_page > size) {
		return SB_ERROR_SLOT_TOO_SMALL;
	}
	/*
	 * The slot is larger than a page and an entry, so adding them cannot
	 * overflow.
	 */
	uint32_t left = size - (uint32_t)one_page;
	uint32_t most = 1 + left / (page_size + SB_TABLE_ENTRY_SIZE);
	uint32_t primary_pages =
		sb_slot_size(sb_layout_primary(layout)) / page_size;
	*count = most < primary_pages ? most : primary_pages;
	return SB_OK;
}

/* Initialize the trailer of a slot that has none. */
static void trailer_init_empty(struct sb_trailer *trailer)
{
	trailer->pages = 0;
	trailer->shared = false;
	trailer->image_end = 0;
}

/*
 * Initialize a trailer that shares no page with the largest image, which has
 * `count` pages.  The trailer needs `pages`.
 */
static void trailer_init_separate(struct sb_trailer *trailer,
				  const struct sb_layout *layout,
				  uint32_t count, uint32_t pages)
{
	uint32_t page_size = sb_layout_page_size(layout);
	uint32_t upgrade_size = sb_slot_size(sb_layout_upgrade(layout));
	bool primary_is_the_limit =
		count == sb_slot_size(sb_layout_primary(layout)) / page_size;
	/*
	 * A larger image needs a larger table.  If the upgrade slot has some
	 * space left, but not enough for both, it counts as part of the
	 * trailer, as the image must not use it.
	 */
	trailer->pages = primary_is_the_limit ?
				 pages :
				 upgrade_size / page_size - 1 - count;
	trailer->shared = false;
	trailer->image_end = 0;
}

/*
 * Initialize the trailers if the upgrade slot is paged, or needs no erase.
 * The table and the marks have pages of their own.
 */
static enum sb_error trailers_init_paged(struct sb_trailers *trailers,
					 const struct sb_layout *layout)
{
	uint32_t page_size = sb_layout_page_size(layout);
	if (page_size < MARK_SIZE) {
		return SB_ERROR_SLOT_TOO_SMALL;
	}
	/* The swap needs one page before the image. */
	uint64_t fixed = (uint64_t)(1 + MARK_PAGES) * page_size;
	uint32_t count;
	enum sb_error error = largest_count(layout, fixed, &count);
	if (error != SB_OK) {
		return error;
	}

	uint32_t table = sb_round_up(sb_table_size(count), page_size);
	uint32_t size = table + MARK_PAGES * page_size;
	trailer_init_empty(&trailers->primary);
	trailer_init_separate(&trailers->upgrade, layout, count,
			      size / page_size);
	trailers->largest_count = count;
	trailers->table.offset = sb_slot_size(sb_layout_upgrade(layout)) - size;
	trailers->table.size = table;
	trailers->table.own_pages = true;
	return SB_OK;
}

/*
 * Initialize the trailers if the upgrade slot is sectored.  The marks are at
 * the very end, and the table is just before them.  The image can use the
 * rest of the page where the table starts.
 */
static enum sb_error trailers_init_sectored(struct sb_trailers *trailers,
					    const struct sb_layout *layout)
{
	uint32_t size = sb_slot_size(sb_layout_upgrade(layout));
	uint32_t page_size = sb_layout_page_size(layout);
	uint32_t write_size = sb_layout_upgrade_write_size(layout);

	/*
	 * The last page of the image needs room for only one write unit, but
	 * the swap needs a whole page before the image.  Between them, that is
	 * one write unit more than the size of the image in pages.
	 */
	uint64_t marks =
		(uint64_t)MARK_UNITS * sb_round_up(MARK_SIZE, write_size);
	uint32_t count;
	enum sb_error error =
		largest_count(layout, marks + write_size, &count);
	if (error != SB_OK) {
		return error;
	}

	uint32_t table = sb_round_up(sb_table_size(count), write_size);
	uint32_t start = size - (uint32_t)marks - table;
	uint32_t page = start / page_size;
	uint32_t pages = size / page_size - page;
	trailer_init_empty(&trailers->primary);
	/* The image starts at page 1, so `count` is also its last page. */
	if (page == count) {
		trailers->upgrade.pages = pages;
		trailers->upgrade.shared = true;
		trailers->upgrade.image_end = start % page_size;
	} else {
		trailer_init_separate(&trailers->upgrade, layout, count,
				      pages);
	}
	trailers->largest_count = count;
	trailers->table.offset = start;
	trailers->table.size = table;
	trailers->table.own_pages = false;
	return SB_OK;
}

uint32_t sb_trailer_pages(const struct sb_trailer *trailer)
{
	return trailer->pages;
}

bool sb_trailer_image_end(const struct sb_trailer *trailer, uint32_t *end)
{
	if (trailer->shared) {
		*end = trailer->image_end;
	}
	return trailer->shared;
}

enum sb_error sb_trailers_init(struct sb_trailers *trailers,
			       const struct sb_layout *layout)
{
	/*
	 * Only the upgrade slot has a trailer, so its device decides on the
	 * encoding.
	 */
	bool paged = !sb_layout_upgrade_needs_erase(layout) ||
		     sb_layout_upgrade_write_size(layout) ==
			     sb_layout_page_size(layout);
	return paged ? trailers_init_paged(trailers, layout) :
		       trailers_init_sectored(trailers, layout);
}

void sb_trailers_deinit(struct sb_trailers *trailers)
{
	trailer_init_empty(&trailers->primary);
	trailer_init_empty(&trailers->upgrade);
	/* No image is this small, so this catches a later use. */
	trailers->largest_count = 0;
}

const struct sb_trailer *sb_trailers_primary(const struct sb_trailers *trailers)
{
	return &trailers->primary;
}

const struct sb_trailer *sb_trailers_upgrade(const struct sb_trailers *trailers)
{
	return &trailers->upgrade;
}

uint32_t sb_trailers_largest_count(const struct sb_trailers *trailers)
{
	return trailers->largest_count;
}

const struct sb_table_space *
sb_trailers_table(const struct sb_trailers *trailers)
{
	return &trailers->table;
}

uint32_t sb_table_space_offset(const struct sb_table_space *space)
{
	return space->offset;
}

uint32_t sb_table_space_size(const struct sb_table_space *space)
{
	return space->size;
}

bool sb_table_space_has_own_pages(const struct sb_table_space *space)
{
	return space->own_pages;
}

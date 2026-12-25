/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/trailer.h"

/*
 * The sizes of the marks are provisional, until they are written.  All of
 * these have to be the same in suitboot/src/trailer.rs.
 */

/* The hash of one page of an image. */
#define PAGE_HASH_SIZE UINT32_C(8)

/*
 * The start of the hash table: its version, the hash function, the upgrade
 * ID, the number of pages, and some reserved space.
 */
#define TABLE_HEADER_SIZE UINT32_C(16)

/* The hash that covers the header and every entry of the table. */
#define TABLE_HASH_SIZE UINT32_C(8)

/* What the table has for each page: a hash for each of the two images. */
#define TABLE_ENTRY_SIZE (2 * PAGE_HASH_SIZE)

/* A mark: its state, the upgrade ID, and a hash. */
#define MARK_SIZE UINT32_C(16)

/* How many pages hold the marks in the paged encoding. */
#define MARK_PAGES UINT32_C(2)

/*
 * How many units hold the marks in the sectored encoding: two for each of
 * requested, started, testing, confirmed, revert and finished.
 */
#define MARK_UNITS (UINT32_C(6) * 2)

/* How many units it takes to hold `size` bytes. */
static uint32_t units_for(uint32_t size, uint32_t unit)
{
	/* Written so that it cannot overflow. */
	return size / unit + (size % unit != 0 ? 1 : 0);
}

/* The size of the hash table for images of `count` pages. */
static uint32_t table_size(uint32_t count)
{
	return TABLE_HEADER_SIZE + TABLE_HASH_SIZE + count * TABLE_ENTRY_SIZE;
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
	uint64_t one_page = fixed + page_size + table_size(1);
	if (one_page > size) {
		return SB_ERROR_SLOT_TOO_SMALL;
	}
	/*
	 * The slot is larger than a page and an entry, so adding them cannot
	 * overflow.
	 */
	uint32_t left = size - (uint32_t)one_page;
	uint32_t most = 1 + left / (page_size + TABLE_ENTRY_SIZE);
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
 * Initialize the trailer of an upgrade slot that is paged, or needs no erase.
 * The table and the marks have pages of their own.
 */
static enum sb_error trailer_init_paged(struct sb_trailer *trailer,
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

	uint32_t pages = units_for(table_size(count), page_size) + MARK_PAGES;
	trailer_init_separate(trailer, layout, count, pages);
	return SB_OK;
}

/*
 * Initialize the trailer of an upgrade slot that is sectored.  The marks are
 * at the very end, and the table is just before them.  The image can use the
 * rest of the page where the table starts.
 */
static enum sb_error trailer_init_sectored(struct sb_trailer *trailer,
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
	uint32_t mark = units_for(MARK_SIZE, write_size) * write_size;
	uint64_t marks = (uint64_t)MARK_UNITS * mark;
	uint32_t count;
	enum sb_error error =
		largest_count(layout, marks + write_size, &count);
	if (error != SB_OK) {
		return error;
	}

	uint32_t table =
		units_for(table_size(count), write_size) * write_size;
	uint32_t start = size - (uint32_t)marks - table;
	uint32_t page = start / page_size;
	uint32_t pages = size / page_size - page;
	/* The image starts at page 1, so `count` is also its last page. */
	if (page != count) {
		trailer_init_separate(trailer, layout, count, pages);
		return SB_OK;
	}
	trailer->pages = pages;
	trailer->shared = true;
	trailer->image_end = start % page_size;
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
	enum sb_error error =
		paged ? trailer_init_paged(&trailers->upgrade, layout) :
			trailer_init_sectored(&trailers->upgrade, layout);
	if (error != SB_OK) {
		return error;
	}
	trailer_init_empty(&trailers->primary);
	return SB_OK;
}

void sb_trailers_deinit(struct sb_trailers *trailers)
{
	trailers->primary.pages = 0;
	trailers->upgrade.pages = 0;
}

const struct sb_trailer *sb_trailers_primary(const struct sb_trailers *trailers)
{
	return &trailers->primary;
}

const struct sb_trailer *sb_trailers_upgrade(const struct sb_trailers *trailers)
{
	return &trailers->upgrade;
}

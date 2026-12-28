/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The pages of both slots, and how they are read.
 *
 * `struct sb_pages` is in suitboot/table.h, as a table includes one.
 */

#ifndef SB_SRC_PAGES_H
#define SB_SRC_PAGES_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/hash.h"
#include "suitboot/layout.h"
#include "suitboot/table.h"
#include "suitboot/trailer.h"

/*
 * One page of a slot, or as much of it as an image has there.  This is a plain
 * value, which refers to nothing.  It may be copied, and needs no deinit.
 */
struct sb_page {
	size_t device;
	uint32_t offset;
	uint32_t len;
};

/* The position of the device in the list of devices. */
size_t sb_page_device(const struct sb_page *page);

/* Where the page starts in its device. */
uint32_t sb_page_offset(const struct sb_page *page);

/*
 * How much of the page the image has.  What comes after that is unknown, and is
 * never read.
 */
uint32_t sb_page_len(const struct sb_page *page);

/* What the caller knows about the flash that it reads. */
enum sb_reading {
	/* It is stable. */
	SB_READING_STABLE,
	/* It may have been interrupted while it was written or erased. */
	SB_READING_UNSTABLE,
};

/* Read from a device in one of these ways. */
enum sb_error sb_reading_read(enum sb_reading reading,
			      const struct sb_flash *flash, uint32_t offset,
			      uint8_t *buf, size_t len);

/* One of the two images that an upgrade exchanges. */
enum sb_image {
	/* The one that was in the primary slot before the upgrade. */
	SB_IMAGE_OLD,
	/* The one that the upgrade installs. */
	SB_IMAGE_NEW,
};

/* The other one. */
enum sb_image sb_image_other(enum sb_image image);

/* The size of one of them. */
uint32_t sb_sizes_of(const struct sb_sizes *sizes, enum sb_image image);

/* What a page was found to hold.  This is a plain value, like a page. */
struct sb_contents {
	uint8_t hash[SB_PAGE_HASH_SIZE];
	/* Whether every byte is the same, and has this value. */
	bool uniform;
	uint8_t value;
};

/* The hash of what the image has in the page. */
const uint8_t *sb_contents_hash(const struct sb_contents *contents);

/*
 * Whether erasing a page of `flash` is enough to give it these contents.
 *
 * With ECC, erased flash is not the same as flash that was written with the
 * erased value.  If the device needs no erase, erasing it does nothing.
 */
bool sb_contents_is_blank_on(const struct sb_contents *contents,
			     const struct sb_flash *flash);

/*
 * Find what a page holds, reading it in pieces of `len` bytes into `buf`.
 * This can be any size but zero.  Nothing after what the image has there is
 * read, not even in the same write unit.
 */
enum sb_error sb_page_contents(const struct sb_page *page,
			       const struct sb_flash *devices,
			       enum sb_reading reading, uint8_t *buf,
			       size_t len, struct sb_contents *contents);

/*
 * Find the pages of a layout, given its trailers.
 *
 * How much of a page is used depends on the image that is in it, so each page
 * is asked for with the size of that image.  This must be from 1 to
 * sb_pages_largest_size(), and the page must be one that the image has.
 */
void sb_pages_init(struct sb_pages *pages, const struct sb_layout *layout,
		   const struct sb_trailers *trailers);

/*
 * The same, given only the layout.  This fails with SB_ERROR_SLOT_TOO_SMALL if
 * there is no room for an image.
 */
enum sb_error sb_pages_init_from_layout(struct sb_pages *pages,
					const struct sb_layout *layout);
void sb_pages_deinit(struct sb_pages *pages);

/* The size in bytes of the largest image. */
uint32_t sb_pages_largest_size(const struct sb_pages *pages);

/*
 * Whether there is room for an image of `size` bytes, which is not empty.
 * Nothing may be worked out from a size before this.
 */
bool sb_pages_has_room_for(const struct sb_pages *pages, uint32_t size);

/* The same, for both images. */
bool sb_pages_has_room_for_both(const struct sb_pages *pages,
				const struct sb_sizes *sizes);

/* How many pages an image of `size` bytes has. */
uint32_t sb_pages_count(const struct sb_pages *pages, uint32_t size);

/* How many pages the larger image has. */
uint32_t sb_pages_larger_count(const struct sb_pages *pages,
			       const struct sb_sizes *sizes);

/* The size in bytes of a page. */
uint32_t sb_pages_page_size(const struct sb_pages *pages);

/* The slot that images run from. */
const struct sb_slot *sb_pages_primary_slot(const struct sb_pages *pages);

/* The slot that has the trailer. */
const struct sb_slot *sb_pages_upgrade_slot(const struct sb_pages *pages);

/*
 * Find the part of the upgrade slot that can have the end of the old image, but
 * can only be erased along with the trailer.  It is in the same page.  This is
 * false if the trailer shares no page with an image.
 */
bool sb_pages_shared(const struct sb_pages *pages, struct sb_page *shared);

/* Where the primary slot has a page of an image with this size. */
struct sb_page sb_pages_primary(const struct sb_pages *pages, uint32_t index,
				uint32_t size);

/*
 * Where the upgrade slot has a page of an image with this size.  The new image
 * starts at the first page, and the old one at the second.
 */
struct sb_page sb_pages_upgrade(const struct sb_pages *pages,
				enum sb_image image, uint32_t index,
				uint32_t size);

/* Whether every byte has this value. */
bool sb_all_equal(const uint8_t *data, size_t len, uint8_t value);

#endif

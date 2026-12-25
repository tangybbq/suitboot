/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/trailer.h"

/*
 * Set a placeholder for the trailer of a slot.
 *
 * `paged` is how many pages it takes on a paged device, where a page cannot
 * hold both a mark and part of the image.  On a sectored device, it takes
 * 1 / `share` of the last page.
 */
static void trailer_init_placeholder(struct sb_trailer *trailer,
				     uint32_t page_size, uint32_t write_size,
				     uint32_t paged, uint32_t share)
{
	if (write_size == page_size) {
		trailer->pages = paged;
		trailer->shared = false;
		trailer->image_end = 0;
		return;
	}
	/*
	 * A page has at least two write units, so rounding down to a whole
	 * unit always leaves some room for the image.
	 */
	uint32_t end = page_size - page_size / share;
	trailer->pages = 1;
	trailer->shared = true;
	trailer->image_end = end - end % write_size;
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

void sb_trailers_init(struct sb_trailers *trailers,
		      const struct sb_layout *layout)
{
	uint32_t page_size = sb_layout_page_size(layout);

	/*
	 * The slots are given different values so that a test can tell them
	 * apart.
	 */
	trailer_init_placeholder(&trailers->primary, page_size,
				 sb_layout_primary_write_size(layout), 1, 4);
	trailer_init_placeholder(&trailers->upgrade, page_size,
				 sb_layout_upgrade_write_size(layout), 3, 2);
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

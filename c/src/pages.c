/* SPDX-License-Identifier: Apache-2.0 */

#include "pages.h"

#include "buffer.h"
#include "trailer.h"

size_t sb_page_device(const struct sb_page *page)
{
	return page->device;
}

uint32_t sb_page_offset(const struct sb_page *page)
{
	return page->offset;
}

uint32_t sb_page_len(const struct sb_page *page)
{
	return page->len;
}

enum sb_error sb_reading_read(enum sb_reading reading,
			      const struct sb_flash *flash, uint32_t offset,
			      uint8_t *buf, size_t len)
{
	return reading == SB_READING_STABLE ?
		       sb_flash_read(flash, offset, buf, len) :
		       sb_flash_read_unstable(flash, offset, buf, len);
}

enum sb_image sb_image_other(enum sb_image image)
{
	return image == SB_IMAGE_OLD ? SB_IMAGE_NEW : SB_IMAGE_OLD;
}

uint32_t sb_sizes_of(const struct sb_sizes *sizes, enum sb_image image)
{
	return image == SB_IMAGE_OLD ? sizes->old_image : sizes->new_image;
}

const uint8_t *sb_contents_hash(const struct sb_contents *contents)
{
	return contents->hash;
}

bool sb_contents_is_blank_on(const struct sb_contents *contents,
			     const struct sb_flash *flash)
{
	uint8_t erased;
	return contents->uniform && sb_flash_erased_value(flash, &erased) &&
	       contents->value == erased && !sb_flash_has_ecc(flash);
}

void sb_pages_init(struct sb_pages *pages, const struct sb_layout *layout,
		   const struct sb_trailers *trailers)
{
	pages->primary = *sb_layout_primary(layout);
	pages->upgrade = *sb_layout_upgrade(layout);
	pages->page_size = sb_layout_page_size(layout);
	pages->largest_count = sb_trailers_largest_count(trailers);
	if (!sb_trailer_image_end(sb_trailers_upgrade(trailers),
				  &pages->last_len)) {
		pages->last_len = pages->page_size;
	}
}

enum sb_error sb_pages_init_from_layout(struct sb_pages *pages,
					const struct sb_layout *layout)
{
	struct sb_trailers trailers;
	enum sb_error error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	sb_pages_init(pages, layout, &trailers);
	sb_trailers_deinit(&trailers);
	return SB_OK;
}

void sb_pages_deinit(struct sb_pages *pages)
{
	sb_slot_deinit(&pages->upgrade);
	sb_slot_deinit(&pages->primary);
}

uint32_t sb_pages_largest_size(const struct sb_pages *pages)
{
	/* It is within a slot, so this cannot overflow. */
	return (pages->largest_count - 1) * pages->page_size + pages->last_len;
}

bool sb_pages_has_room_for(const struct sb_pages *pages, uint32_t size)
{
	return size != 0 && size <= sb_pages_largest_size(pages);
}

bool sb_pages_has_room_for_both(const struct sb_pages *pages,
				const struct sb_sizes *sizes)
{
	return sb_pages_has_room_for(pages, sizes->old_image) &&
	       sb_pages_has_room_for(pages, sizes->new_image);
}

uint32_t sb_pages_count(const struct sb_pages *pages, uint32_t size)
{
	/* Written so that it cannot overflow. */
	uint32_t count = size / pages->page_size;
	return size % pages->page_size != 0 ? count + 1 : count;
}

uint32_t sb_pages_larger_count(const struct sb_pages *pages,
			       const struct sb_sizes *sizes)
{
	return sb_pages_count(pages, sizes->old_image > sizes->new_image ?
					     sizes->old_image :
					     sizes->new_image);
}

uint32_t sb_pages_page_size(const struct sb_pages *pages)
{
	return pages->page_size;
}

const struct sb_slot *sb_pages_primary_slot(const struct sb_pages *pages)
{
	return &pages->primary;
}

const struct sb_slot *sb_pages_upgrade_slot(const struct sb_pages *pages)
{
	return &pages->upgrade;
}

bool sb_pages_shared(const struct sb_pages *pages, struct sb_page *shared)
{
	if (pages->last_len == pages->page_size) {
		return false;
	}
	*shared = (struct sb_page){
		.device = sb_slot_device(&pages->upgrade),
		.offset = sb_slot_offset(&pages->upgrade) +
			  pages->largest_count * pages->page_size,
		.len = pages->last_len,
	};
	return true;
}

/*
 * The page at `place` in a slot, which has the page `index` of an image of
 * `size` bytes.
 */
static struct sb_page find_page(const struct sb_pages *pages,
				const struct sb_slot *slot, uint32_t place,
				uint32_t index, uint32_t size)
{
	/* The page is within the slot, so none of this can overflow. */
	uint32_t left = size - index * pages->page_size;
	return (struct sb_page){
		.device = sb_slot_device(slot),
		.offset = sb_slot_offset(slot) + place * pages->page_size,
		.len = left < pages->page_size ? left : pages->page_size,
	};
}

struct sb_page sb_pages_primary(const struct sb_pages *pages, uint32_t index,
				uint32_t size)
{
	return find_page(pages, &pages->primary, index, index, size);
}

struct sb_page sb_pages_upgrade(const struct sb_pages *pages,
				enum sb_image image, uint32_t index,
				uint32_t size)
{
	uint32_t place = image == SB_IMAGE_OLD ? index + 1 : index;
	return find_page(pages, &pages->upgrade, place, index, size);
}

/* Hash what the image has in a page, and find whether it is uniform. */
static enum sb_error read_page(const struct sb_flash *flash,
			       const struct sb_page *page,
			       enum sb_reading reading, uint8_t *buf,
			       size_t len, struct sb_hasher *hasher,
			       struct sb_contents *contents)
{
	bool uniform = page->len != 0;
	uint8_t value = 0;
	uint32_t done = 0;
	while (done < page->len) {
		size_t piece = sb_piece_size(len, page->len - done);
		enum sb_error error = sb_reading_read(
			reading, flash, page->offset + done, buf, piece);
		if (error != SB_OK) {
			return error;
		}
		error = sb_hasher_update(hasher, buf, piece);
		if (error != SB_OK) {
			return error;
		}
		if (done == 0) {
			value = buf[0];
		}
		uniform = uniform && sb_all_equal(buf, piece, value);
		done += (uint32_t)piece;
	}
	contents->uniform = uniform;
	contents->value = value;
	return SB_OK;
}

enum sb_error sb_page_contents(const struct sb_page *page,
			       const struct sb_flash *devices,
			       enum sb_reading reading, uint8_t *buf,
			       size_t len, struct sb_contents *contents)
{
	struct sb_hasher hasher;
	enum sb_error error = sb_hasher_init(&hasher);
	if (error != SB_OK) {
		return error;
	}
	error = read_page(&devices[page->device], page, reading, buf, len,
			  &hasher, contents);
	if (error == SB_OK) {
		error = sb_hasher_finish(&hasher, contents->hash);
	}
	sb_hasher_deinit(&hasher);
	return error;
}

bool sb_all_equal(const uint8_t *data, size_t len, uint8_t value)
{
	for (size_t i = 0; i < len; i++) {
		if (data[i] != value) {
			return false;
		}
	}
	return true;
}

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

void sb_page_limit_to(struct sb_page *page, const struct sb_page *other)
{
	if (page->len > other->len) {
		page->len = other->len;
	}
}

enum sb_error sb_reading_read(enum sb_reading reading,
			      const struct sb_flash *flash, uint32_t offset,
			      uint8_t *buf, size_t len)
{
	return reading == SB_READING_STABLE ?
		       sb_flash_read(flash, offset, buf, len) :
		       sb_flash_read_unstable(flash, offset, buf, len);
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

void sb_pages_init(struct sb_pages *pages, const struct sb_flash *devices,
		   const struct sb_layout *layout,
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
	const struct sb_flash *flash =
		&devices[sb_slot_device(&pages->upgrade)];
	if (!sb_flash_erased_value(flash, &pages->fill)) {
		pages->fill = 0;
	}
}

enum sb_error sb_pages_init_from_layout(struct sb_pages *pages,
					const struct sb_flash *devices,
					const struct sb_layout *layout)
{
	struct sb_trailers trailers;
	enum sb_error error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	sb_pages_init(pages, devices, layout, &trailers);
	sb_trailers_deinit(&trailers);
	return SB_OK;
}

void sb_pages_deinit(struct sb_pages *pages)
{
	sb_slot_deinit(&pages->upgrade);
	sb_slot_deinit(&pages->primary);
}

uint32_t sb_pages_largest_count(const struct sb_pages *pages)
{
	return pages->largest_count;
}

uint32_t sb_pages_count_for(const struct sb_pages *pages, uint32_t size)
{
	/* Written so that it cannot overflow. */
	uint32_t count = size / pages->page_size;
	if (size % pages->page_size != 0 || count == 0) {
		count++;
	}
	return count < pages->largest_count ? count : pages->largest_count;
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

/* A page of a slot, where `last` is the last one that a swap uses. */
static struct sb_page find_page(const struct sb_pages *pages,
				const struct sb_slot *slot, uint32_t index,
				uint32_t last)
{
	/* The page is within the slot, so this cannot overflow. */
	return (struct sb_page){
		.device = sb_slot_device(slot),
		.offset = sb_slot_offset(slot) + index * pages->page_size,
		.len = index == last ? pages->last_len : pages->page_size,
	};
}

struct sb_page sb_pages_primary(const struct sb_pages *pages, uint32_t index)
{
	return find_page(pages, &pages->primary, index,
			 pages->largest_count - 1);
}

struct sb_page sb_pages_upgrade(const struct sb_pages *pages,
				enum sb_image image, uint32_t index)
{
	uint32_t place = image == SB_IMAGE_OLD ? index + 1 : index;
	return find_page(pages, &pages->upgrade, place, pages->largest_count);
}

struct sb_page sb_pages_rest_of_last(const struct sb_pages *pages,
				     uint32_t count)
{
	struct sb_page page = sb_pages_upgrade(pages, SB_IMAGE_NEW, count - 1);
	uint32_t used = sb_pages_primary(pages, count - 1).len;
	page.offset += used;
	page.len -= used;
	return page;
}

bool sb_pages_is_shared(const struct sb_pages *pages,
			const struct sb_page *page)
{
	return page->len < pages->page_size;
}

/* Hash what can be used of a page, and find whether it is uniform. */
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

enum sb_error sb_pages_contents(const struct sb_pages *pages,
				const struct sb_flash *devices,
				const struct sb_page *page,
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
		error = sb_pages_finish(pages, &hasher, page, contents->hash);
	}
	sb_hasher_deinit(&hasher);
	return error;
}

enum sb_error sb_pages_finish(const struct sb_pages *pages,
			      struct sb_hasher *hasher,
			      const struct sb_page *page,
			      uint8_t hash[SB_PAGE_HASH_SIZE])
{
	for (uint32_t i = page->len; i < pages->page_size; i++) {
		enum sb_error error =
			sb_hasher_update(hasher, &pages->fill, 1);
		if (error != SB_OK) {
			return error;
		}
	}
	return sb_hasher_finish(hasher, hash);
}

uint8_t sb_pages_fill(const struct sb_pages *pages)
{
	return pages->fill;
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

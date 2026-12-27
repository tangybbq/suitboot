/* SPDX-License-Identifier: Apache-2.0 */

#include "image.h"

#include "buffer.h"
#include "table.h"

void sb_image_view_init_primary(struct sb_image_view *view,
				const struct sb_pages *pages,
				enum sb_reading reading)
{
	*view = (struct sb_image_view){
		.pages = pages,
		.count = sb_pages_largest_count(pages),
		.place = SB_IMAGE_PLACE_PRIMARY,
		.reading = reading,
	};
}

void sb_image_view_init_requested(struct sb_image_view *view,
				  const struct sb_pages *pages)
{
	*view = (struct sb_image_view){
		.pages = pages,
		.count = sb_pages_largest_count(pages),
		.place = SB_IMAGE_PLACE_UPGRADE,
	};
}

void sb_image_view_init_swapped(struct sb_image_view *view,
				const struct sb_pages *pages,
				enum sb_image image,
				const struct sb_progress *progress)
{
	*view = (struct sb_image_view){
		.pages = pages,
		.count = sb_progress_count(progress),
		.place = SB_IMAGE_PLACE_SWAPPED,
		.image = image,
		.progress = *progress,
	};
}

const struct sb_pages *sb_image_view_pages(const struct sb_image_view *view)
{
	return view->pages;
}

uint32_t sb_image_view_size(const struct sb_image_view *view)
{
	/* It is within a slot, so this cannot overflow. */
	uint32_t last = view->count - 1;
	struct sb_page page = sb_pages_primary(view->pages, last);
	return last * sb_pages_page_size(view->pages) + sb_page_len(&page);
}

/* Fail with SB_ERROR_IMAGE_BOUNDS if a range is not within the image. */
static enum sb_error check_range(const struct sb_image_view *view,
				 uint32_t offset, uint32_t len)
{
	uint32_t size = sb_image_view_size(view);
	/* Written so that it cannot overflow. */
	if (offset > size || len > size - offset) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	return SB_OK;
}

/* Where a page of the image is, and how to read it. */
static struct sb_page find_page(const struct sb_image_view *view,
				uint32_t index, enum sb_reading *reading)
{
	if (view->place == SB_IMAGE_PLACE_SWAPPED) {
		return sb_progress_place(&view->progress, view->pages,
					 view->image, index, reading);
	}
	struct sb_page primary = sb_pages_primary(view->pages, index);
	if (view->place == SB_IMAGE_PLACE_UPGRADE) {
		struct sb_page page =
			sb_pages_upgrade(view->pages, SB_IMAGE_NEW, index);
		sb_page_limit_to(&page, &primary);
		*reading = SB_READING_UNSTABLE;
		return page;
	}
	*reading = view->reading;
	return primary;
}

enum sb_error sb_image_view_read(const struct sb_image_view *view,
				 const struct sb_flash *devices,
				 uint32_t offset, uint8_t *buf, uint32_t len)
{
	enum sb_error error = check_range(view, offset, len);
	if (error != SB_OK) {
		return error;
	}
	uint32_t page_size = sb_pages_page_size(view->pages);
	uint32_t done = 0;
	while (done < len) {
		uint32_t at = offset + done;
		enum sb_reading reading;
		struct sb_page page = find_page(view, at / page_size, &reading);
		uint32_t within = at % page_size;
		uint32_t left_in_page = sb_page_len(&page) - within;
		uint32_t left = len - done;
		uint32_t piece = left_in_page < left ? left_in_page : left;
		error = sb_reading_read(reading,
					&devices[sb_page_device(&page)],
					sb_page_offset(&page) + within,
					&buf[done], piece);
		if (error != SB_OK) {
			return error == SB_ERROR_ECC ?
				       SB_ERROR_NOT_AUTHENTICATED :
				       error;
		}
		done += piece;
	}
	return SB_OK;
}

enum sb_error sb_image_view_hash(const struct sb_image_view *view,
				 const struct sb_flash *devices,
				 uint32_t offset, uint32_t len,
				 struct sb_digest_hasher *hasher,
				 const struct sb_buffer *buffer)
{
	enum sb_error error = check_range(view, offset, len);
	if (error != SB_OK) {
		return error;
	}
	uint8_t *buf = sb_buffer_data(buffer);
	uint32_t done = 0;
	while (done < len) {
		size_t piece = sb_piece_size(sb_buffer_len(buffer), len - done);
		error = sb_image_view_read(view, devices, offset + done, buf,
					   (uint32_t)piece);
		if (error != SB_OK) {
			return error;
		}
		error = sb_digest_hasher_update(hasher, buf, piece);
		if (error != SB_OK) {
			return error;
		}
		done += (uint32_t)piece;
	}
	return SB_OK;
}

/* Check one page of one of the images. */
static enum sb_error check_page(const struct sb_flash *devices,
				const struct sb_table *table,
				const struct sb_progress *progress,
				enum sb_image image, uint32_t index,
				const struct sb_buffer *buffer)
{
	const struct sb_pages *pages = sb_table_pages(table);
	uint8_t expected[SB_PAGE_HASH_SIZE];
	enum sb_error error =
		image == SB_IMAGE_OLD ?
			sb_table_old_hash(table, devices, index, expected) :
			sb_table_new_hash(table, devices, index, expected);
	if (error != SB_OK) {
		return error;
	}
	enum sb_reading reading;
	struct sb_page page =
		sb_progress_place(progress, pages, image, index, &reading);
	struct sb_contents contents;
	error = sb_pages_contents(pages, devices, &page, reading,
				  sb_buffer_data(buffer),
				  sb_buffer_len(buffer), &contents);
	if (error != SB_OK) {
		return error == SB_ERROR_ECC ? SB_ERROR_PAGE_MISMATCH : error;
	}
	if (!sb_page_hash_equals(sb_contents_hash(&contents), expected)) {
		return SB_ERROR_PAGE_MISMATCH;
	}
	return SB_OK;
}

enum sb_error sb_check_pages(const struct sb_flash *devices,
			     const struct sb_table *table,
			     const struct sb_progress *progress,
			     const struct sb_buffer *buffer)
{
	for (uint32_t i = 0; i < sb_table_count(table); i++) {
		enum sb_error error = check_page(devices, table, progress,
						 SB_IMAGE_OLD, i, buffer);
		if (error == SB_OK) {
			error = check_page(devices, table, progress,
					   SB_IMAGE_NEW, i, buffer);
		}
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

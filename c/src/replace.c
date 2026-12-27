/* SPDX-License-Identifier: Apache-2.0 */

#include "replace.h"

#include "buffer.h"
#include "operations.h"
#include "swap.h"

/* Where a page of the new image is copied from, and where to. */
static void find_copy(const struct sb_pages *pages, uint32_t index,
		      struct sb_page *source, struct sb_page *dest)
{
	sb_operations_places(pages, SB_DIRECTION_INSTALL, SB_IMAGE_NEW, index,
			     source, dest);
}

enum sb_error sb_replace_check(const struct sb_flash *devices,
			       const struct sb_pages *pages, uint32_t count,
			       const struct sb_buffer *buffer)
{
	for (uint32_t i = 0; i < count; i++) {
		struct sb_page source;
		struct sb_page dest;
		find_copy(pages, i, &source, &dest);
		uint8_t hash[SB_PAGE_HASH_SIZE];
		bool readable;
		enum sb_error error = sb_swap_hash_unstable(
			devices, pages, &source, buffer, hash, &readable);
		if (error != SB_OK) {
			return error;
		}
		if (!readable) {
			return SB_ERROR_PAGE_MISMATCH;
		}
	}
	return SB_OK;
}

/* Find whether a page of the primary slot reads the same as the new image. */
static enum sb_error is_page_copied(const struct sb_flash *devices,
				    const struct sb_pages *pages,
				    uint32_t index,
				    const struct sb_buffer *buffer,
				    bool *copied)
{
	struct sb_page source;
	struct sb_page dest;
	find_copy(pages, index, &source, &dest);
	*copied = false;
	uint8_t expected[SB_PAGE_HASH_SIZE];
	bool readable;
	enum sb_error error = sb_swap_hash_unstable(
		devices, pages, &source, buffer, expected, &readable);
	if (error != SB_OK || !readable) {
		return error;
	}
	uint8_t found[SB_PAGE_HASH_SIZE];
	error = sb_swap_hash_unstable(devices, pages, &dest, buffer, found,
				      &readable);
	if (error != SB_OK || !readable) {
		return error;
	}
	*copied = sb_page_hash_equals(found, expected);
	return SB_OK;
}

/* The same, for every page. */
static enum sb_error is_copied(const struct sb_flash *devices,
			       const struct sb_pages *pages, uint32_t count,
			       const struct sb_buffer *buffer, bool *copied)
{
	*copied = true;
	for (uint32_t i = 0; i < count && *copied; i++) {
		enum sb_error error =
			is_page_copied(devices, pages, i, buffer, copied);
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

static enum sb_error copy_page(struct sb_flash *devices,
			       const struct sb_pages *pages, uint32_t index,
			       const struct sb_buffer *buffer)
{
	struct sb_page source;
	struct sb_page dest;
	find_copy(pages, index, &source, &dest);
	struct sb_contents contents;
	enum sb_error error = sb_pages_contents(
		pages, devices, &source, SB_READING_UNSTABLE,
		sb_buffer_data(buffer), sb_buffer_len(buffer), &contents);
	if (error != SB_OK) {
		return error;
	}
	error = sb_flash_erase(&devices[sb_page_device(&dest)],
			       sb_page_offset(&dest),
			       sb_pages_page_size(pages));
	if (error != SB_OK) {
		return error;
	}
	return sb_swap_copy_contents(devices, pages, &source, &dest, &contents,
				     buffer);
}

enum sb_error sb_replace_run(struct sb_flash *devices,
			     const struct sb_pages *pages,
			     const struct sb_upgrade *upgrade, uint32_t count,
			     const struct sb_buffer *buffer)
{
	/*
	 * What is there of "finished" may have been interrupted, and have read
	 * as blank in an earlier boot.  That boot then made the copy again, and
	 * may have been reset before the end.  So it only counts if the copy is
	 * there as well.
	 */
	bool begun;
	bool copied = false;
	enum sb_error error = sb_upgrade_has_begun_to_finish(upgrade, devices,
							     buffer, &begun);
	if (error == SB_OK && begun) {
		error = is_copied(devices, pages, count, buffer, &copied);
	}
	if (error != SB_OK || copied) {
		return error;
	}
	error = sb_upgrade_write_replacing(upgrade, devices, buffer);
	for (uint32_t i = 0; error == SB_OK && i < count; i++) {
		error = copy_page(devices, pages, i, buffer);
	}
	if (error == SB_OK) {
		error = is_copied(devices, pages, count, buffer, &copied);
	}
	if (error != SB_OK) {
		return error;
	}
	return copied ? SB_OK : SB_ERROR_PAGE_MISMATCH;
}

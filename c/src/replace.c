/* SPDX-License-Identifier: Apache-2.0 */

#include "replace.h"

#include "buffer.h"
#include "operations.h"
#include "swap.h"

enum sb_error sb_replace_check(const struct sb_flash *devices,
			       const struct sb_pages *pages, uint32_t size,
			       const struct sb_buffer *buffer)
{
	struct sb_copies copies;
	sb_copies_init_of_new(&copies, pages, size);
	for (uint32_t i = sb_copies_first(&copies); i < sb_copies_end(&copies);
	     i++) {
		struct sb_page source;
		struct sb_page dest;
		sb_copies_places(&copies, pages, i, &source, &dest);
		uint8_t hash[SB_PAGE_HASH_SIZE];
		bool readable;
		enum sb_error error = sb_swap_hash_unstable(
			devices, &source, buffer, hash, &readable);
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
				    const struct sb_copies *copies,
				    uint32_t page,
				    const struct sb_buffer *buffer,
				    bool *copied)
{
	struct sb_page source;
	struct sb_page dest;
	sb_copies_places(copies, pages, page, &source, &dest);
	*copied = false;
	uint8_t expected[SB_PAGE_HASH_SIZE];
	bool readable;
	enum sb_error error = sb_swap_hash_unstable(
		devices, &source, buffer, expected, &readable);
	if (error != SB_OK || !readable) {
		return error;
	}
	uint8_t found[SB_PAGE_HASH_SIZE];
	error = sb_swap_hash_unstable(devices, &dest, buffer, found, &readable);
	if (error != SB_OK || !readable) {
		return error;
	}
	*copied = sb_page_hash_equals(found, expected);
	return SB_OK;
}

/* The same, for every page. */
static enum sb_error is_copied(const struct sb_flash *devices,
			       const struct sb_pages *pages,
			       const struct sb_copies *copies,
			       const struct sb_buffer *buffer, bool *copied)
{
	*copied = true;
	for (uint32_t i = sb_copies_first(copies);
	     i < sb_copies_end(copies) && *copied; i++) {
		enum sb_error error = is_page_copied(devices, pages, copies, i,
						     buffer, copied);
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

static enum sb_error copy_page(struct sb_flash *devices,
			       const struct sb_pages *pages,
			       const struct sb_copies *copies, uint32_t page,
			       const struct sb_buffer *buffer)
{
	struct sb_page source;
	struct sb_page dest;
	sb_copies_places(copies, pages, page, &source, &dest);
	struct sb_contents contents;
	enum sb_error error = sb_page_contents(
		&source, devices, SB_READING_UNSTABLE, sb_buffer_data(buffer),
		sb_buffer_len(buffer), &contents);
	if (error != SB_OK) {
		return error;
	}
	return sb_swap_replace_page(devices, pages, &source, &dest, &contents,
				    buffer);
}

enum sb_error sb_replace_run(struct sb_flash *devices,
			     const struct sb_pages *pages,
			     const struct sb_upgrade *upgrade, uint32_t size,
			     const struct sb_buffer *buffer)
{
	struct sb_copies copies;
	sb_copies_init_of_new(&copies, pages, size);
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
		error = is_copied(devices, pages, &copies, buffer, &copied);
	}
	if (error != SB_OK || copied) {
		return error;
	}
	error = sb_upgrade_write_replacing(upgrade, devices, buffer);
	for (uint32_t i = sb_copies_first(&copies);
	     error == SB_OK && i < sb_copies_end(&copies); i++) {
		error = copy_page(devices, pages, &copies, i, buffer);
	}
	if (error == SB_OK) {
		error = is_copied(devices, pages, &copies, buffer, &copied);
	}
	if (error != SB_OK) {
		return error;
	}
	return copied ? SB_OK : SB_ERROR_PAGE_MISMATCH;
}

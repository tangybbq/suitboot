/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/swap.h"

#include "blank.h"
#include "buffer.h"
#include "operations.h"
#include "pages.h"
#include "swap.h"
#include "table.h"
#include "trailer.h"

/*
 * Find what a page holds.  It may be unstable.  If it cannot be read, this
 * sets `readable` to false, and leaves `contents` alone.
 *
 * This is right for the source of every copy, and not only of the first.  If
 * recovery is itself interrupted, it can go back by one copy each time, and
 * leave a row of pages that were interrupted but still read correctly.
 */
static enum sb_error contents_unstable(const struct sb_flash *devices,
				       const struct sb_page *page,
				       const struct sb_buffer *buffer,
				       struct sb_contents *contents,
				       bool *readable)
{
	enum sb_error error = sb_page_contents(
		page, devices, SB_READING_UNSTABLE, sb_buffer_data(buffer),
		sb_buffer_len(buffer), contents);
	*readable = error == SB_OK;
	return error == SB_ERROR_ECC ? SB_OK : error;
}

/*
 * Read what goes in a piece of a copy, which is `done` bytes into the page, and
 * add it to the hash.  What comes after the end of the image is padding.
 */
static enum sb_error read_piece(const struct sb_flash *from,
				const struct sb_page *source, uint32_t done,
				uint8_t *piece, size_t len, uint8_t padding,
				struct sb_hasher *hasher)
{
	uint32_t size = sb_page_len(source);
	size_t used = 0;
	if (done < size) {
		used = sb_piece_size(len, size - done);
		enum sb_error error = sb_flash_read_unstable(
			from, sb_page_offset(source) + done, piece, used);
		if (error != SB_OK) {
			return error == SB_ERROR_ECC ? SB_ERROR_PAGE_MISMATCH :
						       error;
		}
		error = sb_hasher_update(hasher, piece, used);
		if (error != SB_OK) {
			return error;
		}
	}
	while (used < len) {
		piece[used++] = padding;
	}
	return SB_OK;
}

/* Copy the data of a page to its destination, which was just erased. */
static enum sb_error copy_data(struct sb_flash *devices,
			       const struct sb_pages *pages,
			       const struct sb_page *source,
			       const struct sb_page *dest,
			       const struct sb_buffer *buffer,
			       struct sb_hasher *hasher)
{
	struct sb_flash *to = &devices[sb_page_device(dest)];
	uint8_t erased;
	uint32_t end = sb_flash_erased_value(to, &erased) ?
			       sb_round_up(sb_page_len(source),
					   sb_flash_write_size(to)) :
			       sb_pages_page_size(pages);
	uint8_t *piece = sb_buffer_data(buffer);
	uint32_t done = 0;
	while (done < end) {
		size_t len = sb_piece_size(sb_buffer_len(buffer), end - done);
		enum sb_error error = read_piece(
			&devices[sb_page_device(source)], source, done, piece,
			len, sb_blank_value(to), hasher);
		if (error != SB_OK) {
			return error;
		}
		error = sb_flash_write(to, sb_page_offset(dest) + done, piece,
				       len);
		if (error != SB_OK) {
			return error;
		}
		done += (uint32_t)len;
	}
	return SB_OK;
}

enum sb_error sb_swap_replace_page(struct sb_flash *devices,
				   const struct sb_pages *pages,
				   const struct sb_page *source,
				   const struct sb_page *dest,
				   const struct sb_contents *contents,
				   const struct sb_buffer *buffer)
{
	struct sb_flash *flash = &devices[sb_page_device(dest)];
	enum sb_error error = sb_flash_erase(flash, sb_page_offset(dest),
					     sb_pages_page_size(pages));
	if (error != SB_OK) {
		return error;
	}
	if (sb_contents_is_blank_on(contents, flash)) {
		return SB_OK;
	}
	struct sb_hasher hasher;
	uint8_t hash[SB_PAGE_HASH_SIZE];
	error = sb_hasher_init(&hasher);
	if (error != SB_OK) {
		return error;
	}
	error = copy_data(devices, pages, source, dest, buffer, &hasher);
	if (error == SB_OK) {
		error = sb_hasher_finish(&hasher, hash);
	}
	if (error == SB_OK &&
	    !sb_page_hash_equals(hash, sb_contents_hash(contents))) {
		error = SB_ERROR_PAGE_MISMATCH;
	}
	sb_hasher_deinit(&hasher);
	return error;
}

enum sb_error sb_swap_hash_unstable(const struct sb_flash *devices,
				    const struct sb_page *page,
				    const struct sb_buffer *buffer,
				    uint8_t hash[SB_PAGE_HASH_SIZE],
				    bool *readable)
{
	struct sb_contents contents;
	enum sb_error error = contents_unstable(devices, page, buffer,
						&contents, readable);
	if (error == SB_OK && *readable) {
		const uint8_t *found = sb_contents_hash(&contents);
		for (size_t i = 0; i < SB_PAGE_HASH_SIZE; i++) {
			hash[i] = found[i];
		}
	}
	return error;
}

/* Copy a page, if the source has what it should. */
static enum sb_error copy(struct sb_flash *devices,
			  const struct sb_pages *pages,
			  const struct sb_page *source,
			  const struct sb_page *dest,
			  const uint8_t expected[SB_PAGE_HASH_SIZE],
			  const struct sb_buffer *buffer)
{
	/*
	 * The destination may be the only other copy of something, so do not
	 * touch it before this is known to be good.
	 */
	struct sb_contents contents;
	bool readable;
	enum sb_error error = contents_unstable(devices, source, buffer,
						&contents, &readable);
	if (error != SB_OK) {
		return error;
	}
	if (!readable ||
	    !sb_page_hash_equals(sb_contents_hash(&contents), expected)) {
		return SB_ERROR_PAGE_MISMATCH;
	}
	return sb_swap_replace_page(devices, pages, source, dest, &contents,
				    buffer);
}

/*
 * Copy the end of a longer old image to the primary slot again, all of it.
 *
 * The new image may have written there.  A page that looks right may not be
 * stable, and nothing would show that, so this does not look.  It is not
 * evidence of how far a swap got either.
 */
static enum sb_error repair(struct sb_flash *devices,
			    const struct sb_table *table,
			    const struct sb_buffer *buffer)
{
	const struct sb_pages *pages = sb_table_pages(table);
	struct sb_copies copies;
	sb_copies_init_to_repair(&copies, pages, sb_table_sizes(table));
	for (uint32_t i = sb_copies_first(&copies); i < sb_copies_end(&copies);
	     i++) {
		struct sb_page source;
		struct sb_page dest;
		sb_copies_places(&copies, pages, i, &source, &dest);
		uint8_t contents[SB_PAGE_HASH_SIZE];
		enum sb_error error =
			sb_table_hash(table, devices, sb_copies_image(&copies),
				      i, contents);
		if (error == SB_OK) {
			error = copy(devices, pages, &source, &dest, contents,
				     buffer);
		}
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

/*
 * Find whether a copy had started, as its destination no longer has its old
 * contents.  What cannot be read does not either.
 */
static enum sb_error has_begun(const struct sb_flash *devices,
			       const struct sb_operation *operation,
			       const struct sb_buffer *buffer, bool *begun)
{
	uint8_t found[SB_PAGE_HASH_SIZE];
	bool readable;
	enum sb_error error =
		sb_swap_hash_unstable(devices, sb_operation_replaced(operation),
				      buffer, found, &readable);
	if (error != SB_OK) {
		return error;
	}
	*begun = !readable ||
		 !sb_page_hash_equals(found, sb_operation_before(operation));
	return SB_OK;
}

/* Find the last copy that had started, if there is one. */
static enum sb_error find_last_begun(struct sb_swap *swap,
				     const struct sb_flash *devices,
				     struct sb_operations *operations,
				     const struct sb_buffer *buffer)
{
	struct sb_operation next = swap->first;
	bool has_next = swap->has_first;
	while (has_next) {
		bool begun;
		enum sb_error error = has_begun(devices, &next, buffer, &begun);
		if (error != SB_OK) {
			return error;
		}
		if (begun) {
			swap->first = next;
			swap->rest = *operations;
		}
		error = sb_operations_next(operations, devices, &next,
					   &has_next);
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

enum sb_error sb_swap_init_whole(struct sb_swap *swap,
				 const struct sb_flash *devices,
				 const struct sb_table *table,
				 enum sb_direction direction)
{
	swap->table = table;
	swap->direction = direction;
	sb_operations_init(&swap->rest, table, direction);
	enum sb_error error = sb_operations_next(
		&swap->rest, devices, &swap->first, &swap->has_first);
	if (error != SB_OK) {
		sb_swap_deinit(swap);
	}
	return error;
}

enum sb_error sb_swap_find(struct sb_swap *swap,
			   const struct sb_flash *devices,
			   const struct sb_table *table,
			   enum sb_direction direction,
			   const struct sb_buffer *buffer)
{
	enum sb_error error =
		sb_swap_init_whole(swap, devices, table, direction);
	if (error != SB_OK) {
		return error;
	}
	struct sb_operations operations = swap->rest;
	error = find_last_begun(swap, devices, &operations, buffer);
	sb_operations_deinit(&operations);
	if (error != SB_OK) {
		sb_swap_deinit(swap);
	}
	return error;
}

void sb_swap_deinit(struct sb_swap *swap)
{
	sb_operations_deinit(&swap->rest);
	swap->table = NULL;
}

enum sb_error sb_swap_has_started(const struct sb_flash *devices,
				  const struct sb_table *table,
				  const struct sb_buffer *buffer, bool *started)
{
	struct sb_operations operations;
	sb_operations_init(&operations, table, SB_DIRECTION_INSTALL);
	struct sb_operation next;
	bool has_next;
	*started = false;
	enum sb_error error =
		sb_operations_next(&operations, devices, &next, &has_next);
	while (error == SB_OK && has_next && !*started) {
		error = has_begun(devices, &next, buffer, started);
		if (error == SB_OK && !*started) {
			error = sb_operations_next(&operations, devices, &next,
						   &has_next);
		}
	}
	sb_operations_deinit(&operations);
	return error;
}

struct sb_progress sb_swap_progress(const struct sb_swap *swap)
{
	struct sb_progress progress;
	sb_progress_init(&progress, swap->table, swap->direction,
			 swap->has_first ? &swap->first : NULL);
	return progress;
}

void sb_swap_image(const struct sb_swap *swap, struct sb_image_view *image)
{
	struct sb_progress progress = sb_swap_progress(swap);
	sb_image_view_init_swapped(image, sb_table_pages(swap->table),
				   sb_direction_target(swap->direction),
				   &progress);
}

const struct sb_table *sb_swap_table(const struct sb_swap *swap)
{
	return swap->table;
}

enum sb_error sb_swap_run(struct sb_swap *swap, struct sb_flash *devices,
			  const struct sb_buffer *buffer)
{
	const struct sb_table *table = swap->table;
	struct sb_operation next = swap->first;
	bool has_next = swap->has_first;
	while (has_next) {
		enum sb_error error =
			copy(devices, sb_table_pages(table),
			     sb_operation_source(&next),
			     sb_operation_dest(&next),
			     sb_operation_contents(&next), buffer);
		if (error == SB_OK) {
			error = sb_operations_next(&swap->rest, devices, &next,
						   &has_next);
		}
		if (error != SB_OK) {
			return error;
		}
	}
	return swap->direction == SB_DIRECTION_REVERT ?
		       repair(devices, table, buffer) :
		       SB_OK;
}

enum sb_error sb_swap(struct sb_flash *devices, const struct sb_table *table,
		      enum sb_direction direction, struct sb_buffer *buffer)
{
	struct sb_swap swap;
	enum sb_error error =
		sb_swap_find(&swap, devices, table, direction, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = sb_swap_run(&swap, devices, buffer);
	sb_swap_deinit(&swap);
	return error;
}

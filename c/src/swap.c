/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/swap.h"

#include "buffer.h"
#include "operations.h"
#include "pages.h"
#include "swap.h"
#include "table.h"

/*
 * Find what a page holds.  It may be unstable.  If it cannot be read, this
 * sets `readable` to false, and leaves `contents` alone.
 *
 * This is right for the source of every copy, and not only of the first.  If
 * recovery is itself interrupted, it can go back by one copy each time, and
 * leave a row of pages that were interrupted but still read correctly.
 */
static enum sb_error contents_unstable(const struct sb_flash *devices,
				       const struct sb_pages *pages,
				       const struct sb_page *page,
				       const struct sb_buffer *buffer,
				       struct sb_contents *contents,
				       bool *readable)
{
	enum sb_error error = sb_pages_contents(
		pages, devices, page, SB_READING_UNSTABLE,
		sb_buffer_data(buffer), sb_buffer_len(buffer), contents);
	*readable = error == SB_OK;
	return error == SB_ERROR_ECC ? SB_OK : error;
}

/* Copy the data of a page to its destination, which was just erased. */
static enum sb_error copy_data(struct sb_flash *devices,
			       const struct sb_pages *pages,
			       const struct sb_page *source,
			       const struct sb_page *dest,
			       const struct sb_buffer *buffer,
			       struct sb_hasher *hasher)
{
	const struct sb_flash *from = &devices[sb_page_device(source)];
	struct sb_flash *to = &devices[sb_page_device(dest)];
	uint32_t write_size = sb_flash_write_size(to);
	uint8_t *buf = sb_buffer_data(buffer);
	uint32_t done = 0;
	while (done < sb_page_len(source)) {
		size_t len = sb_piece_size(sb_buffer_len(buffer),
					   sb_page_len(source) - done);
		enum sb_error error = sb_flash_read_unstable(
			from, sb_page_offset(source) + done, buf, len);
		if (error != SB_OK) {
			return error == SB_ERROR_ECC ? SB_ERROR_PAGE_MISMATCH :
						       error;
		}
		error = sb_hasher_update(hasher, buf, len);
		if (error != SB_OK) {
			return error;
		}
		/*
		 * Only the last piece can end within a write unit.  The buffer
		 * is a multiple of the write size, so there is room to pad it.
		 */
		size_t padded = len;
		while (padded % write_size != 0) {
			buf[padded++] = sb_pages_fill(pages);
		}
		error = sb_flash_write(to, sb_page_offset(dest) + done, buf,
				       padded);
		if (error != SB_OK) {
			return error;
		}
		done += (uint32_t)len;
	}
	return SB_OK;
}

enum sb_error sb_swap_copy_contents(struct sb_flash *devices,
				    const struct sb_pages *pages,
				    const struct sb_page *source,
				    const struct sb_page *dest,
				    const struct sb_contents *contents,
				    const struct sb_buffer *buffer)
{
	if (sb_contents_is_blank_on(contents,
				    &devices[sb_page_device(dest)])) {
		return SB_OK;
	}
	struct sb_hasher hasher;
	uint8_t hash[SB_PAGE_HASH_SIZE];
	enum sb_error error = sb_hasher_init(&hasher);
	if (error != SB_OK) {
		return error;
	}
	error = copy_data(devices, pages, source, dest, buffer, &hasher);
	if (error == SB_OK) {
		error = sb_pages_finish(pages, &hasher, source, hash);
	}
	if (error == SB_OK &&
	    !sb_page_hash_equals(hash, sb_contents_hash(contents))) {
		error = SB_ERROR_PAGE_MISMATCH;
	}
	sb_hasher_deinit(&hasher);
	return error;
}

enum sb_error sb_swap_hash_unstable(const struct sb_flash *devices,
				    const struct sb_pages *pages,
				    const struct sb_page *page,
				    const struct sb_buffer *buffer,
				    uint8_t hash[SB_PAGE_HASH_SIZE],
				    bool *readable)
{
	struct sb_contents contents;
	enum sb_error error = contents_unstable(devices, pages, page, buffer,
						&contents, readable);
	if (error == SB_OK && *readable) {
		const uint8_t *found = sb_contents_hash(&contents);
		for (size_t i = 0; i < SB_PAGE_HASH_SIZE; i++) {
			hash[i] = found[i];
		}
	}
	return error;
}

/* Whether a page that was read has this hash. */
static bool holds(const struct sb_contents *contents, bool readable,
		  const uint8_t *hash)
{
	return readable &&
	       sb_page_hash_equals(sb_contents_hash(contents), hash);
}

/* Copy a page, if the source is good. */
static enum sb_error copy(struct sb_flash *devices,
			  const struct sb_pages *pages,
			  const struct sb_operation *operation,
			  const struct sb_buffer *buffer)
{
	/*
	 * The destination may be the only other copy of something, so do not
	 * touch it before this is known to be good.
	 */
	struct sb_contents contents;
	bool readable;
	enum sb_error error = contents_unstable(devices, pages,
						sb_operation_source(operation),
						buffer, &contents, &readable);
	if (error != SB_OK) {
		return error;
	}
	if (!holds(&contents, readable, sb_operation_contents(operation))) {
		return SB_ERROR_PAGE_MISMATCH;
	}

	const struct sb_page *dest = sb_operation_dest(operation);
	error = sb_flash_erase(&devices[sb_page_device(dest)],
			       sb_page_offset(dest),
			       sb_pages_page_size(pages));
	if (error != SB_OK) {
		return error;
	}
	return sb_swap_copy_contents(devices, pages,
				     sb_operation_source(operation), dest,
				     &contents, buffer);
}

/*
 * Find the last copy that looks complete, before the first that does not.  It
 * may be only partly complete, unless the one after it had started.
 */
static enum sb_error find_copies(struct sb_swap *swap,
				 const struct sb_flash *devices,
				 const struct sb_buffer *buffer)
{
	const struct sb_pages *pages = sb_table_pages(swap->table);
	struct sb_operation *next = &swap->next;
	swap->redo = false;
	enum sb_error error = sb_operations_next(&swap->operations, devices,
						 next, &swap->has_next);
	while (error == SB_OK && swap->has_next) {
		struct sb_contents found;
		bool readable;
		error = contents_unstable(devices, pages,
					  sb_operation_dest(next), buffer,
					  &found, &readable);
		if (error != SB_OK) {
			return error;
		}
		if (!holds(&found, readable, sb_operation_contents(next))) {
			bool started = !holds(&found, readable,
					      sb_operation_before(next));
			swap->redo = swap->redo && !started;
			return SB_OK;
		}
		swap->redo = true;
		swap->last = *next;
		error = sb_operations_next(&swap->operations, devices, next,
					   &swap->has_next);
	}
	return error;
}

enum sb_error sb_swap_find(struct sb_swap *swap,
			   const struct sb_flash *devices,
			   const struct sb_table *table,
			   enum sb_direction direction,
			   const struct sb_buffer *buffer)
{
	swap->table = table;
	swap->direction = direction;
	sb_operations_init(&swap->operations, table, direction);
	enum sb_error error = find_copies(swap, devices, buffer);
	if (error != SB_OK) {
		sb_operations_deinit(&swap->operations);
	}
	return error;
}

void sb_swap_deinit(struct sb_swap *swap)
{
	sb_operations_deinit(&swap->operations);
	swap->table = NULL;
}

enum sb_error sb_swap_has_started(const struct sb_flash *devices,
				  const struct sb_table *table,
				  const struct sb_buffer *buffer, bool *started)
{
	struct sb_operations operations;
	sb_operations_init(&operations, table, SB_DIRECTION_INSTALL);
	struct sb_operation first;
	bool has_first;
	enum sb_error error =
		sb_operations_next(&operations, devices, &first, &has_first);
	sb_operations_deinit(&operations);
	if (error != SB_OK) {
		return error;
	}
	if (!has_first) {
		/* Nothing is to change, so it makes no difference. */
		*started = false;
		return SB_OK;
	}
	struct sb_contents found;
	bool readable;
	error = contents_unstable(devices, sb_table_pages(table),
				  sb_operation_dest(&first), buffer, &found,
				  &readable);
	if (error != SB_OK) {
		return error;
	}
	*started = !holds(&found, readable, sb_operation_before(&first));
	return SB_OK;
}

struct sb_progress sb_swap_progress(const struct sb_swap *swap)
{
	const struct sb_operation *first = NULL;
	if (swap->redo) {
		first = &swap->last;
	} else if (swap->has_next) {
		first = &swap->next;
	}
	struct sb_progress progress;
	sb_progress_init(&progress, swap->table, swap->direction, first);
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
	const struct sb_pages *pages = sb_table_pages(swap->table);
	enum sb_error error = SB_OK;
	if (swap->redo) {
		error = copy(devices, pages, &swap->last, buffer);
	}
	while (error == SB_OK && swap->has_next) {
		error = copy(devices, pages, &swap->next, buffer);
		if (error == SB_OK) {
			error = sb_operations_next(&swap->operations, devices,
						   &swap->next,
						   &swap->has_next);
		}
	}
	return error;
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

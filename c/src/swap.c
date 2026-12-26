/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/swap.h"

#include "blank.h"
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

/*
 * Copy what a page was found to hold to another, which was erased.  This fails
 * with SB_ERROR_PAGE_MISMATCH if it now reads differently.
 */
static enum sb_error copy_contents(struct sb_flash *devices,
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

enum sb_error sb_save_last_page(struct sb_flash *devices,
				const struct sb_pages *pages, uint32_t count,
				const struct sb_buffer *buffer)
{
	struct sb_page source;
	struct sb_page dest;
	sb_operations_first_copy(pages, count, &source, &dest);
	struct sb_contents contents;
	enum sb_error error = sb_pages_contents(
		pages, devices, &source, SB_READING_STABLE,
		sb_buffer_data(buffer), sb_buffer_len(buffer), &contents);
	if (error != SB_OK) {
		return error;
	}
	struct sb_flash *flash = &devices[sb_page_device(&dest)];
	uint32_t offset = sb_page_offset(&dest);
	error = sb_pages_is_shared(pages, &dest) ?
			sb_blank_check(flash, offset, sb_page_len(&dest),
				       buffer) :
			sb_flash_erase(flash, offset,
				       sb_pages_page_size(pages));
	if (error != SB_OK) {
		return error;
	}
	return copy_contents(devices, pages, &source, &dest, &contents, buffer);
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
	return copy_contents(devices, pages, sb_operation_source(operation),
			     dest, &contents, buffer);
}

/* How far a swap got, and so what to do first. */
struct progress {
	/* Whether to do the last copy that looks complete again. */
	bool redo;
	struct sb_operation last;
	/* The one after it, if there is one. */
	bool has_next;
	struct sb_operation next;
};

/*
 * Find the last copy that looks complete, before the first that does not.  It
 * may be only partly complete, unless the one after it had started.
 */
static enum sb_error find_progress(const struct sb_flash *devices,
				   const struct sb_pages *pages,
				   struct sb_operations *operations,
				   const struct sb_buffer *buffer,
				   struct progress *progress)
{
	struct sb_operation *next = &progress->next;
	progress->redo = false;
	enum sb_error error = sb_operations_next(operations, devices, next,
						 &progress->has_next);
	while (error == SB_OK && progress->has_next) {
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
			progress->redo = progress->redo && !started;
			return SB_OK;
		}
		progress->redo = true;
		progress->last = *next;
		error = sb_operations_next(operations, devices, next,
					   &progress->has_next);
	}
	return error;
}

static enum sb_error run(struct sb_flash *devices,
			 const struct sb_pages *pages,
			 struct sb_operations *operations,
			 const struct sb_buffer *buffer)
{
	struct progress progress;
	enum sb_error error = find_progress(devices, pages, operations, buffer,
					    &progress);
	if (error == SB_OK && progress.redo) {
		error = copy(devices, pages, &progress.last, buffer);
	}
	while (error == SB_OK && progress.has_next) {
		error = copy(devices, pages, &progress.next, buffer);
		if (error == SB_OK) {
			error = sb_operations_next(operations, devices,
						   &progress.next,
						   &progress.has_next);
		}
	}
	return error;
}

enum sb_error sb_swap(struct sb_flash *devices, const struct sb_table *table,
		      enum sb_direction direction, struct sb_buffer *buffer)
{
	struct sb_operations operations;
	sb_operations_init(&operations, table, direction);
	enum sb_error error =
		run(devices, sb_table_pages(table), &operations, buffer);
	sb_operations_deinit(&operations);
	return error;
}

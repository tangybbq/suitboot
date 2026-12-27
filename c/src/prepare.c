/* SPDX-License-Identifier: Apache-2.0 */

#include "prepare.h"

#include "blank.h"
#include "buffer.h"
#include "operations.h"
#include "swap.h"

/*
 * The two images may be unstable, though they are as they were.  On paged
 * flash, "started" can be lost after the first page to change was interrupted.
 * If that page still reads as it did, this starts again.
 */
#define IMAGES SB_READING_UNSTABLE

/* What cannot be read, or should be blank, is not what it has to be. */
static enum sb_error as_mismatch(enum sb_error error)
{
	return error == SB_ERROR_ECC || error == SB_ERROR_NOT_ERASED ?
		       SB_ERROR_PAGE_MISMATCH :
		       error;
}

/*
 * The error for the result of a write next to the marks.  Each boot repeats the
 * last one, and the device may not allow that any more.  To try yet again could
 * go on for ever, so this counts as something that is wrong.
 */
static enum sb_error cannot_repeat(enum sb_error error)
{
	return error == SB_OK || error == SB_ERROR_POWER_LOSS ?
		       error :
		       SB_ERROR_PAGE_MISMATCH;
}

/*
 * Find the start of the last piece that has anything in it, from `start` to
 * `end`.  If there is none, this sets `found` to false, and leaves `last`
 * alone.
 */
static enum sb_error find_last_piece(const struct sb_flash *flash,
				     uint32_t start, uint32_t end,
				     const struct sb_buffer *buffer,
				     uint32_t *last, bool *found)
{
	*found = false;
	uint32_t at = start;
	while (at < end) {
		uint32_t len = (uint32_t)sb_piece_size(
			sb_buffer_piece_size(buffer), end - at);
		bool blank;
		enum sb_error error =
			sb_blank_is_blank(flash, at, len, buffer, &blank);
		if (error != SB_OK) {
			return error;
		}
		if (!blank) {
			*last = at;
			*found = true;
		}
		at += len;
	}
	return SB_OK;
}

/* Find how far it got, in the space that is shared with the marks. */
static enum sb_error look(struct sb_preparation *preparation,
			  const struct sb_flash *devices,
			  const struct sb_upgrade *upgrade,
			  const struct sb_buffer *buffer)
{
	const struct sb_page *dest = &preparation->dest;
	const struct sb_flash *flash = &devices[sb_page_device(dest)];
	uint32_t table = sb_table_place_offset(&preparation->place);
	uint32_t end = sb_table_place_end(&preparation->place);
	uint32_t space_end = sb_table_place_space_end(&preparation->place);
	enum sb_error error =
		sb_blank_check(flash, end, space_end - end, buffer);
	if (error != SB_OK) {
		return error;
	}
	bool begun;
	error = sb_upgrade_has_begun(upgrade, devices, SB_MARK_STARTED, buffer,
				     &begun);
	if (error != SB_OK) {
		return error;
	}
	if (begun) {
		preparation->is_copied = true;
		preparation->table_from = end;
		return SB_OK;
	}
	bool found;
	error = find_last_piece(flash, table, end, buffer,
				&preparation->table_from, &found);
	if (error != SB_OK) {
		return error;
	}
	if (found) {
		preparation->is_copied = true;
		return SB_OK;
	}
	if (!sb_pages_is_shared(preparation->pages, dest)) {
		return SB_OK;
	}
	uint32_t start = sb_page_offset(dest);
	return find_last_piece(flash, start, start + sb_page_len(dest), buffer,
			       &preparation->copy_from, &found);
}

/*
 * Read what goes in the piece of a copy in shared space at `at`, into the start
 * of the buffer.  This gives its length.
 */
static enum sb_error read_piece(const struct sb_preparation *preparation,
				const struct sb_flash *devices, uint32_t at,
				const struct sb_buffer *buffer, uint32_t *len)
{
	const struct sb_page *source = &preparation->source;
	uint32_t done = at - sb_page_offset(&preparation->dest);
	*len = (uint32_t)sb_piece_size(sb_buffer_piece_size(buffer),
				       sb_page_len(&preparation->dest) - done);
	return sb_reading_read(IMAGES, &devices[sb_page_device(source)],
			       sb_page_offset(source) + done,
			       sb_buffer_data(buffer), *len);
}

/* Check that a copy that is complete has what it should. */
static enum sb_error check_whole_copy(const struct sb_preparation *preparation,
				      const struct sb_flash *devices,
				      const struct sb_buffer *buffer)
{
	const struct sb_pages *pages = preparation->pages;
	struct sb_contents source;
	enum sb_error error = sb_pages_contents(
		pages, devices, &preparation->source, IMAGES,
		sb_buffer_data(buffer), sb_buffer_len(buffer), &source);
	if (error != SB_OK) {
		return error;
	}
	struct sb_contents copy;
	error = sb_pages_contents(pages, devices, &preparation->dest,
				  SB_READING_STABLE, sb_buffer_data(buffer),
				  sb_buffer_len(buffer), &copy);
	if (error != SB_OK) {
		return error;
	}
	return sb_page_hash_equals(sb_contents_hash(&copy),
				   sb_contents_hash(&source)) ?
		       SB_OK :
		       SB_ERROR_PAGE_MISMATCH;
}

/* Check what is there of the copy, other than the piece to write again. */
static enum sb_error check_copy(const struct sb_preparation *preparation,
				const struct sb_flash *devices,
				const struct sb_buffer *buffer)
{
	const struct sb_page *dest = &preparation->dest;
	if (preparation->is_copied) {
		return check_whole_copy(preparation, devices, buffer);
	}
	if (!sb_pages_is_shared(preparation->pages, dest)) {
		/* Whatever it has is replaced. */
		return SB_OK;
	}
	const struct sb_flash *flash = &devices[sb_page_device(dest)];
	const uint8_t *piece = sb_buffer_data(buffer);
	uint32_t at = sb_page_offset(dest);
	uint32_t end = at + sb_page_len(dest);
	while (at < end) {
		uint32_t len;
		enum sb_error error =
			read_piece(preparation, devices, at, buffer, &len);
		if (error != SB_OK) {
			return error;
		}
		if (at < preparation->copy_from) {
			error = sb_table_compare(flash, at, piece, len);
		} else if (at == preparation->copy_from &&
			   sb_blank_is_value(flash, piece, len)) {
			/* This would not have been written. */
			error = sb_blank_check(flash, at, len, buffer);
		}
		if (error != SB_OK) {
			return error;
		}
		at += len;
	}
	return SB_OK;
}

/* Everything in sb_preparation_find(), once it is known where things go. */
static enum sb_error check(struct sb_preparation *preparation,
			   const struct sb_flash *devices,
			   const struct sb_upgrade *upgrade,
			   const struct sb_buffer *buffer)
{
	const struct sb_table_place *place = &preparation->place;
	enum sb_error error = SB_OK;
	if (!sb_table_place_has_own_pages(place)) {
		error = look(preparation, devices, upgrade, buffer);
		if (error == SB_OK) {
			error = check_copy(preparation, devices, buffer);
		}
	}
	if (error == SB_OK) {
		error = sb_table_hash_all(devices, preparation->pages,
					  preparation->count, IMAGES, buffer,
					  preparation->hash);
	}
	if (error != SB_OK) {
		return error;
	}
	return sb_table_place_check_until(place, devices, preparation->pages,
					  preparation->hash,
					  preparation->table_from,
					  sb_buffer_piece_size(buffer), IMAGES,
					  buffer);
}

enum sb_error sb_preparation_find(struct sb_preparation *preparation,
				  const struct sb_flash *devices,
				  const struct sb_layout *layout,
				  const struct sb_pages *pages,
				  const struct sb_upgrade *upgrade,
				  uint32_t count,
				  const struct sb_buffer *buffer)
{
	/* This would not be copied, and the page would not match its hash. */
	struct sb_page rest = sb_pages_rest_of_last(pages, count);
	enum sb_error error = sb_blank_check(&devices[sb_page_device(&rest)],
					     sb_page_offset(&rest),
					     sb_page_len(&rest), buffer);
	if (error != SB_OK) {
		return as_mismatch(error);
	}

	struct sb_trailers trailers;
	error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	sb_table_place_init(&preparation->place, layout, &trailers, count);
	sb_trailers_deinit(&trailers);
	preparation->pages = pages;
	preparation->count = count;
	sb_operations_first_copy(pages, count, &preparation->source,
				 &preparation->dest);
	preparation->is_copied = false;
	preparation->copy_from = sb_page_offset(&preparation->dest);
	preparation->table_from = sb_table_place_offset(&preparation->place);
	error = check(preparation, devices, upgrade, buffer);
	if (error != SB_OK) {
		sb_preparation_deinit(preparation);
	}
	return as_mismatch(error);
}

void sb_preparation_deinit(struct sb_preparation *preparation)
{
	preparation->pages = NULL;
}

bool sb_preparation_can_be_replaced(const struct sb_preparation *preparation)
{
	return sb_table_place_has_own_pages(&preparation->place);
}

/* Copy the last page of the old image to a page of its own. */
static enum sb_error replace_copy(const struct sb_preparation *preparation,
				  struct sb_flash *devices,
				  const struct sb_buffer *buffer)
{
	const struct sb_pages *pages = preparation->pages;
	const struct sb_page *dest = &preparation->dest;
	struct sb_contents contents;
	enum sb_error error = sb_pages_contents(
		pages, devices, &preparation->source, IMAGES,
		sb_buffer_data(buffer), sb_buffer_len(buffer), &contents);
	if (error != SB_OK) {
		return error;
	}
	error = sb_flash_erase(&devices[sb_page_device(dest)],
			       sb_page_offset(dest),
			       sb_pages_page_size(pages));
	if (error != SB_OK) {
		return error;
	}
	return sb_swap_copy_contents(devices, pages, &preparation->source, dest,
				     &contents, buffer);
}

static enum sb_error write_copy(const struct sb_preparation *preparation,
				struct sb_flash *devices,
				const struct sb_buffer *buffer)
{
	const struct sb_page *dest = &preparation->dest;
	if (preparation->is_copied) {
		return SB_OK;
	}
	if (!sb_pages_is_shared(preparation->pages, dest)) {
		return replace_copy(preparation, devices, buffer);
	}
	struct sb_flash *flash = &devices[sb_page_device(dest)];
	const uint8_t *piece = sb_buffer_data(buffer);
	uint32_t at = preparation->copy_from;
	uint32_t end = sb_page_offset(dest) + sb_page_len(dest);
	while (at < end) {
		uint32_t len;
		enum sb_error error =
			read_piece(preparation, devices, at, buffer, &len);
		if (error != SB_OK) {
			return error;
		}
		/*
		 * Even with ECC, a blank piece is left out.  Nothing would show
		 * whether it had been written.
		 */
		if (!sb_blank_is_value(flash, piece, len)) {
			error = cannot_repeat(
				sb_flash_write(flash, at, piece, len));
			if (error != SB_OK) {
				return error;
			}
		}
		at += len;
	}
	return SB_OK;
}

static enum sb_error write_table(const struct sb_preparation *preparation,
				 struct sb_flash *devices,
				 const struct sb_buffer *buffer)
{
	const struct sb_table_place *place = &preparation->place;
	struct sb_flash *flash = &devices[sb_page_device(&preparation->dest)];
	uint32_t at = preparation->table_from;
	while (at < sb_table_place_end(place)) {
		size_t len;
		enum sb_error error = sb_table_place_fill(
			place, devices, preparation->pages, preparation->hash,
			at, sb_buffer_piece_size(buffer), IMAGES, buffer, &len);
		if (error != SB_OK) {
			return as_mismatch(error);
		}
		error = sb_flash_write(flash, at, sb_buffer_data(buffer), len);
		if (!sb_table_place_has_own_pages(place)) {
			error = cannot_repeat(error);
		}
		if (error != SB_OK) {
			return error;
		}
		at += (uint32_t)len;
	}
	return SB_OK;
}

/* Check the copy against the table, and then write "started". */
static enum sb_error start(const struct sb_preparation *preparation,
			   struct sb_flash *devices,
			   const struct sb_upgrade *upgrade,
			   const struct sb_table *table,
			   const struct sb_buffer *buffer)
{
	struct sb_contents copy;
	enum sb_error error = sb_pages_contents(
		preparation->pages, devices, &preparation->dest,
		SB_READING_STABLE, sb_buffer_data(buffer),
		sb_buffer_len(buffer), &copy);
	if (error != SB_OK) {
		return as_mismatch(error);
	}
	uint8_t expected[SB_PAGE_HASH_SIZE];
	error = sb_table_old_hash(table, devices, preparation->count - 1,
				  expected);
	if (error != SB_OK) {
		return error;
	}
	if (!sb_page_hash_equals(sb_contents_hash(&copy), expected)) {
		return SB_ERROR_PAGE_MISMATCH;
	}
	return sb_upgrade_write(upgrade, devices, SB_MARK_STARTED, buffer);
}

enum sb_error sb_preparation_run(const struct sb_preparation *preparation,
				 struct sb_flash *devices,
				 const struct sb_layout *layout,
				 const struct sb_upgrade *upgrade,
				 struct sb_buffer *buffer,
				 struct sb_table *table)
{
	enum sb_error error =
		as_mismatch(write_copy(preparation, devices, buffer));
	if (error == SB_OK &&
	    sb_table_place_has_own_pages(&preparation->place)) {
		error = sb_table_place_erase(&preparation->place, devices);
	}
	if (error == SB_OK) {
		error = write_table(preparation, devices, buffer);
	}
	if (error != SB_OK) {
		return error;
	}

	error = sb_table_open(table, devices, layout, buffer);
	if (error != SB_OK) {
		return error == SB_ERROR_INVALID_TABLE ?
			       SB_ERROR_PAGE_MISMATCH :
			       error;
	}
	error = start(preparation, devices, upgrade, table, buffer);
	if (error != SB_OK) {
		sb_table_deinit(table);
	}
	return error;
}

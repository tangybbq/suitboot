/* SPDX-License-Identifier: Apache-2.0 */

#include "prepare.h"

#include "blank.h"
#include "buffer.h"
#include "operations.h"
#include "swap.h"
#include "trailer.h"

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
	const struct sb_slot *slot = sb_pages_upgrade_slot(preparation->pages);
	const struct sb_flash *flash = &devices[sb_slot_device(slot)];
	const struct sb_shared_copy *copy = &preparation->shared;
	uint32_t table = sb_table_place_offset(&preparation->place);
	uint32_t end = sb_table_place_end(&preparation->place);
	uint32_t space_end = sb_table_place_space_end(&preparation->place);
	enum sb_error error =
		sb_blank_check(flash, end, space_end - end, buffer);
	if (error != SB_OK) {
		return error;
	}
	bool found;
	error = sb_upgrade_has_begun(upgrade, devices, SB_MARK_STARTED, buffer,
				     &found);
	if (error == SB_OK && found) {
		preparation->table_from = end;
	} else if (error == SB_OK) {
		error = find_last_piece(flash, table, end, buffer,
					&preparation->table_from, &found);
	}
	if (error != SB_OK) {
		return error;
	}
	if (found) {
		preparation->are_copied = true;
		preparation->copy_from = copy->end;
		return SB_OK;
	}
	if (!preparation->has_shared) {
		return SB_OK;
	}
	return find_last_piece(flash, sb_page_offset(&copy->dest), copy->end,
			       buffer, &preparation->copy_from,
			       &preparation->are_copied);
}

/*
 * Read what goes in the piece of the shared copy at `at`, into the start of the
 * buffer.  The last one is padded to a whole write unit.  This gives its
 * length.
 */
static enum sb_error read_piece(const struct sb_shared_copy *copy,
				const struct sb_flash *devices, uint32_t at,
				const struct sb_buffer *buffer, uint32_t *len)
{
	const struct sb_page *source = &copy->source;
	uint8_t *piece = sb_buffer_data(buffer);
	uint32_t done = at - sb_page_offset(&copy->dest);
	size_t size = sb_piece_size(sb_buffer_piece_size(buffer),
				    copy->end - at);
	size_t used = sb_piece_size(size, sb_page_len(source) - done);
	enum sb_error error = sb_reading_read(
		IMAGES, &devices[sb_page_device(source)],
		sb_page_offset(source) + done, piece, used);
	if (error != SB_OK) {
		return error;
	}
	while (used < size) {
		piece[used++] =
			sb_blank_value(&devices[sb_page_device(&copy->dest)]);
	}
	*len = (uint32_t)size;
	return SB_OK;
}

/*
 * Check that a copy, which is stable, is the same as its source.  This fails
 * with SB_ERROR_PAGE_MISMATCH if not.
 */
static enum sb_error check_same(const struct sb_flash *devices,
				const struct sb_page *source,
				const struct sb_page *copy,
				const struct sb_buffer *buffer)
{
	struct sb_contents expected;
	enum sb_error error = sb_page_contents(source, devices, IMAGES,
					       sb_buffer_data(buffer),
					       sb_buffer_len(buffer),
					       &expected);
	if (error != SB_OK) {
		return error;
	}
	struct sb_contents found;
	error = sb_page_contents(copy, devices, SB_READING_STABLE,
				 sb_buffer_data(buffer), sb_buffer_len(buffer),
				 &found);
	if (error != SB_OK) {
		return error;
	}
	return sb_page_hash_equals(sb_contents_hash(&found),
				   sb_contents_hash(&expected)) ?
		       SB_OK :
		       SB_ERROR_PAGE_MISMATCH;
}

/* The end of the copies that have pages which can be erased. */
static uint32_t own_pages_end(const struct sb_preparation *preparation)
{
	uint32_t end = sb_copies_end(&preparation->copies);
	return preparation->has_shared ? end - 1 : end;
}

/* Check the copies with pages of their own, if they are complete. */
static enum sb_error check_own_pages(const struct sb_preparation *preparation,
				     const struct sb_flash *devices,
				     const struct sb_buffer *buffer)
{
	const struct sb_copies *copies = &preparation->copies;
	if (!preparation->are_copied) {
		/* Whatever they have is replaced. */
		return SB_OK;
	}
	for (uint32_t i = sb_copies_first(copies);
	     i < own_pages_end(preparation); i++) {
		struct sb_page source;
		struct sb_page dest;
		sb_copies_places(copies, preparation->pages, i, &source, &dest);
		enum sb_error error =
			check_same(devices, &source, &dest, buffer);
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

/* Check what is there of the shared copy, but not the piece to write again. */
static enum sb_error check_shared(const struct sb_preparation *preparation,
				  const struct sb_flash *devices,
				  const struct sb_buffer *buffer)
{
	const struct sb_shared_copy *copy = &preparation->shared;
	const struct sb_flash *flash = &devices[sb_page_device(&copy->dest)];
	struct sb_page space;
	if (sb_pages_shared(preparation->pages, &space)) {
		/* The old image can end before the space does. */
		uint32_t end = sb_page_offset(&space) + sb_page_len(&space);
		enum sb_error error = sb_blank_check(flash, copy->end,
						     end - copy->end, buffer);
		if (error != SB_OK) {
			return error;
		}
	}
	if (preparation->copy_from == copy->end) {
		return check_same(devices, &copy->source, &copy->dest, buffer);
	}
	const uint8_t *piece = sb_buffer_data(buffer);
	uint32_t at = sb_page_offset(&copy->dest);
	while (at < copy->end) {
		uint32_t len;
		enum sb_error error =
			read_piece(copy, devices, at, buffer, &len);
		if (error != SB_OK) {
			return error;
		}
		if (at < preparation->copy_from) {
			/* Only the last piece can be padded, so this is not. */
			error = sb_table_compare(flash, at, piece, len);
		} else if (at == preparation->copy_from &&
			   sb_blank_is_left_out(flash, piece, len)) {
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
			error = check_own_pages(preparation, devices, buffer);
		}
		if (error == SB_OK && preparation->has_shared) {
			error = check_shared(preparation, devices, buffer);
		}
	}
	if (error == SB_OK) {
		error = sb_table_hash_all(devices, preparation->pages,
					  &preparation->sizes, IMAGES, buffer,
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

/* Find the last of the copies, if it is in the page that has the trailer. */
static void find_shared(struct sb_preparation *preparation,
			const struct sb_layout *layout)
{
	struct sb_shared_copy *copy = &preparation->shared;
	*copy = (struct sb_shared_copy){ .end = 0 };
	preparation->has_shared = false;
	struct sb_page space;
	if (!sb_pages_shared(preparation->pages, &space)) {
		return;
	}
	struct sb_page source;
	struct sb_page dest;
	sb_copies_places(&preparation->copies, preparation->pages,
			 sb_copies_end(&preparation->copies) - 1, &source,
			 &dest);
	if (sb_page_device(&dest) != sb_page_device(&space) ||
	    sb_page_offset(&dest) != sb_page_offset(&space)) {
		return;
	}
	preparation->has_shared = true;
	copy->source = source;
	copy->dest = dest;
	copy->end = sb_page_offset(&dest) +
		    sb_round_up(sb_page_len(&dest),
				sb_layout_upgrade_write_size(layout));
}

enum sb_error sb_preparation_find(struct sb_preparation *preparation,
				  const struct sb_flash *devices,
				  const struct sb_layout *layout,
				  const struct sb_pages *pages,
				  const struct sb_upgrade *upgrade,
				  const struct sb_sizes *sizes,
				  const struct sb_buffer *buffer)
{
	if (!sb_pages_has_room_for_both(pages, sizes)) {
		return SB_ERROR_PAGE_MISMATCH;
	}
	struct sb_trailers trailers;
	enum sb_error error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	sb_table_place_init(&preparation->place, layout, &trailers, sizes);
	sb_trailers_deinit(&trailers);
	preparation->pages = pages;
	preparation->sizes = *sizes;
	sb_copies_init_in_advance(&preparation->copies, pages, sizes);
	find_shared(preparation, layout);
	preparation->are_copied = false;
	preparation->copy_from = sb_page_offset(&preparation->shared.dest);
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

/* Make the copies that have pages of their own. */
static enum sb_error write_own_pages(const struct sb_preparation *preparation,
				     struct sb_flash *devices,
				     const struct sb_buffer *buffer)
{
	const struct sb_pages *pages = preparation->pages;
	const struct sb_copies *copies = &preparation->copies;
	if (preparation->are_copied) {
		return SB_OK;
	}
	for (uint32_t i = sb_copies_first(copies);
	     i < own_pages_end(preparation); i++) {
		struct sb_page source;
		struct sb_page dest;
		sb_copies_places(copies, pages, i, &source, &dest);
		struct sb_contents contents;
		enum sb_error error = sb_page_contents(
			&source, devices, IMAGES, sb_buffer_data(buffer),
			sb_buffer_len(buffer), &contents);
		if (error == SB_OK) {
			error = sb_swap_replace_page(devices, pages, &source,
						     &dest, &contents, buffer);
		}
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

/* Write what is left of the shared copy. */
static enum sb_error write_shared(const struct sb_preparation *preparation,
				  struct sb_flash *devices,
				  const struct sb_buffer *buffer)
{
	const struct sb_shared_copy *copy = &preparation->shared;
	struct sb_flash *flash = &devices[sb_page_device(&copy->dest)];
	const uint8_t *piece = sb_buffer_data(buffer);
	uint32_t at = preparation->copy_from;
	while (at < copy->end) {
		uint32_t len;
		enum sb_error error =
			read_piece(copy, devices, at, buffer, &len);
		if (error != SB_OK) {
			return error;
		}
		/* Even with ECC, a blank piece can be left out. */
		if (!sb_blank_is_left_out(flash, piece, len)) {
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

static enum sb_error write_copies(const struct sb_preparation *preparation,
				  struct sb_flash *devices,
				  const struct sb_buffer *buffer)
{
	enum sb_error error = write_own_pages(preparation, devices, buffer);
	if (error == SB_OK && preparation->has_shared) {
		error = write_shared(preparation, devices, buffer);
	}
	return error;
}

static enum sb_error write_table(const struct sb_preparation *preparation,
				 struct sb_flash *devices,
				 const struct sb_buffer *buffer)
{
	const struct sb_table_place *place = &preparation->place;
	struct sb_flash *flash = &devices[sb_slot_device(
		sb_pages_upgrade_slot(preparation->pages))];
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

/* Check one of the copies against the table. */
static enum sb_error check_written(const struct sb_preparation *preparation,
				   const struct sb_flash *devices,
				   const struct sb_table *table, uint32_t page,
				   const struct sb_buffer *buffer)
{
	const struct sb_copies *copies = &preparation->copies;
	struct sb_page source;
	struct sb_page dest;
	sb_copies_places(copies, preparation->pages, page, &source, &dest);
	struct sb_contents copy;
	enum sb_error error = sb_page_contents(&dest, devices,
					       SB_READING_STABLE,
					       sb_buffer_data(buffer),
					       sb_buffer_len(buffer), &copy);
	if (error != SB_OK) {
		return as_mismatch(error);
	}
	uint8_t expected[SB_PAGE_HASH_SIZE];
	error = sb_table_hash(table, devices, sb_copies_image(copies), page,
			      expected);
	if (error != SB_OK) {
		return error;
	}
	return sb_page_hash_equals(sb_contents_hash(&copy), expected) ?
		       SB_OK :
		       SB_ERROR_PAGE_MISMATCH;
}

/* Check the table and every copy, and then write "started". */
static enum sb_error start(const struct sb_preparation *preparation,
			   struct sb_flash *devices,
			   const struct sb_upgrade *upgrade,
			   const struct sb_table *table,
			   const struct sb_buffer *buffer)
{
	const struct sb_sizes *sizes = sb_table_sizes(table);
	if (sizes->old_image != preparation->sizes.old_image ||
	    sizes->new_image != preparation->sizes.new_image) {
		return SB_ERROR_PAGE_MISMATCH;
	}
	const struct sb_copies *copies = &preparation->copies;
	for (uint32_t i = sb_copies_first(copies); i < sb_copies_end(copies);
	     i++) {
		enum sb_error error =
			check_written(preparation, devices, table, i, buffer);
		if (error != SB_OK) {
			return error;
		}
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
		as_mismatch(write_copies(preparation, devices, buffer));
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

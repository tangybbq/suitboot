/* SPDX-License-Identifier: Apache-2.0 */

#include "marks.h"

#include "blank.h"
#include "buffer.h"
#include "suitboot/hash.h"
#include "trailer.h"

/* Where the hash is in a mark. */
#define HASH 8

_Static_assert(HASH + SB_PAGE_HASH_SIZE == SB_MARK_SIZE,
	       "the hash has to be at the end of a mark");

/* How many units each mark has, if the upgrade slot is sectored. */
#define SECTORED_COPIES UINT32_C(2)

static void found_add(struct sb_found *found, enum sb_mark mark)
{
	found->bits = (uint8_t)(found->bits | 1U << mark);
}

bool sb_found_has(const struct sb_found *found, enum sb_mark mark)
{
	return (found->bits & 1U << mark) != 0;
}

bool sb_found_is_empty(const struct sb_found *found)
{
	return found->bits == 0;
}

enum sb_error sb_marks_init(struct sb_marks *marks,
			    const struct sb_layout *layout)
{
	struct sb_trailers trailers;
	enum sb_error error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	const struct sb_table_space space = *sb_trailers_table(&trailers);
	sb_trailers_deinit(&trailers);
	/*
	 * "Closed" has to fit in a page, as every mark does on paged flash.  A
	 * buffer then always has room for a mark as well.
	 */
	uint32_t page_size = sb_layout_page_size(layout);
	if (page_size < SB_MARK_SIZE) {
		return SB_ERROR_SLOT_TOO_SMALL;
	}
	const struct sb_slot *slot = sb_layout_upgrade(layout);
	bool sectored = !sb_table_space_has_own_pages(&space);
	marks->device = sb_slot_device(slot);
	marks->page_size = page_size;
	marks->first_page = sb_slot_offset(slot);
	marks->table = sb_slot_offset(slot) + sb_table_space_offset(&space);
	marks->start = marks->table + sb_table_space_size(&space);
	marks->end = sb_slot_offset(slot) + sb_slot_size(slot);
	marks->unit_size = sectored ? sb_sectored_unit_size(layout) :
				      page_size;
	marks->sectored = sectored;
	return SB_OK;
}

void sb_marks_deinit(struct sb_marks *marks)
{
	/* No list of devices is this long, so this catches a later use. */
	marks->device = SIZE_MAX;
}

/* How many units each mark in the trailer has. */
static uint32_t copies(const struct sb_marks *marks)
{
	return marks->sectored ? SECTORED_COPIES : 1;
}

/* Which of the two pages a mark is in, if it is not sectored. */
static uint32_t page_index(enum sb_mark mark)
{
	/*
	 * What replaces each mark is always something that can take its place,
	 * and losing both of them has to be safe.
	 */
	return mark == SB_MARK_STARTED || mark == SB_MARK_TESTING ||
			       mark == SB_MARK_CONFIRMED ?
		       0 :
		       1;
}

/* Where one of the units of a mark is. */
static uint32_t unit_offset(const struct sb_marks *marks, enum sb_mark mark,
			    uint32_t copy)
{
	if (mark == SB_MARK_CLOSED) {
		return marks->first_page;
	}
	uint32_t index = marks->sectored ?
				 ((uint32_t)mark - 1) * SECTORED_COPIES + copy :
				 page_index(mark);
	return marks->start + index * marks->unit_size;
}

/*
 * Start the hash of a mark with what comes before the hash.  This initializes
 * the hasher, so only success has to be paired with sb_hasher_deinit().
 */
static enum sb_error start_hash(struct sb_hasher *hasher, const uint8_t *id,
				const uint8_t header[SB_MARK_SIZE])
{
	enum sb_error error = sb_hasher_init(hasher);
	if (error != SB_OK) {
		return error;
	}
	error = sb_hasher_update(hasher, id, SB_PAGE_HASH_SIZE);
	if (error == SB_OK) {
		error = sb_hasher_update(hasher, header, HASH);
	}
	if (error != SB_OK) {
		sb_hasher_deinit(hasher);
	}
	return error;
}

/* Add what comes after the hash in the unit at `offset`. */
static enum sb_error hash_rest(const struct sb_marks *marks,
			       const struct sb_flash *flash, uint32_t offset,
			       const struct sb_buffer *buffer,
			       struct sb_hasher *hasher)
{
	uint8_t *buf = sb_buffer_data(buffer);
	uint32_t done = SB_MARK_SIZE;
	while (done < marks->unit_size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer),
					   marks->unit_size - done);
		enum sb_error error =
			sb_flash_read_unstable(flash, offset + done, buf, len);
		if (error != SB_OK) {
			return error;
		}
		error = sb_hasher_update(hasher, buf, len);
		if (error != SB_OK) {
			return error;
		}
		done += (uint32_t)len;
	}
	return SB_OK;
}

static enum sb_error check_unit(const struct sb_marks *marks,
				const struct sb_flash *flash,
				const uint8_t *id, enum sb_mark mark,
				uint32_t offset,
				const struct sb_buffer *buffer, bool *valid)
{
	uint8_t header[SB_MARK_SIZE];
	enum sb_error error = sb_flash_read_unstable(flash, offset, header,
						     sizeof(header));
	if (error != SB_OK) {
		return error;
	}
	if (header[0] != mark) {
		*valid = false;
		return SB_OK;
	}
	struct sb_hasher hasher;
	error = start_hash(&hasher, id, header);
	if (error != SB_OK) {
		return error;
	}
	error = hash_rest(marks, flash, offset, buffer, &hasher);
	uint8_t hash[SB_PAGE_HASH_SIZE];
	if (error == SB_OK) {
		error = sb_hasher_finish(&hasher, hash);
	}
	if (error == SB_OK) {
		*valid = sb_page_hash_equals(hash, &header[HASH]);
	}
	sb_hasher_deinit(&hasher);
	return error;
}

/*
 * Find whether the unit at `offset` holds a mark.  One that cannot be read
 * does not.
 */
static enum sb_error is_valid(const struct sb_marks *marks,
			      const struct sb_flash *devices,
			      const uint8_t *id, enum sb_mark mark,
			      uint32_t offset, const struct sb_buffer *buffer,
			      bool *valid)
{
	enum sb_error error = check_unit(marks, &devices[marks->device], id,
					 mark, offset, buffer, valid);
	if (error == SB_ERROR_ECC) {
		*valid = false;
		return SB_OK;
	}
	return error;
}

/* Add a mark to those that were found, if any of its units is valid. */
static enum sb_error find_mark(const struct sb_marks *marks,
			       const struct sb_flash *devices,
			       const uint8_t *id, enum sb_mark mark,
			       uint32_t count, const struct sb_buffer *buffer,
			       struct sb_found *found)
{
	for (uint32_t copy = 0; copy < count; copy++) {
		bool valid;
		enum sb_error error =
			is_valid(marks, devices, id, mark,
				 unit_offset(marks, mark, copy), buffer,
				 &valid);
		if (error != SB_OK) {
			return error;
		}
		if (valid) {
			found_add(found, mark);
		}
	}
	return SB_OK;
}

enum sb_error sb_marks_find(const struct sb_marks *marks,
			    const struct sb_flash *devices, const uint8_t *id,
			    const struct sb_buffer *buffer,
			    struct sb_found *found)
{
	struct sb_found all = { .bits = 0 };
	for (unsigned int i = SB_MARK_REQUESTED; i <= SB_MARK_FINISHED; i++) {
		enum sb_error error = find_mark(marks, devices, id,
						(enum sb_mark)i, copies(marks),
						buffer, &all);
		if (error != SB_OK) {
			return error;
		}
	}
	if (marks->sectored) {
		enum sb_error error = find_mark(marks, devices, id,
						SB_MARK_CLOSED, 1, buffer,
						&all);
		if (error != SB_OK) {
			return error;
		}
	}
	*found = all;
	return SB_OK;
}

static void fill_zero(uint8_t *data, size_t len)
{
	for (size_t i = 0; i < len; i++) {
		data[i] = 0;
	}
}

/* Make the start of a mark.  The buffer, which is zero, stands for the rest. */
static enum sb_error encode_mark(const struct sb_marks *marks,
				 const uint8_t *id, enum sb_mark mark,
				 const struct sb_buffer *buffer,
				 uint8_t header[SB_MARK_SIZE])
{
	fill_zero(header, SB_MARK_SIZE);
	header[0] = (uint8_t)mark;
	struct sb_hasher hasher;
	enum sb_error error = start_hash(&hasher, id, header);
	if (error != SB_OK) {
		return error;
	}
	uint32_t left = marks->unit_size - SB_MARK_SIZE;
	while (error == SB_OK && left > 0) {
		size_t len = sb_piece_size(sb_buffer_len(buffer), left);
		error = sb_hasher_update(&hasher, sb_buffer_data(buffer), len);
		left -= (uint32_t)len;
	}
	if (error == SB_OK) {
		error = sb_hasher_finish(&hasher, &header[HASH]);
	}
	sb_hasher_deinit(&hasher);
	return error;
}

static enum sb_error write_unit(const struct sb_marks *marks,
				struct sb_flash *devices, const uint8_t *id,
				enum sb_mark mark, uint32_t offset,
				const struct sb_buffer *buffer)
{
	uint8_t *buf = sb_buffer_data(buffer);
	fill_zero(buf, sb_buffer_len(buffer));
	uint8_t header[SB_MARK_SIZE];
	enum sb_error error = encode_mark(marks, id, mark, buffer, header);
	if (error != SB_OK) {
		return error;
	}

	/*
	 * Only memory that needs no erase can take more than one piece here.
	 * The first has everything that is not zero, so the mark is either
	 * there or not, wherever this is interrupted.
	 */
	for (size_t i = 0; i < SB_MARK_SIZE; i++) {
		buf[i] = header[i];
	}
	uint32_t done = 0;
	while (done < marks->unit_size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer),
					   marks->unit_size - done);
		error = sb_flash_write(&devices[marks->device], offset + done,
				       buf, len);
		if (error != SB_OK) {
			return error;
		}
		fill_zero(buf, SB_MARK_SIZE);
		done += (uint32_t)len;
	}
	return SB_OK;
}

/*
 * Erase the page that a mark is in, and write it.  On memory that needs no
 * erase, the write replaces what was there.
 */
static enum sb_error replace_page(const struct sb_marks *marks,
				  struct sb_flash *devices, const uint8_t *id,
				  enum sb_mark mark,
				  const struct sb_buffer *buffer)
{
	uint32_t offset = unit_offset(marks, mark, 0);
	enum sb_error error = sb_flash_erase(&devices[marks->device], offset,
					     marks->page_size);
	if (error != SB_OK) {
		return error;
	}
	return write_unit(marks, devices, id, mark, offset, buffer);
}

enum sb_error sb_marks_write(const struct sb_marks *marks,
			     struct sb_flash *devices, const uint8_t *id,
			     enum sb_mark mark,
			     const struct sb_buffer *buffer)
{
	if (!marks->sectored) {
		return replace_page(marks, devices, id, mark, buffer);
	}
	for (uint32_t copy = 0; copy < SECTORED_COPIES; copy++) {
		uint32_t offset = unit_offset(marks, mark, copy);
		bool valid;
		enum sb_error error = is_valid(marks, devices, id, mark,
					       offset, buffer, &valid);
		if (error == SB_OK && !valid) {
			error = write_unit(marks, devices, id, mark, offset,
					   buffer);
		}
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

enum sb_error sb_marks_complete(const struct sb_marks *marks,
				struct sb_flash *devices, const uint8_t *id,
				enum sb_mark mark,
				const struct sb_buffer *buffer)
{
	return marks->sectored ?
		       sb_marks_write(marks, devices, id, mark, buffer) :
		       SB_OK;
}

enum sb_error sb_marks_close(const struct sb_marks *marks,
			     struct sb_flash *devices, const uint8_t *id,
			     const struct sb_buffer *buffer)
{
	if (!marks->sectored) {
		return SB_OK;
	}
	for (uint32_t copy = 0; copy < SECTORED_COPIES; copy++) {
		uint32_t offset = unit_offset(marks, SB_MARK_FINISHED, copy);
		bool valid;
		enum sb_error error = is_valid(marks, devices, id,
					       SB_MARK_FINISHED, offset,
					       buffer, &valid);
		if (error != SB_OK || !valid) {
			return error;
		}
	}
	return replace_page(marks, devices, id, SB_MARK_CLOSED, buffer);
}

static enum sb_error erase_sectored(const struct sb_marks *marks,
				    struct sb_flash *flash,
				    const struct sb_buffer *buffer)
{
	/* The table may start within a page.  Slots start on a page. */
	uint32_t start = marks->table - marks->table % marks->page_size;
	/*
	 * "Closed" stays, until the next image is written over it.  It is only
	 * valid with a table that no longer exists.
	 */
	return sb_blank_wipe(flash, start, marks->end - start, buffer);
}

static enum sb_error erase_paged(const struct sb_marks *marks,
				 struct sb_flash *flash,
				 const struct sb_buffer *buffer)
{
	/* One mark from each of the two pages. */
	const enum sb_mark pages[] = { SB_MARK_REQUESTED, SB_MARK_STARTED };
	enum sb_error error = sb_blank_wipe(
		flash, marks->table, marks->start - marks->table, buffer);
	for (size_t i = 0; error == SB_OK && i < 2; i++) {
		error = sb_blank_wipe(flash, unit_offset(marks, pages[i], 0),
				      marks->page_size, buffer);
	}
	return error;
}

enum sb_error sb_marks_erase_all(const struct sb_marks *marks,
				 struct sb_flash *devices,
				 const struct sb_buffer *buffer)
{
	struct sb_flash *flash = &devices[marks->device];
	return marks->sectored ? erase_sectored(marks, flash, buffer) :
				 erase_paged(marks, flash, buffer);
}

enum sb_error sb_marks_check_erased(const struct sb_marks *marks,
				    const struct sb_flash *devices,
				    const struct sb_buffer *buffer)
{
	const struct sb_flash *flash = &devices[marks->device];
	return sb_blank_check(flash, marks->table, marks->end - marks->table,
			      buffer);
}

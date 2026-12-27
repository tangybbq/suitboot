/* SPDX-License-Identifier: Apache-2.0 */

#include "marks.h"

#include "blank.h"
#include "buffer.h"
#include "pages.h"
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
	found->bits = (uint16_t)(found->bits | 1U << mark);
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

/*
 * How many units a mark in the trailer has.
 *
 * On paged flash, "finished" has one on both pages.  An earlier mark may still
 * be unstable when the upgrade ends, and can later read as the one that it
 * replaced.  This leaves nothing of either page that could be.  "Replacing"
 * does too, so that there is always one while the other is written.
 */
static uint32_t copies(const struct sb_marks *marks, enum sb_mark mark)
{
	if (marks->sectored) {
		return SECTORED_COPIES;
	}
	return mark == SB_MARK_FINISHED || mark == SB_MARK_REPLACING ? 2 : 1;
}

/* Which of the two pages a unit of a mark is in, if it is not sectored. */
static uint32_t page_index(enum sb_mark mark, uint32_t copy)
{
	/*
	 * What replaces each mark is always something that can take its place,
	 * and losing both of them has to be safe.
	 */
	switch (mark) {
	case SB_MARK_STARTED:
	case SB_MARK_TESTING:
	case SB_MARK_CONFIRMED:
		return 0;
	case SB_MARK_FINISHED:
		/* The first is where it replaces what asked for the swap. */
		return 1 - copy;
	case SB_MARK_REPLACING:
		return copy;
	case SB_MARK_REQUESTED:
	case SB_MARK_REVERT:
	case SB_MARK_CLOSED:
		break;
	}
	return 1;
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
				 page_index(mark, copy);
	return marks->start + index * marks->unit_size;
}

/*
 * Add what comes after the hash in the unit at `offset`, and find whether it is
 * all zero.
 */
static enum sb_error hash_rest(const struct sb_marks *marks,
			       const struct sb_flash *flash, uint32_t offset,
			       const struct sb_buffer *buffer,
			       struct sb_hasher *hasher, bool *is_zero)
{
	uint8_t *buf = sb_buffer_data(buffer);
	uint32_t done = SB_MARK_SIZE;
	*is_zero = true;
	while (done < marks->unit_size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer),
					   marks->unit_size - done);
		enum sb_error error =
			sb_flash_read_unstable(flash, offset + done, buf, len);
		if (error != SB_OK) {
			return error;
		}
		*is_zero = *is_zero && sb_all_equal(buf, len, 0);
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
				enum sb_mark mark, uint32_t offset,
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
	error = sb_hasher_init(&hasher);
	if (error != SB_OK) {
		return error;
	}
	bool is_zero = false;
	uint8_t hash[SB_PAGE_HASH_SIZE];
	error = sb_hasher_update(&hasher, header, HASH);
	if (error == SB_OK) {
		error = hash_rest(marks, flash, offset, buffer, &hasher,
				  &is_zero);
	}
	if (error == SB_OK) {
		error = sb_hasher_finish(&hasher, hash);
	}
	if (error == SB_OK) {
		*valid = is_zero && sb_all_equal(&header[1], HASH - 1, 0) &&
			 sb_page_hash_equals(hash, &header[HASH]);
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
			      enum sb_mark mark, uint32_t offset,
			      const struct sb_buffer *buffer, bool *valid)
{
	enum sb_error error = check_unit(marks, &devices[marks->device], mark,
					 offset, buffer, valid);
	if (error == SB_ERROR_ECC) {
		*valid = false;
		return SB_OK;
	}
	return error;
}

/* Add a mark to those that were found, if any of its units is valid. */
static enum sb_error find_mark(const struct sb_marks *marks,
			       const struct sb_flash *devices,
			       enum sb_mark mark, uint32_t count,
			       const struct sb_buffer *buffer,
			       struct sb_found *found)
{
	for (uint32_t copy = 0; copy < count; copy++) {
		bool valid;
		enum sb_error error =
			is_valid(marks, devices, mark,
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
			    const struct sb_flash *devices,
			    const struct sb_buffer *buffer,
			    struct sb_found *found)
{
	struct sb_found all = { .bits = 0 };
	/* These are all of the marks that are in the trailer. */
	for (unsigned int i = SB_MARK_REQUESTED; i <= SB_MARK_REPLACING; i++) {
		enum sb_mark mark = (enum sb_mark)i;
		enum sb_error error = find_mark(marks, devices, mark,
						copies(marks, mark), buffer,
						&all);
		if (error != SB_OK) {
			return error;
		}
	}
	if (marks->sectored) {
		enum sb_error error = find_mark(marks, devices, SB_MARK_CLOSED,
						1, buffer, &all);
		if (error != SB_OK) {
			return error;
		}
	}
	*found = all;
	return SB_OK;
}

enum sb_error sb_marks_has_begun(const struct sb_marks *marks,
				 const struct sb_flash *devices,
				 enum sb_mark mark,
				 const struct sb_buffer *buffer, bool *begun)
{
	const struct sb_flash *flash = &devices[marks->device];
	*begun = false;
	for (uint32_t copy = 0; copy < copies(marks, mark) && !*begun; copy++) {
		bool blank;
		enum sb_error error = sb_blank_is_blank(
			flash, unit_offset(marks, mark, copy),
			marks->unit_size, buffer, &blank);
		if (error != SB_OK) {
			return error;
		}
		*begun = !blank;
	}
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
				 enum sb_mark mark,
				 const struct sb_buffer *buffer,
				 uint8_t header[SB_MARK_SIZE])
{
	fill_zero(header, SB_MARK_SIZE);
	header[0] = (uint8_t)mark;
	struct sb_hasher hasher;
	enum sb_error error = sb_hasher_init(&hasher);
	if (error != SB_OK) {
		return error;
	}
	error = sb_hasher_update(&hasher, header, HASH);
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
				struct sb_flash *devices, enum sb_mark mark,
				uint32_t offset, const struct sb_buffer *buffer)
{
	uint8_t *buf = sb_buffer_data(buffer);
	fill_zero(buf, sb_buffer_len(buffer));
	uint8_t header[SB_MARK_SIZE];
	enum sb_error error = encode_mark(marks, mark, buffer, header);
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
 * Erase the page at `offset`, and write a mark there.  On memory that needs no
 * erase, the write replaces what was there.
 */
static enum sb_error replace_page(const struct sb_marks *marks,
				  struct sb_flash *devices, enum sb_mark mark,
				  uint32_t offset,
				  const struct sb_buffer *buffer)
{
	enum sb_error error = sb_flash_erase(&devices[marks->device], offset,
					     marks->page_size);
	if (error != SB_OK) {
		return error;
	}
	return write_unit(marks, devices, mark, offset, buffer);
}

/* Write the unit at `offset`, on sectored flash, if it is not valid. */
static enum sb_error complete_unit(const struct sb_marks *marks,
				   struct sb_flash *devices, enum sb_mark mark,
				   uint32_t offset,
				   const struct sb_buffer *buffer)
{
	bool valid;
	enum sb_error error =
		is_valid(marks, devices, mark, offset, buffer, &valid);
	if (error != SB_OK || valid) {
		return error;
	}
	return write_unit(marks, devices, mark, offset, buffer);
}

enum sb_error sb_marks_write(const struct sb_marks *marks,
			     struct sb_flash *devices, enum sb_mark mark,
			     const struct sb_buffer *buffer)
{
	for (uint32_t copy = 0; copy < copies(marks, mark); copy++) {
		uint32_t offset = unit_offset(marks, mark, copy);
		enum sb_error error =
			marks->sectored ?
				complete_unit(marks, devices, mark, offset,
					      buffer) :
				replace_page(marks, devices, mark, offset,
					     buffer);
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

/* Write "replacing" on both pages, on paged flash. */
static enum sb_error replacing_on_pages(const struct sb_marks *marks,
					struct sb_flash *devices,
					const struct sb_buffer *buffer)
{
	const enum sb_mark mark = SB_MARK_REPLACING;
	bool has_first;
	enum sb_error error = is_valid(marks, devices, mark,
				       unit_offset(marks, mark, 0), buffer,
				       &has_first);
	if (error != SB_OK) {
		return error;
	}
	uint32_t first = has_first ? 1 : 0;
	error = replace_page(marks, devices, mark,
			     unit_offset(marks, mark, first), buffer);
	if (error != SB_OK) {
		return error;
	}
	return replace_page(marks, devices, mark,
			    unit_offset(marks, mark, 1 - first), buffer);
}

/*
 * Write one unit of "replacing" if it is not valid, on sectored flash, and find
 * whether it then is.  It is not an error if the device refuses the write.
 */
static enum sb_error try_replacing_unit(const struct sb_marks *marks,
					struct sb_flash *devices,
					uint32_t offset,
					const struct sb_buffer *buffer,
					bool *valid)
{
	const enum sb_mark mark = SB_MARK_REPLACING;
	enum sb_error error =
		is_valid(marks, devices, mark, offset, buffer, valid);
	if (error != SB_OK) {
		return error;
	}
	if (!*valid) {
		error = write_unit(marks, devices, mark, offset, buffer);
		/*
		 * What it then reads as shows whether that worked.  If PSA
		 * failed, it was not tried, and nothing may be written.
		 */
		if (error == SB_ERROR_POWER_LOSS || error == SB_ERROR_CRYPTO) {
			return error;
		}
	}
	return is_valid(marks, devices, mark, offset, buffer, valid);
}

enum sb_error sb_marks_write_replacing(const struct sb_marks *marks,
				       struct sb_flash *devices,
				       const struct sb_buffer *buffer)
{
	if (!marks->sectored) {
		return replacing_on_pages(marks, devices, buffer);
	}
	bool has_any = false;
	for (uint32_t copy = 0; copy < SECTORED_COPIES; copy++) {
		uint32_t offset = unit_offset(marks, SB_MARK_REPLACING, copy);
		bool valid;
		enum sb_error error = try_replacing_unit(marks, devices, offset,
							 buffer, &valid);
		if (error != SB_OK) {
			return error;
		}
		has_any = has_any || valid;
	}
	return has_any ? SB_OK : SB_ERROR_DEVICE;
}

enum sb_error sb_marks_has_begun_to_finish(const struct sb_marks *marks,
					   const struct sb_flash *devices,
					   const struct sb_buffer *buffer,
					   bool *begun)
{
	if (!marks->sectored) {
		*begun = false;
		return SB_OK;
	}
	return sb_marks_has_begun(marks, devices, SB_MARK_FINISHED, buffer,
				  begun);
}

static enum sb_error has_every_unit(const struct sb_marks *marks,
				    const struct sb_flash *devices,
				    enum sb_mark mark,
				    const struct sb_buffer *buffer, bool *every)
{
	*every = true;
	for (uint32_t copy = 0; copy < copies(marks, mark) && *every; copy++) {
		enum sb_error error = is_valid(marks, devices, mark,
					       unit_offset(marks, mark, copy),
					       buffer, every);
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

enum sb_error sb_marks_is_finish_in_doubt(const struct sb_marks *marks,
					  const struct sb_flash *devices,
					  const struct sb_found *found,
					  const struct sb_buffer *buffer,
					  bool *in_doubt)
{
	*in_doubt = false;
	if (!marks->sectored || !sb_found_has(found, SB_MARK_REPLACING) ||
	    !sb_found_has(found, SB_MARK_FINISHED) ||
	    sb_found_has(found, SB_MARK_CLOSED)) {
		return SB_OK;
	}
	bool every;
	enum sb_error error = has_every_unit(marks, devices, SB_MARK_FINISHED,
					     buffer, &every);
	if (error == SB_OK) {
		*in_doubt = !every;
	}
	return error;
}

enum sb_error sb_marks_complete(const struct sb_marks *marks,
				struct sb_flash *devices, enum sb_mark mark,
				const struct sb_buffer *buffer)
{
	if (!marks->sectored) {
		uint32_t last =
			unit_offset(marks, mark, copies(marks, mark) - 1);
		bool valid;
		enum sb_error error = is_valid(marks, devices, mark, last,
					       buffer, &valid);
		if (error != SB_OK || valid) {
			return error;
		}
	}
	return sb_marks_write(marks, devices, mark, buffer);
}

enum sb_error sb_marks_close(const struct sb_marks *marks,
			     struct sb_flash *devices,
			     const struct sb_buffer *buffer)
{
	if (!marks->sectored) {
		return SB_OK;
	}
	bool every;
	enum sb_error error = has_every_unit(marks, devices, SB_MARK_FINISHED,
					     buffer, &every);
	if (error != SB_OK || !every) {
		return error;
	}
	bool is_closed;
	error = is_valid(marks, devices, SB_MARK_CLOSED, marks->first_page,
			 buffer, &is_closed);
	if (error != SB_OK) {
		return error;
	}
	if (is_closed) {
		error = has_every_unit(marks, devices, SB_MARK_REQUESTED,
				       buffer, &every);
		if (error != SB_OK || !every) {
			return error;
		}
	}
	return replace_page(marks, devices, SB_MARK_CLOSED, marks->first_page,
			    buffer);
}

static enum sb_error erase_sectored(const struct sb_marks *marks,
				    struct sb_flash *flash,
				    const struct sb_buffer *buffer)
{
	/*
	 * The table and the marks may each start within a page.  Slots start on
	 * a page.  "Closed" stays, until the next image is written over it.
	 */
	uint32_t table = marks->table - marks->table % marks->page_size;
	uint32_t start = marks->start - marks->start % marks->page_size;
	enum sb_error error =
		sb_blank_wipe(flash, start, marks->end - start, buffer);
	if (error == SB_OK && table < start) {
		error = sb_blank_wipe(flash, table, start - table, buffer);
	}
	return error;
}

static enum sb_error erase_table(const struct sb_marks *marks,
				 struct sb_flash *flash,
				 const struct sb_buffer *buffer)
{
	return sb_blank_wipe(flash, marks->table, marks->start - marks->table,
			     buffer);
}

/* Erase the page that has the first unit of a mark. */
static enum sb_error erase_page_of(const struct sb_marks *marks,
				   struct sb_flash *flash, enum sb_mark mark,
				   const struct sb_buffer *buffer)
{
	return sb_blank_wipe(flash, unit_offset(marks, mark, 0),
			     marks->page_size, buffer);
}

/*
 * Erase everything on paged flash.
 *
 * "Requested" may have been interrupted, and could still count later, so the
 * page with that goes first.  After an upgrade, both pages have "finished", and
 * the other one stays until nothing else is left.  That may have been
 * interrupted too, and could read as the mark that it replaced.
 */
static enum sb_error erase_paged(const struct sb_marks *marks,
				 struct sb_flash *devices, bool is_over,
				 const struct sb_buffer *buffer)
{
	struct sb_flash *flash = &devices[marks->device];
	enum sb_error error = SB_OK;
	if (is_over) {
		error = replace_page(marks, devices, SB_MARK_FINISHED,
				     unit_offset(marks, SB_MARK_STARTED, 0),
				     buffer);
	}
	if (error == SB_OK) {
		error = erase_page_of(marks, flash, SB_MARK_REQUESTED, buffer);
	}
	if (error == SB_OK && is_over) {
		error = erase_table(marks, flash, buffer);
	}
	if (error == SB_OK) {
		error = erase_page_of(marks, flash, SB_MARK_STARTED, buffer);
	}
	if (error == SB_OK && !is_over) {
		error = erase_table(marks, flash, buffer);
	}
	return error;
}

enum sb_error sb_marks_erase_all(const struct sb_marks *marks,
				 struct sb_flash *devices, bool is_over,
				 const struct sb_buffer *buffer)
{
	return marks->sectored ?
		       erase_sectored(marks, &devices[marks->device], buffer) :
		       erase_paged(marks, devices, is_over, buffer);
}

enum sb_error sb_marks_check_erased(const struct sb_marks *marks,
				    const struct sb_flash *devices,
				    const struct sb_buffer *buffer)
{
	const struct sb_flash *flash = &devices[marks->device];
	return sb_blank_check(flash, marks->table, marks->end - marks->table,
			      buffer);
}

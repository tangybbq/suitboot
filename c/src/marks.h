/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The marks that show what an upgrade has got to.
 *
 * docs/swap.md has the reasons for all of this.  Each mark takes a whole
 * *unit*, and has a hash that covers everything else in it.  If the upgrade
 * slot is sectored, a unit is 16 bytes rounded up to the write size, and each
 * mark has two of its own.  If not, a unit is a page, and there are two, which
 * the marks take turns to use.
 *
 * Offset  Size  Contents
 * 0       1     the state, which is the value of the mark
 * 1       7     reserved, written as zero
 * 8       8     the hash
 * 16      *     the rest of the unit: reserved, written as zero
 *
 * The hash is of the ID of the upgrade, then the first 8 bytes, and then what
 * is after the hash.  The ID itself is not stored, so a mark is only valid
 * together with the table that it was made for.
 *
 * A mark may always have been interrupted, so all of them are read as
 * unstable.
 *
 * An `id` has SB_PAGE_HASH_SIZE bytes, and the devices are those that the
 * layout was initialized with.
 */

#ifndef SB_SRC_MARKS_H
#define SB_SRC_MARKS_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * Something that is known about an upgrade, once it has been written.
 *
 * The values are neither of those that erased flash has.  All but the last
 * are in the trailer, in this order.
 */
enum sb_mark {
	/* The application wrote the whole table. */
	SB_MARK_REQUESTED = 1,
	/* The bootloader accepted the request. */
	SB_MARK_STARTED = 2,
	/* The install completed, and the new image may have been started. */
	SB_MARK_TESTING = 3,
	/* The application wants to keep the new image. */
	SB_MARK_CONFIRMED = 4,
	/* The bootloader decided to put the old image back. */
	SB_MARK_REVERT = 5,
	/* There is nothing left to do. */
	SB_MARK_FINISHED = 6,
	/*
	 * The same, written where it outlasts the others while they are
	 * erased.  This is only used if the upgrade slot is sectored.
	 */
	SB_MARK_CLOSED = 7,
};

/*
 * The marks that were found to be valid.  This is a plain value, which refers
 * to nothing.  It may be copied, and needs no deinit.
 */
struct sb_found {
	/* The bit for each mark is that of its value. */
	uint8_t bits;
};

/* Whether a mark is among them. */
bool sb_found_has(const struct sb_found *found, enum sb_mark mark);

/* Whether there are none. */
bool sb_found_is_empty(const struct sb_found *found);

/*
 * Where the marks are, and the table that goes with them.
 *
 * This comes from the layout alone, so nothing in flash can change it.  The
 * offsets are in the device of the upgrade slot.  It refers to nothing, so it
 * may be copied.
 */
struct sb_marks {
	size_t device;
	uint32_t page_size;
	/* The first page of the slot, which can hold "closed". */
	uint32_t first_page;
	/* The start of the space for the table. */
	uint32_t table;
	/* The start of the marks, which is the end of that space. */
	uint32_t start;
	/* The end of the marks and of the slot. */
	uint32_t end;
	uint32_t unit_size;
	/* Whether the marks share a page with each other and the table. */
	bool sectored;
};

/*
 * Find where the marks are.  This fails with SB_ERROR_SLOT_TOO_SMALL if there
 * is no room for them.
 */
enum sb_error sb_marks_init(struct sb_marks *marks,
			    const struct sb_layout *layout);
void sb_marks_deinit(struct sb_marks *marks);

/* Find every mark that is valid for the upgrade with this ID. */
enum sb_error sb_marks_find(const struct sb_marks *marks,
			    const struct sb_flash *devices, const uint8_t *id,
			    const struct sb_buffer *buffer,
			    struct sb_found *found);

/*
 * Write a mark, and return once it is stable.
 *
 * On paged flash, this replaces the mark that the page had.  On sectored flash
 * it writes each unit that is not valid.  If the write of one was interrupted,
 * that repeats it.  One that is valid is left alone, as the device may not
 * allow it to be written again.
 */
enum sb_error sb_marks_write(const struct sb_marks *marks,
			     struct sb_flash *devices, const uint8_t *id,
			     enum sb_mark mark,
			     const struct sb_buffer *buffer);

/*
 * Write any unit that a mark lacks, before it is relied on.
 *
 * On paged flash this does nothing.  To write the mark again there would put
 * it at risk.
 */
enum sb_error sb_marks_complete(const struct sb_marks *marks,
				struct sb_flash *devices, const uint8_t *id,
				enum sb_mark mark,
				const struct sb_buffer *buffer);

/*
 * Before the marks are erased, write "closed" if they share a sector with the
 * table.  The upgrade must be over, if it was ever requested.
 *
 * This does nothing unless every unit of "finished" is valid.  If one is not,
 * then either the upgrade was never requested, or the erase of the marks had
 * started.  That shows that "closed" is complete, and to write it again would
 * put it at risk.
 */
enum sb_error sb_marks_close(const struct sb_marks *marks,
			     struct sb_flash *devices, const uint8_t *id,
			     const struct sb_buffer *buffer);

/*
 * Erase the table, and then the marks.  The upgrade must be over, and
 * "closed" written if it is needed.
 */
enum sb_error sb_marks_erase_all(const struct sb_marks *marks,
				 struct sb_flash *devices,
				 const struct sb_buffer *buffer);

/*
 * Check that sb_marks_erase_all() seems to have completed, and fail with
 * SB_ERROR_NOT_ERASED if not.
 */
enum sb_error sb_marks_check_erased(const struct sb_marks *marks,
				    const struct sb_flash *devices,
				    const struct sb_buffer *buffer);

#endif

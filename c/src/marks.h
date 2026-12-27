/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The marks that show what an upgrade has got to.
 *
 * docs/swap.md has the reasons for all of this.  Each mark takes a whole
 * *unit*, and has a hash that covers everything else in it.  If the upgrade
 * slot is sectored, a unit is 16 bytes rounded up to the write size, and each
 * mark has two of its own.  If not, a unit is a page, and there are two, which
 * the marks take turns to use.  "Finished" and "replacing" are written to both
 * of them.
 *
 * Offset  Size  Contents
 * 0       1     the state, which is the value of the mark
 * 1       7     reserved, and zero
 * 8       8     the hash
 * 16      *     the rest of the unit: reserved, and zero
 *
 * The hash is of the first 8 bytes, and then what is after the hash.  A mark
 * where anything reserved is not zero is not valid.  If that gets a meaning
 * later, code that does not know it then does not act on the mark.
 *
 * A mark means the same in every upgrade.  Nothing ties it to one, so the marks
 * have to be erased before the next.
 *
 * A mark may always have been interrupted, so all of them are read as
 * unstable.
 *
 * The devices are those that the layout was initialized with.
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
	/* The application wrote the whole of the new image. */
	SB_MARK_REQUESTED = 1,
	/* The bootloader accepted the request, and wrote the whole table. */
	SB_MARK_STARTED = 2,
	/* The install completed, and the new image may have been started. */
	SB_MARK_TESTING = 3,
	/* The application wants to keep the new image. */
	SB_MARK_CONFIRMED = 4,
	/* The bootloader decided to put the old image back. */
	SB_MARK_REVERT = 5,
	/* There is nothing left to do. */
	SB_MARK_FINISHED = 6,
	/* The new image is being copied over one that could not be started. */
	SB_MARK_REPLACING = 7,
	/*
	 * The same, written where it outlasts the others while they are
	 * erased.  This is only used if the upgrade slot is sectored.
	 */
	SB_MARK_CLOSED = 8,
};

/*
 * The marks that were found to be valid.  This is a plain value, which refers
 * to nothing.  It may be copied, and needs no deinit.
 */
struct sb_found {
	/* The bit for each mark is that of its value. */
	uint16_t bits;
};

/* Whether a mark is among them. */
bool sb_found_has(const struct sb_found *found, enum sb_mark mark);

/* Whether there are none. */
bool sb_found_is_empty(const struct sb_found *found);

/*
 * Where the marks are, and the space for the table.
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

/* Find every mark that is valid. */
enum sb_error sb_marks_find(const struct sb_marks *marks,
			    const struct sb_flash *devices,
			    const struct sb_buffer *buffer,
			    struct sb_found *found);

/*
 * Find whether anything at all is in the place of a mark, once the marks were
 * erased.  That shows that a write of it had started, and so that what comes
 * before the mark is complete, even if the mark itself is not valid.
 */
enum sb_error sb_marks_has_begun(const struct sb_marks *marks,
				 const struct sb_flash *devices,
				 enum sb_mark mark,
				 const struct sb_buffer *buffer, bool *begun);

/*
 * Write a mark, and return once it is stable.
 *
 * On paged flash, this replaces the mark that each page had.  On sectored flash
 * it writes each unit that is not valid.  If the write of one was interrupted,
 * that repeats it.  One that is valid is left alone, as the device may not
 * allow it to be written again.
 */
enum sb_error sb_marks_write(const struct sb_marks *marks,
			     struct sb_flash *devices, enum sb_mark mark,
			     const struct sb_buffer *buffer);

/*
 * Write "replacing", before the primary slot changes.  This has to be done on
 * every boot, even if it is there.
 *
 * On paged flash, it goes on both pages.  Either can be unstable: it may have
 * been interrupted, or "finished" may have been.  One could later show that
 * there is nothing to do, or that nothing was requested, with the copy only
 * partly done.  One that has this mark is left until the other is written.
 *
 * On sectored flash, one unit is enough.  The device may allow no more writes
 * to the first, if that was interrupted twice.  No old image can be started
 * then, so to give up would leave nothing.
 */
enum sb_error sb_marks_write_replacing(const struct sb_marks *marks,
				       struct sb_flash *devices,
				       const struct sb_buffer *buffer);

/*
 * Find whether a write of "finished" had started, on sectored flash.  On paged
 * flash, this is always false, as its place can have another mark.
 */
enum sb_error sb_marks_has_begun_to_finish(const struct sb_marks *marks,
					   const struct sb_flash *devices,
					   const struct sb_buffer *buffer,
					   bool *begun);

/*
 * Find whether "finished" is there, but may be from before the copy that
 * "replacing" asks for was made again.  This is only possible on sectored
 * flash.
 *
 * The first unit may have been interrupted, and have read as blank in a boot
 * that then made the copy again.  The second is only written once the first is
 * valid or was repeated, after a complete copy, so both are enough.  "Closed"
 * is only written after both.
 */
enum sb_error sb_marks_is_finish_in_doubt(const struct sb_marks *marks,
					  const struct sb_flash *devices,
					  const struct sb_found *found,
					  const struct sb_buffer *buffer,
					  bool *in_doubt);

/*
 * Write any unit that a mark lacks, before it is relied on.  The mark must have
 * been found.
 *
 * On paged flash, only "finished" can lack one here, and which one matters.  If
 * it is the second, the first may have been interrupted, and only look valid.
 * It is then written again before the second is, as what that replaces still
 * shows that the upgrade had got this far.  If it is only the first, cleaning
 * up has started, and both are left alone.
 */
enum sb_error sb_marks_complete(const struct sb_marks *marks,
				struct sb_flash *devices, enum sb_mark mark,
				const struct sb_buffer *buffer);

/*
 * Write "closed" if the marks share a sector with each other, before they are
 * erased.  The upgrade must be over, if it was ever requested.
 *
 * This does nothing unless every unit of "finished" is valid.  If one is not,
 * then either the upgrade was never requested, or the erase of the marks had
 * started.  That shows that "closed" is complete, and to write it again would
 * put it at risk.  If "closed" is valid, "requested" has to be as well, for the
 * same reason.  It may never have been completely valid, but if "closed" is not
 * valid either, the erase cannot have started.
 */
enum sb_error sb_marks_close(const struct sb_marks *marks,
			     struct sb_flash *devices,
			     const struct sb_buffer *buffer);

/*
 * Erase the table and the marks.  `is_over` is whether the marks show that an
 * upgrade has finished.  If not, one must never have been requested, or the
 * request must not have completed.  "Closed" has to be there by now, if it is
 * needed.
 *
 * Marks that are left must not be misunderstood while others are erased, so the
 * order matters.  docs/swap.md has the reasons.
 */
enum sb_error sb_marks_erase_all(const struct sb_marks *marks,
				 struct sb_flash *devices, bool is_over,
				 const struct sb_buffer *buffer);

/*
 * Check that sb_marks_erase_all() seems to have completed, and fail with
 * SB_ERROR_NOT_ERASED if not.
 */
enum sb_error sb_marks_check_erased(const struct sb_marks *marks,
				    const struct sb_flash *devices,
				    const struct sb_buffer *buffer);

#endif

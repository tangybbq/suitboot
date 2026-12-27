/* SPDX-License-Identifier: Apache-2.0 */

/* The upgrade that the marks describe. */

#ifndef SB_SRC_UPGRADE_H
#define SB_SRC_UPGRADE_H

#include <stdbool.h>

#include "marks.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"
#include "suitboot/swap.h"

/* What the bootloader has to do for an upgrade. */
enum sb_task {
	/* Only what sb_upgrade_settle() does. */
	SB_TASK_SETTLE,
	/* Start or resume a swap in one of the directions. */
	SB_TASK_SWAP,
	/* Go on with copying the new image, whatever else is there. */
	SB_TASK_REPLACE,
};

/*
 * An upgrade, as the marks showed it when this was opened.  They are enough to
 * decide what to do, though a swap also needs the table.
 */
struct sb_upgrade {
	struct sb_marks marks;
	struct sb_found found;
	/*
	 * Whether "finished" is there, but only a copy that is complete can
	 * show that it counts.  See sb_marks_is_finish_in_doubt().
	 */
	bool is_in_doubt;
};

/* Find the marks.  Success has to be paired with sb_upgrade_deinit(). */
enum sb_error sb_upgrade_open(struct sb_upgrade *upgrade,
			      const struct sb_flash *devices,
			      const struct sb_layout *layout,
			      const struct sb_buffer *buffer);
void sb_upgrade_deinit(struct sb_upgrade *upgrade);

/* Whether it had a mark. */
bool sb_upgrade_has(const struct sb_upgrade *upgrade, enum sb_mark mark);

/*
 * Whether nothing is left to do.  The application can rely on this, as it only
 * runs once the bootloader has made sure of the image.
 */
bool sb_upgrade_is_over(const struct sb_upgrade *upgrade);

/* Whether it was requested, and something is left to do. */
bool sb_upgrade_is_under_way(const struct sb_upgrade *upgrade);

/*
 * Decide what to do, from the marks.  docs/swap.md has the reasons.  This sets
 * `direction` if the task is a swap, and leaves it alone if not.
 */
enum sb_task sb_upgrade_task(const struct sb_upgrade *upgrade,
			     enum sb_direction *direction);

/*
 * Make sure of the marks that show that the images stay where they are, if
 * there are any.
 */
enum sb_error sb_upgrade_settle(const struct sb_upgrade *upgrade,
				struct sb_flash *devices,
				const struct sb_buffer *buffer);

/* Write a mark.  See sb_marks_write(). */
enum sb_error sb_upgrade_write(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices, enum sb_mark mark,
			       const struct sb_buffer *buffer);

/* Find whether the write of a mark had started.  See sb_marks_has_begun(). */
enum sb_error sb_upgrade_has_begun(const struct sb_upgrade *upgrade,
				   const struct sb_flash *devices,
				   enum sb_mark mark,
				   const struct sb_buffer *buffer, bool *begun);

/* Write "replacing".  See sb_marks_write_replacing(). */
enum sb_error sb_upgrade_write_replacing(const struct sb_upgrade *upgrade,
					 struct sb_flash *devices,
					 const struct sb_buffer *buffer);

/*
 * Find whether an earlier boot may have copied the whole of the new image, and
 * only have to record that.  On sectored flash, "finished" cannot be erased,
 * and the device may refuse to complete it.  The copy must not be made again on
 * every boot then.  On paged flash it is just made again.
 */
enum sb_error sb_upgrade_has_begun_to_finish(const struct sb_upgrade *upgrade,
					     const struct sb_flash *devices,
					     const struct sb_buffer *buffer,
					     bool *begun);

/* Write "closed" if it is needed.  See sb_marks_close(). */
enum sb_error sb_upgrade_close(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices,
			       const struct sb_buffer *buffer);

/* Erase the table and the marks.  See sb_marks_erase_all(). */
enum sb_error sb_upgrade_erase_all(const struct sb_upgrade *upgrade,
				   struct sb_flash *devices,
				   const struct sb_buffer *buffer);

/* Check that nothing is there.  See sb_marks_check_erased(). */
enum sb_error sb_upgrade_check_erased(const struct sb_upgrade *upgrade,
				      const struct sb_flash *devices,
				      const struct sb_buffer *buffer);

#endif

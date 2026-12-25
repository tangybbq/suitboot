/* SPDX-License-Identifier: Apache-2.0 */

/* The upgrade that the table and the marks describe. */

#ifndef SB_SRC_UPGRADE_H
#define SB_SRC_UPGRADE_H

#include <stdbool.h>

#include "marks.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"
#include "suitboot/table.h"

/*
 * An upgrade that has a valid table, and the marks that it had when it was
 * opened.
 */
struct sb_upgrade {
	struct sb_table table;
	struct sb_marks marks;
	struct sb_found found;
};

/*
 * Find the table, and then the marks that belong to it.  This fails with
 * SB_ERROR_INVALID_TABLE if there is no valid table.  No mark means anything
 * without one.  Success has to be paired with sb_upgrade_deinit().
 */
enum sb_error sb_upgrade_open(struct sb_upgrade *upgrade,
			      const struct sb_flash *devices,
			      const struct sb_layout *layout,
			      struct sb_buffer *buffer);
void sb_upgrade_deinit(struct sb_upgrade *upgrade);

/* The table. */
const struct sb_table *sb_upgrade_table(const struct sb_upgrade *upgrade);

/* Whether it had a mark. */
bool sb_upgrade_has(const struct sb_upgrade *upgrade, enum sb_mark mark);

/* Whether nothing is left to do. */
bool sb_upgrade_is_over(const struct sb_upgrade *upgrade);

/* Whether it was requested, and something is left to do. */
bool sb_upgrade_is_under_way(const struct sb_upgrade *upgrade);

/* Write a mark.  See sb_marks_write(). */
enum sb_error sb_upgrade_write(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices, enum sb_mark mark,
			       const struct sb_buffer *buffer);

/* Write what a mark lacks.  See sb_marks_complete(). */
enum sb_error sb_upgrade_complete(const struct sb_upgrade *upgrade,
				  struct sb_flash *devices, enum sb_mark mark,
				  const struct sb_buffer *buffer);

/* Write "closed" if it is needed.  See sb_marks_close(). */
enum sb_error sb_upgrade_close(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices,
			       const struct sb_buffer *buffer);

#endif

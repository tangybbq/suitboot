/* SPDX-License-Identifier: Apache-2.0 */

#include "upgrade.h"

#include "table.h"

/* Open the table, and find its marks, once it is known where they are. */
static enum sb_error open_table(struct sb_upgrade *upgrade,
				const struct sb_flash *devices,
				const struct sb_layout *layout,
				struct sb_buffer *buffer)
{
	enum sb_error error =
		sb_table_open(&upgrade->table, devices, layout, buffer);
	if (error != SB_OK) {
		return error;
	}
	error = sb_marks_find(&upgrade->marks, devices,
			      sb_table_id(&upgrade->table), buffer,
			      &upgrade->found);
	if (error != SB_OK) {
		sb_table_deinit(&upgrade->table);
	}
	return error;
}

enum sb_error sb_upgrade_open(struct sb_upgrade *upgrade,
			      const struct sb_flash *devices,
			      const struct sb_layout *layout,
			      struct sb_buffer *buffer)
{
	enum sb_error error = sb_marks_init(&upgrade->marks, layout);
	if (error != SB_OK) {
		return error;
	}
	error = open_table(upgrade, devices, layout, buffer);
	if (error != SB_OK) {
		sb_marks_deinit(&upgrade->marks);
	}
	return error;
}

void sb_upgrade_deinit(struct sb_upgrade *upgrade)
{
	sb_table_deinit(&upgrade->table);
	sb_marks_deinit(&upgrade->marks);
}

const struct sb_table *sb_upgrade_table(const struct sb_upgrade *upgrade)
{
	return &upgrade->table;
}

bool sb_upgrade_has(const struct sb_upgrade *upgrade, enum sb_mark mark)
{
	return sb_found_has(&upgrade->found, mark);
}

bool sb_upgrade_is_over(const struct sb_upgrade *upgrade)
{
	return sb_upgrade_has(upgrade, SB_MARK_FINISHED) ||
	       sb_upgrade_has(upgrade, SB_MARK_CLOSED);
}

bool sb_upgrade_is_under_way(const struct sb_upgrade *upgrade)
{
	return !sb_upgrade_is_over(upgrade) &&
	       !sb_found_is_empty(&upgrade->found);
}

enum sb_task sb_upgrade_task(const struct sb_upgrade *upgrade,
			     enum sb_direction *direction)
{
	bool confirmed = sb_upgrade_has(upgrade, SB_MARK_CONFIRMED);
	if (sb_upgrade_is_over(upgrade)) {
		return SB_TASK_SETTLE;
	}
	if (sb_upgrade_has(upgrade, SB_MARK_REVERT) ||
	    (sb_upgrade_has(upgrade, SB_MARK_TESTING) && !confirmed)) {
		*direction = SB_DIRECTION_REVERT;
		return SB_TASK_SWAP;
	}
	if (confirmed) {
		return SB_TASK_SETTLE;
	}
	if (sb_upgrade_has(upgrade, SB_MARK_STARTED) ||
	    sb_upgrade_has(upgrade, SB_MARK_REQUESTED)) {
		*direction = SB_DIRECTION_INSTALL;
		return SB_TASK_SWAP;
	}
	/* The request was not completed. */
	return SB_TASK_SETTLE;
}

/* Write what a mark lacks.  See sb_marks_complete(). */
static enum sb_error complete(const struct sb_upgrade *upgrade,
			      struct sb_flash *devices, enum sb_mark mark,
			      const struct sb_buffer *buffer)
{
	return sb_marks_complete(&upgrade->marks, devices,
				 sb_table_id(&upgrade->table), mark, buffer);
}

enum sb_error sb_upgrade_settle(const struct sb_upgrade *upgrade,
				struct sb_flash *devices,
				const struct sb_buffer *buffer)
{
	if (sb_upgrade_has(upgrade, SB_MARK_CLOSED)) {
		/* "Finished" may be partly erased, so leave it alone. */
		return SB_OK;
	}
	if (sb_upgrade_has(upgrade, SB_MARK_FINISHED)) {
		return complete(upgrade, devices, SB_MARK_FINISHED, buffer);
	}
	if (sb_upgrade_has(upgrade, SB_MARK_CONFIRMED)) {
		enum sb_error error =
			complete(upgrade, devices, SB_MARK_CONFIRMED, buffer);
		if (error != SB_OK) {
			return error;
		}
		return sb_upgrade_write(upgrade, devices, SB_MARK_FINISHED,
					buffer);
	}
	return SB_OK;
}

enum sb_error sb_upgrade_write(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices, enum sb_mark mark,
			       const struct sb_buffer *buffer)
{
	return sb_marks_write(&upgrade->marks, devices,
			      sb_table_id(&upgrade->table), mark, buffer);
}

enum sb_error sb_upgrade_close(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices,
			       const struct sb_buffer *buffer)
{
	return sb_marks_close(&upgrade->marks, devices,
			      sb_table_id(&upgrade->table), buffer);
}

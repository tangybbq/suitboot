/* SPDX-License-Identifier: Apache-2.0 */

#include "upgrade.h"

enum sb_error sb_upgrade_open(struct sb_upgrade *upgrade,
			      const struct sb_flash *devices,
			      const struct sb_layout *layout,
			      const struct sb_buffer *buffer)
{
	enum sb_error error = sb_marks_init(&upgrade->marks, layout);
	if (error != SB_OK) {
		return error;
	}
	error = sb_marks_find(&upgrade->marks, devices, buffer,
			      &upgrade->found);
	if (error == SB_OK) {
		error = sb_marks_is_finish_in_doubt(&upgrade->marks, devices,
						    &upgrade->found, buffer,
						    &upgrade->is_in_doubt);
	}
	if (error != SB_OK) {
		sb_marks_deinit(&upgrade->marks);
	}
	return error;
}

void sb_upgrade_deinit(struct sb_upgrade *upgrade)
{
	sb_marks_deinit(&upgrade->marks);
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
	if (upgrade->is_in_doubt) {
		return SB_TASK_REPLACE;
	}
	if (sb_upgrade_is_over(upgrade)) {
		return SB_TASK_SETTLE;
	}
	if (sb_upgrade_has(upgrade, SB_MARK_REPLACING)) {
		return SB_TASK_REPLACE;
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
	/* Nothing was requested, or not completely. */
	return SB_TASK_SETTLE;
}

/* Write what a mark lacks.  See sb_marks_complete(). */
static enum sb_error complete(const struct sb_upgrade *upgrade,
			      struct sb_flash *devices, enum sb_mark mark,
			      const struct sb_buffer *buffer)
{
	return sb_marks_complete(&upgrade->marks, devices, mark, buffer);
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
	return sb_marks_write(&upgrade->marks, devices, mark, buffer);
}

enum sb_error sb_upgrade_has_begun(const struct sb_upgrade *upgrade,
				   const struct sb_flash *devices,
				   enum sb_mark mark,
				   const struct sb_buffer *buffer, bool *begun)
{
	return sb_marks_has_begun(&upgrade->marks, devices, mark, buffer,
				  begun);
}

enum sb_error sb_upgrade_write_replacing(const struct sb_upgrade *upgrade,
					 struct sb_flash *devices,
					 const struct sb_buffer *buffer)
{
	return sb_marks_write_replacing(&upgrade->marks, devices, buffer);
}

enum sb_error sb_upgrade_has_begun_to_finish(const struct sb_upgrade *upgrade,
					     const struct sb_flash *devices,
					     const struct sb_buffer *buffer,
					     bool *begun)
{
	/* Without "replacing", it could be from a request that was refused. */
	if (!sb_upgrade_has(upgrade, SB_MARK_REPLACING)) {
		*begun = false;
		return SB_OK;
	}
	return sb_marks_has_begun_to_finish(&upgrade->marks, devices, buffer,
					    begun);
}

enum sb_error sb_upgrade_close(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices,
			       const struct sb_buffer *buffer)
{
	return sb_marks_close(&upgrade->marks, devices, buffer);
}

enum sb_error sb_upgrade_erase_all(const struct sb_upgrade *upgrade,
				   struct sb_flash *devices,
				   const struct sb_buffer *buffer)
{
	return sb_marks_erase_all(&upgrade->marks, devices,
				  sb_upgrade_is_over(upgrade), buffer);
}

enum sb_error sb_upgrade_check_erased(const struct sb_upgrade *upgrade,
				      const struct sb_flash *devices,
				      const struct sb_buffer *buffer)
{
	return sb_marks_check_erased(&upgrade->marks, devices, buffer);
}

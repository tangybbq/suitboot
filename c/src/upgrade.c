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

enum sb_error sb_upgrade_write(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices, enum sb_mark mark,
			       const struct sb_buffer *buffer)
{
	return sb_marks_write(&upgrade->marks, devices,
			      sb_table_id(&upgrade->table), mark, buffer);
}

enum sb_error sb_upgrade_complete(const struct sb_upgrade *upgrade,
				  struct sb_flash *devices, enum sb_mark mark,
				  const struct sb_buffer *buffer)
{
	return sb_marks_complete(&upgrade->marks, devices,
				 sb_table_id(&upgrade->table), mark, buffer);
}

enum sb_error sb_upgrade_close(const struct sb_upgrade *upgrade,
			       struct sb_flash *devices,
			       const struct sb_buffer *buffer)
{
	return sb_marks_close(&upgrade->marks, devices,
			      sb_table_id(&upgrade->table), buffer);
}

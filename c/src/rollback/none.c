/* SPDX-License-Identifier: Apache-2.0 */

/*
 * No rollback protection.  Any image that is authenticated can be installed, and
 * no counter is read.
 */

#include "../rollback.h"

#include <stddef.h>

enum sb_error sb_old_counter_read(struct sb_old_counter *counter,
				  const struct sb_front_end *front_end,
				  const struct sb_flash *devices,
				  const struct sb_image_view *matched)
{
	(void)front_end;
	(void)devices;
	(void)matched;
	counter->value = 0;
	return SB_OK;
}

void sb_rollback_check_init(struct sb_rollback_check *check,
			    const struct sb_front_end *front_end,
			    const struct sb_old_counter *old)
{
	(void)front_end;
	check->front_end = NULL;
	check->old = *old;
}

void sb_rollback_check_deinit(struct sb_rollback_check *check)
{
	check->front_end = NULL;
}

enum sb_error sb_rollback_check_run(const struct sb_rollback_check *check,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched)
{
	(void)check;
	(void)devices;
	(void)matched;
	return SB_OK;
}

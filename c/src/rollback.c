/* SPDX-License-Identifier: Apache-2.0 */

#include "rollback.h"

#include <stddef.h>

void sb_rollback_check_init_new(struct sb_rollback_check *check,
				const struct sb_front_end *front_end,
				const struct sb_limits *limits,
				const struct sb_old_counter *old)
{
	check->kind = SB_CHECK_NEW;
	check->front_end = front_end;
	check->limits = *limits;
	check->old = *old;
}

/* Nothing looks at the counter of the old image for the other kinds. */
static void init_without_old(struct sb_rollback_check *check,
			     enum sb_check_kind kind,
			     const struct sb_front_end *front_end,
			     const struct sb_limits *limits)
{
	check->kind = kind;
	check->front_end = front_end;
	check->limits = *limits;
	check->old.value = UINT64_MAX;
}

void sb_rollback_check_init_replace(struct sb_rollback_check *check,
				    const struct sb_front_end *front_end,
				    const struct sb_limits *limits)
{
	init_without_old(check, SB_CHECK_REPLACE, front_end, limits);
}

void sb_rollback_check_init_resume(struct sb_rollback_check *check,
				   const struct sb_front_end *front_end,
				   const struct sb_limits *limits)
{
	init_without_old(check, SB_CHECK_RESUME, front_end, limits);
}

void sb_rollback_check_deinit(struct sb_rollback_check *check)
{
	check->front_end = NULL;
}

/* SPDX-License-Identifier: Apache-2.0 */

/* What the levels without a counter in the device have in common. */

#include "../boot.h"
#include "../rollback.h"

enum sb_error sb_limits_check_start(const struct sb_limits *limits,
				    const struct sb_front_end *front_end,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched,
				    struct sb_image_counter *counter)
{
	(void)limits;
	(void)front_end;
	(void)devices;
	(void)matched;
	counter->value = 0;
	return SB_OK;
}

enum sb_error sb_boot(struct sb_flash *devices, const struct sb_layout *layout,
		      const struct sb_trust_anchor *anchors, size_t count,
		      struct sb_buffer *buffer, struct sb_start *start)
{
	const struct sb_trusted trusted = {
		.anchors = anchors,
		.count = count,
		.limits = { .lowest = 0, .highest = UINT64_MAX },
	};
	struct sb_image_counter counter;
	bool is_settled;
	return sb_run_boot(devices, layout, &trusted, buffer, start, &counter,
			   &is_settled);
}

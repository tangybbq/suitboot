/* SPDX-License-Identifier: Apache-2.0 */

/* What the entry points of all the levels of rollback protection call. */

#ifndef SB_SRC_BOOT_H
#define SB_SRC_BOOT_H

#include <stdbool.h>
#include <stddef.h>

#include "rollback.h"
#include "suitboot/boot.h"
#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * What makes the bootloader accept an image.  The anchors belong to the caller.
 */
struct sb_trusted {
	/* The image has to be authenticated by one of these. */
	const struct sb_trust_anchor *anchors;
	size_t count;
	/* What the device allows.  No image is started without this. */
	struct sb_limits limits;
};

/*
 * Do what the entry point of each level describes.
 *
 * `is_settled` is true if no upgrade was under way when this boot started, and
 * the marks that say so are complete.  Then nothing can ask for an older image,
 * now or on a later boot, and `counter` is set to that of the image to start.
 * It is false in a boot that ends an upgrade, but not in the one after it.
 */
enum sb_error sb_run_boot(struct sb_flash *devices,
			  const struct sb_layout *layout,
			  const struct sb_trusted *trusted,
			  struct sb_buffer *buffer, struct sb_start *start,
			  struct sb_image_counter *counter, bool *is_settled);

/*
 * Authenticate the image in the primary slot once more, and give its counter.
 * This is only for when sb_run_boot() gave one, and nothing was written since.
 */
enum sb_error sb_read_counter_again(struct sb_flash *devices,
				    const struct sb_layout *layout,
				    const struct sb_trusted *trusted,
				    struct sb_buffer *buffer,
				    struct sb_image_counter *counter);

#endif

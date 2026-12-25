/* SPDX-License-Identifier: Apache-2.0 */

/*
 * What the application does to upgrade itself.
 *
 * These are stubs, and their signatures are provisional.
 */

#ifndef SUITBOOT_APPLICATION_H
#define SUITBOOT_APPLICATION_H

#include <stddef.h>

#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * Ask for the image in the upgrade slot to be installed at the next boot.
 * The image starts at the second page of the slot.
 */
enum sb_error sb_request(struct sb_flash *devices, size_t count,
			 const struct sb_layout *layout);

/* Keep the image that is running, instead of reverting at the next boot. */
enum sb_error sb_confirm(struct sb_flash *devices, size_t count,
			 const struct sb_layout *layout);

/* Clear the upgrade slot, once an upgrade has finished. */
enum sb_error sb_clean_up(struct sb_flash *devices, size_t count,
			  const struct sb_layout *layout);

#endif

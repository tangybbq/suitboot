/* SPDX-License-Identifier: Apache-2.0 */

/* What the bootloader does. */

#ifndef SUITBOOT_BOOT_H
#define SUITBOOT_BOOT_H

#include <stddef.h>

#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * Start, resume or revert an upgrade as needed, leaving the image to run in
 * the primary slot.
 *
 * This is a stub, and its signature is provisional.
 */
enum sb_error sb_boot(struct sb_flash *devices, size_t count,
		      const struct sb_layout *layout);

#endif

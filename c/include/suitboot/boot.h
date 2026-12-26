/* SPDX-License-Identifier: Apache-2.0 */

/* What the bootloader does. */

#ifndef SUITBOOT_BOOT_H
#define SUITBOOT_BOOT_H

#include "suitboot/buffer.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"
#include "suitboot/layout.h"

/*
 * Install, resume, finish or revert an upgrade, as the table and the marks in
 * the upgrade slot say.  docs/swap.md describes the decision.  The devices are
 * those that the layout was initialized with.  psa_crypto_init() has to have
 * succeeded before this (see suitboot/hash.h).
 *
 * THIS DOES NOT AUTHENTICATE ANYTHING, AND DOES NOT START AN IMAGE.  The table
 * and the marks can be forged, so success says nothing about whether the image
 * in the primary slot can be trusted.  Until this library can authenticate it,
 * the caller must not start it.
 *
 * If this succeeds, there is nothing more to do in this boot, and nothing in
 * the primary slot is left unstable.  If there was an upgrade, the slot has a
 * whole image: the new one if it is to be tested or was confirmed, or the old
 * one if it was reverted.  An image that is being tested is reverted by the
 * next call, unless sb_confirm() comes first.  If there was no upgrade,
 * nothing was changed, and this has not looked at what the slot has.
 *
 * If this fails, the primary slot may have parts of both images.  With
 * SB_ERROR_PAGE_MISMATCH, a page is not what the table says.  Everything is
 * then left as it is, and later calls normally fail in the same way.  With
 * SB_ERROR_CRYPTO, the platform failed.  Like a loss of power, this can be at
 * any point, and the next boot resumes from there.
 */
enum sb_error sb_boot(struct sb_flash *devices, const struct sb_layout *layout,
		      struct sb_buffer *buffer);

#endif

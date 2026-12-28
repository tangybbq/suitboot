/* SPDX-License-Identifier: Apache-2.0 */

/* The error type, which everything shares. */

#ifndef SUITBOOT_ERROR_H
#define SUITBOOT_ERROR_H

/*
 * Why an operation failed.  Every function that can fail returns this, and
 * gives any result through an out-parameter, which is only set on success.
 *
 * The values after SB_OK correspond one to one to the variants of `Error`
 * in Rust.  Change both together.
 */
enum sb_error {
	SB_OK = 0,

	/*
	 * Power was lost during the operation.  Only simulated flash returns
	 * this.  It stands for the code no longer running, so it must always
	 * be passed up to the caller, and never handled.  No flash operation
	 * may follow it.
	 */
	SB_ERROR_POWER_LOSS = 1,

	/*
	 * The data could not be corrected by the part's ECC.  This says that
	 * the contents are bad, and not that the device is faulty.  Recovery
	 * treats it like any other wrong contents.
	 */
	SB_ERROR_ECC = 2,

	/* The device failed in some other way. */
	SB_ERROR_DEVICE = 3,

	/* A slot names a device that does not exist. */
	SB_ERROR_UNKNOWN_DEVICE = 4,

	/* A slot is empty, or is not made up of whole pages. */
	SB_ERROR_SLOT_ALIGNMENT = 5,

	/* A slot goes past the end of its device. */
	SB_ERROR_SLOT_BOUNDS = 6,

	/* The devices holding the slots differ in erase size. */
	SB_ERROR_ERASE_SIZE_MISMATCH = 7,

	/* The slots overlap. */
	SB_ERROR_SLOT_OVERLAP = 8,

	/*
	 * The slots are too small for any image, once the trailer and the
	 * page that the swap needs are left out, or a page is too small for a
	 * mark.
	 */
	SB_ERROR_SLOT_TOO_SMALL = 9,

	/* The buffer is smaller than the minimum. */
	SB_ERROR_BUFFER_TOO_SMALL = 10,

	/* An image is empty, or larger than the slots have room for. */
	SB_ERROR_IMAGE_SIZE = 11,

	/*
	 * The place for the hash table, the marks, or the copy of the end of
	 * the old image is not blank.  What was there has to be erased first.
	 */
	SB_ERROR_NOT_ERASED = 12,

	/* There is no hash table, or it is not one that this code can use. */
	SB_ERROR_INVALID_TABLE = 13,

	/*
	 * A page does not match its hash in the table, so it was not copied,
	 * or the copy is wrong.
	 */
	SB_ERROR_PAGE_MISMATCH = 14,

	/*
	 * An upgrade has been requested and has not finished, so what it needs
	 * cannot be erased or replaced.
	 */
	SB_ERROR_UPGRADE_IN_PROGRESS = 15,

	/*
	 * An image is not one that can be trusted: it has no valid signature,
	 * its digest is wrong, or it cannot be read.
	 */
	SB_ERROR_NOT_AUTHENTICATED = 16,

	/*
	 * The metadata of an image has a command that is not supported, or
	 * that is not allowed at that point.
	 */
	SB_ERROR_COMMAND_REFUSED = 17,

	/* The metadata of an image refers to something outside of it. */
	SB_ERROR_IMAGE_BOUNDS = 18,

	/*
	 * The PSA Crypto API could not calculate something.  This is a failure
	 * of the platform, and says nothing about any image or about what is
	 * in flash, so nothing may be changed because of it.  The Rust
	 * implementation never returns this.
	 */
	SB_ERROR_CRYPTO = 19,

	/*
	 * The security counter of an image is too low.  The image may be
	 * authentic, but it is older than what the rollback protection allows.
	 */
	SB_ERROR_TOO_OLD = 20,
};

#endif

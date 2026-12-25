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

	/* The operation is a stub. */
	SB_ERROR_NOT_IMPLEMENTED = 4,

	/* A slot names a device that does not exist. */
	SB_ERROR_UNKNOWN_DEVICE = 5,

	/* A slot is empty, or is not made up of whole pages. */
	SB_ERROR_SLOT_ALIGNMENT = 6,

	/* A slot goes past the end of its device. */
	SB_ERROR_SLOT_BOUNDS = 7,

	/* The devices holding the slots differ in erase size. */
	SB_ERROR_ERASE_SIZE_MISMATCH = 8,

	/* The slots overlap. */
	SB_ERROR_SLOT_OVERLAP = 9,

	/*
	 * The slots are too small for any image, once the trailer and the
	 * page that the swap needs are left out, or a page is too small for a
	 * mark.
	 */
	SB_ERROR_SLOT_TOO_SMALL = 10,

	/* The buffer is smaller than the minimum. */
	SB_ERROR_BUFFER_TOO_SMALL = 11,

	/* An image has no pages, or more than the slots have room for. */
	SB_ERROR_PAGE_COUNT = 12,

	/*
	 * The place for the hash table or the marks is not blank.  What was
	 * there has to be cleaned up first.
	 */
	SB_ERROR_NOT_ERASED = 13,

	/* There is no hash table, or it is not one that this code can use. */
	SB_ERROR_INVALID_TABLE = 14,

	/*
	 * A page does not match its hash in the table, so it was not copied,
	 * or the copy is wrong.
	 */
	SB_ERROR_PAGE_MISMATCH = 15,

	/*
	 * An upgrade has been requested and has not finished, so what it needs
	 * cannot be erased or replaced.
	 */
	SB_ERROR_UPGRADE_IN_PROGRESS = 16,
};

#endif

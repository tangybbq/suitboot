/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The items of CBOR, read from an image.
 *
 * Only the deterministic encoding of RFC 8949, section 4.2.1, is accepted, and
 * only the types that SUIT uses here.  The order of the keys in a map is left
 * to what reads the map.
 *
 * Nothing here loops over a count, or goes into an item that contains others.
 * The caller does that, and knows how deep it goes.
 *
 * Whatever is wrong with the data gives SB_ERROR_NOT_AUTHENTICATED.  Errors
 * from reading are passed up as they are.
 */

#ifndef SB_SRC_FRONT_END_SUIT_CBOR_H
#define SB_SRC_FRONT_END_SUIT_CBOR_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "../../image.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"

/* Fail with SB_ERROR_NOT_AUTHENTICATED unless this holds. */
enum sb_error sb_cbor_require(bool holds);

/*
 * A part of an image.  Its end is a uint32_t as well.  This is a plain value,
 * which refers to nothing.  It may be copied, and needs no deinit.
 */
struct sb_range {
	uint32_t offset;
	uint32_t len;
};

/*
 * This fails with SB_ERROR_IMAGE_BOUNDS if the end is not a uint32_t.  It does
 * not check that the range is within the image, as reading it does.
 */
enum sb_error sb_range_init(struct sb_range *range, uint32_t offset,
			    uint32_t len);

/* Where it starts, from the beginning of the image. */
uint32_t sb_range_offset(const struct sb_range *range);

/* The size in bytes. */
uint32_t sb_range_len(const struct sb_range *range);

/* The types of items.  The values are those of the encoding. */
enum sb_cbor_major {
	/* An integer that is not negative. */
	SB_CBOR_UINT = 0,
	/* The integer that is this much less than -1. */
	SB_CBOR_NEGATIVE = 1,
	/* The size of a byte string.  The bytes are next. */
	SB_CBOR_BYTES = 2,
	/* The size of a text.  Nothing accepts one. */
	SB_CBOR_TEXT = 3,
	/* How many items an array has.  They are next. */
	SB_CBOR_ARRAY = 4,
	/* How many pairs a map has.  They are next. */
	SB_CBOR_MAP = 5,
	/* A tag, for the item that is next. */
	SB_CBOR_TAG = 6,
	/*
	 * One of the simple values.  A float is read as this too, with a number
	 * that none of those below has.
	 */
	SB_CBOR_SIMPLE = 7,
};

/* The numbers of two of the simple values. */
#define SB_CBOR_TRUE 21
#define SB_CBOR_NULL 22

/*
 * What an item starts with: its type and a number.  This is a plain value,
 * which refers to nothing.  It may be copied, and needs no deinit.
 */
struct sb_cbor_head {
	enum sb_cbor_major major;
	uint64_t value;
};

/*
 * The items in a range of an image that have not been read yet.
 *
 * This only refers to the devices and the image, which have to outlive it.  It
 * may be copied, and needs no deinit.
 */
struct sb_cbor {
	const struct sb_flash *devices;
	const struct sb_image_view *image;
	/* Where the next one is, which is never after the end. */
	uint32_t at;
	uint32_t end;
};

void sb_cbor_init(struct sb_cbor *cbor, const struct sb_flash *devices,
		  const struct sb_image_view *image,
		  const struct sb_range *range);

/* The items in a byte string of the same image as `outer`. */
void sb_cbor_init_within(struct sb_cbor *cbor, const struct sb_cbor *outer,
			 const struct sb_range *range);

/* What has not been read yet. */
struct sb_range sb_cbor_rest(const struct sb_cbor *cbor);

/* Check that nothing is left. */
enum sb_error sb_cbor_end(const struct sb_cbor *cbor);

/*
 * Read the head of the next item.  This is the only place that decides what
 * type an item has, so an error from reading is never taken for one.
 */
enum sb_error sb_cbor_head(struct sb_cbor *cbor, struct sb_cbor_head *head);

/* Read heads that have to be exactly these. */
enum sb_error sb_cbor_expect(struct sb_cbor *cbor,
			     const struct sb_cbor_head *heads, size_t count);

/* Read an integer that is not negative. */
enum sb_error sb_cbor_uint(struct sb_cbor *cbor, uint64_t *value);

/* The same, for one that has to fit in 32 bits. */
enum sb_error sb_cbor_uint32(struct sb_cbor *cbor, uint32_t *value);

/* Read a byte string, and give where the bytes are. */
enum sb_error sb_cbor_bytes(struct sb_cbor *cbor, struct sb_range *range);

/* The same, for one that has to have this size. */
enum sb_error sb_cbor_bytes_of(struct sb_cbor *cbor, uint32_t len,
			       struct sb_range *range);

/*
 * Read the head of an array, and give how many items it has.  That can be more
 * than there is data for.
 */
enum sb_error sb_cbor_array(struct sb_cbor *cbor, uint32_t *count);

/*
 * Read the head of a map, and give how many pairs it has.  That can be more
 * than there is data for.
 */
enum sb_error sb_cbor_map(struct sb_cbor *cbor, uint32_t *count);

/* Read a byte string that has to have one byte, and give that. */
enum sb_error sb_cbor_byte(struct sb_cbor *cbor, uint8_t *byte);

/*
 * Read all of a range of the same image.  This does not depend on what has been
 * read so far.
 */
enum sb_error sb_cbor_read(const struct sb_cbor *cbor,
			   const struct sb_range *range, uint8_t *data);

#endif

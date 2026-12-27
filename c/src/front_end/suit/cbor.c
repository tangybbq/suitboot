/* SPDX-License-Identifier: Apache-2.0 */

#include "cbor.h"

/* The most that the head of an item takes. */
#define LONGEST_HEAD 9

enum sb_error sb_cbor_require(bool holds)
{
	return holds ? SB_OK : SB_ERROR_NOT_AUTHENTICATED;
}

enum sb_error sb_range_init(struct sb_range *range, uint32_t offset,
			    uint32_t len)
{
	if (len > UINT32_MAX - offset) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	*range = (struct sb_range){ .offset = offset, .len = len };
	return SB_OK;
}

uint32_t sb_range_offset(const struct sb_range *range)
{
	return range->offset;
}

uint32_t sb_range_len(const struct sb_range *range)
{
	return range->len;
}

void sb_cbor_init(struct sb_cbor *cbor, const struct sb_flash *devices,
		  const struct sb_image_view *image,
		  const struct sb_range *range)
{
	*cbor = (struct sb_cbor){
		.devices = devices,
		.image = image,
		.at = range->offset,
		/* sb_range_init() makes sure that this cannot overflow. */
		.end = range->offset + range->len,
	};
}

void sb_cbor_init_within(struct sb_cbor *cbor, const struct sb_cbor *outer,
			 const struct sb_range *range)
{
	sb_cbor_init(cbor, outer->devices, outer->image, range);
}

struct sb_range sb_cbor_rest(const struct sb_cbor *cbor)
{
	return (struct sb_range){
		.offset = cbor->at,
		.len = cbor->end - cbor->at,
	};
}

enum sb_error sb_cbor_end(const struct sb_cbor *cbor)
{
	return sb_cbor_require(cbor->at == cbor->end);
}

enum sb_error sb_cbor_head(struct sb_cbor *cbor, struct sb_cbor_head *head)
{
	uint32_t len = cbor->end - cbor->at;
	if (len == 0) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	if (len > LONGEST_HEAD) {
		len = LONGEST_HEAD;
	}
	uint8_t data[LONGEST_HEAD];
	enum sb_error error = sb_image_view_read(cbor->image, cbor->devices,
						 cbor->at, data, len);
	if (error != SB_OK) {
		return error;
	}

	uint32_t info = data[0] & 0x1f;
	uint64_t value = info;
	uint32_t extra = 0;
	if (info >= 24) {
		/* The others are reserved, or for an indefinite length. */
		if (info > 27) {
			return SB_ERROR_NOT_AUTHENTICATED;
		}
		extra = UINT32_C(1) << (info - 24);
		if (extra >= len) {
			return SB_ERROR_NOT_AUTHENTICATED;
		}
		value = 0;
		for (uint32_t i = 1; i <= extra; i++) {
			value = value << 8 | data[i];
		}
		/* It must not fit in the next shorter form. */
		bool is_shortest = extra == 1 ? value >= 24 :
						value >> (extra * 4) != 0;
		if (!is_shortest) {
			return SB_ERROR_NOT_AUTHENTICATED;
		}
	}
	head->major = (enum sb_cbor_major)(data[0] >> 5);
	head->value = value;
	cbor->at += 1 + extra;
	return SB_OK;
}

enum sb_error sb_cbor_expect(struct sb_cbor *cbor,
			     const struct sb_cbor_head *heads, size_t count)
{
	for (size_t i = 0; i < count; i++) {
		struct sb_cbor_head head;
		enum sb_error error = sb_cbor_head(cbor, &head);
		if (error != SB_OK) {
			return error;
		}
		if (head.major != heads[i].major ||
		    head.value != heads[i].value) {
			return SB_ERROR_NOT_AUTHENTICATED;
		}
	}
	return SB_OK;
}

/* Read the head of an item of this type, and give its number. */
static enum sb_error read_typed(struct sb_cbor *cbor, enum sb_cbor_major major,
				uint64_t *value)
{
	struct sb_cbor_head head;
	enum sb_error error = sb_cbor_head(cbor, &head);
	if (error != SB_OK) {
		return error;
	}
	if (head.major != major) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	*value = head.value;
	return SB_OK;
}

/*
 * The same, for a number that has to fit in 32 bits.  Nothing that does not is
 * accepted, apart from the sequence number.
 */
static enum sb_error read_typed32(struct sb_cbor *cbor,
				  enum sb_cbor_major major, uint32_t *value)
{
	uint64_t whole;
	enum sb_error error = read_typed(cbor, major, &whole);
	if (error != SB_OK) {
		return error;
	}
	if (whole > UINT32_MAX) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	*value = (uint32_t)whole;
	return SB_OK;
}

enum sb_error sb_cbor_uint(struct sb_cbor *cbor, uint64_t *value)
{
	return read_typed(cbor, SB_CBOR_UINT, value);
}

enum sb_error sb_cbor_uint32(struct sb_cbor *cbor, uint32_t *value)
{
	return read_typed32(cbor, SB_CBOR_UINT, value);
}

enum sb_error sb_cbor_bytes(struct sb_cbor *cbor, struct sb_range *range)
{
	uint32_t len;
	enum sb_error error = read_typed32(cbor, SB_CBOR_BYTES, &len);
	if (error != SB_OK) {
		return error;
	}
	if (len > cbor->end - cbor->at) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	*range = (struct sb_range){ .offset = cbor->at, .len = len };
	cbor->at += len;
	return SB_OK;
}

enum sb_error sb_cbor_bytes_of(struct sb_cbor *cbor, uint32_t len,
			       struct sb_range *range)
{
	struct sb_range found;
	enum sb_error error = sb_cbor_bytes(cbor, &found);
	if (error != SB_OK) {
		return error;
	}
	if (found.len != len) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	*range = found;
	return SB_OK;
}

enum sb_error sb_cbor_array(struct sb_cbor *cbor, uint32_t *count)
{
	return read_typed32(cbor, SB_CBOR_ARRAY, count);
}

enum sb_error sb_cbor_map(struct sb_cbor *cbor, uint32_t *count)
{
	return read_typed32(cbor, SB_CBOR_MAP, count);
}

enum sb_error sb_cbor_byte(struct sb_cbor *cbor, uint8_t *byte)
{
	struct sb_range range;
	enum sb_error error = sb_cbor_bytes_of(cbor, 1, &range);
	if (error != SB_OK) {
		return error;
	}
	return sb_cbor_read(cbor, &range, byte);
}

enum sb_error sb_cbor_read(const struct sb_cbor *cbor,
			   const struct sb_range *range, uint8_t *data)
{
	return sb_image_view_read(cbor->image, cbor->devices, range->offset,
				  data, range->len);
}

/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The image format of MCUboot: a header, the body, and then TLVs.
 *
 * The signature is over the digest of the image, which is in a TLV.  This only
 * checks the signature.  The executor compares the image with the digest, which
 * covers the header, the body and the protected TLVs.  Until then, those are
 * only used to locate things, and to refuse the image.  The security counter is
 * a protected TLV, so it is only read after that.
 *
 * Refusing is safe before the digest has matched.  If something was changed to
 * hide a reason to refuse, the digest does not match, so the image is refused
 * anyway.  If it was changed to give a reason, the image is not the one that
 * was signed.
 *
 * All sizes and offsets are from the image, so nothing is done with one before
 * it was checked.
 */

#include "suitboot/front_end/mcuboot.h"

#include "../buffer.h"
#include "../front_end.h"
#include "../signature.h"

#define MAGIC UINT32_C(0x96f3b83d)
#define HEADER_SIZE UINT32_C(32)

/* What an area of TLVs starts with, before its size. */
#define PROTECTED_MAGIC 0x6908
#define UNPROTECTED_MAGIC 0x6907

/*
 * The size of what is before the TLVs of an area, and of what is before the
 * data of a TLV.
 */
#define INFO_SIZE UINT32_C(4)
#define TLV_SIZE UINT32_C(4)

/* The types of TLV that matter here.  All others are ignored. */
#define KEY_HASH 0x01
#define SHA256 0x10
#define SHA384 0x11
#define SHA512 0x12
#define ECDSA_SIGNATURE 0x22
#define DEPENDENCY 0x40
#define COUNTER 0x50

/* The size of the security counter. */
#define COUNTER_SIZE UINT32_C(4)

/*
 * How many signatures are tried.  Each one takes a long time, and there is room
 * in the TLVs for more than a thousand that are wrong.
 */
#define MOST_TRIES 8

enum sb_error sb_trust_anchor_from_spki(struct sb_trust_anchor *anchor,
					const uint8_t *der, size_t len,
					bool *valid)
{
	*valid = false;
	/* Neither of these has an algorithm, so nothing can match them. */
	*anchor = (struct sb_trust_anchor){ 0 };
	struct sb_trust_anchor found = { 0 };
	bool key_valid;
	enum sb_error error =
		sb_public_key_from_spki(&found.key, der, len, &key_valid);
	if (error != SB_OK || !key_valid) {
		return error;
	}
	error = sb_public_key_digest(&found.key, der, len, &found.hash);
	if (error != SB_OK) {
		return error;
	}
	*anchor = found;
	*valid = true;
	return SB_OK;
}

void sb_trust_anchor_deinit(struct sb_trust_anchor *anchor)
{
	*anchor = (struct sb_trust_anchor){ 0 };
}

/* A number at a fixed place in one of the structures. */
static uint16_t u16_at(const uint8_t *data, size_t at)
{
	return (uint16_t)(data[at] | (uint16_t)(data[at + 1] << 8));
}

/* The same, for a larger one. */
static uint32_t u32_at(const uint8_t *data, size_t at)
{
	return u16_at(data, at) | ((uint32_t)u16_at(data, at + 2) << 16);
}

/*
 * What is needed from the header.  The version and the load address are not
 * used.
 */
struct header {
	/*
	 * The size of the header, with what it is padded with.  The body starts
	 * after that.
	 */
	uint32_t size;
	uint32_t protected_size;
	uint32_t body_size;
};

static enum sb_error read_header(struct header *header,
				 const struct sb_flash *devices,
				 const struct sb_image_view *image)
{
	uint8_t data[HEADER_SIZE];
	enum sb_error error =
		sb_image_view_read(image, devices, 0, data, sizeof(data));
	if (error != SB_OK) {
		return error;
	}
	header->size = u16_at(data, 8);
	header->protected_size = u16_at(data, 10);
	header->body_size = u32_at(data, 12);
	/*
	 * No flags are supported.  Each one that is defined says that the image
	 * cannot simply be started where it is.
	 */
	uint32_t flags = u32_at(data, 16);
	if (u32_at(data, 0) != MAGIC || flags != 0) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	/* Without a body, the image would start in its TLVs. */
	if (header->size < HEADER_SIZE || header->body_size == 0) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	return SB_OK;
}

/* One TLV, whose data is within its area. */
struct tlv {
	uint16_t kind;
	/* Where the data is in the image. */
	uint32_t offset;
	uint32_t len;
};

/*
 * The TLVs of an area that have not been read yet.  A copy goes over the same
 * ones again.
 */
struct tlvs {
	/* Where the next one is, which is never after the end. */
	uint32_t at;
	/* Where the area ends, which is within the image. */
	uint32_t end;
};

/* Find the area that starts at `start`. */
static enum sb_error open_tlvs(struct tlvs *tlvs,
			       const struct sb_flash *devices,
			       const struct sb_image_view *image,
			       uint32_t start, uint16_t magic)
{
	uint8_t info[INFO_SIZE];
	enum sb_error error =
		sb_image_view_read(image, devices, start, info, sizeof(info));
	if (error != SB_OK) {
		return error;
	}
	uint32_t size = u16_at(info, 2);
	if (u16_at(info, 0) != magic || size < INFO_SIZE) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	/* What was read is within the image, so this cannot overflow. */
	if (size > sb_image_view_size(image) - start) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	tlvs->at = start + INFO_SIZE;
	tlvs->end = start + size;
	return SB_OK;
}

/*
 * Give the next TLV.  At the end, this sets `found` to false.  It fails if the
 * TLV is not all there.
 */
static enum sb_error next_tlv(struct tlvs *tlvs,
			      const struct sb_flash *devices,
			      const struct sb_image_view *image,
			      struct tlv *tlv, bool *found)
{
	*found = false;
	uint32_t left = tlvs->end - tlvs->at;
	if (left == 0) {
		return SB_OK;
	}
	if (left < TLV_SIZE) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	uint8_t data[TLV_SIZE];
	enum sb_error error = sb_image_view_read(image, devices, tlvs->at, data,
						 sizeof(data));
	if (error != SB_OK) {
		return error;
	}
	tlv->kind = u16_at(data, 0);
	tlv->offset = tlvs->at + TLV_SIZE;
	tlv->len = u16_at(data, 2);
	if (tlv->len > left - TLV_SIZE) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	tlvs->at = tlv->offset + tlv->len;
	*found = true;
	return SB_OK;
}

/*
 * Check that the protected TLVs are well formed, and have nothing that is
 * refused.  This sets `has_counter` to whether there is a security counter.  If
 * so, `counter` is that, and it has the right size.  Its value is not read.
 *
 * What belongs in the other area is refused here, instead of being ignored.
 * No proper image has it.  Something else that reads the image could find the
 * wrong one, and disagree on what was signed.
 */
static enum sb_error check_protected(const struct sb_flash *devices,
				     const struct sb_image_view *image,
				     struct tlvs tlvs, struct tlv *counter,
				     bool *has_counter)
{
	*has_counter = false;
	struct tlv tlv;
	bool found;
	enum sb_error error = next_tlv(&tlvs, devices, image, &tlv, &found);
	while (error == SB_OK && found) {
		switch (tlv.kind) {
		case COUNTER:
			if (*has_counter || tlv.len != COUNTER_SIZE) {
				return SB_ERROR_NOT_AUTHENTICATED;
			}
			*counter = tlv;
			*has_counter = true;
			break;
		case KEY_HASH:
		case SHA256:
		case SHA384:
		case SHA512:
		case ECDSA_SIGNATURE:
		case DEPENDENCY:
			return SB_ERROR_NOT_AUTHENTICATED;
		default:
			break;
		}
		error = next_tlv(&tlvs, devices, image, &tlv, &found);
	}
	return error;
}

/* Read a SHA-256 digest. */
static enum sb_error read_sha256(const struct sb_flash *devices,
				 const struct sb_image_view *image,
				 const struct tlv *tlv,
				 struct sb_digest *digest)
{
	uint8_t bytes[SB_SHA256_SIZE];
	if (tlv->len != sizeof(bytes)) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	enum sb_error error = sb_image_view_read(image, devices, tlv->offset,
						 bytes, sizeof(bytes));
	if (error == SB_OK) {
		sb_digest_init_sha256(digest, bytes);
	}
	return error;
}

/*
 * Check that the unprotected TLVs are well formed, and find the only digest.  A
 * security counter is refused here, as nothing covers it.
 */
static enum sb_error find_digest(const struct sb_flash *devices,
				 const struct sb_image_view *image,
				 struct tlvs tlvs, struct sb_digest *digest)
{
	bool has_digest = false;
	struct tlv tlv;
	bool found;
	enum sb_error error = next_tlv(&tlvs, devices, image, &tlv, &found);
	while (error == SB_OK && found) {
		switch (tlv.kind) {
		case SHA256:
			if (has_digest) {
				return SB_ERROR_NOT_AUTHENTICATED;
			}
			error = read_sha256(devices, image, &tlv, digest);
			if (error != SB_OK) {
				return error;
			}
			has_digest = true;
			break;
		case SHA384:
		case SHA512:
		case DEPENDENCY:
		case COUNTER:
			return SB_ERROR_NOT_AUTHENTICATED;
		default:
			break;
		}
		error = next_tlv(&tlvs, devices, image, &tlv, &found);
	}
	if (error != SB_OK) {
		return error;
	}
	return has_digest ? SB_OK : SB_ERROR_NOT_AUTHENTICATED;
}

/*
 * Find the key that has the hash in this TLV.  The result is NULL if none does.
 * `buf` has room for the longest signature.
 */
static enum sb_error select_key(const struct sb_flash *devices,
				const struct sb_image_view *image,
				const struct tlv *tlv,
				const struct sb_trust_anchor *anchors,
				size_t count, uint8_t *buf,
				const struct sb_trust_anchor **selected)
{
	*selected = NULL;
	if (tlv->len > SB_LONGEST_SIGNATURE) {
		return SB_OK;
	}
	enum sb_error error =
		sb_image_view_read(image, devices, tlv->offset, buf, tlv->len);
	if (error != SB_OK) {
		return error;
	}
	for (size_t i = 0; i < count; i++) {
		size_t size = sb_digest_size(&anchors[i].hash);
		const uint8_t *hash = sb_digest_bytes(&anchors[i].hash);
		bool is_same = size != 0 && size == tlv->len;
		for (size_t j = 0; is_same && j < size; j++) {
			is_same = hash[j] == buf[j];
		}
		if (is_same) {
			*selected = &anchors[i];
			return SB_OK;
		}
	}
	return SB_OK;
}

/* Find whether the signature in this TLV is a good one, by this key. */
static enum sb_error try_signature(const struct sb_flash *devices,
				   const struct sb_image_view *image,
				   const struct tlv *tlv,
				   const struct sb_digest *digest,
				   const struct sb_trust_anchor *anchor,
				   uint8_t *buf, bool *verified)
{
	*verified = false;
	if (tlv->len > SB_LONGEST_SIGNATURE) {
		return SB_OK;
	}
	enum sb_error error =
		sb_image_view_read(image, devices, tlv->offset, buf, tlv->len);
	if (error != SB_OK) {
		return error;
	}
	return sb_public_key_verifies(&anchor->key, digest, buf, tlv->len,
				      verified);
}

/*
 * Check that one of the keys signed the digest.  This fails if not.
 *
 * A key hash selects the key for the next signature only.  A signature without
 * one is not used, as only the image could say which key it is for.
 *
 * If a signature could not be checked, this does not go on to another one.
 */
static enum sb_error check_signature(const struct sb_flash *devices,
				     const struct sb_image_view *image,
				     struct tlvs tlvs,
				     const struct sb_digest *digest,
				     const struct sb_trust_anchor *anchors,
				     size_t count, uint8_t *buf)
{
	const struct sb_trust_anchor *selected = NULL;
	uint32_t tries = 0;
	struct tlv tlv;
	bool found;
	enum sb_error error = next_tlv(&tlvs, devices, image, &tlv, &found);
	while (error == SB_OK && found) {
		if (tlv.kind == KEY_HASH) {
			error = select_key(devices, image, &tlv, anchors, count,
					   buf, &selected);
			if (error != SB_OK) {
				return error;
			}
		} else if (tlv.kind == ECDSA_SIGNATURE && selected != NULL) {
			if (tries == MOST_TRIES) {
				return SB_ERROR_NOT_AUTHENTICATED;
			}
			tries++;
			bool verified;
			error = try_signature(devices, image, &tlv, digest,
					      selected, buf, &verified);
			selected = NULL;
			if (error != SB_OK) {
				return error;
			}
			if (verified) {
				return SB_OK;
			}
		}
		error = next_tlv(&tlvs, devices, image, &tlv, &found);
	}
	return error != SB_OK ? error : SB_ERROR_NOT_AUTHENTICATED;
}

/*
 * Find where the part that the digest covers ends, and the security counter in
 * it, if there is one.  This checks the protected TLVs.
 */
static enum sb_error find_content_end(const struct sb_flash *devices,
				      const struct sb_image_view *image,
				      const struct header *header,
				      uint32_t *end, struct tlv *counter,
				      bool *has_counter)
{
	*has_counter = false;
	if (header->body_size > UINT32_MAX - header->size) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	uint32_t body_end = header->size + header->body_size;
	if (header->protected_size == 0) {
		*end = body_end;
		return SB_OK;
	}
	struct tlvs tlvs;
	enum sb_error error =
		open_tlvs(&tlvs, devices, image, body_end, PROTECTED_MAGIC);
	if (error != SB_OK) {
		return error;
	}
	if (tlvs.end - body_end != header->protected_size) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	*end = tlvs.end;
	return check_protected(devices, image, tlvs, counter, has_counter);
}

uint32_t sb_front_end_longest_read(void)
{
	/* A signature is read in one piece. */
	return SB_LONGEST_SIGNATURE;
}

enum sb_error sb_front_end_open(struct sb_front_end *front_end,
				const struct sb_flash *devices,
				const struct sb_image_view *image,
				const struct sb_trust_anchor *anchors,
				size_t count, const struct sb_buffer *buffer)
{
	struct header header;
	enum sb_error error = read_header(&header, devices, image);
	if (error != SB_OK) {
		return error;
	}
	uint32_t content_end;
	/* Where the counter is does not count until the image matches. */
	struct tlv counter;
	bool has_counter;
	error = find_content_end(devices, image, &header, &content_end,
				 &counter, &has_counter);
	if (error != SB_OK) {
		return error;
	}
	struct tlvs unprotected;
	error = open_tlvs(&unprotected, devices, image, content_end,
			  UNPROTECTED_MAGIC);
	if (error != SB_OK) {
		return error;
	}
	struct sb_digest digest;
	error = find_digest(devices, image, unprotected, &digest);
	if (error != SB_OK) {
		return error;
	}
	error = check_signature(devices, image, unprotected, &digest, anchors,
				count, sb_buffer_whole(buffer));
	if (error != SB_OK) {
		return error;
	}
	front_end->digest = digest;
	front_end->content = (struct sb_content){
		.offset = 0,
		.size = content_end,
		.start = header.size,
	};
	/* The end of the last TLV. */
	front_end->size = unprotected.end;
	return SB_OK;
}

void sb_front_end_deinit(struct sb_front_end *front_end)
{
	(void)front_end;
}

struct sb_content sb_front_end_content(const struct sb_front_end *front_end)
{
	return front_end->content;
}

uint32_t sb_front_end_size(const struct sb_front_end *front_end)
{
	return front_end->size;
}

void sb_front_end_commands(const struct sb_front_end *front_end,
			   enum sb_sequence sequence,
			   struct sb_commands *commands)
{
	sb_synthesized_init(&commands->synthesized, sequence,
			    &front_end->digest, front_end->content.size);
}

enum sb_error sb_front_end_next(const struct sb_front_end *front_end,
				struct sb_commands *commands,
				const struct sb_flash *devices,
				const struct sb_image_view *image, bool matches,
				const struct sb_buffer *buffer,
				struct sb_command *command, bool *found)
{
	(void)front_end;
	(void)devices;
	(void)image;
	(void)matches;
	(void)buffer;
	*found = sb_synthesized_next(&commands->synthesized, command);
	return SB_OK;
}

enum sb_error sb_front_end_counter(const struct sb_front_end *front_end,
				   const struct sb_flash *devices,
				   const struct sb_image_view *image,
				   bool matches, uint64_t *counter)
{
	/* Only the digest of the image covers the counter. */
	if (!matches) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	/*
	 * What sb_front_end_open() read was not authenticated then.  Flash may
	 * also give something else now, so all of the checks are done again.
	 */
	struct header header;
	enum sb_error error = read_header(&header, devices, image);
	if (error != SB_OK) {
		return error;
	}
	uint32_t content_end;
	struct tlv tlv;
	bool has_counter;
	error = find_content_end(devices, image, &header, &content_end, &tlv,
				 &has_counter);
	if (error != SB_OK) {
		return error;
	}
	/* The digest covers nothing after this. */
	if (header.size != front_end->content.start ||
	    content_end != front_end->content.size) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	if (!has_counter) {
		*counter = 0;
		return SB_OK;
	}
	uint8_t data[COUNTER_SIZE];
	error = sb_image_view_read(image, devices, tlv.offset, data,
				   sizeof(data));
	if (error != SB_OK) {
		return error;
	}
	*counter = u32_at(data, 0);
	return SB_OK;
}

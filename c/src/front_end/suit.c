/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The image format for SUIT: a header, the body, and then an envelope with a
 * manifest.  docs/suit/design-embedded-suit.md has the layout.
 *
 * The signature is over the digest of the manifest, and the manifest has the
 * digest of the body.  This checks the first two, and the executor compares the
 * body with the last one.
 *
 * The header, the padding after it, and what says how long the envelope is are
 * not signed.  They only say where things are.  If one of them is wrong,
 * something that is signed is not where it should be, with one exception: a
 * signed image can be moved, along with its envelope.  So where the body starts
 * has to be what the caller says.  See docs/security.md.
 *
 * The digest that is signed is only read once, so that the manifest is compared
 * with that one.  But the manifest is not kept, and each command is read again
 * when it is needed, from wherever the image is by then.  So flash that gives
 * something else the second time could change one.  docs/commands.md says why
 * that is accepted.
 *
 * All sizes and offsets are from the image, so nothing is done with one before
 * it was checked.
 */

#include "suitboot/front_end/suit.h"

#include "../buffer.h"
#include "../front_end.h"
#include "../signature.h"
#include "suit/cbor.h"
#include "suit/metadata.h"

/* What an image starts with, before the size of the header and of the body. */
#define MAGIC UINT32_C(0x96f3b83e)
#define HEADER_SIZE UINT32_C(12)

/* What comes after the body, before the size of the envelope: "SUIT". */
#define ENVELOPE_MAGIC UINT32_C(0x54495553)
#define ENVELOPE_INFO_SIZE UINT32_C(8)

/*
 * The Sig_structure of RFC 9052, section 4.4, up to the 32 bytes of the
 * manifest's digest, which are all that differs from one image to another.  The
 * decoder makes sure that the envelope has the same protected header, and the
 * same start of the SUIT_Digest.
 *
 * The first line is an array of four that starts with "Signature1".  The second
 * is the protected header, which says ESP256, no external data, and then the
 * start of the payload, which is a SUIT_Digest with SHA-256.
 */
static const uint8_t signed_prefix[] = {
	0x84, 0x6a, 0x53, 0x69, 0x67, 0x6e, 0x61, 0x74, 0x75, 0x72, 0x65, 0x31,
	0x43, 0xa1, 0x01, 0x28, 0x40, 0x58, 0x24, 0x82, 0x2f, 0x58, 0x20,
};

enum sb_error sb_trust_anchor_from_spki(struct sb_trust_anchor *anchor,
					const uint8_t *der, size_t len,
					uint32_t header_size, bool *valid)
{
	*valid = false;
	/* Neither of these has an algorithm, so nothing can match them. */
	*anchor = (struct sb_trust_anchor){ 0 };
	if (header_size < HEADER_SIZE) {
		return SB_OK;
	}
	struct sb_trust_anchor found = { .header_size = header_size };
	bool key_valid;
	enum sb_error error =
		sb_public_key_from_spki(&found.key, der, len, &key_valid);
	if (error != SB_OK || !key_valid) {
		return error;
	}
	error = sb_public_key_digest(&found.key, der, len, &found.key_id);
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
static uint32_t u32_at(const uint8_t *data, size_t at)
{
	return (uint32_t)data[at] | (uint32_t)data[at + 1] << 8 |
	       (uint32_t)data[at + 2] << 16 | (uint32_t)data[at + 3] << 24;
}

/* What an image starts with. */
struct header {
	/*
	 * The size of the header, with what it is padded with.  The body starts
	 * after that.
	 */
	uint32_t size;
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
	header->size = u32_at(data, 4);
	header->body_size = u32_at(data, 8);
	/* Without a body, there is nothing to start. */
	return sb_cbor_require(u32_at(data, 0) == MAGIC &&
			       header->body_size != 0);
}

/*
 * Find the envelope, which comes after the body.  This does not check that it is
 * within the image.
 */
static enum sb_error find_envelope(struct sb_range *range,
				   const struct sb_flash *devices,
				   const struct sb_image_view *image,
				   const struct header *header)
{
	if (header->body_size > UINT32_MAX - header->size) {
		return SB_ERROR_IMAGE_BOUNDS;
	}
	uint32_t body_end = header->size + header->body_size;
	uint8_t info[ENVELOPE_INFO_SIZE];
	enum sb_error error = sb_image_view_read(image, devices, body_end, info,
						 sizeof(info));
	if (error != SB_OK) {
		return error;
	}
	if (u32_at(info, 0) != ENVELOPE_MAGIC) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	/* What was read is within the image, so the sum cannot overflow. */
	return sb_range_init(range, body_end + ENVELOPE_INFO_SIZE,
			     u32_at(info, 4));
}

/*
 * Find the key that the envelope says it is signed with.  That is not signed, so
 * it says nothing about whether it is.
 */
static enum sb_error find_anchor(const struct sb_flash *devices,
				 const struct sb_image_view *image,
				 const struct sb_suit_envelope *envelope,
				 const struct sb_trust_anchor *anchors,
				 size_t count,
				 const struct sb_trust_anchor **anchor)
{
	uint8_t bytes[SB_SUIT_KEY_ID_SIZE];
	enum sb_error error =
		sb_image_view_read(image, devices,
				   sb_range_offset(&envelope->key_id), bytes,
				   sizeof(bytes));
	if (error != SB_OK) {
		return error;
	}
	struct sb_digest key_id;
	sb_digest_init_sha256(&key_id, bytes);
	for (size_t i = 0; i < count; i++) {
		if (sb_digest_equals(&anchors[i].key_id, &key_id)) {
			*anchor = &anchors[i];
			return SB_OK;
		}
	}
	return SB_ERROR_NOT_AUTHENTICATED;
}

/*
 * Check that this key signed the envelope, and give the digest of the manifest
 * that it signed.
 */
static enum sb_error check_signature(const struct sb_flash *devices,
				     const struct sb_image_view *image,
				     const struct sb_suit_envelope *envelope,
				     const struct sb_trust_anchor *anchor,
				     const struct sb_buffer *buffer,
				     struct sb_digest *digest)
{
	uint8_t to_sign[sizeof(signed_prefix) + SB_SHA256_SIZE];
	for (size_t i = 0; i < sizeof(signed_prefix); i++) {
		to_sign[i] = signed_prefix[i];
	}
	uint8_t *bytes = &to_sign[sizeof(signed_prefix)];
	enum sb_error error =
		sb_image_view_read(image, devices,
				   sb_range_offset(&envelope->digest_bytes),
				   bytes, SB_SHA256_SIZE);
	if (error != SB_OK) {
		return error;
	}
	uint8_t *signature = sb_buffer_whole(buffer);
	error = sb_image_view_read(image, devices,
				   sb_range_offset(&envelope->signature),
				   signature, SB_SUIT_SIGNATURE_SIZE);
	if (error != SB_OK) {
		return error;
	}
	struct sb_digest signed_digest;
	error = sb_public_key_digest(&anchor->key, to_sign, sizeof(to_sign),
				     &signed_digest);
	if (error != SB_OK) {
		return error;
	}
	bool verified;
	error = sb_public_key_verifies_raw(&anchor->key, &signed_digest,
					   signature, SB_SUIT_SIGNATURE_SIZE,
					   &verified);
	if (error != SB_OK) {
		return error;
	}
	if (!verified) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	sb_digest_init_sha256(digest, bytes);
	return SB_OK;
}

/* Check that this is the digest of the manifest. */
static enum sb_error check_manifest(const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    const struct sb_suit_envelope *envelope,
				    const struct sb_digest *digest,
				    const struct sb_buffer *buffer)
{
	struct sb_digest_hasher hasher;
	enum sb_error error = sb_digest_hasher_init(&hasher, digest->function);
	if (error != SB_OK) {
		return error;
	}
	struct sb_digest found;
	error = sb_image_view_hash(image, devices,
				   sb_range_offset(&envelope->hashed),
				   sb_range_len(&envelope->hashed), &hasher,
				   buffer);
	if (error == SB_OK) {
		error = sb_digest_hasher_finish(&hasher, &found);
	}
	sb_digest_hasher_deinit(&hasher);
	if (error != SB_OK) {
		return error;
	}
	return sb_cbor_require(sb_digest_equals(&found, digest));
}

uint32_t sb_front_end_longest_read(void)
{
	/* A signature is read in one piece. */
	return SB_SUIT_SIGNATURE_SIZE;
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
	struct sb_range range;
	error = find_envelope(&range, devices, image, &header);
	if (error != SB_OK) {
		return error;
	}
	struct sb_suit_envelope envelope;
	error = sb_suit_envelope_open(&envelope, devices, image, &range);
	if (error != SB_OK) {
		return error;
	}
	const struct sb_trust_anchor *anchor;
	error = find_anchor(devices, image, &envelope, anchors, count, &anchor);
	if (error != SB_OK) {
		return error;
	}
	/* Otherwise a signed image could have been moved. */
	if (header.size != anchor->header_size) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	struct sb_digest digest;
	error = check_signature(devices, image, &envelope, anchor, buffer,
				&digest);
	if (error != SB_OK) {
		return error;
	}
	/* This reads up to the end of the envelope, so that is in the image. */
	error = check_manifest(devices, image, &envelope, &digest, buffer);
	if (error != SB_OK) {
		return error;
	}
	struct sb_suit_manifest manifest;
	error = sb_suit_manifest_open(&manifest, devices, image,
				      &envelope.manifest);
	if (error != SB_OK) {
		return error;
	}
	front_end->manifest = manifest;
	front_end->content = (struct sb_content){
		.offset = header.size,
		.size = header.body_size,
		.start = header.size,
	};
	/* sb_range_init() makes sure that this cannot overflow. */
	front_end->size = sb_range_offset(&range) + sb_range_len(&range);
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
	sb_suit_commands_init(&commands->suit, &front_end->manifest, sequence);
}

enum sb_error sb_front_end_next(const struct sb_front_end *front_end,
				struct sb_commands *commands,
				const struct sb_flash *devices,
				const struct sb_image_view *image, bool matches,
				const struct sb_buffer *buffer,
				struct sb_command *command, bool *found)
{
	(void)front_end;
	(void)buffer;
	/*
	 * The manifest is signed, so it does not matter whether the body
	 * matches.
	 */
	(void)matches;
	return sb_suit_commands_next(&commands->suit, devices, image, command,
				     found);
}

enum sb_error sb_front_end_counter(const struct sb_front_end *front_end,
				   const struct sb_flash *devices,
				   const struct sb_image_view *image,
				   bool matches, uint64_t *counter)
{
	(void)devices;
	(void)image;
	/* The manifest is signed, so this is only for the other formats. */
	if (!matches) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	*counter = sb_suit_manifest_sequence_number(&front_end->manifest);
	return SB_OK;
}

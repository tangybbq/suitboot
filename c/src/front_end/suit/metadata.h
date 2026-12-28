/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The envelope and the manifest of SUIT.
 *
 * Only what the loader can act on is accepted.  Nothing is skipped because it
 * is not known: every key and command has to be one of those in metadata.c.  So
 * nothing here recurses, and a count that is too large ends where the data
 * does.
 *
 * All offsets are from the beginning of the image.  They stay right when a swap
 * moves it.
 *
 * Everything here is a plain value, which refers to nothing.  It may be copied,
 * and needs no deinit.
 */

#ifndef SB_SRC_FRONT_END_SUIT_METADATA_H
#define SB_SRC_FRONT_END_SUIT_METADATA_H

#include <stdbool.h>
#include <stdint.h>

#include "../../command.h"
#include "../../image.h"
#include "cbor.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"

/* The key ID is the SHA-256 of the key. */
#define SB_SUIT_KEY_ID_SIZE 32

/* The two numbers of a signature with P-256. */
#define SB_SUIT_SIGNATURE_SIZE 64

/* Where the parts of an envelope are. */
struct sb_suit_envelope {
	/* The SUIT_Digest, which is the payload that is signed. */
	struct sb_range digest;
	/* The 32 bytes of SHA-256 in it. */
	struct sb_range digest_bytes;
	/*
	 * The protected header, which is signed as well.  It says that the
	 * algorithm is ESP256, and nothing else.
	 */
	struct sb_range protected_header;
	/* The 32 bytes that say which key it is signed with. */
	struct sb_range key_id;
	/* The 64 bytes of the signature. */
	struct sb_range signature;
	/*
	 * The manifest with the head of its byte string.  The digest is that of
	 * this.
	 */
	struct sb_range hashed;
	/* The manifest itself. */
	struct sb_range manifest;
};

/*
 * Read the envelope that has to fill this range of the image.  Of the manifest,
 * this only finds where it is.  It does not check the signature, or that the
 * digest is that of the manifest.
 */
enum sb_error sb_suit_envelope_open(struct sb_suit_envelope *envelope,
				    const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    const struct sb_range *range);

/* A range that may be missing.  It only counts if the flag is set. */
struct sb_suit_optional {
	bool is_present;
	struct sb_range range;
};

/* What a manifest has, apart from its commands, and where those are. */
struct sb_suit_manifest {
	uint64_t sequence_number;
	/* How many components it has, which is one or two. */
	uint32_t components;
	struct sb_range shared;
	struct sb_suit_optional install;
	struct sb_suit_optional validate;
	struct sb_suit_optional invoke;
};

/*
 * Read the manifest that has to fill this range of the image.  The sequences
 * are only read by sb_suit_commands_next(), so what is wrong in one is found
 * there.
 */
enum sb_error sb_suit_manifest_open(struct sb_suit_manifest *manifest,
				    const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    const struct sb_range *range);

/* The number that is higher in a newer manifest. */
uint64_t
sb_suit_manifest_sequence_number(const struct sb_suit_manifest *manifest);

/* How many components it has. */
uint32_t sb_suit_manifest_components(const struct sb_suit_manifest *manifest);

/*
 * The place in a sequence, which starts with the shared one.
 *
 * This only has offsets in the image, so it still holds after the image was
 * moved.
 */
struct sb_suit_commands {
	/* How many components the manifest has. */
	uint32_t components;
	/*
	 * Whether the only component still has to be chosen, as the manifest
	 * does not have to do it.
	 */
	bool needs_index;
	/* What has not been read yet of the sequence that this is in. */
	struct sb_suit_optional current;
	/*
	 * How many commands are left there, or 0 if it has not been started.
	 */
	uint32_t left;
	/* The sequence that comes after it. */
	struct sb_suit_optional then;
};

/*
 * Start a sequence.  If the manifest does not have it, this has no commands,
 * and not the shared ones either.
 */
void sb_suit_commands_init(struct sb_suit_commands *commands,
			   const struct sb_suit_manifest *manifest,
			   enum sb_sequence sequence);

/*
 * Give the next command.  At the end of the sequence, this sets `found` to
 * false, and leaves `command` alone.  The image is the one that has the
 * manifest, wherever that is now.
 */
enum sb_error sb_suit_commands_next(struct sb_suit_commands *commands,
				    const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    struct sb_command *command, bool *found);

#endif

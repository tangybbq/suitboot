/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The image format, which is selected by which file in c/src/front_end is
 * built.  Exactly one of them has to be, and this is the interface to it.  The
 * one for SUIT also needs the files in c/src/front_end/suit.
 *
 * A front end finds the metadata of an image and checks its signature, and
 * then gives the commands that the metadata has or stands for.  Everything
 * behind it is independent of the format.  Each one also defines `struct
 * sb_trust_anchor`, which is what an image is accepted by, in a header of its
 * own in suitboot/front_end.  For a format with signatures, this is a public
 * key and its algorithm.
 *
 * A front end may leave the digest of the image to the executor, as long as
 * the signature covers the one that it puts in a command.  That decides what
 * sb_front_end_next() may read from the image:
 *
 * - Metadata that the signature covers can be read at any time.
 * - Anything that only the digest of the image covers is not authenticated
 *   until it is told that the image matches.  Before that, it can only be used
 *   to locate things.  A value that needs this, such as a version, can be read
 *   then, and put in a command that comes after the match.
 */

#ifndef SB_SRC_FRONT_END_H
#define SB_SRC_FRONT_END_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "command.h"
#include "front_end/suit/metadata.h"
#include "image.h"
#include "suitboot/boot.h"
#include "suitboot/buffer.h"
#include "suitboot/digest.h"
#include "suitboot/error.h"
#include "suitboot/flash.h"

/*
 * Where the parts of an image are, as its metadata says.  The offsets are in
 * the image, whichever slot it is in.
 *
 * Nothing relies on this being right.  The executor checks it.  This is a plain
 * value, which refers to nothing.  It may be copied, and needs no deinit.
 */
struct sb_content {
	/* Where the part that the digest covers starts. */
	uint32_t offset;
	/* The size of that part. */
	uint32_t size;
	/* Where to start the image, which has to be in that part. */
	uint32_t start;
};

/*
 * An image that was accepted.  Each front end keeps one of the values in the
 * union, and nothing else uses that.
 */
struct sb_front_end {
	union {
		/* For metadata without commands: the digest of the content. */
		struct sb_digest digest;
		/* For SUIT. */
		struct sb_suit_manifest manifest;
		/* Only for tests: what the list has for the image. */
		struct {
			struct sb_digest digest;
			uint64_t counter;
			enum sb_error counter_error;
		} listed;
	};
	struct sb_content content;
	/* How much of a slot the image takes. */
	uint32_t size;
};

/*
 * How much a front end has to read into the buffer in one piece.  The buffer is
 * never smaller than this.
 */
uint32_t sb_front_end_longest_read(void);

/*
 * Accept an image, wherever its pages are.  This fails unless the metadata is
 * authenticated by one of the `count` trust anchors.  The buffer is free for it
 * to use, such as for a signature.  Success has to be paired with
 * sb_front_end_deinit().
 */
enum sb_error sb_front_end_open(struct sb_front_end *front_end,
				const struct sb_flash *devices,
				const struct sb_image_view *image,
				const struct sb_trust_anchor *anchors,
				size_t count, const struct sb_buffer *buffer);
void sb_front_end_deinit(struct sb_front_end *front_end);

/* Where the parts of the image are. */
struct sb_content sb_front_end_content(const struct sb_front_end *front_end);

/*
 * How much of a slot the image takes, with all of its metadata.  A swap moves
 * this much.
 */
uint32_t sb_front_end_size(const struct sb_front_end *front_end);

/* The place in a sequence, with one value for each kind of front end. */
struct sb_commands {
	union {
		/* For metadata without commands. */
		struct sb_synthesized synthesized;
		/* For SUIT. */
		struct sb_suit_commands suit;
	};
};

/* Start a sequence. */
void sb_front_end_commands(const struct sb_front_end *front_end,
			   enum sb_sequence sequence,
			   struct sb_commands *commands);

/*
 * Give the next command.  At the end of the sequence, this sets `found` to
 * false, and leaves `command` alone.  The command before it has succeeded by
 * then.
 *
 * `image` is the image, wherever it is now, as a swap moves it.  `matches` is
 * whether image-match has succeeded on the current component, and still counts.
 */
enum sb_error sb_front_end_next(const struct sb_front_end *front_end,
				struct sb_commands *commands,
				const struct sb_flash *devices,
				const struct sb_image_view *image, bool matches,
				const struct sb_buffer *buffer,
				struct sb_command *command, bool *found);

/*
 * Give the security counter of the image.  It is higher in a newer image that
 * must not be replaced by an older one, and 0 if the image has none.
 *
 * `image` and `matches` are as for sb_front_end_next().  If the image does not
 * match, this fails with SB_ERROR_COMMAND_REFUSED in every format, even in one
 * where the signature covers the counter.  If it fails, it leaves `counter`
 * alone.
 */
enum sb_error sb_front_end_counter(const struct sb_front_end *front_end,
				   const struct sb_flash *devices,
				   const struct sb_image_view *image,
				   bool matches, uint64_t *counter);

#endif

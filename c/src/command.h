/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The commands that drive the loader.
 *
 * The names and meanings are those of the SUIT manifest.  docs/commands.md has
 * the design.  A front end produces them, and the executor runs them.
 *
 * Everything here is a plain value, which refers to nothing.  It may be copied,
 * and needs no deinit.
 */

#ifndef SB_SRC_COMMAND_H
#define SB_SRC_COMMAND_H

#include <stdbool.h>
#include <stdint.h>

#include "suitboot/digest.h"

/* The component that is the image in the primary slot. */
#define SB_COMPONENT_PRIMARY UINT32_C(0)

/* The component that is the image to be installed, wherever its pages are. */
#define SB_COMPONENT_UPGRADE UINT32_C(1)

/* How many components there are. */
#define SB_COMPONENTS UINT32_C(2)

/* The sequences of commands that the metadata of an image has. */
enum sb_sequence {
	/* Put the image in the primary slot. */
	SB_SEQUENCE_INSTALL,
	/* Check the image in the primary slot. */
	SB_SEQUENCE_VALIDATE,
	/* Start it. */
	SB_SEQUENCE_INVOKE,
};

/*
 * What to set for a component.  Each value only counts if the flag before it is
 * set.  Whatever is not set stays as it was.
 */
struct sb_parameters {
	/* The digest of the content of the image. */
	bool has_image_digest;
	struct sb_digest image_digest;
	/* The size in bytes of that content. */
	bool has_image_size;
	uint32_t image_size;
	/* The component that a swap is with. */
	bool has_source_component;
	uint32_t source_component;
};

/* Replace the values that `new` has. */
void sb_parameters_set(struct sb_parameters *parameters,
		       const struct sb_parameters *new);

enum sb_command_kind {
	/* Choose the component that the commands after this are for. */
	SB_COMMAND_SET_COMPONENT_INDEX,
	/* Choose all of the components. */
	SB_COMMAND_SET_ALL_COMPONENTS,
	/* Set parameters of the current component, or of all of them. */
	SB_COMMAND_OVERRIDE_PARAMETERS,
	/* Check the content of the current component against its parameters. */
	SB_COMMAND_IMAGE_MATCH,
	/* Exchange the current component with its source component. */
	SB_COMMAND_SWAP,
	/* Start the current component.  This ends the run. */
	SB_COMMAND_INVOKE,
};

/* One command.  Nothing in it has been checked, apart from its signature. */
struct sb_command {
	enum sb_command_kind kind;
	union {
		/* For set-component-index. */
		uint32_t component_index;
		/* For override-parameters. */
		struct sb_parameters parameters;
	};
};

/*
 * The commands for an image whose metadata has none.
 *
 * These are the ones that a SUIT manifest for the same image would have.  The
 * metadata does not say how to install it, so that is always a swap.
 */
struct sb_synthesized {
	enum sb_sequence sequence;
	struct sb_digest digest;
	uint32_t size;
	/* How many have been given. */
	uint32_t given;
};

/* Start a sequence, for an image with this content. */
void sb_synthesized_init(struct sb_synthesized *synthesized,
			 enum sb_sequence sequence,
			 const struct sb_digest *digest, uint32_t size);

/*
 * Give the next command, and return true.  At the end of the sequence, this
 * returns false and leaves `command` alone.
 */
bool sb_synthesized_next(struct sb_synthesized *synthesized,
			 struct sb_command *command);

#endif

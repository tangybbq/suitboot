/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The numbers here are from appendix A of draft-ietf-suit-manifest-38.  The one
 * for set-version is from draft-ietf-suit-update-management-17, and those of
 * COSE are from RFC 9052, 9053 and 9864.
 */

#include "metadata.h"

#define ENVELOPE_TAG 107
#define AUTHENTICATION 2
#define MANIFEST 3

#define SIGN1_TAG 18
#define ALGORITHM 1
#define KEY_ID 4
/* ESP256, which is -9.  These two are how much less than -1 they are. */
#define ESP256 8
/* SHA-256, which is -16. */
#define SHA256 15
/* The key ID is the SHA-256 of the key. */
#define KEY_ID_SIZE 32
/* The two numbers of a signature with P-256. */
#define SIGNATURE_SIZE 64

/* The members of a manifest. */
#define MANIFEST_VERSION 1
#define SEQUENCE_NUMBER 2
#define COMMON 3
#define SET_VERSION 6
#define VALIDATE 7
#define INVOKE 9
#define PAYLOAD_FETCH 16
#define INSTALL 20

/* The members of the common part. */
#define COMPONENTS 2
#define SHARED_SEQUENCE 4

#define CONDITION_IMAGE_MATCH 3
#define DIRECTIVE_SET_COMPONENT_INDEX 12
#define DIRECTIVE_OVERRIDE_PARAMETERS 20
#define DIRECTIVE_INVOKE 23
#define DIRECTIVE_SWAP 31

#define PARAMETER_IMAGE_DIGEST 3
#define PARAMETER_IMAGE_SIZE 14
#define PARAMETER_SOURCE_COMPONENT 22

/* The most that a reporting policy can be.  It has four flags. */
#define REPORT_ALL 15

/* Read heads that have to be exactly those in this array. */
#define EXPECT(cbor, heads) \
	sb_cbor_expect(cbor, heads, sizeof(heads) / sizeof((heads)[0]))

/* Read a SUIT_Digest, and give where its bytes are. */
static enum sb_error open_digest(const struct sb_cbor *outer,
				 const struct sb_range *digest,
				 struct sb_range *bytes)
{
	static const struct sb_cbor_head start[] = {
		{ SB_CBOR_ARRAY, 2 },
		{ SB_CBOR_NEGATIVE, SHA256 },
	};
	struct sb_cbor cbor;
	sb_cbor_init_within(&cbor, outer, digest);
	enum sb_error error = EXPECT(&cbor, start);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_bytes_of(&cbor, SB_SHA256_SIZE, bytes);
	if (error != SB_OK) {
		return error;
	}
	return sb_cbor_end(&cbor);
}

static enum sb_error check_protected(const struct sb_cbor *outer,
				     const struct sb_range *protected_header)
{
	static const struct sb_cbor_head all[] = {
		{ SB_CBOR_MAP, 1 },
		{ SB_CBOR_UINT, ALGORITHM },
		{ SB_CBOR_NEGATIVE, ESP256 },
	};
	struct sb_cbor cbor;
	sb_cbor_init_within(&cbor, outer, protected_header);
	enum sb_error error = EXPECT(&cbor, all);
	if (error != SB_OK) {
		return error;
	}
	return sb_cbor_end(&cbor);
}

/* Read the COSE_Sign1. */
static enum sb_error open_sign1(const struct sb_cbor *outer,
				const struct sb_range *sign1,
				struct sb_suit_envelope *envelope)
{
	static const struct sb_cbor_head start[] = {
		{ SB_CBOR_TAG, SIGN1_TAG },
		{ SB_CBOR_ARRAY, 4 },
	};
	static const struct sb_cbor_head unprotected[] = {
		{ SB_CBOR_MAP, 1 },
		{ SB_CBOR_UINT, KEY_ID },
	};
	/* The payload is not here, but is the SUIT_Digest. */
	static const struct sb_cbor_head payload[] = {
		{ SB_CBOR_SIMPLE, SB_CBOR_NULL },
	};
	struct sb_cbor cbor;
	sb_cbor_init_within(&cbor, outer, sign1);
	enum sb_error error = EXPECT(&cbor, start);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_bytes(&cbor, &envelope->protected_header);
	if (error != SB_OK) {
		return error;
	}
	error = check_protected(outer, &envelope->protected_header);
	if (error != SB_OK) {
		return error;
	}
	error = EXPECT(&cbor, unprotected);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_bytes_of(&cbor, KEY_ID_SIZE, &envelope->key_id);
	if (error != SB_OK) {
		return error;
	}
	error = EXPECT(&cbor, payload);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_bytes_of(&cbor, SIGNATURE_SIZE, &envelope->signature);
	if (error != SB_OK) {
		return error;
	}
	return sb_cbor_end(&cbor);
}

/* Read the authentication wrapper. */
static enum sb_error open_authentication(const struct sb_cbor *outer,
					 const struct sb_range *authentication,
					 struct sb_suit_envelope *envelope)
{
	static const struct sb_cbor_head start[] = { { SB_CBOR_ARRAY, 2 } };
	struct sb_cbor cbor;
	sb_cbor_init_within(&cbor, outer, authentication);
	enum sb_error error = EXPECT(&cbor, start);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_bytes(&cbor, &envelope->digest);
	if (error != SB_OK) {
		return error;
	}
	struct sb_range sign1;
	error = sb_cbor_bytes(&cbor, &sign1);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_end(&cbor);
	if (error != SB_OK) {
		return error;
	}
	error = open_digest(outer, &envelope->digest, &envelope->digest_bytes);
	if (error != SB_OK) {
		return error;
	}
	return open_sign1(outer, &sign1, envelope);
}

enum sb_error sb_suit_envelope_open(struct sb_suit_envelope *envelope,
				    const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    const struct sb_range *range)
{
	static const struct sb_cbor_head start[] = {
		{ SB_CBOR_TAG, ENVELOPE_TAG },
		{ SB_CBOR_MAP, 2 },
		{ SB_CBOR_UINT, AUTHENTICATION },
	};
	static const struct sb_cbor_head manifest[] = {
		{ SB_CBOR_UINT, MANIFEST },
	};
	struct sb_cbor cbor;
	sb_cbor_init(&cbor, devices, image, range);
	enum sb_error error = EXPECT(&cbor, start);
	if (error != SB_OK) {
		return error;
	}
	struct sb_range authentication;
	error = sb_cbor_bytes(&cbor, &authentication);
	if (error != SB_OK) {
		return error;
	}
	error = EXPECT(&cbor, manifest);
	if (error != SB_OK) {
		return error;
	}
	struct sb_suit_envelope found;
	/* The manifest is the last member, so it is all that is left. */
	found.hashed = sb_cbor_rest(&cbor);
	error = sb_cbor_bytes(&cbor, &found.manifest);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_end(&cbor);
	if (error != SB_OK) {
		return error;
	}
	error = open_authentication(&cbor, &authentication, &found);
	if (error != SB_OK) {
		return error;
	}
	*envelope = found;
	return SB_OK;
}

/* Read a key of a map, which has to be higher than the last one. */
static enum sb_error next_key(struct sb_cbor *cbor, uint64_t *last)
{
	uint64_t key;
	enum sb_error error = sb_cbor_uint(cbor, &key);
	if (error != SB_OK) {
		return error;
	}
	if (key <= *last) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	*last = key;
	return SB_OK;
}

/* Read the name of a component, which has to be the one for this slot. */
static enum sb_error check_component(struct sb_cbor *cbor, uint32_t slot)
{
	static const struct sb_cbor_head start[] = { { SB_CBOR_ARRAY, 2 } };
	enum sb_error error = EXPECT(cbor, start);
	if (error != SB_OK) {
		return error;
	}
	/* The first part is the number of the image, and there is only one. */
	uint8_t image;
	error = sb_cbor_byte(cbor, &image);
	if (error != SB_OK) {
		return error;
	}
	uint8_t name;
	error = sb_cbor_byte(cbor, &name);
	if (error != SB_OK) {
		return error;
	}
	return sb_cbor_require(image == 0 && name == slot);
}

/* Find the number of components, and the shared sequence. */
static enum sb_error read_common(const struct sb_cbor *outer,
				 const struct sb_range *common,
				 struct sb_suit_manifest *manifest)
{
	static const struct sb_cbor_head start[] = {
		{ SB_CBOR_MAP, 2 },
		{ SB_CBOR_UINT, COMPONENTS },
	};
	static const struct sb_cbor_head shared[] = {
		{ SB_CBOR_UINT, SHARED_SEQUENCE },
	};
	struct sb_cbor cbor;
	sb_cbor_init_within(&cbor, outer, common);
	enum sb_error error = EXPECT(&cbor, start);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_array(&cbor, &manifest->components);
	if (error != SB_OK) {
		return error;
	}
	if (manifest->components != 1 && manifest->components != 2) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	for (uint32_t slot = 0; slot < manifest->components; slot++) {
		error = check_component(&cbor, slot);
		if (error != SB_OK) {
			return error;
		}
	}
	error = EXPECT(&cbor, shared);
	if (error != SB_OK) {
		return error;
	}
	error = sb_cbor_bytes(&cbor, &manifest->shared);
	if (error != SB_OK) {
		return error;
	}
	return sb_cbor_end(&cbor);
}

/*
 * Check the version of the image, which is not used yet.  Any number of
 * integers is allowed.
 */
static enum sb_error check_version(const struct sb_cbor *outer,
				   const struct sb_range *version)
{
	struct sb_cbor cbor;
	sb_cbor_init_within(&cbor, outer, version);
	uint32_t count;
	enum sb_error error = sb_cbor_array(&cbor, &count);
	if (error != SB_OK) {
		return error;
	}
	if (count == 0) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	for (uint32_t i = 0; i < count; i++) {
		struct sb_cbor_head part;
		error = sb_cbor_head(&cbor, &part);
		if (error != SB_OK) {
			return error;
		}
		if (part.major != SB_CBOR_UINT &&
		    part.major != SB_CBOR_NEGATIVE) {
			return SB_ERROR_NOT_AUTHENTICATED;
		}
	}
	return sb_cbor_end(&cbor);
}

/* Read a member of the manifest that is optional. */
static enum sb_error read_optional(struct sb_cbor *cbor, uint64_t *last,
				   struct sb_suit_manifest *manifest)
{
	enum sb_error error = next_key(cbor, last);
	if (error != SB_OK) {
		return error;
	}
	struct sb_suit_optional value = { .is_present = true };
	error = sb_cbor_bytes(cbor, &value.range);
	if (error != SB_OK) {
		return error;
	}
	if (sb_range_len(&value.range) == 0) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	switch (*last) {
	case SET_VERSION:
		return check_version(cbor, &value.range);
	case VALIDATE:
		manifest->validate = value;
		return SB_OK;
	case INVOKE:
		manifest->invoke = value;
		return SB_OK;
	case PAYLOAD_FETCH:
		/* This is for what downloads the image, and is not run here. */
		return SB_OK;
	case INSTALL:
		manifest->install = value;
		return SB_OK;
	default:
		return SB_ERROR_NOT_AUTHENTICATED;
	}
}

enum sb_error sb_suit_manifest_open(struct sb_suit_manifest *manifest,
				    const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    const struct sb_range *range)
{
	static const struct sb_cbor_head start[] = {
		{ SB_CBOR_UINT, MANIFEST_VERSION },
		{ SB_CBOR_UINT, 1 },
		{ SB_CBOR_UINT, SEQUENCE_NUMBER },
	};
	static const struct sb_cbor_head common_key[] = {
		{ SB_CBOR_UINT, COMMON },
	};
	struct sb_cbor cbor;
	sb_cbor_init(&cbor, devices, image, range);
	/* These three are required, and have the lowest keys. */
	uint32_t count;
	enum sb_error error = sb_cbor_map(&cbor, &count);
	if (error != SB_OK) {
		return error;
	}
	if (count < 3) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	error = EXPECT(&cbor, start);
	if (error != SB_OK) {
		return error;
	}
	struct sb_suit_manifest found = { 0 };
	error = sb_cbor_uint(&cbor, &found.sequence_number);
	if (error != SB_OK) {
		return error;
	}
	error = EXPECT(&cbor, common_key);
	if (error != SB_OK) {
		return error;
	}
	struct sb_range common;
	error = sb_cbor_bytes(&cbor, &common);
	if (error != SB_OK) {
		return error;
	}
	error = read_common(&cbor, &common, &found);
	if (error != SB_OK) {
		return error;
	}

	uint64_t last = COMMON;
	for (uint32_t i = 3; i < count; i++) {
		error = read_optional(&cbor, &last, &found);
		if (error != SB_OK) {
			return error;
		}
	}
	error = sb_cbor_end(&cbor);
	if (error != SB_OK) {
		return error;
	}
	*manifest = found;
	return SB_OK;
}

uint64_t
sb_suit_manifest_sequence_number(const struct sb_suit_manifest *manifest)
{
	return manifest->sequence_number;
}

uint32_t sb_suit_manifest_components(const struct sb_suit_manifest *manifest)
{
	return manifest->components;
}

void sb_suit_commands_init(struct sb_suit_commands *commands,
			   const struct sb_suit_manifest *manifest,
			   enum sb_sequence sequence)
{
	struct sb_suit_optional then = { 0 };
	switch (sequence) {
	case SB_SEQUENCE_INSTALL:
		then = manifest->install;
		break;
	case SB_SEQUENCE_VALIDATE:
		then = manifest->validate;
		break;
	case SB_SEQUENCE_INVOKE:
		then = manifest->invoke;
		break;
	}
	*commands = (struct sb_suit_commands){
		.components = manifest->components,
		.needs_index = manifest->components == 1,
		.current = {
			.is_present = then.is_present,
			.range = manifest->shared,
		},
		.left = 0,
		.then = then,
	};
}

/* Read the argument of set-component-index. */
static enum sb_error read_component_index(struct sb_cbor *cbor,
					  uint32_t components,
					  struct sb_command *command)
{
	struct sb_cbor_head head;
	enum sb_error error = sb_cbor_head(cbor, &head);
	if (error != SB_OK) {
		return error;
	}
	*command = (struct sb_command){
		.kind = SB_COMMAND_SET_COMPONENT_INDEX,
		.component_index = SB_COMPONENT_PRIMARY,
	};
	if (head.major == SB_CBOR_UINT && head.value < components) {
		command->component_index = (uint32_t)head.value;
		return SB_OK;
	}
	if (head.major == SB_CBOR_SIMPLE && head.value == SB_CBOR_TRUE) {
		/* All of them are the ones that the manifest has. */
		if (components != 1) {
			command->kind = SB_COMMAND_SET_ALL_COMPONENTS;
		}
		return SB_OK;
	}
	return SB_ERROR_NOT_AUTHENTICATED;
}

/* Read the image-digest parameter. */
static enum sb_error read_digest(struct sb_cbor *cbor, struct sb_digest *digest)
{
	struct sb_range whole;
	enum sb_error error = sb_cbor_bytes(cbor, &whole);
	if (error != SB_OK) {
		return error;
	}
	struct sb_range place;
	error = open_digest(cbor, &whole, &place);
	if (error != SB_OK) {
		return error;
	}
	uint8_t bytes[SB_SHA256_SIZE];
	error = sb_cbor_read(cbor, &place, bytes);
	if (error != SB_OK) {
		return error;
	}
	sb_digest_init_sha256(digest, bytes);
	return SB_OK;
}

/* Read one of the parameters. */
static enum sb_error read_parameter(struct sb_cbor *cbor, uint32_t components,
				    uint64_t *last,
				    struct sb_parameters *parameters)
{
	enum sb_error error = next_key(cbor, last);
	if (error != SB_OK) {
		return error;
	}
	switch (*last) {
	case PARAMETER_IMAGE_DIGEST:
		parameters->has_image_digest = true;
		return read_digest(cbor, &parameters->image_digest);
	case PARAMETER_IMAGE_SIZE:
		parameters->has_image_size = true;
		return sb_cbor_uint32(cbor, &parameters->image_size);
	case PARAMETER_SOURCE_COMPONENT:
		parameters->has_source_component = true;
		error = sb_cbor_uint32(cbor, &parameters->source_component);
		if (error != SB_OK) {
			return error;
		}
		return sb_cbor_require(parameters->source_component <
				       components);
	default:
		return SB_ERROR_NOT_AUTHENTICATED;
	}
}

/* Read the argument of override-parameters. */
static enum sb_error read_parameters(struct sb_cbor *cbor, uint32_t components,
				     struct sb_command *command)
{
	uint32_t count;
	enum sb_error error = sb_cbor_map(cbor, &count);
	if (error != SB_OK) {
		return error;
	}
	if (count == 0) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	*command = (struct sb_command){
		.kind = SB_COMMAND_OVERRIDE_PARAMETERS,
		.parameters = { 0 },
	};
	/* No parameter has this as its key. */
	uint64_t last = 0;
	for (uint32_t i = 0; i < count; i++) {
		error = read_parameter(cbor, components, &last,
				       &command->parameters);
		if (error != SB_OK) {
			return error;
		}
	}
	return SB_OK;
}

static enum sb_error read_command(struct sb_cbor *cbor, uint32_t components,
				  struct sb_command *command)
{
	uint64_t number;
	enum sb_error error = sb_cbor_uint(cbor, &number);
	if (error != SB_OK) {
		return error;
	}
	enum sb_command_kind kind;
	switch (number) {
	case DIRECTIVE_SET_COMPONENT_INDEX:
		return read_component_index(cbor, components, command);
	case DIRECTIVE_OVERRIDE_PARAMETERS:
		return read_parameters(cbor, components, command);
	case CONDITION_IMAGE_MATCH:
		kind = SB_COMMAND_IMAGE_MATCH;
		break;
	case DIRECTIVE_SWAP:
		kind = SB_COMMAND_SWAP;
		break;
	case DIRECTIVE_INVOKE:
		kind = SB_COMMAND_INVOKE;
		break;
	default:
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	/* What to report, which the loader does not do. */
	uint64_t report;
	error = sb_cbor_uint(cbor, &report);
	if (error != SB_OK) {
		return error;
	}
	*command = (struct sb_command){ .kind = kind };
	return sb_cbor_require(report <= REPORT_ALL);
}

enum sb_error sb_suit_commands_next(struct sb_suit_commands *commands,
				    const struct sb_flash *devices,
				    const struct sb_image_view *image,
				    struct sb_command *command, bool *found)
{
	*found = false;
	if (!commands->current.is_present) {
		return SB_OK;
	}
	if (commands->needs_index) {
		commands->needs_index = false;
		*command = (struct sb_command){
			.kind = SB_COMMAND_SET_COMPONENT_INDEX,
			.component_index = SB_COMPONENT_PRIMARY,
		};
		*found = true;
		return SB_OK;
	}
	struct sb_cbor cbor;
	sb_cbor_init(&cbor, devices, image, &commands->current.range);
	enum sb_error error;
	bool is_first = commands->left == 0;
	uint32_t left = commands->left;
	if (is_first) {
		/* Each command has one argument. */
		uint32_t count;
		error = sb_cbor_array(&cbor, &count);
		if (error != SB_OK) {
			return error;
		}
		if (count == 0 || count % 2 != 0) {
			return SB_ERROR_NOT_AUTHENTICATED;
		}
		left = count / 2;
	}
	struct sb_command next;
	error = read_command(&cbor, commands->components, &next);
	if (error != SB_OK) {
		return error;
	}
	/* This is a requirement of the draft, at the end of section 6.2. */
	if (is_first && commands->components > 1 &&
	    next.kind != SB_COMMAND_SET_COMPONENT_INDEX &&
	    next.kind != SB_COMMAND_SET_ALL_COMPONENTS) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	left--;
	if (left == 0) {
		error = sb_cbor_end(&cbor);
		if (error != SB_OK) {
			return error;
		}
		commands->current = commands->then;
		commands->then = (struct sb_suit_optional){ 0 };
	} else {
		commands->current.range = sb_cbor_rest(&cbor);
	}
	commands->left = left;
	*command = next;
	*found = true;
	return SB_OK;
}

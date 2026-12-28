/* SPDX-License-Identifier: Apache-2.0 */

#include "table.h"

#include "blank.h"
#include "buffer.h"
#include "pages.h"
#include "trailer.h"

/* The version of the format.  This is neither value that erased flash has. */
#define VERSION 2

/* Where the entries start. */
#define ENTRIES (SB_TABLE_HEADER_SIZE + SB_TABLE_HASH_SIZE)

static void put_le32(uint8_t bytes[4], uint32_t value)
{
	for (unsigned int i = 0; i < 4; i++) {
		bytes[i] = (uint8_t)(value >> (8 * i));
	}
}

static uint32_t get_le32(const uint8_t bytes[4])
{
	uint32_t value = 0;
	for (unsigned int i = 0; i < 4; i++) {
		value |= (uint32_t)bytes[i] << (8 * i);
	}
	return value;
}

static void encode_header(uint8_t header[SB_TABLE_HEADER_SIZE],
			  const struct sb_sizes *sizes)
{
	for (size_t i = 0; i < SB_TABLE_HEADER_SIZE; i++) {
		header[i] = 0;
	}
	header[0] = VERSION;
	header[1] = SB_HASH_FUNCTION;
	put_le32(&header[8], sizes->old_image);
	put_le32(&header[12], sizes->new_image);
}

/*
 * Get the sizes, which have not been checked.  This is false if the header is
 * not what this version writes for them, with this hash function.
 */
static bool decode_header(const uint8_t header[SB_TABLE_HEADER_SIZE],
			  struct sb_sizes *sizes)
{
	sizes->old_image = get_le32(&header[8]);
	sizes->new_image = get_le32(&header[12]);
	uint8_t expected[SB_TABLE_HEADER_SIZE];
	encode_header(expected, sizes);
	for (size_t i = 0; i < SB_TABLE_HEADER_SIZE; i++) {
		if (header[i] != expected[i]) {
			return false;
		}
	}
	return true;
}

/* Find the pages of a layout, and the space for the table. */
static enum sb_error find_space(const struct sb_layout *layout,
				struct sb_pages *pages,
				struct sb_table_space *space)
{
	struct sb_trailers trailers;
	enum sb_error error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	sb_pages_init(pages, layout, &trailers);
	*space = *sb_trailers_table(&trailers);
	sb_trailers_deinit(&trailers);
	return SB_OK;
}

/* Add the entries of a table of `size` bytes to its hash. */
static enum sb_error hash_entries(const struct sb_flash *flash,
				  uint32_t offset, uint32_t size,
				  const struct sb_buffer *buffer,
				  struct sb_hasher *hasher)
{
	uint8_t *buf = sb_buffer_data(buffer);
	uint32_t at = ENTRIES;
	while (at < size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer), size - at);
		enum sb_error error =
			sb_flash_read_unstable(flash, offset + at, buf, len);
		if (error != SB_OK) {
			return error;
		}
		error = sb_hasher_update(hasher, buf, len);
		if (error != SB_OK) {
			return error;
		}
		at += (uint32_t)len;
	}
	return SB_OK;
}

/* Check the hash of a table of `size` bytes, of which this is the header. */
static enum sb_error check_hash(const struct sb_flash *flash, uint32_t offset,
				uint32_t size, const uint8_t *header,
				const uint8_t *expected,
				const struct sb_buffer *buffer)
{
	struct sb_hasher hasher;
	uint8_t hash[SB_PAGE_HASH_SIZE];
	enum sb_error error = sb_hasher_init(&hasher);
	if (error != SB_OK) {
		return error;
	}
	error = sb_hasher_update(&hasher, header, SB_TABLE_HEADER_SIZE);
	if (error == SB_OK) {
		error = hash_entries(flash, offset, size, buffer, &hasher);
	}
	if (error == SB_OK) {
		error = sb_hasher_finish(&hasher, hash);
	}
	if (error == SB_OK && !sb_page_hash_equals(hash, expected)) {
		error = SB_ERROR_INVALID_TABLE;
	}
	sb_hasher_deinit(&hasher);
	return error;
}

/* Check the header and the hash of the table at `offset`.  Give the sizes. */
static enum sb_error check_table(const struct sb_flash *flash,
				 uint32_t offset, const struct sb_pages *pages,
				 const struct sb_buffer *buffer,
				 struct sb_sizes *sizes)
{
	uint8_t header[SB_TABLE_HEADER_SIZE];
	enum sb_error error = sb_flash_read_unstable(flash, offset, header,
						     sizeof(header));
	if (error != SB_OK) {
		return error;
	}
	uint8_t expected[SB_PAGE_HASH_SIZE];
	error = sb_flash_read_unstable(flash, offset + SB_TABLE_HEADER_SIZE,
				       expected, sizeof(expected));
	if (error != SB_OK) {
		return error;
	}

	/*
	 * Anyone could have written the sizes, so nothing is worked out from
	 * them before it is known that both images fit.
	 */
	if (!decode_header(header, sizes) ||
	    !sb_pages_has_room_for_both(pages, sizes)) {
		return SB_ERROR_INVALID_TABLE;
	}
	return check_hash(flash, offset,
			  sb_table_size(sb_pages_larger_count(pages, sizes)),
			  header, expected, buffer);
}

/* Check the hashes of the pages that only the other image has. */
static enum sb_error check_missing(const struct sb_table *table,
				   const struct sb_flash *devices,
				   enum sb_image image)
{
	const uint8_t no_page[SB_PAGE_HASH_SIZE] = { 0 };
	uint32_t page = sb_pages_count(&table->pages,
				       sb_sizes_of(&table->sizes, image));
	while (page < sb_table_count(table)) {
		uint8_t hash[SB_PAGE_HASH_SIZE];
		enum sb_error error =
			sb_table_hash(table, devices, image, page, hash);
		if (error != SB_OK) {
			return error;
		}
		if (!sb_page_hash_equals(hash, no_page)) {
			return SB_ERROR_INVALID_TABLE;
		}
		page++;
	}
	return SB_OK;
}

enum sb_error sb_table_open(struct sb_table *table,
			    const struct sb_flash *devices,
			    const struct sb_layout *layout,
			    struct sb_buffer *buffer)
{
	struct sb_pages pages;
	struct sb_table_space space;
	enum sb_error error = find_space(layout, &pages, &space);
	if (error != SB_OK) {
		return error;
	}

	const struct sb_slot *slot = sb_pages_upgrade_slot(&pages);
	uint32_t offset = sb_slot_offset(slot) + sb_table_space_offset(&space);
	struct sb_sizes sizes;
	error = check_table(&devices[sb_slot_device(slot)], offset, &pages,
			    buffer, &sizes);
	if (error == SB_OK) {
		table->pages = pages;
		table->offset = offset;
		table->sizes = sizes;
		error = check_missing(table, devices, SB_IMAGE_OLD);
		if (error == SB_OK) {
			error = check_missing(table, devices, SB_IMAGE_NEW);
		}
		if (error != SB_OK) {
			sb_table_deinit(table);
		}
	}
	sb_pages_deinit(&pages);
	/* The table may be unstable, so this only says that it is bad. */
	return error == SB_ERROR_ECC ? SB_ERROR_INVALID_TABLE : error;
}

void sb_table_deinit(struct sb_table *table)
{
	table->sizes = (struct sb_sizes){ 0 };
	sb_pages_deinit(&table->pages);
}

const struct sb_sizes *sb_table_sizes(const struct sb_table *table)
{
	return &table->sizes;
}

uint32_t sb_table_count(const struct sb_table *table)
{
	return sb_pages_larger_count(&table->pages, &table->sizes);
}

const struct sb_pages *sb_table_pages(const struct sb_table *table)
{
	return &table->pages;
}

enum sb_error sb_table_hash(const struct sb_table *table,
			    const struct sb_flash *devices,
			    enum sb_image image, uint32_t page,
			    uint8_t hash[SB_PAGE_HASH_SIZE])
{
	const struct sb_slot *slot = sb_pages_upgrade_slot(&table->pages);
	uint32_t within_entry = image == SB_IMAGE_OLD ? 0 : SB_PAGE_HASH_SIZE;
	uint32_t offset = table->offset + ENTRIES +
			  page * SB_TABLE_ENTRY_SIZE + within_entry;
	enum sb_error error =
		sb_flash_read_unstable(&devices[sb_slot_device(slot)], offset,
				       hash, SB_PAGE_HASH_SIZE);
	return error == SB_ERROR_ECC ? SB_ERROR_INVALID_TABLE : error;
}

/*
 * Work out a hash in the table, where `position` counts the hashes: a page of
 * the old image, and then the same one of the new image.  If the image does not
 * have that page, there is nothing to read, and this gives zero.  The rest is
 * the same as for sb_page_contents().
 */
static enum sb_error hash_at(const struct sb_pages *pages,
			     const struct sb_flash *devices,
			     const struct sb_sizes *sizes, uint32_t position,
			     enum sb_reading reading, uint8_t *buf, size_t len,
			     uint8_t hash[SB_PAGE_HASH_SIZE])
{
	enum sb_image image = position % 2 == 0 ? SB_IMAGE_OLD : SB_IMAGE_NEW;
	uint32_t index = position / 2;
	uint32_t size = sb_sizes_of(sizes, image);
	struct sb_contents contents = { .hash = { 0 } };
	if (index < sb_pages_count(pages, size)) {
		/* This is where both images are before an install. */
		struct sb_page page =
			image == SB_IMAGE_OLD ?
				sb_pages_primary(pages, index, size) :
				sb_pages_upgrade(pages, image, index, size);
		enum sb_error error = sb_page_contents(
			&page, devices, reading, buf, len, &contents);
		if (error != SB_OK) {
			return error;
		}
	}
	for (size_t i = 0; i < SB_PAGE_HASH_SIZE; i++) {
		hash[i] = contents.hash[i];
	}
	return SB_OK;
}

void sb_table_place_init(struct sb_table_place *place,
			 const struct sb_layout *layout,
			 const struct sb_trailers *trailers,
			 const struct sb_sizes *sizes)
{
	struct sb_pages pages;
	sb_pages_init(&pages, layout, trailers);
	uint32_t count = sb_pages_larger_count(&pages, sizes);
	sb_pages_deinit(&pages);
	const struct sb_slot *slot = sb_layout_upgrade(layout);
	const struct sb_table_space *space = sb_trailers_table(trailers);
	place->device = sb_slot_device(slot);
	place->offset = sb_slot_offset(slot) + sb_table_space_offset(space);
	place->size = sb_round_up(sb_table_size(count),
				  sb_layout_upgrade_write_size(layout));
	place->space = sb_table_space_size(space);
	place->own_pages = sb_table_space_has_own_pages(space);
	place->sizes = *sizes;
}

uint32_t sb_table_place_offset(const struct sb_table_place *place)
{
	return place->offset;
}

uint32_t sb_table_place_end(const struct sb_table_place *place)
{
	return place->offset + place->size;
}

bool sb_table_place_has_own_pages(const struct sb_table_place *place)
{
	return place->own_pages;
}

uint32_t sb_table_place_space_end(const struct sb_table_place *place)
{
	return place->offset + place->space;
}

enum sb_error sb_table_place_erase(const struct sb_table_place *place,
				   struct sb_flash *devices)
{
	return sb_flash_erase(&devices[place->device], place->offset,
			      place->space);
}

/*
 * Copy `from` to `to`, which has room for `room` bytes, and leave out what does
 * not fit.  This returns how much was copied.
 */
static size_t copy_part(uint8_t *to, size_t room, const uint8_t *from,
			size_t len)
{
	size_t count = len < room ? len : room;
	for (size_t i = 0; i < count; i++) {
		to[i] = from[i];
	}
	return count;
}

enum sb_error sb_table_place_fill(const struct sb_table_place *place,
				  const struct sb_flash *devices,
				  const struct sb_pages *pages,
				  const uint8_t hash[SB_PAGE_HASH_SIZE],
				  uint32_t at, size_t len,
				  enum sb_reading reading,
				  const struct sb_buffer *buffer,
				  size_t *filled)
{
	uint8_t *buf = sb_buffer_data(buffer);
	size_t size = sb_piece_size(len, sb_table_place_end(place) - at);
	uint8_t start[ENTRIES];
	encode_header(start, &place->sizes);
	copy_part(&start[SB_TABLE_HEADER_SIZE], SB_TABLE_HASH_SIZE, hash,
		  SB_PAGE_HASH_SIZE);

	uint32_t end =
		sb_table_size(sb_pages_larger_count(pages, &place->sizes));
	size_t done = 0;
	while (done < size) {
		/*
		 * The part of the table that this comes from can start before
		 * this piece, or go on after it.
		 */
		uint32_t offset = at - place->offset + (uint32_t)done;
		if (offset < ENTRIES) {
			done += copy_part(&buf[done], size - done,
					  &start[offset], ENTRIES - offset);
			continue;
		}
		if (offset >= end) {
			/* It is padded to a whole write unit. */
			buf[done++] = sb_blank_value(&devices[place->device]);
			continue;
		}
		uint32_t position = (offset - ENTRIES) / SB_PAGE_HASH_SIZE;
		uint32_t within = (offset - ENTRIES) % SB_PAGE_HASH_SIZE;
		uint8_t page_hash[SB_PAGE_HASH_SIZE];
		/* The buffer has some left, as there is something to fill. */
		enum sb_error error =
			hash_at(pages, devices, &place->sizes, position,
				reading, &buf[done],
				sb_buffer_len(buffer) - done, page_hash);
		if (error != SB_OK) {
			return error;
		}
		done += copy_part(&buf[done], size - done, &page_hash[within],
				  SB_PAGE_HASH_SIZE - within);
	}
	*filled = size;
	return SB_OK;
}

enum sb_error sb_table_place_check_until(
	const struct sb_table_place *place, const struct sb_flash *devices,
	const struct sb_pages *pages, const uint8_t hash[SB_PAGE_HASH_SIZE],
	uint32_t until, size_t piece, enum sb_reading reading,
	const struct sb_buffer *buffer)
{
	uint32_t at = place->offset;
	while (at < until) {
		size_t len;
		enum sb_error error =
			sb_table_place_fill(place, devices, pages, hash, at,
					    piece, reading, buffer, &len);
		if (error != SB_OK) {
			return error;
		}
		error = sb_table_compare(&devices[place->device], at,
					 sb_buffer_data(buffer), len);
		if (error != SB_OK) {
			return error;
		}
		at += (uint32_t)len;
	}
	return SB_OK;
}

enum sb_error sb_table_hash_all(const struct sb_flash *devices,
				const struct sb_pages *pages,
				const struct sb_sizes *sizes,
				enum sb_reading reading,
				const struct sb_buffer *buffer,
				uint8_t hash[SB_PAGE_HASH_SIZE])
{
	uint8_t header[SB_TABLE_HEADER_SIZE];
	encode_header(header, sizes);
	uint32_t count = sb_pages_larger_count(pages, sizes);
	struct sb_hasher hasher;
	enum sb_error error = sb_hasher_init(&hasher);
	if (error != SB_OK) {
		return error;
	}
	error = sb_hasher_update(&hasher, header, sizeof(header));
	for (uint32_t i = 0; error == SB_OK && i < 2 * count; i++) {
		uint8_t page_hash[SB_PAGE_HASH_SIZE];
		error = hash_at(pages, devices, sizes, i, reading,
				sb_buffer_data(buffer), sb_buffer_len(buffer),
				page_hash);
		if (error == SB_OK) {
			error = sb_hasher_update(&hasher, page_hash,
						 SB_PAGE_HASH_SIZE);
		}
	}
	if (error == SB_OK) {
		error = sb_hasher_finish(&hasher, hash);
	}
	sb_hasher_deinit(&hasher);
	return error;
}

enum sb_error sb_table_compare(const struct sb_flash *flash, uint32_t offset,
			       const uint8_t *data, size_t len)
{
	uint8_t found[32];
	size_t done = 0;
	while (done < len) {
		size_t left = len - done;
		size_t part = left < sizeof(found) ? left : sizeof(found);
		enum sb_error error = sb_flash_read(
			flash, offset + (uint32_t)done, found, part);
		if (error != SB_OK) {
			return error;
		}
		for (size_t i = 0; i < part; i++) {
			if (found[i] != data[done + i]) {
				return SB_ERROR_PAGE_MISMATCH;
			}
		}
		done += part;
	}
	return SB_OK;
}

/* Write every piece of a table, to flash that was erased. */
static enum sb_error write_pieces(struct sb_flash *devices,
				  const struct sb_pages *pages,
				  const struct sb_table_place *place,
				  const uint8_t *hash,
				  const struct sb_buffer *buffer)
{
	uint32_t at = place->offset;
	while (at < sb_table_place_end(place)) {
		size_t len;
		enum sb_error error = sb_table_place_fill(
			place, devices, pages, hash, at, sb_buffer_len(buffer),
			SB_READING_STABLE, buffer, &len);
		if (error == SB_OK) {
			error = sb_flash_write(&devices[place->device], at,
					       sb_buffer_data(buffer), len);
		}
		if (error != SB_OK) {
			return error;
		}
		at += (uint32_t)len;
	}
	return SB_OK;
}

/* Everything in sb_table_write(), once it is known where the table goes. */
static enum sb_error write_at(struct sb_flash *devices,
			      const struct sb_pages *pages,
			      const struct sb_table_place *place,
			      const struct sb_buffer *buffer)
{
	enum sb_error error = SB_OK;
	if (!place->own_pages) {
		error = sb_blank_check(&devices[place->device], place->offset,
				       place->size, buffer);
	}
	uint8_t hash[SB_PAGE_HASH_SIZE];
	if (error == SB_OK) {
		error = sb_table_hash_all(devices, pages, &place->sizes,
					  SB_READING_STABLE, buffer, hash);
	}
	if (error == SB_OK && place->own_pages) {
		error = sb_table_place_erase(place, devices);
	}
	if (error == SB_OK) {
		error = write_pieces(devices, pages, place, hash, buffer);
	}
	return error;
}

enum sb_error sb_table_write(struct sb_flash *devices,
			     const struct sb_layout *layout,
			     const struct sb_sizes *sizes,
			     struct sb_buffer *buffer)
{
	struct sb_trailers trailers;
	enum sb_error error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	struct sb_pages pages;
	sb_pages_init(&pages, layout, &trailers);
	if (!sb_pages_has_room_for_both(&pages, sizes)) {
		error = SB_ERROR_IMAGE_SIZE;
	} else {
		struct sb_table_place place;
		sb_table_place_init(&place, layout, &trailers, sizes);
		error = write_at(devices, &pages, &place, buffer);
	}
	sb_pages_deinit(&pages);
	sb_trailers_deinit(&trailers);
	return error;
}

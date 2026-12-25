/* SPDX-License-Identifier: Apache-2.0 */

#include "table.h"

#include "buffer.h"
#include "pages.h"
#include "trailer.h"

/* The version of the format.  This is neither value that erased flash has. */
#define VERSION 1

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

static void encode_header(uint8_t header[SB_TABLE_HEADER_SIZE], uint32_t id,
			  uint32_t count)
{
	for (size_t i = 0; i < SB_TABLE_HEADER_SIZE; i++) {
		header[i] = 0;
	}
	header[0] = VERSION;
	header[1] = SB_HASH_FUNCTION;
	put_le32(&header[4], id);
	put_le32(&header[8], count);
}

/*
 * Get the upgrade ID and the number of pages, neither of which has been
 * checked.  This is false if the header is not from this version, with this
 * hash function.
 */
static bool decode_header(const uint8_t header[SB_TABLE_HEADER_SIZE],
			  uint32_t *id, uint32_t *count)
{
	*id = get_le32(&header[4]);
	*count = get_le32(&header[8]);
	return header[0] == VERSION && header[1] == SB_HASH_FUNCTION;
}

/* Find the pages of a layout, and the space for the table. */
static enum sb_error find_space(const struct sb_flash *devices,
				const struct sb_layout *layout,
				struct sb_pages *pages,
				struct sb_table_space *space)
{
	struct sb_trailers trailers;
	enum sb_error error = sb_trailers_init(&trailers, layout);
	if (error != SB_OK) {
		return error;
	}
	sb_pages_init(pages, devices, layout, &trailers);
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
		sb_hasher_update(hasher, buf, len);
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
	sb_hasher_init(&hasher);
	sb_hasher_update(&hasher, header, SB_TABLE_HEADER_SIZE);
	enum sb_error error =
		hash_entries(flash, offset, size, buffer, &hasher);
	if (error == SB_OK) {
		sb_hasher_finish(&hasher, hash);
		if (!sb_page_hash_equals(hash, expected)) {
			error = SB_ERROR_INVALID_TABLE;
		}
	}
	sb_hasher_deinit(&hasher);
	return error;
}

/*
 * Check the table at `offset`, for images of at most `most` pages, and give
 * its ID and its number of pages.
 */
static enum sb_error check_table(const struct sb_flash *flash,
				 uint32_t offset, uint32_t most,
				 const struct sb_buffer *buffer, uint32_t *id,
				 uint32_t *count)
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

	/* The size can only be calculated once the count is known to fit. */
	if (!decode_header(header, id, count) || *count == 0 ||
	    *count > most) {
		return SB_ERROR_INVALID_TABLE;
	}
	return check_hash(flash, offset, sb_table_size(*count), header,
			  expected, buffer);
}

enum sb_error sb_table_open(struct sb_table *table,
			    const struct sb_flash *devices,
			    const struct sb_layout *layout,
			    struct sb_buffer *buffer)
{
	struct sb_pages pages;
	struct sb_table_space space;
	enum sb_error error = find_space(devices, layout, &pages, &space);
	if (error != SB_OK) {
		return error;
	}

	const struct sb_slot *slot = sb_pages_upgrade_slot(&pages);
	uint32_t offset = sb_slot_offset(slot) + sb_table_space_offset(&space);
	uint32_t id;
	uint32_t count;
	error = check_table(&devices[sb_slot_device(slot)], offset,
			    sb_pages_largest_count(&pages), buffer, &id,
			    &count);
	if (error == SB_OK) {
		table->pages = pages;
		table->offset = offset;
		table->id = id;
		table->count = count;
	}
	sb_pages_deinit(&pages);
	/* The table may be unstable, so this only says that it is bad. */
	return error == SB_ERROR_ECC ? SB_ERROR_INVALID_TABLE : error;
}

void sb_table_deinit(struct sb_table *table)
{
	table->count = 0;
	sb_pages_deinit(&table->pages);
}

uint32_t sb_table_id(const struct sb_table *table)
{
	return table->id;
}

uint32_t sb_table_count(const struct sb_table *table)
{
	return table->count;
}

const struct sb_pages *sb_table_pages(const struct sb_table *table)
{
	return &table->pages;
}

static enum sb_error read_hash(const struct sb_table *table,
			       const struct sb_flash *devices, uint32_t page,
			       uint32_t within_entry,
			       uint8_t hash[SB_PAGE_HASH_SIZE])
{
	const struct sb_slot *slot = sb_pages_upgrade_slot(&table->pages);
	uint32_t offset = table->offset + ENTRIES +
			  page * SB_TABLE_ENTRY_SIZE + within_entry;
	return sb_flash_read(&devices[sb_slot_device(slot)], offset, hash,
			     SB_PAGE_HASH_SIZE);
}

enum sb_error sb_table_old_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE])
{
	return read_hash(table, devices, page, 0, hash);
}

enum sb_error sb_table_new_hash(const struct sb_table *table,
				const struct sb_flash *devices, uint32_t page,
				uint8_t hash[SB_PAGE_HASH_SIZE])
{
	return read_hash(table, devices, page, SB_PAGE_HASH_SIZE, hash);
}

/* Check that flash looks erased. */
static enum sb_error check_erased(const struct sb_flash *flash,
				  uint32_t offset, uint32_t size,
				  const struct sb_buffer *buffer)
{
	uint8_t *buf = sb_buffer_data(buffer);
	uint8_t erased;
	if (!sb_flash_erased_value(flash, &erased)) {
		return SB_ERROR_NOT_ERASED;
	}
	uint32_t done = 0;
	while (done < size) {
		size_t len = sb_piece_size(sb_buffer_len(buffer), size - done);
		/* The caller may be wrong about this being stable. */
		enum sb_error error =
			sb_flash_read_unstable(flash, offset + done, buf, len);
		if (error == SB_ERROR_ECC) {
			return SB_ERROR_NOT_ERASED;
		}
		if (error != SB_OK) {
			return error;
		}
		if (!sb_all_equal(buf, len, erased)) {
			return SB_ERROR_NOT_ERASED;
		}
		done += (uint32_t)len;
	}
	return SB_OK;
}

/*
 * The page that a hash in the table is of, where `position` counts the
 * hashes: a page of the old image, and then the same one of the new image.
 */
static struct sb_page hashed_page(const struct sb_pages *pages,
				  uint32_t position)
{
	uint32_t index = position / 2;
	return position % 2 == 0 ? sb_pages_primary(pages, index) :
				   sb_pages_upgrade(pages, index + 1);
}

/* Find the hash of a table, from its header and the pages of the images. */
static enum sb_error hash_table(const struct sb_flash *devices,
				const struct sb_pages *pages,
				const uint8_t *header, uint32_t count,
				const struct sb_buffer *buffer,
				uint8_t hash[SB_PAGE_HASH_SIZE])
{
	struct sb_hasher hasher;
	sb_hasher_init(&hasher);
	sb_hasher_update(&hasher, header, SB_TABLE_HEADER_SIZE);
	enum sb_error error = SB_OK;
	for (uint32_t i = 0; error == SB_OK && i < 2 * count; i++) {
		struct sb_page page = hashed_page(pages, i);
		struct sb_contents contents;
		error = sb_pages_contents(pages, devices, &page,
					  SB_READING_STABLE,
					  sb_buffer_data(buffer),
					  sb_buffer_len(buffer), &contents);
		if (error == SB_OK) {
			sb_hasher_update(&hasher, sb_contents_hash(&contents),
					 SB_PAGE_HASH_SIZE);
		}
	}
	if (error == SB_OK) {
		sb_hasher_finish(&hasher, hash);
	}
	sb_hasher_deinit(&hasher);
	return error;
}

/* Collects data until there is enough to fill a buffer, and then writes it. */
struct writer {
	struct sb_flash *flash;
	/* Where the buffer will be written. */
	uint32_t offset;
	uint8_t *buf;
	/* The size of the buffer, a multiple of the write size. */
	size_t len;
	size_t filled;
};

static void writer_init(struct writer *writer, struct sb_flash *flash,
			uint32_t offset, const struct sb_buffer *buffer)
{
	writer->flash = flash;
	writer->offset = offset;
	writer->buf = sb_buffer_data(buffer);
	writer->len = sb_buffer_len(buffer);
	writer->filled = 0;
}

static void writer_deinit(struct writer *writer)
{
	writer->flash = NULL;
	writer->buf = NULL;
}

/*
 * The rest of the buffer, which is free until the next call.  It is never
 * empty, as a full buffer is written immediately.
 */
static uint8_t *writer_unused(const struct writer *writer, size_t *len)
{
	*len = writer->len - writer->filled;
	return &writer->buf[writer->filled];
}

static enum sb_error writer_write(struct writer *writer)
{
	enum sb_error error = sb_flash_write(writer->flash, writer->offset,
					     writer->buf, writer->filled);
	if (error != SB_OK) {
		return error;
	}
	writer->offset += (uint32_t)writer->filled;
	writer->filled = 0;
	return SB_OK;
}

static enum sb_error writer_push(struct writer *writer, const uint8_t *data,
				 size_t len)
{
	for (size_t i = 0; i < len; i++) {
		writer->buf[writer->filled++] = data[i];
		if (writer->filled == writer->len) {
			enum sb_error error = writer_write(writer);
			if (error != SB_OK) {
				return error;
			}
		}
	}
	return SB_OK;
}

/* Write what is left, padded to a whole write unit. */
static enum sb_error writer_finish(struct writer *writer, uint8_t fill)
{
	if (writer->filled == 0) {
		return SB_OK;
	}
	while (writer->filled % sb_flash_write_size(writer->flash) != 0) {
		writer->buf[writer->filled++] = fill;
	}
	return writer_write(writer);
}

/* Write a whole table, with the given header and hash. */
static enum sb_error write_table(const struct sb_flash *devices,
				 const struct sb_pages *pages,
				 const uint8_t *header, const uint8_t *hash,
				 uint32_t count, struct writer *writer)
{
	enum sb_error error =
		writer_push(writer, header, SB_TABLE_HEADER_SIZE);
	if (error == SB_OK) {
		error = writer_push(writer, hash, SB_PAGE_HASH_SIZE);
	}
	for (uint32_t i = 0; error == SB_OK && i < 2 * count; i++) {
		struct sb_page page = hashed_page(pages, i);
		struct sb_contents contents;
		size_t len;
		uint8_t *buf = writer_unused(writer, &len);
		error = sb_pages_contents(pages, devices, &page,
					  SB_READING_STABLE, buf, len,
					  &contents);
		if (error == SB_OK) {
			error = writer_push(writer,
					    sb_contents_hash(&contents),
					    SB_PAGE_HASH_SIZE);
		}
	}
	if (error == SB_OK) {
		error = writer_finish(writer, sb_pages_fill(pages));
	}
	return error;
}

/* Everything in sb_table_write(), once it is known where the table goes. */
static enum sb_error replace_table(struct sb_flash *devices,
				   const struct sb_pages *pages,
				   const struct sb_table_space *space,
				   uint32_t id, uint32_t count,
				   const struct sb_buffer *buffer)
{
	if (count == 0 || count > sb_pages_largest_count(pages)) {
		return SB_ERROR_PAGE_COUNT;
	}
	const struct sb_slot *slot = sb_pages_upgrade_slot(pages);
	struct sb_flash *flash = &devices[sb_slot_device(slot)];
	uint32_t offset = sb_slot_offset(slot) + sb_table_space_offset(space);
	bool own_pages = sb_table_space_has_own_pages(space);
	enum sb_error error = SB_OK;
	if (!own_pages) {
		uint32_t size = sb_round_up(sb_table_size(count),
					    sb_flash_write_size(flash));
		error = check_erased(flash, offset, size, buffer);
	}

	uint8_t header[SB_TABLE_HEADER_SIZE];
	uint8_t hash[SB_PAGE_HASH_SIZE];
	encode_header(header, id, count);
	if (error == SB_OK) {
		error = hash_table(devices, pages, header, count, buffer,
				   hash);
	}
	if (error == SB_OK && own_pages) {
		error = sb_flash_erase(flash, offset,
				       sb_table_space_size(space));
	}
	if (error == SB_OK) {
		struct writer writer;
		writer_init(&writer, flash, offset, buffer);
		error = write_table(devices, pages, header, hash, count,
				    &writer);
		writer_deinit(&writer);
	}
	return error;
}

enum sb_error sb_table_write(struct sb_flash *devices,
			     const struct sb_layout *layout, uint32_t id,
			     uint32_t count, struct sb_buffer *buffer)
{
	struct sb_pages pages;
	struct sb_table_space space;
	enum sb_error error = find_space(devices, layout, &pages, &space);
	if (error != SB_OK) {
		return error;
	}
	error = replace_table(devices, &pages, &space, id, count, buffer);
	sb_pages_deinit(&pages);
	return error;
}

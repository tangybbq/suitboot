/* SPDX-License-Identifier: Apache-2.0 */

/*
 * No image can have a lower security counter than the device, which keeps one
 * in storage that the application cannot lower.
 *
 * It does not matter what the marks claim, so this also stops someone who can
 * write to the upgrade slot.  See docs/security.md.
 */

#include "suitboot/counter.h"

#include <stdbool.h>

#include "../boot.h"
#include "../executor.h"
#include "../rollback.h"

enum sb_error sb_security_counter_read(struct sb_security_counter *counter,
				       uint64_t *value)
{
	return counter->read(counter->context, value);
}

enum sb_error sb_security_counter_raise(struct sb_security_counter *counter,
					uint64_t value)
{
	return counter->raise(counter->context, value);
}

uint64_t sb_security_counter_highest(const struct sb_security_counter *counter)
{
	return counter->highest(counter->context);
}

enum sb_error sb_limits_check_start(const struct sb_limits *limits,
				    const struct sb_front_end *front_end,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched,
				    struct sb_image_counter *counter)
{
	/* In Rust, there is always a front end. */
	if (front_end == NULL || matched == NULL) {
		return SB_ERROR_COMMAND_REFUSED;
	}
	uint64_t value;
	enum sb_error error = sb_front_end_counter(front_end, devices, matched,
						   true, &value);
	if (error != SB_OK) {
		return error;
	}
	if (value < limits->lowest) {
		return SB_ERROR_TOO_OLD;
	}
	counter->value = value;
	return SB_OK;
}

/* Nothing else has to be known, as the images are not compared. */
enum sb_error sb_old_counter_read(struct sb_old_counter *counter,
				  const struct sb_front_end *front_end,
				  const struct sb_flash *devices,
				  const struct sb_image_view *matched)
{
	(void)front_end;
	(void)devices;
	(void)matched;
	counter->value = 0;
	return SB_OK;
}

enum sb_error sb_rollback_check_run(const struct sb_rollback_check *check,
				    const struct sb_flash *devices,
				    const struct sb_image_view *matched)
{
	struct sb_image_counter counter;
	enum sb_error error =
		sb_limits_check_start(&check->limits, check->front_end, devices,
				      matched, &counter);
	if (error != SB_OK) {
		return error;
	}
	/*
	 * If the image is new, the counter also has to be able to catch up with
	 * it.
	 */
	bool is_new = check->kind != SB_CHECK_RESUME;
	return is_new && counter.value > check->limits.highest ?
		       SB_ERROR_COMMAND_REFUSED :
		       SB_OK;
}

/* Raise the counter of the device to that of the image in the primary slot. */
static enum sb_error raise(struct sb_flash *devices,
			   const struct sb_layout *layout,
			   const struct sb_trusted *trusted,
			   struct sb_security_counter *counter, uint64_t value,
			   struct sb_buffer *buffer)
{
	/*
	 * To raise it as far as it goes would not help, and could use up fuses.
	 */
	if (value > trusted->limits.highest) {
		return SB_ERROR_DEVICE;
	}
	/*
	 * The value was read from flash after it was authenticated.  If that one
	 * read was wrong, no image might ever be allowed again, so it must not
	 * be enough.
	 */
	struct sb_image_counter again;
	enum sb_error error = sb_read_counter_again(devices, layout, trusted,
						    buffer, &again);
	if (error != SB_OK) {
		return error;
	}
	if (again.value != value) {
		return SB_ERROR_NOT_AUTHENTICATED;
	}
	return sb_security_counter_raise(counter, value);
}

enum sb_error sb_boot_with_counter(struct sb_flash *devices,
				   const struct sb_layout *layout,
				   const struct sb_trust_anchor *anchors,
				   size_t count,
				   struct sb_security_counter *counter,
				   struct sb_buffer *buffer,
				   struct sb_start *start,
				   enum sb_error *counter_error)
{
	*counter_error = SB_OK;
	/* If the caller ignores an error, there is nothing here to start. */
	sb_start_init(start, SIZE_MAX, UINT32_MAX);

	struct sb_trusted trusted = { .anchors = anchors, .count = count };
	enum sb_error error =
		sb_security_counter_read(counter, &trusted.limits.lowest);
	if (error != SB_OK) {
		return error;
	}
	trusted.limits.highest = sb_security_counter_highest(counter);

	struct sb_image_counter image;
	bool is_settled;
	error = sb_run_boot(devices, layout, &trusted, buffer, start, &image,
			    &is_settled);
	if (error != SB_OK || !is_settled ||
	    image.value <= trusted.limits.lowest) {
		return error;
	}
	error = raise(devices, layout, &trusted, counter, image.value, buffer);
	if (error == SB_ERROR_POWER_LOSS) {
		sb_start_init(start, SIZE_MAX, UINT32_MAX);
		return error;
	}
	*counter_error = error;
	return SB_OK;
}

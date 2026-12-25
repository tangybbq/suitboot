/* SPDX-License-Identifier: Apache-2.0 */

#include "suitboot/boot.h"

enum sb_error sb_boot(struct sb_flash *devices, size_t count,
		      const struct sb_layout *layout)
{
	(void)devices;
	(void)count;
	(void)layout;
	return SB_ERROR_NOT_IMPLEMENTED;
}

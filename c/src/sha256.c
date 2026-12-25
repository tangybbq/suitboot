/* SPDX-License-Identifier: Apache-2.0 */

/*
 * The names of the functions and variables here are those of FIPS 180-4,
 * which has all of the numbers as well.
 */

#include "suitboot/sha256.h"

/* Section 5.3.3. */
static const uint32_t H0[8] = {
	0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
	0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
};

/* Section 4.2.2. */
static const uint32_t K[64] = {
	0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5,
	0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
	0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3,
	0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
	0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc,
	0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
	0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
	0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
	0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13,
	0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
	0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3,
	0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
	0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5,
	0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
	0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208,
	0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
};

static uint32_t rotr(uint32_t x, unsigned int n)
{
	return x >> n | x << (32 - n);
}

/* The next word of the message schedule, from the 16 before it. */
static uint32_t schedule(const uint32_t w[16], unsigned int t)
{
	uint32_t w2 = w[(t - 2) % 16];
	uint32_t w15 = w[(t - 15) % 16];
	uint32_t sigma1 = rotr(w2, 17) ^ rotr(w2, 19) ^ w2 >> 10;
	uint32_t sigma0 = rotr(w15, 7) ^ rotr(w15, 18) ^ w15 >> 3;
	return sigma1 + w[(t - 7) % 16] + sigma0 + w[t % 16];
}

/*
 * Section 6.2.2.  This uses the block for the last 16 words of the message
 * schedule, so it does not keep its contents.
 */
static void compress(uint32_t state[8], uint32_t w[16])
{
	uint32_t a = state[0], b = state[1], c = state[2], d = state[3];
	uint32_t e = state[4], f = state[5], g = state[6], h = state[7];

	for (unsigned int t = 0; t < 64; t++) {
		if (t >= 16) {
			w[t % 16] = schedule(w, t);
		}
		uint32_t sum1 = rotr(e, 6) ^ rotr(e, 11) ^ rotr(e, 25);
		uint32_t ch = (e & f) ^ (~e & g);
		uint32_t t1 = h + sum1 + ch + K[t] + w[t % 16];
		uint32_t sum0 = rotr(a, 2) ^ rotr(a, 13) ^ rotr(a, 22);
		uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
		uint32_t t2 = sum0 + maj;
		h = g;
		g = f;
		f = e;
		e = d + t1;
		d = c;
		c = b;
		b = a;
		a = t1 + t2;
	}
	state[0] += a;
	state[1] += b;
	state[2] += c;
	state[3] += d;
	state[4] += e;
	state[5] += f;
	state[6] += g;
	state[7] += h;
}

static void add_byte(struct sb_sha256 *sha256, uint8_t byte)
{
	/* After four bytes, nothing is left of what was in the word before. */
	uint32_t *word = &sha256->block[sha256->len % 64 / 4];
	*word = *word << 8 | byte;
	sha256->len++;
	if (sha256->len % 64 == 0) {
		compress(sha256->state, sha256->block);
	}
}

void sb_sha256_init(struct sb_sha256 *sha256)
{
	for (size_t i = 0; i < 8; i++) {
		sha256->state[i] = H0[i];
	}
	for (size_t i = 0; i < 16; i++) {
		sha256->block[i] = 0;
	}
	sha256->len = 0;
}

void sb_sha256_deinit(struct sb_sha256 *sha256)
{
	/* The data is not secret, so there is nothing to clear. */
	(void)sha256;
}

void sb_sha256_update(struct sb_sha256 *sha256, const uint8_t *data,
		      size_t len)
{
	for (size_t i = 0; i < len; i++) {
		add_byte(sha256, data[i]);
	}
}

void sb_sha256_finish(struct sb_sha256 *sha256,
		      uint8_t digest[SB_SHA256_SIZE])
{
	/* Section 5.1.1.  The padding ends with the length in bits. */
	uint64_t bits = sha256->len * 8;
	add_byte(sha256, 0x80);
	while (sha256->len % 64 != 56) {
		add_byte(sha256, 0);
	}
	for (unsigned int shift = 64; shift > 0; shift -= 8) {
		add_byte(sha256, (uint8_t)(bits >> (shift - 8)));
	}
	for (size_t i = 0; i < SB_SHA256_SIZE; i++) {
		digest[i] = (uint8_t)(sha256->state[i / 4] >>
				      (24 - 8 * (i % 4)));
	}
}

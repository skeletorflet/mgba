#include <mgba-util/md5.h>
#include <mgba-util/sha1.h>
#include <string.h>

void oracle_md5(const void* data, size_t len, unsigned char* out) {
	struct MD5Context ctx;
	md5Init(&ctx);
	md5Update(&ctx, data, len);
	md5Finalize(&ctx);
	memcpy(out, ctx.digest, 16);
}

void oracle_sha1(const void* data, size_t len, unsigned char* out) {
	struct SHA1Context ctx;
	sha1Init(&ctx);
	sha1Update(&ctx, data, len);
	sha1Finalize(out, &ctx);
}

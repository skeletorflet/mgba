/* fileCrc32 stays in C: it walks a VFile with function pointers. crc32/doCrc32 come from the
 * Rust crate when USE_RUST_CRC32 is on. */
#include <mgba-util/crc32.h>
#include <mgba-util/vfs.h>

enum {
	BUFFER_SIZE = 1024
};

uint32_t fileCrc32(struct VFile* vf, size_t endOffset) {
	uint8_t buffer[BUFFER_SIZE];
	size_t blocksize;
	size_t alreadyRead = 0;
	if (vf->seek(vf, 0, SEEK_SET) < 0) {
		return 0;
	}
	uint32_t crc = 0;
	while (alreadyRead < endOffset) {
		size_t toRead = sizeof(buffer);
		if (toRead + alreadyRead > endOffset) {
			toRead = endOffset - alreadyRead;
		}
		blocksize = vf->read(vf, buffer, toRead);
		alreadyRead += blocksize;
		crc = crc32(crc, buffer, blocksize);
		if (blocksize < toRead) {
			return 0;
		}
	}
	return crc;
}

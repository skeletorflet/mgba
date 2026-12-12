/* Test oracle: drives the C util units that util-extra ports.
 *
 * The resampler oracle owns both audio buffers and installs them into the C resampler,
 * because the C struct otherwise keeps borrowed pointers.
 */

#include <mgba-util/audio-buffer.h>
#include <mgba-util/audio-resampler.h>
#include <mgba-util/common.h>
#include <mgba-util/convolve.h>
#include <mgba-util/geometry.h>
#include <mgba-util/interpolator.h>
#include <mgba-util/memory.h>
#include <mgba-util/string.h>
#include <mgba-util/text-codec.h>
#include <mgba-util/vfs.h>

#ifdef USE_ELF
#include <mgba-util/elf-read.h>
#endif

/* ---- audio resampler ---- */

struct OracleResampler {
	struct mAudioResampler resampler;
	struct mAudioBuffer source;
	struct mAudioBuffer destination;
};

void* oracle_resampler_new(int type, unsigned channels, size_t sourceCapacity, size_t destCapacity) {
	struct OracleResampler* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	mAudioBufferInit(&oracle->source, sourceCapacity, channels);
	mAudioBufferInit(&oracle->destination, destCapacity, channels);
	mAudioResamplerInit(&oracle->resampler, (enum mInterpolatorType) type);
	return oracle;
}

void oracle_resampler_free(void* handle) {
	struct OracleResampler* oracle = handle;
	if (!oracle) {
		return;
	}
	mAudioResamplerDeinit(&oracle->resampler);
	mAudioBufferDeinit(&oracle->source);
	mAudioBufferDeinit(&oracle->destination);
	free(oracle);
}

void oracle_resampler_set_rates(void* handle, double sourceRate, double destRate, int consume) {
	struct OracleResampler* oracle = handle;
	mAudioResamplerSetSource(&oracle->resampler, &oracle->source, sourceRate, consume);
	mAudioResamplerSetDestination(&oracle->resampler, &oracle->destination, destRate);
}

size_t oracle_resampler_feed(void* handle, const int16_t* samples, size_t frames) {
	struct OracleResampler* oracle = handle;
	return mAudioBufferWrite(&oracle->source, samples, frames);
}

size_t oracle_resampler_process(void* handle) {
	struct OracleResampler* oracle = handle;
	return mAudioResamplerProcess(&oracle->resampler);
}

size_t oracle_resampler_source_available(void* handle) {
	struct OracleResampler* oracle = handle;
	return mAudioBufferAvailable(&oracle->source);
}

size_t oracle_resampler_dest_available(void* handle) {
	struct OracleResampler* oracle = handle;
	return mAudioBufferAvailable(&oracle->destination);
}

size_t oracle_resampler_dump_source(void* handle, int16_t* out, size_t frames) {
	struct OracleResampler* oracle = handle;
	return mAudioBufferDump(&oracle->source, out, frames, 0);
}

size_t oracle_resampler_dump_dest(void* handle, int16_t* out, size_t frames) {
	struct OracleResampler* oracle = handle;
	return mAudioBufferDump(&oracle->destination, out, frames, 0);
}

double oracle_resampler_timestamp(void* handle) {
	struct OracleResampler* oracle = handle;
	return oracle->resampler.timestamp;
}

/* ---- interpolator ---- */

struct OracleSamples {
	const int16_t* samples;
	size_t count;
};

static int16_t _oracleSampleAt(int index, const void* context) {
	const struct OracleSamples* samples = context;
	if (index < 0 || (size_t) index >= samples->count) {
		return 0;
	}
	return samples->samples[index];
}

int16_t oracle_interpolate(int type, const int16_t* samples, size_t count, double time, double step) {
	struct OracleSamples context = { samples, count };
	struct mInterpolationData data = { _oracleSampleAt, &context };
	if (type == mINTERPOLATOR_SINC) {
		struct mInterpolatorSinc sinc;
		mInterpolatorSincInit(&sinc, 0, 0);
		int16_t value = sinc.d.interpolate(&sinc.d, &data, time, step);
		mInterpolatorSincDeinit(&sinc);
		return value;
	}
	struct mInterpolatorCosine cosine;
	mInterpolatorCosineInit(&cosine, 0);
	int16_t value = cosine.d.interpolate(&cosine.d, &data, time, step);
	mInterpolatorCosineDeinit(&cosine);
	return value;
}

/* ---- convolution ---- */

void oracle_kernel_fill(int rank, const size_t* dims, int mode, int normalize, float* out) {
	struct ConvolutionKernel kernel;
	ConvolutionKernelCreate(&kernel, (size_t) rank, (size_t*) dims);
	if (mode == 0) {
		ConvolutionKernelFillRadial(&kernel, normalize != 0);
	} else {
		ConvolutionKernelFillCircle(&kernel, normalize != 0);
	}
	size_t size = 1;
	int i;
	for (i = 0; i < rank; ++i) {
		size *= dims[i];
	}
	memcpy(out, kernel.kernel, size * sizeof(float));
	ConvolutionKernelDestroy(&kernel);
}

void oracle_convolve_1d(const int32_t* src, int32_t* dst, size_t length, const float* values, size_t klen) {
	struct ConvolutionKernel kernel;
	size_t dims = klen;
	ConvolutionKernelCreate(&kernel, 1, &dims);
	memcpy(kernel.kernel, values, klen * sizeof(float));
	Convolve1DPad0PackedS32(src, dst, length, &kernel);
	ConvolutionKernelDestroy(&kernel);
}

void oracle_convolve_2d_packed(const uint8_t* src, uint8_t* dst, size_t width, size_t height, size_t stride, const float* values, size_t kw, size_t kh) {
	struct ConvolutionKernel kernel;
	size_t dims[2] = { kw, kh };
	ConvolutionKernelCreate(&kernel, 2, dims);
	memcpy(kernel.kernel, values, kw * kh * sizeof(float));
	Convolve2DClampPacked8(src, dst, width, height, stride, &kernel);
	ConvolutionKernelDestroy(&kernel);
}

void oracle_convolve_2d_channels(const uint8_t* src, uint8_t* dst, size_t width, size_t height, size_t stride, size_t channels, const float* values, size_t kw, size_t kh) {
	struct ConvolutionKernel kernel;
	size_t dims[2] = { kw, kh };
	ConvolutionKernelCreate(&kernel, 2, dims);
	memcpy(kernel.kernel, values, kw * kh * sizeof(float));
	Convolve2DClampChannels8(src, dst, width, height, stride, channels, &kernel);
	ConvolutionKernelDestroy(&kernel);
}

/* ---- geometry ---- */

void oracle_rect_union(int* rect, const int* add) {
	struct mRectangle r = { rect[0], rect[1], rect[2], rect[3] };
	struct mRectangle a = { add[0], add[1], add[2], add[3] };
	mRectangleUnion(&r, &a);
	rect[0] = r.x;
	rect[1] = r.y;
	rect[2] = r.width;
	rect[3] = r.height;
}

int oracle_rect_intersection(int* rect, const int* add) {
	struct mRectangle r = { rect[0], rect[1], rect[2], rect[3] };
	struct mRectangle a = { add[0], add[1], add[2], add[3] };
	bool result = mRectangleIntersection(&r, &a);
	if (result) {
		rect[0] = r.x;
		rect[1] = r.y;
		rect[2] = r.width;
		rect[3] = r.height;
	}
	return result;
}

void oracle_rect_center(const int* reference, int* rect) {
	struct mRectangle r = { reference[0], reference[1], reference[2], reference[3] };
	struct mRectangle c = { rect[0], rect[1], rect[2], rect[3] };
	mRectangleCenter(&r, &c);
	rect[0] = c.x;
	rect[1] = c.y;
	rect[2] = c.width;
	rect[3] = c.height;
}

/* ---- memory ---- */

void* oracle_anonymous_memory_map(size_t size) {
	return anonymousMemoryMap(size);
}

void oracle_mapped_memory_free(void* memory, size_t size) {
	mappedMemoryFree(memory, size);
}

/* ---- text codec ---- */

struct OracleCodec {
	struct TextCodec codec;
	struct TextCodecIterator iterator;
	struct VFile* vf;
	int reverse;
};

void* oracle_codec_load(const uint8_t* data, size_t size, int reverse) {
	struct OracleCodec* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->vf = VFileFromConstMemory(data, size);
	if (!oracle->vf) {
		free(oracle);
		return NULL;
	}
	oracle->reverse = reverse;
	if (!TextCodecLoadTBL(&oracle->codec, oracle->vf, reverse != 0)) {
		oracle->vf->close(oracle->vf);
		free(oracle);
		return (void*) (uintptr_t) 1;
	}
	oracle->vf->close(oracle->vf);
	oracle->vf = NULL;
	return oracle;
}

void oracle_codec_free(void* handle) {
	struct OracleCodec* oracle = handle;
	if (!oracle || oracle == (void*) (uintptr_t) 1) {
		return;
	}
	TextCodecDeinit(&oracle->codec);
	free(oracle);
}

void oracle_codec_start(void* handle, int encode) {
	struct OracleCodec* oracle = handle;
	if (encode) {
		TextCodecStartEncode(&oracle->codec, &oracle->iterator);
	} else {
		TextCodecStartDecode(&oracle->codec, &oracle->iterator);
	}
}

ssize_t oracle_codec_advance(void* handle, uint8_t byte, uint8_t* output, size_t outputLength) {
	struct OracleCodec* oracle = handle;
	return TextCodecAdvance(&oracle->iterator, byte, output, outputLength);
}

ssize_t oracle_codec_finish(void* handle, uint8_t* output, size_t outputLength) {
	struct OracleCodec* oracle = handle;
	return TextCodecFinish(&oracle->iterator, output, outputLength);
}

/* ---- text conversions ---- */

/* `gbkToUtf8` itself under-allocates when the UTF-8 output is longer than the GBK
 * input, which makes its heap contents unreliable for exactly those sequences. Keep the
 * same state machine and table, but encode into the caller's buffer with `toUtf8`. */
extern const uint16_t gbkUnicodeTable[];

size_t oracle_gbk_to_utf8(const uint8_t* input, size_t length, uint8_t* output, size_t capacity) {
	size_t written = 0;
	uint8_t gbk1 = 0;
	size_t offset;
	for (offset = 0; offset < length; ++offset) {
		unsigned unichar = 0xFFFD;
		uint8_t byte = input[offset];
		if (!gbk1 && !(byte & 0x80)) {
			unichar = byte;
		} else if (gbk1) {
			uint8_t gbk2 = byte;
			if (gbk2 >= 0x40 && gbk2 != 0xFF) {
				unichar = gbkUnicodeTable[gbk1 * 0xBF + gbk2 - 0x40];
			}
			gbk1 = 0;
		} else if (byte == 0xFF) {
			unichar = 0xFFFD;
		} else if (byte == 0x80) {
			unichar = 0x20AC;
		} else {
			gbk1 = byte - 0x81;
			continue;
		}

		char buffer[4];
		size_t size = toUtf8(unichar, buffer);
		if (written + size > capacity) {
			return (size_t) -1;
		}
		memcpy(output + written, buffer, size);
		written += size;
	}
	return written;
}

uint32_t oracle_utf8_char(const uint8_t* input, size_t length, size_t* consumed) {
	const char* cursor = (const char*) input;
	size_t remaining = length;
	uint32_t value = utf8Char(&cursor, &remaining);
	*consumed = length - remaining;
	return value;
}

uint32_t oracle_utf16_char(const uint16_t* input, size_t units, size_t* consumedBytes) {
	const uint16_t* cursor = input;
	size_t remaining = units * 2;
	uint32_t value = utf16Char(&cursor, &remaining);
	*consumedBytes = units * 2 - remaining;
	return value;
}

size_t oracle_to_utf8(uint32_t unichar, uint8_t* output) {
	char buffer[4];
	size_t size = toUtf8(unichar, buffer);
	memcpy(output, buffer, size);
	return size;
}

size_t oracle_to_utf16(uint32_t unichar, uint16_t* output) {
	uint16_t buffer[2];
	size_t size = toUtf16(unichar, buffer);
	memcpy(output, buffer, size * sizeof(uint16_t));
	return size;
}

/* ---- ELF (only with libelf) ---- */

#ifdef USE_ELF
struct OracleElf {
	struct ELF* elf;
	struct VFile* vf;
};

void* oracle_elf_open(const void* data, size_t size) {
	struct OracleElf* oracle = calloc(1, sizeof(*oracle));
	if (!oracle) {
		return NULL;
	}
	oracle->vf = VFileFromConstMemory(data, size);
	if (!oracle->vf) {
		free(oracle);
		return NULL;
	}
	oracle->elf = ELFOpen(oracle->vf);
	if (!oracle->elf) {
		oracle->vf->close(oracle->vf);
		free(oracle);
		return (void*) (uintptr_t) 1;
	}
	return oracle;
}

void oracle_elf_free(void* handle) {
	struct OracleElf* oracle = handle;
	if (!oracle || oracle == (void*) (uintptr_t) 1) {
		return;
	}
	ELFClose(oracle->elf);
	oracle->vf->close(oracle->vf);
	free(oracle);
}

uint16_t oracle_elf_machine(void* handle) {
	return ELFMachine(((struct OracleElf*) handle)->elf);
}

uint32_t oracle_elf_entry(void* handle) {
	return ELFEntry(((struct OracleElf*) handle)->elf);
}

size_t oracle_elf_program_headers(void* handle, uint32_t* out, size_t capacity) {
	struct OracleElf* oracle = handle;
	struct ELFProgramHeaders headers;
	ELFProgramHeadersInit(&headers, 0);
	ELFGetProgramHeaders(oracle->elf, &headers);
	size_t total = ELFProgramHeadersSize(&headers);
	size_t count = total > capacity ? capacity : total;
	size_t i;
	for (i = 0; i < count; ++i) {
		Elf32_Phdr* header = ELFProgramHeadersGetPointer(&headers, i);
		out[i * 8 + 0] = header->p_type;
		out[i * 8 + 1] = header->p_offset;
		out[i * 8 + 2] = header->p_vaddr;
		out[i * 8 + 3] = header->p_paddr;
		out[i * 8 + 4] = header->p_filesz;
		out[i * 8 + 5] = header->p_memsz;
		out[i * 8 + 6] = header->p_flags;
		out[i * 8 + 7] = header->p_align;
	}
	ELFProgramHeadersDeinit(&headers);
	return count;
}

size_t oracle_elf_section_headers(void* handle, uint32_t* out, size_t capacity) {
	struct OracleElf* oracle = handle;
	struct ELFSectionHeaders headers;
	ELFSectionHeadersInit(&headers, 0);
	ELFGetSectionHeaders(oracle->elf, &headers);
	size_t total = ELFSectionHeadersSize(&headers);
	size_t count = total > capacity ? capacity : total;
	size_t i;
	for (i = 0; i < count; ++i) {
		Elf32_Shdr* header = ELFSectionHeadersGetPointer(&headers, i);
		out[i * 10 + 0] = header->sh_name;
		out[i * 10 + 1] = header->sh_type;
		out[i * 10 + 2] = header->sh_flags;
		out[i * 10 + 3] = header->sh_addr;
		out[i * 10 + 4] = header->sh_offset;
		out[i * 10 + 5] = header->sh_size;
		out[i * 10 + 6] = header->sh_link;
		out[i * 10 + 7] = header->sh_info;
		out[i * 10 + 8] = header->sh_addralign;
		out[i * 10 + 9] = header->sh_entsize;
	}
	ELFSectionHeadersDeinit(&headers);
	return count;
}

size_t oracle_elf_total_section_headers(void* handle) {
	struct OracleElf* oracle = handle;
	struct ELFSectionHeaders headers;
	ELFSectionHeadersInit(&headers, 0);
	ELFGetSectionHeaders(oracle->elf, &headers);
	size_t total = ELFSectionHeadersSize(&headers);
	ELFSectionHeadersDeinit(&headers);
	return total;
}

size_t oracle_elf_find_section(void* handle, const char* name) {
	return ELFFindSection(((struct OracleElf*) handle)->elf, name);
}

int oracle_elf_get_string(void* handle, size_t section, size_t string, char* out, size_t capacity) {
	const char* value = ELFGetString(((struct OracleElf*) handle)->elf, section, string);
	if (!value) {
		return -1;
	}
	size_t length = strlen(value);
	if (length + 1 > capacity) {
		return -2;
	}
	memcpy(out, value, length + 1);
	return (int) length;
}
#endif

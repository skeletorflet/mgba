/* Minimal libavformat stand-in for compiling `src/gba/cart/ereader.c` with `USE_FFMPEG`.
 *
 * The e-Reader scanner uses exactly one FFmpeg symbol, `FFmpegScale`, which the test oracle
 * implements itself. `feature/ffmpeg/ffmpeg-common.h` still includes libavformat and needs the
 * pixel-format enumeration to compile, so this header supplies only that.
 */
#ifndef MGBA_TEST_FAKE_AVFORMAT_H
#define MGBA_TEST_FAKE_AVFORMAT_H

#define AV_VERSION_INT(a, b, c) (((a) << 16) | ((b) << 8) | (c))

enum AVPixelFormat {
	AV_PIX_FMT_NONE = -1,
	AV_PIX_FMT_0RGB,
	AV_PIX_FMT_0BGR,
	AV_PIX_FMT_RGB0,
	AV_PIX_FMT_BGR0,
	AV_PIX_FMT_ARGB,
	AV_PIX_FMT_ABGR,
	AV_PIX_FMT_RGBA,
	AV_PIX_FMT_BGRA,
	AV_PIX_FMT_RGB555,
	AV_PIX_FMT_BGR555,
	AV_PIX_FMT_RGB565,
	AV_PIX_FMT_BGR565,
	AV_PIX_FMT_RGB24,
	AV_PIX_FMT_BGR24,
	AV_PIX_FMT_GRAY8,
};

#endif

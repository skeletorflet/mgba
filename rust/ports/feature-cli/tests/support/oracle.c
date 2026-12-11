// C oracle for the command line parser and updater differential tests.
//
// The oracle exposes the original `commandline.c` and `updater.c` through flat C functions
// that serialize their observations as text. The Rust tests build the same text from the port
// and compare it, plus the `mArgumentsParse` return value and the diagnostics getopt prints.

#include <mgba/core/config.h>
#include <mgba/feature/commandline.h>
#include <mgba/feature/updater.h>
#include <mgba-util/configuration.h>
#include <mgba-util/string.h>
#include <mgba-util/table.h>
#include <mgba-util/vfs.h>
#include <mgba-util/vector.h>

#include <io.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

// getopt_long globals live in commandline.c through the mingw header it includes. The
// `optreset` macro expands to `__mingw_optreset` there, so that is the symbol to reset.
extern int optind;
extern int __mingw_optreset;
extern int opterr;
extern char** __argv;

// Defined in the C original by version.c, configured by build.rs.
extern const char* const projectVersion;
extern const char* const gitCommit;

// updater.c is compiled with mCoreConfigSave/mCoreConfigDirectory renamed to these.
bool oracle_update_save_noop(const struct mCoreConfig* config);
void oracle_config_directory(char* out, size_t outLength);

static char g_directory[PATH_MAX] = "C:/oracle";

void oracle_update_save_noop(const struct mCoreConfig* config) {
	(void) config;
}

void oracle_config_directory(char* out, size_t outLength) {
	strlcpy(out, g_directory, outLength);
}

void oracle_set_directory(const char* directory) {
	strlcpy(g_directory, directory, sizeof(g_directory));
}

static void append(char* out, size_t outSize, size_t* used, const char* fmt, ...) {
	if (*used + 1 >= outSize) {
		return;
	}
	va_list args;
	va_start(args, fmt);
	int written = vsnprintf(out + *used, outSize - *used, fmt, args);
	va_end(args);
	if (written < 0) {
		return;
	}
	if ((size_t) written >= outSize - *used) {
		*used = outSize - 1;
	} else {
		*used += (size_t) written;
	}
}

static void terminate(char* out, size_t outSize, size_t used) {
	if (outSize) {
		out[used < outSize ? used : outSize - 1] = '\0';
	}
}

static void appendHexString(char* out, size_t outSize, size_t* used, const char* value) {
	if (!value) {
		append(out, outSize, used, "-");
		return;
	}
	for (const unsigned char* c = (const unsigned char*) value; *c; ++c) {
		append(out, outSize, used, "%02x", *c);
	}
}

struct kv {
	char* key;
	char* value;
	bool hasValue;
};

struct kvList {
	struct kv* items;
	size_t count;
	size_t capacity;
};

static void kvAdd(struct kvList* list, const char* key, const char* value, bool hasValue) {
	if (list->count == list->capacity) {
		size_t capacity = list->capacity ? list->capacity * 2 : 16;
		list->items = realloc(list->items, capacity * sizeof(*list->items));
		list->capacity = capacity;
	}
	list->items[list->count].key = strdup(key);
	list->items[list->count].value = value ? strdup(value) : NULL;
	list->items[list->count].hasValue = hasValue;
	++list->count;
}

static void kvTableHandler(const char* key, void* value, void* user) {
	struct kvList* list = user;
	if (value) {
		kvAdd(list, key, value, true);
	} else {
		kvAdd(list, key, NULL, false);
	}
}

static int kvCompare(const void* a, const void* b) {
	const struct kv* left = a;
	const struct kv* right = b;
	return strcmp(left->key, right->key);
}

static void kvDump(struct kvList* list, const char* label, char* out, size_t outSize, size_t* used) {
	if (list->count > 1) {
		qsort(list->items, list->count, sizeof(*list->items), kvCompare);
	}
	for (size_t i = 0; i < list->count; ++i) {
		append(out, outSize, used, "%s\t", label);
		appendHexString(out, outSize, used, list->items[i].key);
		append(out, outSize, used, "\t");
		if (list->items[i].hasValue) {
			appendHexString(out, outSize, used, list->items[i].value);
		} else {
			append(out, outSize, used, "-");
		}
		append(out, outSize, used, "\n");
	}
}

static void kvFree(struct kvList* list) {
	for (size_t i = 0; i < list->count; ++i) {
		free(list->items[i].key);
		free(list->items[i].value);
	}
	free(list->items);
}

static void dumpTable(const struct Table* table, const char* label, char* out, size_t outSize, size_t* used) {
	struct kvList list = {0};
	HashTableEnumerate(table, kvTableHandler, &list);
	kvDump(&list, label, out, outSize, used);
	kvFree(&list);
}

// --- stdout/stderr capture -------------------------------------------------------------------

static FILE* g_capture;
static int g_captureSaved = -1;

static void captureBegin(int fd) {
	fflush(stdout);
	fflush(stderr);
	g_capture = tmpfile();
	g_captureSaved = _dup(fd);
	_dup2(_fileno(g_capture), fd);
}

static void captureEnd(int fd, char* out, size_t outSize) {
	fflush(stdout);
	fflush(stderr);
	_dup2(g_captureSaved, fd);
	_close(g_captureSaved);
	g_captureSaved = -1;

	fseek(g_capture, 0, SEEK_END);
	long length = ftell(g_capture);
	fseek(g_capture, 0, SEEK_SET);
	char* raw = malloc((size_t) length + 1);
	size_t got = fread(raw, 1, (size_t) length, g_capture);
	raw[got] = '\0';
	fclose(g_capture);
	g_capture = NULL;

	// getopt prefixes each diagnostic with `__progname`, which is `__argv[0]`. The port has no
	// such global, so the prefix is stripped here and only the message is compared.
	size_t used = 0;
	const char* program = __argv[0];
	size_t programLength = strlen(program);
	const char* line = raw;
	while (*line) {
		const char* newline = strchr(line, '\n');
		size_t lineLength = newline ? (size_t) (newline - line) + 1 : strlen(line);
		size_t skip = 0;
		if (lineLength > programLength + 2
		    && strncmp(line, program, programLength) == 0
		    && line[programLength] == ':'
		    && line[programLength + 1] == ' ') {
			skip = programLength + 2;
		}
		append(out, outSize, &used, "%.*s", (int) (lineLength - skip), line + skip);
		line += lineLength;
	}
	terminate(out, outSize, used);
	free(raw);
}

// --- subparsers ------------------------------------------------------------------------------

struct testOpts {
	char value[256];
	bool flag;
	char extras[1024];
	size_t extrasLength;
};

static bool _testParse(struct mSubParser* parser, int option, const char* arg) {
	struct testOpts* opts = parser->opts;
	switch (option) {
	case 'x':
		if (arg) {
			strlcpy(opts->value, arg, sizeof(opts->value));
		}
		return true;
	case 'y':
		opts->flag = true;
		return true;
	default:
		return false;
	}
}

static bool _testParseLong(struct mSubParser* parser, const char* option, const char* arg) {
	struct testOpts* opts = parser->opts;
	if (strcmp(option, "longonly") == 0) {
		if (arg) {
			strlcpy(opts->value, arg, sizeof(opts->value));
		}
		return true;
	}
	return false;
}

static void _testApply(struct mSubParser* parser, struct mCoreConfig* config) {
	struct testOpts* opts = parser->opts;
	mCoreConfigSetOverrideValue(config, "test.value", opts->value);
	if (opts->flag) {
		mCoreConfigSetOverrideValue(config, "test.flag", "1");
	}
}

static bool _testHandleExtraArg(struct mSubParser* parser, const char* arg) {
	struct testOpts* opts = parser->opts;
	if (arg[0] != '@') {
		return false;
	}
	size_t length = strlen(arg);
	if (opts->extrasLength + length + 2 >= sizeof(opts->extras)) {
		return true;
	}
	if (opts->extrasLength) {
		opts->extras[opts->extrasLength++] = '\n';
	}
	memcpy(opts->extras + opts->extrasLength, arg, length);
	opts->extrasLength += length;
	opts->extras[opts->extrasLength] = '\0';
	return true;
}

static const struct mOption _testLongOptions[] = {
	{ "extra", true, 'x' },
	{ "longonly", true, '\0' },
	{ "flag", false, 'y' },
	{ 0, 0, 0 }
};

static int setupSubparsers(struct mSubParser* parsers, struct mGraphicsOpts* graphics, struct testOpts* test, int mode) {
	memset(parsers, 0, 2 * sizeof(*parsers));
	memset(graphics, 0, sizeof(*graphics));
	memset(test, 0, sizeof(*test));
	int count = 0;
	if (mode >= 1) {
		mSubParserGraphicsInit(&parsers[count], graphics);
		++count;
	}
	if (mode >= 2) {
		parsers[count].usage = "Test options:\n  -x, --extra FILE          Test value\n  --longonly FILE           Long-only value\n  -y, --flag                Test flag";
		parsers[count].parse = _testParse;
		parsers[count].parseLong = _testParseLong;
		parsers[count].apply = _testApply;
		parsers[count].handleExtraArg = _testHandleExtraArg;
		parsers[count].extraOptions = "x:yW;";
		parsers[count].longOptions = _testLongOptions;
		parsers[count].opts = test;
		++count;
	}
	return count;
}

static void dumpArguments(const struct mArguments* args, const struct mGraphicsOpts* graphics, const struct testOpts* test, int mode, char* out, size_t outSize, size_t* used) {
	append(out, outSize, used, "fname=");
	appendHexString(out, outSize, used, args->fname);
	append(out, outSize, used, "\n");
	append(out, outSize, used, "patch=");
	appendHexString(out, outSize, used, args->patch);
	append(out, outSize, used, "\n");
	append(out, outSize, used, "cheatsFile=");
	appendHexString(out, outSize, used, args->cheatsFile);
	append(out, outSize, used, "\n");
	append(out, outSize, used, "savestate=");
	appendHexString(out, outSize, used, args->savestate);
	append(out, outSize, used, "\n");
	append(out, outSize, used, "bios=");
	appendHexString(out, outSize, used, args->bios);
	append(out, outSize, used, "\n");
	append(out, outSize, used, "logLevel=%d\n", args->logLevel);
	append(out, outSize, used, "frameskip=%d\n", args->frameskip);
	append(out, outSize, used, "debugAtStart=%d\n", args->debugAtStart);
	append(out, outSize, used, "debugCli=%d\n", args->debugCli);
	append(out, outSize, used, "debugGdb=%d\n", args->debugGdb);
	append(out, outSize, used, "showHelp=%d\n", args->showHelp);
	append(out, outSize, used, "showVersion=%d\n", args->showVersion);
	dumpTable(&args->configOverrides, "override", out, outSize, used);
	if (mode >= 1) {
		append(out, outSize, used, "graphics\tmultiplier=%d\tfullscreen=%d\n", graphics->multiplier, graphics->fullscreen);
	}
	if (mode >= 2) {
		append(out, outSize, used, "test\tvalue=");
		appendHexString(out, outSize, used, test->value);
		append(out, outSize, used, "\tflag=%d\textras=", test->flag);
		appendHexString(out, outSize, used, test->extras);
		append(out, outSize, used, "\n");
	}
}

int oracle_args_parse(int argc, char** argv, int mode, char* out, size_t outSize, char* diagnostics, size_t diagnosticsSize) {
	struct mArguments args;
	struct mGraphicsOpts graphics;
	struct testOpts test;
	struct mSubParser parsers[2];
	int count = setupSubparsers(parsers, &graphics, &test, mode);

	optind = 1;
	__mingw_optreset = 1;
	opterr = 1;

	captureBegin(2);
	bool ok = mArgumentsParse(&args, argc, argv, parsers, count);
	captureEnd(2, diagnostics, diagnosticsSize);

	size_t used = 0;
	dumpArguments(&args, &graphics, &test, mode, out, outSize, &used);
	if (ok) {
		struct mCoreConfig config;
		mCoreConfigInit(&config, NULL);
		mArgumentsApply(&args, parsers, count, &config);
		dumpTable(&config.overridesTable.root, "config", out, outSize, &used);
		mCoreConfigDeinit(&config);
	}
	terminate(out, outSize, used);
	mArgumentsDeinit(&args);
	return ok;
}

void oracle_usage(const char* arg0, const char* prologue, const char* epilogue, int mode, char* out, size_t outSize) {
	struct mGraphicsOpts graphics;
	struct testOpts test;
	struct mSubParser parsers[2];
	int count = setupSubparsers(parsers, &graphics, &test, mode);

	captureBegin(1);
	usage(arg0, prologue, epilogue, parsers, count);
	captureEnd(1, out, outSize);
}

void oracle_version(const char* arg0, char* out, size_t outSize) {
	captureBegin(1);
	version(arg0);
	captureEnd(1, out, outSize);
}

// --- updater ---------------------------------------------------------------------------------

void* oracle_updater_new(const char* manifest) {
	struct mUpdaterContext* context = calloc(1, sizeof(*context));
	if (!mUpdaterInit(context, manifest)) {
		free(context);
		return NULL;
	}
	return context;
}

void oracle_updater_free(void* handle) {
	struct mUpdaterContext* context = handle;
	if (!context) {
		return;
	}
	mUpdaterDeinit(context);
	free(context);
}

static int stringCompare(const void* a, const void* b) {
	const char* const* left = a;
	const char* const* right = b;
	return strcmp(*left, *right);
}

void oracle_updater_platforms(void* handle, char* out, size_t outSize) {
	struct mUpdaterContext* context = handle;
	struct StringList platforms;
	StringListInit(&platforms, 0);
	mUpdaterGetPlatforms(context, &platforms);

	size_t count = StringListSize(&platforms);
	char** items = malloc(count ? count * sizeof(*items) : 1);
	for (size_t i = 0; i < count; ++i) {
		items[i] = *StringListGetPointer(&platforms, i);
	}
	qsort(items, count, sizeof(*items), stringCompare);

	size_t used = 0;
	for (size_t i = 0; i < count; ++i) {
		append(out, outSize, &used, "%s\n", items[i]);
	}
	terminate(out, outSize, used);
	free(items);
	StringListDeinit(&platforms);
}

static void dumpUpdate(const char* label, const struct mUpdate* update, char* out, size_t outSize, size_t* used) {
	append(out, outSize, used, "%s\t", label);
	appendHexString(out, outSize, used, update->path);
	append(out, outSize, used, "\t%llu\t%d\t", (unsigned long long) update->size, update->rev);
	appendHexString(out, outSize, used, update->version);
	append(out, outSize, used, "\t");
	appendHexString(out, outSize, used, update->commit);
	append(out, outSize, used, "\t");
	appendHexString(out, outSize, used, update->sha256);
	append(out, outSize, used, "\n");
}

struct updateList {
	char* channel;
	const struct mUpdate* update;
};

struct updateListBuilder {
	struct updateList* items;
	size_t count;
	size_t capacity;
};

static void collectUpdate(const char* key, void* value, void* user) {
	struct updateListBuilder* builder = user;
	if (builder->count == builder->capacity) {
		size_t capacity = builder->capacity ? builder->capacity * 2 : 8;
		builder->items = realloc(builder->items, capacity * sizeof(*builder->items));
		builder->capacity = capacity;
	}
	builder->items[builder->count].channel = strdup(key);
	builder->items[builder->count].update = value;
	++builder->count;
}

static int updateCompare(const void* a, const void* b) {
	const struct updateList* left = a;
	const struct updateList* right = b;
	return strcmp(left->channel, right->channel);
}

void oracle_updater_updates(void* handle, const char* platform, char* out, size_t outSize) {
	struct mUpdaterContext* context = handle;
	struct Table updates;
	HashTableInit(&updates, 4, free);
	mUpdaterGetUpdates(context, platform, &updates);

	struct updateListBuilder builder = {0};
	HashTableEnumerate(&updates, collectUpdate, &builder);
	if (builder.count > 1) {
		qsort(builder.items, builder.count, sizeof(*builder.items), updateCompare);
	}

	size_t used = 0;
	for (size_t i = 0; i < builder.count; ++i) {
		dumpUpdate(builder.items[i].channel, builder.items[i].update, out, outSize, &used);
		free(builder.items[i].channel);
	}
	free(builder.items);
	terminate(out, outSize, used);
	HashTableDeinit(&updates);
}

void oracle_updater_update_for_channel(void* handle, const char* platform, const char* channel, char* out, size_t outSize) {
	struct mUpdaterContext* context = handle;
	struct mUpdate update;
	memset(&update, 0, sizeof(update));
	mUpdaterGetUpdateForChannel(context, platform, channel, &update);
	size_t used = 0;
	dumpUpdate("update", &update, out, outSize, &used);
	terminate(out, outSize, used);
}

void oracle_updater_bucket(void* handle, char* out, size_t outSize) {
	struct mUpdaterContext* context = handle;
	size_t used = 0;
	appendHexString(out, outSize, &used, mUpdaterGetBucket(context));
	terminate(out, outSize, used);
}

void oracle_update_record_load(const char* prefix, const char* path, unsigned long long size, int rev, const char* version, const char* commit, const char* sha256, char* out, size_t outSize) {
	struct mUpdate update = {
		.path = path,
		.size = (size_t) size,
		.rev = rev,
		.version = version,
		.commit = commit,
		.sha256 = sha256,
	};
	struct mCoreConfig config;
	mCoreConfigInit(&config, NULL);
	mUpdateRecord(&config, prefix, &update);

	size_t used = 0;
	dumpTable(&config.configTable.root, "config", out, outSize, &used);

	struct mUpdate loaded;
	bool ok = mUpdateLoad(&config, prefix, &loaded);
	append(out, outSize, &used, "loaded=%d\n", ok);
	if (ok) {
		dumpUpdate("load", &loaded, out, outSize, &used);
	}
	terminate(out, outSize, used);
	mCoreConfigDeinit(&config);
}

void oracle_update_register(const char* arg0, const char* updatePath, char* out, size_t outSize) {
	struct mCoreConfig config;
	mCoreConfigInit(&config, NULL);
	mUpdateRegister(&config, arg0, updatePath);

	size_t used = 0;
	dumpTable(&config.configTable.root, "config", out, outSize, &used);
	append(out, outSize, &used, "root=");
	appendHexString(out, outSize, &used, mUpdateGetRoot(&config));
	append(out, outSize, &used, "\ncommand=");
	appendHexString(out, outSize, &used, mUpdateGetCommand(&config));
	append(out, outSize, &used, "\nextension=");
	appendHexString(out, outSize, &used, mUpdateGetArchiveExtension(&config));
	append(out, outSize, &used, "\n");

	char archive[PATH_MAX];
	if (mUpdateGetArchivePath(&config, archive, sizeof(archive))) {
		append(out, outSize, &used, "archive=");
		appendHexString(out, outSize, &used, archive);
		append(out, outSize, &used, "\n");
	} else {
		append(out, outSize, &used, "archive=-\n");
	}

	mUpdateDeregister(&config);
	dumpTable(&config.configTable.root, "deregistered", out, outSize, &used);
	terminate(out, outSize, used);
	mCoreConfigDeinit(&config);
}

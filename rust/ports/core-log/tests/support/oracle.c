/* Test oracle for the Rust port of src/core/log.c.
 *
 * The oracle drives the C implementation directly: the category registry, mLogFilter,
 * mStandardLogger writing to a VFileMemChunk, and the mCoreConfig-backed load/save
 * helpers. Integration tests compare every getter against the Rust port.
 */
#include <mgba/core/log.h>
#include <mgba/core/config.h>
#include <mgba-util/vfs.h>

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

struct OracleLogger {
	struct mStandardLogger logger;
	struct VFile* chunk;
};

/* Category registry */

int oracle_log_generate_category(const char* name, const char* id) {
	return mLogGenerateCategory(name, id);
}

const char* oracle_log_category_name(int category) {
	return mLogCategoryName(category);
}

const char* oracle_log_category_id(int category) {
	return mLogCategoryId(category);
}

int oracle_log_category_by_id(const char* id) {
	return mLogCategoryById(id);
}

/* Logging contexts */

void oracle_log_set_default(void* handle) {
	mLogSetDefaultLogger(&((struct OracleLogger*) handle)->logger.d);
}

void oracle_log_clear_default(void) {
	mLogSetDefaultLogger(NULL);
}

void oracle_log_set_thread(void* handle) {
	mLogSetThreadLogger(&((struct OracleLogger*) handle)->logger.d);
}

void oracle_log_clear_thread(void) {
	mLogSetThreadLogger(NULL);
}

int oracle_log_thread_logger_set(void) {
	return mLogGetThreadLogger() != NULL;
}

int oracle_log_context_set(void) {
	return mLogGetContext() != NULL;
}

void oracle_log_text(int category, int level, const char* text) {
	mLog(category, (enum mLogLevel) level, "%s", text);
}

void oracle_log_int(int category, int level, int value) {
	mLog(category, (enum mLogLevel) level, "%i", value);
}

void oracle_log_int_text(int category, int level, int value, const char* text) {
	mLog(category, (enum mLogLevel) level, "%i|%s", value, text);
}

void oracle_log_explicit_text(void* handle, int category, int level, const char* text) {
	mLogExplicit(&((struct OracleLogger*) handle)->logger.d, category,
	             (enum mLogLevel) level, "%s", text);
}

void oracle_log_explicit_int(void* handle, int category, int level, int value) {
	mLogExplicit(&((struct OracleLogger*) handle)->logger.d, category,
	             (enum mLogLevel) level, "%i", value);
}

/* mLogFilter */

void* oracle_filter_new(void) {
	struct mLogFilter* filter = malloc(sizeof(*filter));
	mLogFilterInit(filter);
	/* mLogFilterInit leaves defaultLevels uninitialized; the port starts at zero. */
	filter->defaultLevels = 0;
	return filter;
}

void oracle_filter_free(void* handle) {
	struct mLogFilter* filter = handle;
	if (!filter) {
		return;
	}
	mLogFilterDeinit(filter);
	free(filter);
}

int oracle_filter_default_levels(const void* handle) {
	return ((const struct mLogFilter*) handle)->defaultLevels;
}

void oracle_filter_set_default_levels(void* handle, int levels) {
	((struct mLogFilter*) handle)->defaultLevels = levels;
}

void oracle_filter_set(void* handle, const char* category, int levels) {
	mLogFilterSet(handle, category, levels);
}

void oracle_filter_reset(void* handle, const char* category) {
	mLogFilterReset(handle, category);
}

int oracle_filter_levels(const void* handle, int category) {
	return mLogFilterLevels(handle, category);
}

int oracle_filter_test(const void* handle, int category, int level) {
	return mLogFilterTest(handle, category, (enum mLogLevel) level);
}

void oracle_filter_load(void* handle, const void* config) {
	mLogFilterLoad(handle, config);
}

void oracle_filter_save(const void* handle, void* config) {
	mLogFilterSave(handle, config);
}

/* mCoreConfig */

void* oracle_config_new(void) {
	struct mCoreConfig* config = malloc(sizeof(*config));
	mCoreConfigInit(config, NULL);
	return config;
}

void oracle_config_free(void* handle) {
	struct mCoreConfig* config = handle;
	if (!config) {
		return;
	}
	mCoreConfigDeinit(config);
	free(config);
}

void oracle_config_set(void* handle, const char* key, const char* value) {
	mCoreConfigSetValue(handle, key, value);
}

void oracle_config_set_default(void* handle, const char* key, const char* value) {
	mCoreConfigSetDefaultValue(handle, key, value);
}

void oracle_config_set_override(void* handle, const char* key, const char* value) {
	mCoreConfigSetOverrideValue(handle, key, value);
}

const char* oracle_config_get(const void* handle, const char* key) {
	return mCoreConfigGetValue(handle, key);
}

int oracle_config_get_int(const void* handle, const char* key, int* out) {
	return mCoreConfigGetIntValue(handle, key, out);
}

int oracle_config_get_bool(const void* handle, const char* key, int* out) {
	bool value = false;
	int success = mCoreConfigGetBoolValue(handle, key, &value);
	*out = value;
	return success;
}

/* mStandardLogger */

void* oracle_stdlog_new(void) {
	struct OracleLogger* logger = malloc(sizeof(*logger));
	memset(logger, 0, sizeof(*logger));
	mStandardLoggerInit(&logger->logger);
	/* mLogFilterInit leaves defaultLevels uninitialized; the port starts at zero. */
	logger->logger.d.filter->defaultLevels = 0;
	logger->chunk = VFileMemChunk(NULL, 0);
	logger->logger.logFile = logger->chunk;
	return logger;
}

void oracle_stdlog_free(void* handle) {
	struct OracleLogger* logger = handle;
	if (!logger) {
		return;
	}
	mStandardLoggerDeinit(&logger->logger);
	if (logger->chunk) {
		logger->chunk->close(logger->chunk);
	}
	free(logger);
}

void oracle_stdlog_configure(void* handle, const void* config) {
	struct OracleLogger* logger = handle;
	mStandardLoggerConfig(&logger->logger, (struct mCoreConfig*) config);
}

void* oracle_stdlog_filter(void* handle) {
	return ((struct OracleLogger*) handle)->logger.d.filter;
}

int oracle_stdlog_log_to_stdout(const void* handle) {
	return ((const struct OracleLogger*) handle)->logger.logToStdout;
}

const void* oracle_stdlog_bytes(const void* handle, size_t* size) {
	const struct OracleLogger* logger = handle;
	ssize_t length = logger->chunk->size(logger->chunk);
	if (length <= 0) {
		*size = 0;
		return NULL;
	}
	*size = (size_t) length;
	return logger->chunk->map(logger->chunk, (size_t) length, MAP_READ);
}

void oracle_stdlog_clear(void* handle) {
	struct OracleLogger* logger = handle;
	logger->chunk->truncate(logger->chunk, 0);
	logger->chunk->seek(logger->chunk, 0, SEEK_SET);
}

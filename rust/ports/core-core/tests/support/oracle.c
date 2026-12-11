/* Test oracle for the Rust port of src/core/core.c.
 *
 * The C file is compiled with M_CORE_GBA and M_CORE_GB, so the dispatch table has the real two
 * entries. The cores themselves are not linked: this file supplies the four symbols the filter
 * table needs (GBAIsROM/GBACoreCreate/GBIsROM/GBCoreCreate) with content-based markers, plus an
 * instrumented "fake core" that records what the helpers do to it.
 */

#include <mgba/core/cheats.h>
#include <mgba/core/core.h>
#include <mgba/core/serialize.h>
#include <mgba/gba/core.h>
#include <mgba/gba/interface.h>
#include <mgba/gb/core.h>
#include <mgba/gb/interface.h>
#include <mgba-util/configuration.h>
#include <mgba-util/vfs.h>

#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

struct OracleConfigResult {
    size_t audioBuffers;
    uint32_t fpsTargetBits;
    int32_t logLevel;
    int32_t width;
    int32_t loadConfigCalled;
    uint32_t loadConfigSampleRate;
    size_t audioBufferSet;
    char bios[64];
    char cheatAutosave[32];
    char cheatAutoload[32];
    char savePlayerId[32];
};

struct OracleCore {
    struct mCore core;
    enum mPlatform platform;
    uint8_t memory[0x100];
    struct mCoreMemoryBlock blocks[3];
    struct mCoreRegisterInfo registers[2];
    const char* registerAliases[3];

    int32_t frequency;
    int32_t frameCycles;

    size_t audioBufferSet;
    bool loadConfigCalled;
    unsigned loadConfigSampleRate;

    uint8_t loadedBytes[64];
    uint32_t loadedSize;
    int loadedKind;
    bool loadRomResult;
    bool unloaded;

    uint8_t state[64];
    uint32_t stateSize;
    bool loadStateResult;
    bool extraSaved;
    bool extraLoaded;
};

static int _copyString(const char* value, char* out, int capacity) {
    if (!value) {
        if (out && capacity) {
            out[0] = '\0';
        }
        return -1;
    }
    size_t length = strlen(value);
    if (out && capacity) {
        size_t n = length < (size_t) (capacity - 1) ? length : (size_t) (capacity - 1);
        memcpy(out, value, n);
        out[n] = '\0';
    }
    return (int) length;
}

static void _setBlock(struct mCoreMemoryBlock* block, size_t id, const char* internalName,
    const char* shortName, const char* longName, uint32_t start, uint32_t size, uint32_t flags) {
    block->id = id;
    block->internalName = internalName;
    block->shortName = shortName;
    block->longName = longName;
    block->start = start;
    block->end = start + size;
    block->size = size;
    block->flags = flags;
    block->maxSegment = 0;
    block->segmentStart = 0;
}

static void _setRegister(struct mCoreRegisterInfo* info, const char* name, const char** aliases,
    unsigned width, uint32_t mask, enum mCoreRegisterType type) {
    info->name = name;
    info->aliases = aliases;
    info->width = width;
    info->mask = mask;
    info->type = type;
}

static bool _readsMagic(struct VFile* vf, const char* magic, size_t length) {
    if (!vf) {
        return false;
    }
    char buffer[4] = { 0 };
    vf->seek(vf, 0, SEEK_SET);
    if (vf->read(vf, buffer, length) != (ssize_t) length) {
        return false;
    }
    return memcmp(buffer, magic, length) == 0;
}

static bool _oracleIsRom(struct VFile* vf) {
    return _readsMagic(vf, "GBA", 3) || _readsMagic(vf, "GB!", 3);
}

static void _readAll(struct VFile* vf, struct OracleCore* o) {
    vf->seek(vf, 0, SEEK_SET);
    ssize_t read = vf->read(vf, o->loadedBytes, sizeof(o->loadedBytes));
    o->loadedSize = read > 0 ? (uint32_t) read : 0;
}

static enum mPlatform _oraclePlatform(const struct mCore* core) {
    return ((const struct OracleCore*) core)->platform;
}

static void _oracleSetAudioBufferSize(struct mCore* core, size_t samples) {
    ((struct OracleCore*) core)->audioBufferSet = samples;
}

static void _oracleLoadConfig(struct mCore* core, const struct mCoreConfig* config) {
    struct OracleCore* o = (struct OracleCore*) core;
    unsigned rate = 0;
    mCoreConfigGetUIntValue(config, "sampleRate", &rate);
    o->loadConfigCalled = true;
    o->loadConfigSampleRate = rate;
}

static bool _oracleLoadROM(struct mCore* core, struct VFile* vf) {
    struct OracleCore* o = (struct OracleCore*) core;
    o->loadedKind = 1;
    _readAll(vf, o);
    if (o->loadRomResult) {
        vf->close(vf);
        return true;
    }
    return false;
}

static bool _oracleLoadSave(struct mCore* core, struct VFile* vf) {
    struct OracleCore* o = (struct OracleCore*) core;
    o->loadedKind = 2;
    vf->close(vf);
    return true;
}

static bool _oracleLoadTemporarySave(struct mCore* core, struct VFile* vf) {
    struct OracleCore* o = (struct OracleCore*) core;
    o->loadedKind = 3;
    vf->close(vf);
    return true;
}

static void _oracleUnloadROM(struct mCore* core) {
    ((struct OracleCore*) core)->unloaded = true;
}

static size_t _oracleListMemoryBlocks(const struct mCore* core,
    const struct mCoreMemoryBlock** blocks) {
    struct OracleCore* o = (struct OracleCore*) core;
    *blocks = o->blocks;
    return 3;
}

static void* _oracleGetMemoryBlock(struct mCore* core, size_t id, size_t* sizeOut) {
    struct OracleCore* o = (struct OracleCore*) core;
    if (id >= 3) {
        *sizeOut = 0;
        return NULL;
    }
    *sizeOut = o->blocks[id].size;
    return o->memory + o->blocks[id].start;
}

static size_t _oracleListRegisters(const struct mCore* core,
    const struct mCoreRegisterInfo** registers) {
    struct OracleCore* o = (struct OracleCore*) core;
    *registers = o->registers;
    return 2;
}

static int32_t _oracleFrequency(const struct mCore* core) {
    return ((const struct OracleCore*) core)->frequency;
}

static int32_t _oracleFrameCycles(const struct mCore* core) {
    return ((const struct OracleCore*) core)->frameCycles;
}

static size_t _oracleStateSize(struct mCore* core) {
    return ((struct OracleCore*) core)->stateSize;
}

static bool _oracleSaveState(struct mCore* core, void* state) {
    struct OracleCore* o = (struct OracleCore*) core;
    memcpy(state, o->state, o->stateSize);
    return true;
}

static bool _oracleLoadState(struct mCore* core, const void* state) {
    struct OracleCore* o = (struct OracleCore*) core;
    memcpy(o->state, state, o->stateSize);
    return o->loadStateResult;
}

static bool _oracleSaveExtraState(struct mCore* core, struct mStateExtdata* extdata) {
    (void) extdata;
    ((struct OracleCore*) core)->extraSaved = true;
    return true;
}

static bool _oracleLoadExtraState(struct mCore* core, const struct mStateExtdata* extdata) {
    (void) extdata;
    ((struct OracleCore*) core)->extraLoaded = true;
    return true;
}

static struct mCheatDevice* _oracleCheatDevice(struct mCore* core) {
    (void) core;
    return NULL;
}

static size_t _oracleSavedataClone(struct mCore* core, void** sram) {
    (void) core;
    *sram = NULL;
    return 0;
}

static void _oracleCurrentVideoSize(const struct mCore* core, unsigned* width, unsigned* height) {
    (void) core;
    *width = 240;
    *height = 160;
}

static void _initCore(struct OracleCore* o, enum mPlatform platform) {
    unsigned i;
    for (i = 0; i < sizeof(o->memory); ++i) {
        o->memory[i] = (uint8_t) (i * 7 + 3);
    }
    _setBlock(&o->blocks[0], 0, "bios", "BIOS", "BIOS block", 0x10, 0x20,
        mCORE_MEMORY_READ | mCORE_MEMORY_WRITE | mCORE_MEMORY_MAPPED);
    _setBlock(&o->blocks[1], 1, "wram", "WRAM", "Work RAM", 0x40, 0x20,
        mCORE_MEMORY_READ | mCORE_MEMORY_MAPPED | mCORE_MEMORY_VIRTUAL);
    _setBlock(&o->blocks[2], 2, "rom", "ROM", "Read-only block", 0x80, 0x20,
        mCORE_MEMORY_READ);

    o->registerAliases[0] = "zero";
    o->registerAliases[1] = "z0";
    o->registerAliases[2] = NULL;
    _setRegister(&o->registers[0], "r0", o->registerAliases, 32, 0xFFFFFFFFu,
        mCORE_REGISTER_GPR);
    _setRegister(&o->registers[1], "pc", NULL, 32, 0xFFFFFFFEu, mCORE_REGISTER_GPR);

    o->platform = platform;
    o->frequency = 0x400000;
    o->frameCycles = 280896;
    o->loadRomResult = true;

    struct mCore* core = &o->core;
    memset(core, 0, sizeof(*core));
    core->platform = _oraclePlatform;
    core->setAudioBufferSize = _oracleSetAudioBufferSize;
    core->loadConfig = _oracleLoadConfig;
    core->isROM = _oracleIsRom;
    core->loadROM = _oracleLoadROM;
    core->loadSave = _oracleLoadSave;
    core->loadTemporarySave = _oracleLoadTemporarySave;
    core->unloadROM = _oracleUnloadROM;
    core->listMemoryBlocks = _oracleListMemoryBlocks;
    core->getMemoryBlock = _oracleGetMemoryBlock;
    core->listRegisters = _oracleListRegisters;
    core->frequency = _oracleFrequency;
    core->frameCycles = _oracleFrameCycles;
    core->stateSize = _oracleStateSize;
    core->loadState = _oracleLoadState;
    core->saveState = _oracleSaveState;
    core->loadExtraState = _oracleLoadExtraState;
    core->saveExtraState = _oracleSaveExtraState;
    core->currentVideoSize = _oracleCurrentVideoSize;
    core->cheatDevice = _oracleCheatDevice;
    core->savedataClone = _oracleSavedataClone;

    mCoreConfigInit(&core->config, NULL);
    core->opts.width = 123;
    core->opts.logLevel = 7;
}

void* oracle_core_new(int platform) {
    struct OracleCore* o = calloc(1, sizeof(*o));
    if (!o) {
        return NULL;
    }
    _initCore(o, (enum mPlatform) platform);
    return o;
}

void oracle_core_free(void* handle) {
    struct OracleCore* o = handle;
    if (!o) {
        return;
    }
    mCoreConfigDeinit(&o->core.config);
    free(o);
}

/* --- configuration ------------------------------------------------------ */

void oracle_core_init_config(void* handle, const char* port) {
    mCoreInitConfig(&((struct OracleCore*) handle)->core, port);
}

void oracle_config_set_int(void* handle, const char* key, int value) {
    mCoreConfigSetIntValue(&((struct OracleCore*) handle)->core.config, key, value);
}

int oracle_config_table_value(void* handle, const char* section, const char* key, char* out,
    int capacity) {
    struct Configuration* config = mCoreConfigGetInput(&((struct OracleCore*) handle)->core.config);
    return _copyString(ConfigurationGetValue(config, section, key), out, capacity);
}

void oracle_load_foreign_config(void* handle, const char* const* keys, const char* const* values,
    int n, struct OracleConfigResult* out) {
    struct OracleCore* o = handle;
    struct mCoreConfig source;
    mCoreConfigInit(&source, NULL);
    int i;
    for (i = 0; i < n; ++i) {
        mCoreConfigSetValue(&source, keys[i], values[i]);
    }

    mCoreLoadForeignConfig(&o->core, &source);
    mCoreConfigDeinit(&source);

    memset(out, 0, sizeof(*out));
    out->audioBuffers = o->core.opts.audioBuffers;
    memcpy(&out->fpsTargetBits, &o->core.opts.fpsTarget, sizeof(uint32_t));
    out->logLevel = o->core.opts.logLevel;
    out->width = o->core.opts.width;
    out->loadConfigCalled = o->loadConfigCalled;
    out->loadConfigSampleRate = o->loadConfigSampleRate;
    out->audioBufferSet = o->audioBufferSet;
    _copyString(o->core.opts.bios, out->bios, sizeof(out->bios));
    _copyString(mCoreConfigGetValue(&o->core.config, "cheatAutosave"), out->cheatAutosave,
        sizeof(out->cheatAutosave));
    _copyString(mCoreConfigGetValue(&o->core.config, "cheatAutoload"), out->cheatAutoload,
        sizeof(out->cheatAutoload));
    _copyString(mCoreConfigGetValue(&o->core.config, "savePlayerId"), out->savePlayerId,
        sizeof(out->savePlayerId));
}

/* --- memory blocks, registers, timing ----------------------------------- */

int oracle_mem_block_copy(void* handle, uint32_t start, uint32_t mask, uint8_t* out, uint32_t cap,
    uint32_t* sizeOut) {
    size_t size = 0;
    uint8_t* block = mCoreGetMemoryBlockMasked(&((struct OracleCore*) handle)->core, start, &size,
        mask);
    *sizeOut = (uint32_t) size;
    if (!block) {
        return 0;
    }
    uint32_t n = (uint32_t) size < cap ? (uint32_t) size : cap;
    memcpy(out, block, n);
    return 1;
}

int oracle_mem_block_info(void* handle, uint32_t address, uint32_t* id, uint32_t* start,
    uint32_t* size, uint32_t* flags) {
    const struct mCoreMemoryBlock* block = mCoreGetMemoryBlockInfo(
        &((struct OracleCore*) handle)->core, address);
    if (!block) {
        return 0;
    }
    *id = (uint32_t) block->id;
    *start = block->start;
    *size = block->size;
    *flags = block->flags;
    return 1;
}

int oracle_register_lookup(void* handle, const char* name, unsigned* width, uint32_t* mask,
    int* type) {
    const struct mCoreRegisterInfo* info = mCoreGetRegisterInfo(
        &((struct OracleCore*) handle)->core, name);
    if (!info) {
        return 0;
    }
    *width = info->width;
    *mask = info->mask;
    *type = (int) info->type;
    return 1;
}

int oracle_register_alias_count(void* handle, const char* name) {
    const struct mCoreRegisterInfo* info = mCoreGetRegisterInfo(
        &((struct OracleCore*) handle)->core, name);
    if (!info || !info->aliases) {
        return 0;
    }
    int count = 0;
    while (info->aliases[count]) {
        ++count;
    }
    return count;
}

int oracle_register_alias(void* handle, const char* name, int index, char* out, int capacity) {
    const struct mCoreRegisterInfo* info = mCoreGetRegisterInfo(
        &((struct OracleCore*) handle)->core, name);
    if (!info || !info->aliases) {
        return -1;
    }
    int count = 0;
    while (info->aliases[count]) {
        ++count;
    }
    if (index < 0 || index >= count) {
        return -1;
    }
    return _copyString(info->aliases[index], out, capacity);
}

void oracle_core_set_timing(void* handle, int32_t frequency, int32_t frameCycles) {
    struct OracleCore* o = handle;
    o->frequency = frequency;
    o->frameCycles = frameCycles;
}

double oracle_framerate_ratio(void* handle, double desired) {
    return mCoreCalculateFramerateRatio(&((struct OracleCore*) handle)->core, desired);
}

/* --- RTC ---------------------------------------------------------------- */

void oracle_set_rtc(void* handle, void* source) {
    mCoreSetRTC(&((struct OracleCore*) handle)->core, source);
}

int oracle_rtc_override(void* handle) {
    return ((struct OracleCore*) handle)->core.rtc.override;
}

int oracle_rtc_custom_is(void* handle, void* source) {
    return ((struct OracleCore*) handle)->core.rtc.custom == source;
}

/* --- screenshot --------------------------------------------------------- */

int oracle_take_screenshot_vf(void* handle, uint32_t* sizeOut) {
    struct VFile* vf = VFileMemChunk(NULL, 0);
    if (!vf) {
        return -1;
    }
    bool result = mCoreTakeScreenshotVF(&((struct OracleCore*) handle)->core, vf);
    *sizeOut = (uint32_t) vf->size(vf);
    vf->close(vf);
    return result ? 1 : 0;
}

/* --- dispatch ----------------------------------------------------------- */

static struct OracleCore g_gbaCore;
static struct OracleCore g_gbCore;
static bool g_dispatchInit;

static void _initDispatchCores(void) {
    if (g_dispatchInit) {
        return;
    }
    _initCore(&g_gbaCore, mPLATFORM_GBA);
    _initCore(&g_gbCore, mPLATFORM_GB);
    g_dispatchInit = true;
}

bool GBAIsROM(struct VFile* vf) {
    return _readsMagic(vf, "GBA", 3);
}

bool GBIsROM(struct VFile* vf) {
    return _readsMagic(vf, "GB!", 3);
}

struct mCore* GBACoreCreate(void) {
    _initDispatchCores();
    return &g_gbaCore.core;
}

struct mCore* GBCoreCreate(void) {
    _initDispatchCores();
    return &g_gbCore.core;
}

static int _coreCode(struct mCore* core) {
    if (!core) {
        return 0;
    }
    _initDispatchCores();
    if (core == &g_gbaCore.core) {
        return 1;
    }
    if (core == &g_gbCore.core) {
        return 2;
    }
    return 3;
}

int oracle_find_vf(const uint8_t* data, uint32_t size) {
    struct VFile* vf = VFileMemChunk(NULL, size);
    if (!vf) {
        return -1;
    }
    if (size) {
        vf->write(vf, data, size);
    }
    struct mCore* core = mCoreFindVF(vf);
    int code = _coreCode(core);
    vf->close(vf);
    return code;
}

int oracle_is_compatible(const uint8_t* data, uint32_t size) {
    struct VFile* vf = VFileMemChunk(NULL, size);
    if (!vf) {
        return -1;
    }
    if (size) {
        vf->write(vf, data, size);
    }
    int platform = (int) mCoreIsCompatible(vf);
    vf->close(vf);
    return platform;
}

int oracle_create(int platform) {
    return _coreCode(mCoreCreate((enum mPlatform) platform));
}

int oracle_find_path(const char* path) {
    return _coreCode(mCoreFind(path));
}

/* --- ROM and save loading ---------------------------------------------- */

int oracle_load_file(void* handle, const char* path) {
    return mCoreLoadFile(&((struct OracleCore*) handle)->core, path) ? 1 : 0;
}

int oracle_preload_file(void* handle, const char* path) {
    return mCorePreloadFile(&((struct OracleCore*) handle)->core, path) ? 1 : 0;
}

int oracle_load_save_file(void* handle, const char* path, int temporary) {
    return mCoreLoadSaveFile(&((struct OracleCore*) handle)->core, path, temporary) ? 1 : 0;
}

int oracle_core_loaded_kind(void* handle) {
    return ((struct OracleCore*) handle)->loadedKind;
}

uint32_t oracle_core_loaded_size(void* handle) {
    return ((struct OracleCore*) handle)->loadedSize;
}

uint32_t oracle_core_loaded_bytes(void* handle, uint8_t* out, uint32_t cap) {
    struct OracleCore* o = handle;
    uint32_t n = o->loadedSize < cap ? o->loadedSize : cap;
    memcpy(out, o->loadedBytes, n);
    return n;
}

int oracle_core_unloaded(void* handle) {
    return ((struct OracleCore*) handle)->unloaded ? 1 : 0;
}

/* --- savestates --------------------------------------------------------- */

void oracle_core_set_state(void* handle, const uint8_t* data, uint32_t size) {
    struct OracleCore* o = handle;
    if (size > sizeof(o->state)) {
        size = sizeof(o->state);
    }
    memcpy(o->state, data, size);
    o->stateSize = size;
}

void oracle_core_set_load_state_result(void* handle, int result) {
    ((struct OracleCore*) handle)->loadStateResult = result != 0;
}

uint32_t oracle_core_get_state(void* handle, uint8_t* out, uint32_t cap) {
    struct OracleCore* o = handle;
    uint32_t n = o->stateSize < cap ? o->stateSize : cap;
    memcpy(out, o->state, n);
    return n;
}

int oracle_core_extra_flags(void* handle) {
    struct OracleCore* o = handle;
    return (o->extraSaved ? 1 : 0) | (o->extraLoaded ? 2 : 0);
}

int oracle_save_state_named(void* handle, int flags, uint8_t* out, uint32_t cap,
    uint32_t* sizeOut) {
    struct VFile* vf = VFileMemChunk(NULL, 0);
    if (!vf) {
        return -1;
    }
    bool result = mCoreSaveStateNamed(&((struct OracleCore*) handle)->core, vf, flags);
    size_t size = vf->size(vf);
    *sizeOut = (uint32_t) size;
    if (result && out && size <= cap) {
        vf->seek(vf, 0, SEEK_SET);
        vf->read(vf, out, size);
    }
    vf->close(vf);
    return result ? 1 : 0;
}

int oracle_load_state_named(void* handle, int flags, const uint8_t* data, uint32_t size) {
    struct VFile* vf = VFileMemChunk(NULL, size);
    if (!vf) {
        return -1;
    }
    if (size) {
        vf->write(vf, data, size);
    }
    bool result = mCoreLoadStateNamed(&((struct OracleCore*) handle)->core, vf, flags);
    vf->close(vf);
    return result ? 1 : 0;
}

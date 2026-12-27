#include <nvEncodeAPI.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
typedef HMODULE Module;
#define library(name) LoadLibraryExW(name, NULL, LOAD_LIBRARY_SEARCH_SYSTEM32)
#define symbol GetProcAddress
#define unload FreeLibrary
#define ENCODER L"nvEncodeAPI64.dll"
#define CUDA L"nvcuda.dll"
#else
#include <dlfcn.h>
typedef void *Module;
#define library(name) dlopen(name, RTLD_LOCAL | RTLD_NOW)
#define symbol dlsym
#define unload dlclose
#define ENCODER "libnvidia-encode.so.1"
#define CUDA "libcuda.so.1"
#endif

typedef struct {
    Module cuda, nvenc;
    void *context, *session;
    int (NVENCAPI *destroy)(void *);
    NV_ENCODE_API_FUNCTION_LIST api;
    NV_ENC_INITIALIZE_PARAMS init;
    NV_ENC_CONFIG config;
    NV_ENC_INPUT_PTR input;
    NV_ENC_OUTPUT_PTR output;
    uint64_t timestamp;
} NvEncoder;

void rd_nv_free(NvEncoder *e) {
    if (!e) return;
    if (e->session) {
        if (e->output) e->api.nvEncDestroyBitstreamBuffer(e->session, e->output);
        if (e->input) e->api.nvEncDestroyInputBuffer(e->session, e->input);
        e->api.nvEncDestroyEncoder(e->session);
    }
    if (e->context) e->destroy(e->context);
    if (e->nvenc) unload(e->nvenc);
    if (e->cuda) unload(e->cuda);
    free(e);
}

static int load_driver(NvEncoder *e) {
    e->cuda = library(CUDA);
    e->nvenc = library(ENCODER);
    if (!e->cuda || !e->nvenc) return -1;
    int (NVENCAPI *init)(unsigned);
    int (NVENCAPI *device)(int *, int);
    int (NVENCAPI *create)(void **, unsigned, int);
    int (NVENCAPI *pop)(void **);
    NVENCSTATUS (NVENCAPI *instance)(NV_ENCODE_API_FUNCTION_LIST *);
#define LOAD(target, module, name) do { \
    void *ptr = (void *)symbol(module, name); \
    if (!ptr) return -1; \
    memcpy(&target, &ptr, sizeof(target)); \
} while (0)
    LOAD(init, e->cuda, "cuInit");
    LOAD(device, e->cuda, "cuDeviceGet");
    LOAD(create, e->cuda, "cuCtxCreate_v2");
    LOAD(pop, e->cuda, "cuCtxPopCurrent_v2");
    LOAD(e->destroy, e->cuda, "cuCtxDestroy_v2");
    LOAD(instance, e->nvenc, "NvEncodeAPICreateInstance");
#undef LOAD
    e->api.version = NV_ENCODE_API_FUNCTION_LIST_VER;
    if (instance(&e->api) != NV_ENC_SUCCESS) return -2;
    // Give NVENC a floating CUDA context. Restore the calling worker's
    // previous context before it can be returned to the thread pool.
    int gpu;
    void *current = NULL;
    if (init(0) || device(&gpu, 0) || create(&e->context, 0, gpu)
        || pop(&current) || current != e->context) return -3;
    return 0;
}

static void set_rate(NvEncoder *e, uint32_t bitrate) {
    NV_ENC_RC_PARAMS *rc = &e->config.rcParams;
    rc->rateControlMode = NV_ENC_PARAMS_RC_VBR;
    rc->averageBitRate = rc->maxBitRate = bitrate;
    rc->vbvBufferSize = 2 * bitrate / e->init.frameRateNum;
    rc->vbvInitialDelay = rc->vbvBufferSize;
    rc->enableMinQP = 1;
    rc->minQP.qpInterP = rc->minQP.qpInterB = rc->minQP.qpIntra = 16;
}

NvEncoder *rd_nv_open(uint32_t w, uint32_t h, uint32_t fps, uint32_t rate, int *status) {
    NvEncoder *e = calloc(1, sizeof(*e));
    if (!e) return NULL;
    *status = load_driver(e);
    if (*status) goto fail;
#define CHECK(call) do { *status = (call); if (*status != NV_ENC_SUCCESS) goto fail; } while (0)
    NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS open = {0};
    open.version = NV_ENC_OPEN_ENCODE_SESSION_EX_PARAMS_VER;
    open.apiVersion = NVENCAPI_VERSION;
    open.deviceType = NV_ENC_DEVICE_TYPE_CUDA;
    open.device = e->context;
    CHECK(e->api.nvEncOpenEncodeSessionEx(&open, &e->session));
    NV_ENC_INITIALIZE_PARAMS *init = &e->init;
    init->version = NV_ENC_INITIALIZE_PARAMS_VER;
    init->encodeGUID = NV_ENC_CODEC_H264_GUID;
    init->presetGUID = rate < 2000000 ? NV_ENC_PRESET_P3_GUID : NV_ENC_PRESET_P1_GUID;
    init->tuningInfo = NV_ENC_TUNING_INFO_ULTRA_LOW_LATENCY;
    init->encodeWidth = init->darWidth = w;
    init->encodeHeight = init->darHeight = h;
    init->frameRateNum = fps;
    init->frameRateDen = 1;
    init->enablePTD = 1;
    NV_ENC_PRESET_CONFIG preset = {0};
    preset.version = NV_ENC_PRESET_CONFIG_VER;
    preset.presetCfg.version = NV_ENC_CONFIG_VER;
    CHECK(e->api.nvEncGetEncodePresetConfigEx(e->session, init->encodeGUID,
        init->presetGUID, init->tuningInfo, &preset));
    e->config = preset.presetCfg;
    e->config.profileGUID = NV_ENC_H264_PROFILE_BASELINE_GUID;
    e->config.gopLength = NVENC_INFINITE_GOPLENGTH;
    e->config.frameIntervalP = 1;
    e->config.rcParams.enableLookahead = 0;
    e->config.rcParams.zeroReorderDelay = 1;
    e->config.rcParams.enableAQ = rate < 2000000 && w * h >= 1920 * 1080;
    set_rate(e, rate);
    NV_ENC_CONFIG_H264 *h264 = &e->config.encodeCodecConfig.h264Config;
    h264->idrPeriod = NVENC_INFINITE_GOPLENGTH;
    h264->repeatSPSPPS = 1;
    h264->chromaFormatIDC = 1;
    init->encodeConfig = &e->config;
    CHECK(e->api.nvEncInitializeEncoder(e->session, init));
    NV_ENC_CREATE_INPUT_BUFFER in = {0};
    in.version = NV_ENC_CREATE_INPUT_BUFFER_VER;
    in.width = w;
    in.height = h;
    in.bufferFmt = NV_ENC_BUFFER_FORMAT_ARGB;
    CHECK(e->api.nvEncCreateInputBuffer(e->session, &in));
    e->input = in.inputBuffer;
    NV_ENC_CREATE_BITSTREAM_BUFFER out = {0};
    out.version = NV_ENC_CREATE_BITSTREAM_BUFFER_VER;
    CHECK(e->api.nvEncCreateBitstreamBuffer(e->session, &out));
    e->output = out.bitstreamBuffer;
#undef CHECK
    return e;
fail:
    rd_nv_free(e);
    return NULL;
}

int rd_nv_rate(NvEncoder *e, uint32_t rate) {
    set_rate(e, rate);
    NV_ENC_RECONFIGURE_PARAMS next = {0};
    next.version = NV_ENC_RECONFIGURE_PARAMS_VER;
    next.reInitEncodeParams = e->init;
    next.forceIDR = 1;
    return e->api.nvEncReconfigureEncoder(e->session, &next);
}

int rd_nv_encode(NvEncoder *e, const uint8_t *bgra, int keyframe, const uint8_t **data, uint32_t *length) {
    const uint32_t width = e->init.encodeWidth, height = e->init.encodeHeight;
    NVENCSTATUS status;
    if (bgra) {
        NV_ENC_LOCK_INPUT_BUFFER in = {0};
        in.version = NV_ENC_LOCK_INPUT_BUFFER_VER;
        in.inputBuffer = e->input;
        status = e->api.nvEncLockInputBuffer(e->session, &in);
        if (status != NV_ENC_SUCCESS) return status;
        size_t row = (size_t)width * 4;
        if (in.bufferDataPtr && in.pitch >= row) {
            if (in.pitch == row) memcpy(in.bufferDataPtr, bgra, row * height);
            else {
                for (size_t y = 0; y < height; y++)
                    memcpy((uint8_t *)in.bufferDataPtr + y * in.pitch, bgra + y * row, row);
            }
        } else status = NV_ENC_ERR_INVALID_PTR;
        NVENCSTATUS end = e->api.nvEncUnlockInputBuffer(e->session, e->input);
        if (status != NV_ENC_SUCCESS) return status;
        if (end != NV_ENC_SUCCESS) return end;
    }
    // With no frame reordering the same input buffer is available again
    // after the previous bitstream unlock, including for idle refreshes.
    NV_ENC_PIC_PARAMS pic = {0};
    pic.version = NV_ENC_PIC_PARAMS_VER;
    pic.inputWidth = width;
    pic.inputHeight = height;
    pic.inputTimeStamp = e->timestamp++;
    pic.inputBuffer = e->input;
    pic.outputBitstream = e->output;
    pic.bufferFmt = NV_ENC_BUFFER_FORMAT_ARGB;
    pic.pictureStruct = NV_ENC_PIC_STRUCT_FRAME;
    if (keyframe) pic.encodePicFlags = NV_ENC_PIC_FLAG_FORCEIDR | NV_ENC_PIC_FLAG_OUTPUT_SPSPPS;
    status = e->api.nvEncEncodePicture(e->session, &pic);
    if (status != NV_ENC_SUCCESS) return status;
    NV_ENC_LOCK_BITSTREAM bits = {0};
    bits.version = NV_ENC_LOCK_BITSTREAM_VER;
    bits.outputBitstream = e->output;
    status = e->api.nvEncLockBitstream(e->session, &bits);
    if (status == NV_ENC_SUCCESS) {
        *length = bits.bitstreamSizeInBytes;
        *data = bits.bitstreamBufferPtr;
    }
    return status;
}

int rd_nv_unlock(NvEncoder *e) {
    return e->api.nvEncUnlockBitstream(e->session, e->output);
}

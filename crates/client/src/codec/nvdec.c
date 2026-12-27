#include "nvidia.h"
#include <dynlink_cuda.h>
#include <dynlink_nvcuvid.h>
#include <stdlib.h>

typedef struct {
    Module cuda, video;
    CUcontext ctx;
    CUvideoparser parser;
    CUvideodecoder decoder;
    tcuCtxDestroy_v2 *destroy;
    tcuCtxPushCurrent_v2 *push;
    tcuCtxPopCurrent_v2 *pop;
    tcuMemcpy2D_v2 *copy;
    tcuvidCreateVideoParser *create_parser;
    tcuvidDestroyVideoParser *destroy_parser;
    tcuvidParseVideoData *parse;
    tcuvidCreateDecoder *create_decoder;
    tcuvidDestroyDecoder *destroy_decoder;
    tcuvidDecodePicture *decode;
    tcuvidMapVideoFrame64 *map;
    tcuvidUnmapVideoFrame64 *unmap;
    unsigned width, height;
    int picture;
    uint8_t *nv12;
} NvDecoder;

static int load_driver(NvDecoder *d) {
    d->cuda = library(CUDA);
    d->video = library(DECODER);
    if (!d->cuda || !d->video) return -1;
    tcuInit *init;
    tcuDeviceGet *device;
    tcuCtxCreate_v2 *create;
    LOAD(init, d->cuda, "cuInit");
    LOAD(device, d->cuda, "cuDeviceGet");
    LOAD(create, d->cuda, "cuCtxCreate_v2");
    LOAD(d->destroy, d->cuda, "cuCtxDestroy_v2");
    LOAD(d->push, d->cuda, "cuCtxPushCurrent_v2");
    LOAD(d->pop, d->cuda, "cuCtxPopCurrent_v2");
    LOAD(d->copy, d->cuda, "cuMemcpy2D_v2");
    LOAD(d->create_parser, d->video, "cuvidCreateVideoParser");
    LOAD(d->destroy_parser, d->video, "cuvidDestroyVideoParser");
    LOAD(d->parse, d->video, "cuvidParseVideoData");
    LOAD(d->create_decoder, d->video, "cuvidCreateDecoder");
    LOAD(d->destroy_decoder, d->video, "cuvidDestroyDecoder");
    LOAD(d->decode, d->video, "cuvidDecodePicture");
    LOAD(d->map, d->video, "cuvidMapVideoFrame64");
    LOAD(d->unmap, d->video, "cuvidUnmapVideoFrame64");
    CUdevice gpu;
    if (init(0) || device(&gpu, 0) || create(&d->ctx, CU_CTX_SCHED_BLOCKING_SYNC, gpu)) return -1;
    return 0;
}

static int CUDAAPI sequence(void *opaque, CUVIDEOFORMAT *f) {
    NvDecoder *d = opaque;
    unsigned w = f->display_area.right, h = f->display_area.bottom;
    unsigned surfaces = f->min_num_decode_surfaces;
    uint64_t pixels = (uint64_t)f->coded_width * f->coded_height;
    if (f->codec != cudaVideoCodec_H264 || f->chroma_format != cudaVideoChromaFormat_420
        || f->bit_depth_luma_minus8 || f->bit_depth_chroma_minus8 || !f->progressive_sequence
        || f->display_area.left || f->display_area.top || w < 16 || h < 16 || (w | h) & 1
        || w > f->coded_width || h > f->coded_height || f->coded_width > 8192
        || f->coded_height > 8192 || pixels > 4096 * 2304 || !surfaces || surfaces > 20
        || pixels * surfaces > 96 * 1024 * 1024) return 0;
    if (d->decoder) {
        d->destroy_decoder(d->decoder);
        d->decoder = NULL;
    }
    free(d->nv12);
    d->nv12 = malloc(w * h * 3 / 2);
    if (!d->nv12) return 0;
    CUVIDDECODECREATEINFO info = {0};
    info.CodecType = f->codec;
    info.ChromaFormat = f->chroma_format;
    info.OutputFormat = cudaVideoSurfaceFormat_NV12;
    info.DeinterlaceMode = cudaVideoDeinterlaceMode_Weave;
    info.ulNumDecodeSurfaces = surfaces;
    info.ulNumOutputSurfaces = 1;
    info.ulWidth = f->coded_width;
    info.ulHeight = f->coded_height;
    info.display_area.right = info.ulTargetWidth = d->width = w;
    info.display_area.bottom = info.ulTargetHeight = d->height = h;
    return d->create_decoder(&d->decoder, &info) ? 0 : (int)surfaces;
}

static int CUDAAPI decode(void *opaque, CUVIDPICPARAMS *picture) {
    NvDecoder *d = opaque;
    return d->decoder && d->decode(d->decoder, picture) == CUDA_SUCCESS;
}

static int CUDAAPI display(void *opaque, CUVIDPARSERDISPINFO *info) {
    NvDecoder *d = opaque;
    if (!info || !info->progressive_frame || d->picture != -1) return 0;
    d->picture = info->picture_index;
    return 1;
}

void rd_nvdec_free(NvDecoder *d) {
    if (!d) return;
    if (d->ctx) {
        CUcontext ctx;
        if (!d->push(d->ctx)) {
            if (d->parser) d->destroy_parser(d->parser);
            if (d->decoder) d->destroy_decoder(d->decoder);
            d->pop(&ctx);
        }
        d->destroy(d->ctx);
    }
    free(d->nv12);
    if (d->video) unload(d->video);
    if (d->cuda) unload(d->cuda);
    free(d);
}

NvDecoder *rd_nvdec_open(void) {
    NvDecoder *d = calloc(1, sizeof(*d));
    if (!d) return NULL;
    if (load_driver(d)) goto fail;
    CUVIDPARSERPARAMS params = {0};
    params.CodecType = cudaVideoCodec_H264;
    params.ulMaxNumDecodeSurfaces = 1;
    params.ulMaxDisplayDelay = 0;
    params.pUserData = d;
    params.pfnSequenceCallback = sequence;
    params.pfnDecodePicture = decode;
    params.pfnDisplayPicture = display;
    CUresult result = d->create_parser(&d->parser, &params);
    CUcontext ctx;
    if (d->pop(&ctx) || result) goto fail;
    return d;
fail:
    rd_nvdec_free(d);
    return NULL;
}

// A single complete access unit arrives at a time. Do not hold the last
// picture until a second packet arrives, even when the desktop goes idle.
int rd_nvdec_frame(NvDecoder *d, const uint8_t *bytes, uint32_t len,
                   const uint8_t **pixels, uint32_t *w, uint32_t *h) {
    if (d->push(d->ctx)) return -1;
    CUVIDSOURCEDATAPACKET packet = {0};
    packet.flags = CUVID_PKT_ENDOFPICTURE;
    packet.payload = bytes;
    packet.payload_size = len;
    d->picture = -1;
    int status = -1;
    CUcontext ctx;
    if (d->parse(d->parser, &packet) || d->picture < 0 || !d->decoder || !d->nv12) goto done;
    CUVIDPROCPARAMS params = {0};
    params.progressive_frame = 1;
    unsigned long long address;
    unsigned pitch;
    if (d->map(d->decoder, d->picture, &address, &pitch, &params)) goto done;
    CUDA_MEMCPY2D copy = {0};
    copy.srcMemoryType = CU_MEMORYTYPE_DEVICE;
    copy.srcDevice = address;
    copy.srcPitch = pitch;
    copy.dstMemoryType = CU_MEMORYTYPE_HOST;
    copy.dstHost = d->nv12;
    copy.WidthInBytes = copy.dstPitch = d->width;
    copy.Height = d->height * 3 / 2;
    if (pitch >= d->width && !d->copy(&copy)) {
        *pixels = d->nv12;
        *w = d->width;
        *h = d->height;
        status = 0;
    }
    if (d->unmap(d->decoder, address)) status = -1;
done:
    return d->pop(&ctx) ? -1 : status;
}

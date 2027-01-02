#include <libavcodec/avcodec.h>
#include <libavutil/opt.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vaapi.h>
#include <limits.h>
#include <stddef.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <va/va_backend.h>
#include <va/va_drmcommon.h>
#include <va/va_vpp.h>

#define PLANES 4
#define DRM_XRGB8888 0x34325258

// A picture of the codec, in the memory of the computer.
typedef struct {
    uint8_t *data[3];
    int32_t steps[3], count, width, height;
} Planes;

// A BGRX picture in the memory of the graphics card.
typedef struct {
    uint64_t device, modifier; // no device if every card can read it
    uint32_t width, height, count;
    int fds[PLANES];
    uint32_t offsets[PLANES], strides[PLANES];
} CardBuffers;

typedef struct {
    AVCodecContext *ctx;
    AVFrame *frame;
    AVFrame *hardware;
    AVPacket *packet;
    int64_t pts;
    // Converts pictures on the card that the encoder runs on.
    VADisplay display;
    VAConfigID config;
    VAContextID drawing;
    uint64_t device;
    // The bitrate on the card, if it is no longer the first one.
    int rate;
    VAStatus (*end)(VADriverContextP, VAContextID);
} Video;

void rd_video_free(Video *v) {
    if (!v) return;
    if (v->drawing != VA_INVALID_ID) vaDestroyContext(v->display, v->drawing);
    if (v->config != VA_INVALID_ID) vaDestroyConfig(v->display, v->config);
    av_packet_free(&v->packet);
    av_frame_free(&v->hardware);
    av_frame_free(&v->frame);
    avcodec_free_context(&v->ctx);
    free(v);
}

static Video *allocate(const AVCodec *codec) {
    if (!codec) return NULL;
    Video *v = calloc(1, sizeof(*v));
    if (!v) return NULL;
    v->config = v->drawing = VA_INVALID_ID;
    v->ctx = avcodec_alloc_context3(codec);
    v->frame = av_frame_alloc();
    v->packet = av_packet_alloc();
    if (!v->ctx || !v->frame || !v->packet) {
        rd_video_free(v);
        return NULL;
    }
    v->ctx->log_level_offset = AV_LOG_WARNING;
    return v;
}

static int setup_vaapi(Video *v, const char *path) {
    AVBufferRef *device = NULL;
    struct stat node;
    if (av_hwdevice_ctx_create(&device, AV_HWDEVICE_TYPE_VAAPI, path, NULL, 0) < 0) return -1;
    v->display = ((AVVAAPIDeviceContext *)((AVHWDeviceContext *)device->data)->hwctx)->display;
    if (!stat(path, &node)) v->device = node.st_rdev;
    AVCodecContext *c = v->ctx;
    c->hw_frames_ctx = av_hwframe_ctx_alloc(device);
    av_buffer_unref(&device);
    v->hardware = av_frame_alloc();
    if (!c->hw_frames_ctx || !v->hardware) return -1;
    AVHWFramesContext *frames = (AVHWFramesContext *)c->hw_frames_ctx->data;
    frames->format = c->pix_fmt = AV_PIX_FMT_VAAPI;
    frames->sw_format = AV_PIX_FMT_NV12;
    frames->width = c->width;
    frames->height = c->height;
    frames->initial_pool_size = 4;
    av_opt_set(c->priv_data, "async_depth", "1", 0);
    av_opt_set(c->priv_data, "idr_interval", "0", 0);
    // A constant bitrate would fill up the pictures of a still screen.
    av_opt_set(c->priv_data, "rc_mode", "VBR", 0);
    return av_hwframe_ctx_init(c->hw_frames_ctx);
}

static void set_rate(AVCodecContext *c, int bitrate, int x264) {
    c->bit_rate = c->rc_max_rate = bitrate;
    c->rc_buffer_size = bitrate * 2 / c->framerate.num;
    // At very low rates two frames may not even cover a desktop IDR.
    if (x264) {
        int reserve = FFMIN(c->width * c->height / 8, bitrate / 8);
        c->rc_buffer_size = FFMAX(c->rc_buffer_size, reserve);
    }
}

Video *rd_encoder(int w, int h, int fps, int bitrate, int backend, const char *va_device) {
    const int nvenc = backend == 1, vp8 = backend == 2;
    const AVCodec *codec = avcodec_find_encoder_by_name(
        vp8 ? "libvpx" : nvenc ? "h264_nvenc" : va_device ? "h264_vaapi" : "libx264");
    Video *v = allocate(codec);
    if (!v) return NULL;
    AVCodecContext *c = v->ctx;
    c->width = w;
    c->height = h;
    c->time_base = (AVRational){1, fps};
    c->framerate = (AVRational){fps, 1};
    // The host schedules recovery points when opening a stream or on request.
    c->gop_size = INT_MAX;
    c->max_b_frames = 0;
    set_rate(c, bitrate, !nvenc && !vp8 && !va_device);
    c->flags |= AV_CODEC_FLAG_LOW_DELAY;
    c->pix_fmt = nvenc ? AV_PIX_FMT_BGRA : AV_PIX_FMT_YUV420P;
    if (!vp8 && av_opt_set(c->priv_data, "profile", va_device ? "constrained_baseline" : "baseline", 0) < 0) goto fail;
    if (!vp8 && !va_device) av_opt_set(c->priv_data, "forced-idr", "1", 0);
    if (vp8) {
        c->thread_count = 4;
        c->slices = 4;
        c->rc_min_rate = bitrate;
        av_opt_set(c->priv_data, "deadline", "realtime", 0);
        av_opt_set(c->priv_data, "cpu-used", "12", 0);
        av_opt_set(c->priv_data, "lag-in-frames", "0", 0);
    } else if (nvenc) {
        int limited = bitrate < 2000000;
        av_opt_set(c->priv_data, "preset", limited ? "p3" : "p1", 0);
        if (limited && w * h >= 1920 * 1080) av_opt_set(c->priv_data, "spatial-aq", "1", 0);
        av_opt_set(c->priv_data, "tune", "ull", 0);
        // Avoid filler on simple pictures. Keep a live bitrate limit so
        // congestion feedback can still reconfigure the encoder.
        av_opt_set(c->priv_data, "rc", "vbr", 0);
        c->qmin = 16;
        av_opt_set(c->priv_data, "delay", "0", 0);
        av_opt_set(c->priv_data, "zerolatency", "1", 0);
    } else if (va_device) {
        if (setup_vaapi(v, va_device) < 0) goto fail;
    } else {
        c->thread_count = 4;
        av_opt_set(c->priv_data, "preset", "ultrafast", 0);
        av_opt_set(c->priv_data, "tune", "zerolatency", 0);
        av_opt_set(c->priv_data, "x264-params", "repeat-headers=1:scenecut=0", 0);
    }
    AVFrame *f = v->frame;
    f->width = w;
    f->height = h;
    f->format = va_device ? AV_PIX_FMT_NV12 : c->pix_fmt;
    if (avcodec_open2(c, codec, NULL) < 0 || (!nvenc && av_frame_get_buffer(f, 32) < 0)) goto fail;
    return v;
fail:
    rd_video_free(v);
    return NULL;
}

int rd_bitrate(Video *v, int bitrate) {
    AVCodecContext *c = v->ctx;
    if (c->codec_id == AV_CODEC_ID_VP8) return 0;
    if (v->hardware) {
        v->rate = bitrate;
        return 1;
    }
    set_rate(c, bitrate, c->pix_fmt == AV_PIX_FMT_YUV420P);
    return 1;
}

static _Thread_local Video *encoding;

static VABufferID tell(VADisplay d, VAContextID context, VAEncMiscParameterType type,
                       const void *data, size_t size) {
    // A `VAEncMiscParameterBuffer` with room for its data.
    struct {
        VAEncMiscParameterType type;
        uint32_t data[32];
    } message = {.type = type};
    VABufferID buffer = VA_INVALID_ID;
    memcpy(message.data, data, size);
    size += offsetof(VAEncMiscParameterBuffer, data);
    if (!vaCreateBuffer(d, context, VAEncMiscParameterBufferType, size, 1, &message, &buffer))
        vaRenderPicture(d, context, &buffer, 1);
    return buffer;
}

static VAStatus end_picture(VADriverContextP driver, VAContextID context) {
    Video *v = encoding;
    const unsigned fps = v->ctx->framerate.num, share = v->rate * 2u / fps;
    VAEncMiscParameterRateControl rate = {
        .bits_per_second = v->rate, .target_percentage = 100, .window_size = 2000 / fps,
    };
    VAEncMiscParameterHRD buffer = {.buffer_size = share, .initial_buffer_fullness = share / 4 * 3};
    VABufferID told[] = {
        tell(v->display, context, VAEncMiscParameterTypeRateControl, &rate, sizeof(rate)),
        tell(v->display, context, VAEncMiscParameterTypeHRD, &buffer, sizeof(buffer)),
    };
    VAStatus status = v->end(driver, context);
    for (int i = 0; i < 2; i++)
        if (told[i] != VA_INVALID_ID) vaDestroyBuffer(v->display, told[i]);
    return status;
}

static int submit(Video *v, AVFrame *f, int keyframe, const uint8_t **out) {
    f->pts = v->pts++;
    f->pict_type = keyframe ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
    av_packet_unref(v->packet);
    // FFmpeg names the bitrate to the driver in keyframes only, and always the first one. Drivers
    // take another one with any picture, so add it to each before its end.
    struct VADriverVTable *calls = NULL;
    if (v->rate) {
        calls = ((VADisplayContextP)v->display)->pDriverContext->vtable;
        encoding = v;
        v->end = calls->vaEndPicture;
        calls->vaEndPicture = end_picture;
    }
    int ret = avcodec_send_frame(v->ctx, f);
    if (ret >= 0) ret = avcodec_receive_packet(v->ctx, v->packet);
    if (calls) calls->vaEndPicture = v->end;
    if (ret < 0) return ret;
    *out = v->packet->data;
    return v->packet->size;
}

// Scale a picture to the target and convert it to NV12, both on the card.
static int draw(Video *v, const CardBuffers *picture, VASurfaceID target) {
    VADisplay d = v->display;
    if (v->drawing == VA_INVALID_ID) {
        if (v->config == VA_INVALID_ID &&
            vaCreateConfig(d, VAProfileNone, VAEntrypointVideoProc, NULL, 0, &v->config)) return -1;
        if (vaCreateContext(d, v->config, v->ctx->width, v->ctx->height, VA_PROGRESSIVE,
                            NULL, 0, &v->drawing)) return -1;
    }
    VADRMPRIMESurfaceDescriptor layout = {
        .fourcc = VA_FOURCC_BGRX,
        .width = picture->width,
        .height = picture->height,
        .num_objects = picture->count,
        .num_layers = 1,
        .layers[0] = {.drm_format = DRM_XRGB8888, .num_planes = picture->count},
    };
    for (uint32_t i = 0; i < picture->count; i++) {
        off_t size = lseek(picture->fds[i], 0, SEEK_END);
        if (size <= 0 || size > UINT32_MAX) return -1;
        layout.objects[i].fd = picture->fds[i];
        layout.objects[i].size = size;
        layout.objects[i].drm_format_modifier = picture->modifier;
        layout.layers[0].object_index[i] = i;
        layout.layers[0].offset[i] = picture->offsets[i];
        layout.layers[0].pitch[i] = picture->strides[i];
    }
    VASurfaceAttrib attributes[] = {
        {VASurfaceAttribMemoryType, VA_SURFACE_ATTRIB_SETTABLE,
         {VAGenericValueTypeInteger, {.i = VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2}}},
        {VASurfaceAttribExternalBufferDescriptor, VA_SURFACE_ATTRIB_SETTABLE,
         {VAGenericValueTypePointer, {.p = &layout}}},
    };
    VASurfaceID source;
    if (vaCreateSurfaces(d, VA_RT_FORMAT_RGB32, picture->width, picture->height,
                         &source, 1, attributes, 2)) return -1;
    VAProcPipelineParameterBuffer step = {
        .surface = source,
        // Equal standards keep the card from also converting gamma and primaries.
        .surface_color_standard = VAProcColorStandardBT601,
        .output_color_standard = VAProcColorStandardBT601,
    };
    VABufferID buffer;
    int failed = vaCreateBuffer(d, v->drawing, VAProcPipelineParameterBufferType,
                                sizeof(step), 1, &step, &buffer);
    if (!failed) {
        failed = vaBeginPicture(d, v->drawing, target);
        if (!failed) {
            failed = vaRenderPicture(d, v->drawing, &buffer, 1);
            // Ends the picture in any case, the context is unusable otherwise.
            failed |= vaEndPicture(d, v->drawing);
        }
        vaDestroyBuffer(d, buffer);
    }
    vaDestroySurfaces(d, &source, 1);
    return failed ? -1 : 0;
}

int rd_encode_card(Video *v, const CardBuffers *picture, int keyframe, const uint8_t **out) {
    if (!v->hardware || (picture->device && v->device != picture->device)) return -1;
    AVFrame *next = av_frame_alloc();
    if (!next || av_hwframe_get_buffer(v->ctx->hw_frames_ctx, next, 0) < 0 ||
        draw(v, picture, (VASurfaceID)(uintptr_t)next->data[3]) < 0) {
        av_frame_free(&next);
        return -1;
    }
    av_frame_unref(v->hardware);
    av_frame_move_ref(v->hardware, next);
    av_frame_free(&next);
    return submit(v, v->hardware, keyframe, out);
}

static void describe(const AVFrame *f, int count, Planes *out) {
    *out = (Planes){.count = count, .width = f->width, .height = f->height};
    for (int i = 0; i < count; i++) {
        out->data[i] = f->data[i];
        out->steps[i] = f->linesize[i];
    }
}

// Where the next picture goes before `rd_encode`. No planes if the encoder takes BGRA.
int rd_canvas(Video *v, Planes *out) {
    AVFrame *f = v->frame;
    int count = f->format == AV_PIX_FMT_BGRA ? 0 : f->format == AV_PIX_FMT_NV12 ? 2 : 3;
    if (count && av_frame_make_writable(f) < 0) return -1;
    describe(f, count, out);
    return 0;
}

int rd_encode(Video *v, const uint8_t *pixels, const void *owner,
              void *(*retain)(const void *), void (*release)(void *, uint8_t *),
              int keyframe, const uint8_t **out) {
    AVFrame *f = v->frame;
    const int stride = f->width * 4;
    if (!pixels) {
        // Reuse the encoder input on idle screens, including after a keyframe request.
        if (v->pts == 0) return -1;
    } else if (f->format == AV_PIX_FMT_BGRA) {
        // NVENC accepts BGRA directly. Hold the last capture for idle refresh.
        void *held = retain(owner);
        AVBufferRef *ref = av_buffer_create((uint8_t *)pixels, (size_t)stride * f->height,
                                             release, held, AV_BUFFER_FLAG_READONLY);
        if (!ref) {
            release(held, NULL);
            return -1;
        }
        av_buffer_unref(&f->buf[0]);
        f->buf[0] = ref;
        f->data[0] = ref->data;
        f->linesize[0] = stride;
    }
    if (v->hardware) {
        // An idle screen is still on the card.
        if (!pixels) return submit(v, v->hardware, keyframe, out);
        av_frame_unref(v->hardware);
        if (av_hwframe_get_buffer(v->ctx->hw_frames_ctx, v->hardware, 0) < 0 ||
            av_hwframe_transfer_data(v->hardware, f, 0) < 0) return -1;
        f = v->hardware;
    }
    return submit(v, f, keyframe, out);
}

Video *rd_decoder(void) {
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_H264);
    Video *v = allocate(codec);
    if (!v) return NULL;
    v->ctx->flags |= AV_CODEC_FLAG_LOW_DELAY;
    v->ctx->thread_count = 4;
    v->ctx->thread_type = FF_THREAD_SLICE;
    v->ctx->max_pixels = 4096*2304;
    if (avcodec_open2(v->ctx, codec, NULL) < 0) {
        rd_video_free(v);
        return NULL;
    }
    return v;
}

int rd_decode(Video *v, const uint8_t *data, int len, Planes *out) {
    av_packet_unref(v->packet);
    if (av_new_packet(v->packet, len) < 0) return -1;
    memcpy(v->packet->data, data, len);
    int ret = avcodec_send_packet(v->ctx, v->packet);
    if (ret < 0) return ret;
    ret = avcodec_receive_frame(v->ctx, v->frame);
    if (ret == AVERROR(EAGAIN)) return 0;
    if (ret < 0) return ret;
    if (v->frame->format != AV_PIX_FMT_YUV420P) return -1;
    describe(v->frame, 3, out);
    return 1;
}

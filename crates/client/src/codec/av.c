#include <libavcodec/avcodec.h>
#include <libavutil/opt.h>
#include <libswscale/swscale.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    AVCodecContext *ctx;
    AVFrame *frame;
    AVPacket *packet;
    struct SwsContext *converter;
    int64_t pts;
} Video;

void rd_video_free(Video *v) {
    if (!v) return;
    sws_freeContext(v->converter);
    av_packet_free(&v->packet);
    av_frame_free(&v->frame);
    avcodec_free_context(&v->ctx);
    free(v);
}

static Video *allocate(const AVCodec *codec) {
    if (!codec) return NULL;
    Video *v = calloc(1, sizeof(*v));
    if (!v) return NULL;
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

Video *rd_encoder(int w, int h, int fps, int bitrate, int gpu) {
    const AVCodec *codec = avcodec_find_encoder_by_name(gpu ? "h264_nvenc" : "libx264");
    Video *v = allocate(codec);
    if (!v) return NULL;
    AVCodecContext *c = v->ctx;
    c->width = w;
    c->height = h;
    c->time_base = (AVRational){1, fps};
    c->framerate = (AVRational){fps, 1};
    c->gop_size = fps * 2;
    c->max_b_frames = 0;
    c->bit_rate = c->rc_max_rate = bitrate;
    c->rc_buffer_size = bitrate * 2 / fps;
    c->flags |= AV_CODEC_FLAG_LOW_DELAY;
    c->pix_fmt = gpu ? AV_PIX_FMT_BGRA : AV_PIX_FMT_YUV420P;
    av_opt_set(c->priv_data, "profile", "baseline", 0);
    av_opt_set(c->priv_data, "forced-idr", "1", 0);
    if (gpu) {
        av_opt_set(c->priv_data, "preset", "p1", 0);
        av_opt_set(c->priv_data, "tune", "ull", 0);
        av_opt_set(c->priv_data, "rc", "cbr", 0);
        av_opt_set(c->priv_data, "delay", "0", 0);
        av_opt_set(c->priv_data, "zerolatency", "1", 0);
    } else {
        c->thread_count = 4;
        av_opt_set(c->priv_data, "preset", "ultrafast", 0);
        av_opt_set(c->priv_data, "tune", "zerolatency", 0);
        av_opt_set(c->priv_data, "x264-params", "repeat-headers=1:scenecut=0", 0);
        v->converter = sws_getContext(w, h, AV_PIX_FMT_BGRA, w, h, c->pix_fmt, SWS_FAST_BILINEAR, NULL, NULL, NULL);
        if (!v->converter) goto fail;
    }
    AVFrame *f = v->frame;
    f->width = w;
    f->height = h;
    f->format = c->pix_fmt;
    if (avcodec_open2(c, codec, NULL) < 0 || av_frame_get_buffer(f, 32) < 0) goto fail;
    return v;
fail:
    rd_video_free(v);
    return NULL;
}

int rd_encode(Video *v, const uint8_t *pixels, int keyframe, const uint8_t **out) {
    AVFrame *f = v->frame;
    if (pixels && av_frame_make_writable(f) < 0) return -1;
    const int stride = f->width * 4;
    if (!pixels) {
        // Reuse the encoder input on idle screens, including after a keyframe request.
        if (v->pts == 0) return -1;
    } else if (v->converter) {
        const uint8_t *in[] = {pixels, NULL, NULL, NULL};
        const int steps[] = {stride, 0, 0, 0};
        if (sws_scale(v->converter, in, steps, 0, f->height, f->data, f->linesize) != f->height) return -1;
    } else {
        for (int i=0;i<f->height;i++) memcpy(f->data[0]+i*f->linesize[0],pixels+i*stride,stride);
    }
    f->pts = v->pts++;
    f->pict_type = keyframe ? AV_PICTURE_TYPE_I : AV_PICTURE_TYPE_NONE;
    av_packet_unref(v->packet);
    int ret = avcodec_send_frame(v->ctx, f);
    if (ret < 0) return ret;
    ret = avcodec_receive_packet(v->ctx, v->packet);
    if (ret < 0) return ret;
    *out = v->packet->data;
    return v->packet->size;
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

int rd_decode(Video *v, const uint8_t *data, int len, int *w, int *h) {
    av_packet_unref(v->packet);
    if (av_new_packet(v->packet, len) < 0) return -1;
    memcpy(v->packet->data, data, len);
    int ret = avcodec_send_packet(v->ctx, v->packet);
    if (ret < 0) return ret;
    ret = avcodec_receive_frame(v->ctx, v->frame);
    if (ret == AVERROR(EAGAIN)) return 0;
    if (ret < 0) return ret;
    *w = v->frame->width;
    *h = v->frame->height;
    return 1;
}

int rd_pixels(Video *v, uint8_t *out) {
    AVFrame *f = v->frame;
    v->converter = sws_getCachedContext(v->converter, f->width, f->height, f->format,
        f->width, f->height, AV_PIX_FMT_BGRA, SWS_FAST_BILINEAR, NULL, NULL, NULL);
    if (!v->converter) return -1;
    uint8_t *dst[] = {out,NULL,NULL,NULL};
    int stride[] = {f->width*4,0,0,0};
    return sws_scale(v->converter, (const uint8_t *const *)f->data, f->linesize, 0, f->height, dst, stride);
}

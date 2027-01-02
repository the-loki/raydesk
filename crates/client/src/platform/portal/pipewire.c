#include <pipewire/pipewire.h>
#include <spa/param/video/format-utils.h>
#include <spa/param/buffers.h>
#include <stdlib.h>
#include <unistd.h>
#include <string.h>
#include <pthread.h>
#include <errno.h>
#include <fcntl.h>

// Every card reads rows of pixels. Only the card that drew a picture can read a layout without a name.
static const int64_t layouts[] = {0 /* rows */, 0x00ffffffffffffff /* without a name */};

typedef struct {
    struct pw_thread_loop *loop;
    struct pw_context *context;
    struct pw_core *core;
    struct pw_stream *stream;
    struct spa_hook listener;
    struct spa_video_info_raw info;
    struct pw_buffer *held;
    // A picture on the graphics card that the encoder may still read.
    struct pw_buffer *lent;
    // How many of the layouts on the card are wanted; none reads from memory.
    uint32_t overwritten, fps, layouts;
    bool running, streaming, failed;
} PortalStream;

// Of a BGRX picture in the memory of the graphics card.
typedef struct {
    uint64_t modifier;
    uint32_t count;
    int fds[4];
    uint32_t offsets[4], strides[4];
} Shared;

static void give_back(PortalStream *p, struct pw_buffer **buffer) {
    if (*buffer) pw_stream_queue_buffer(p->stream, *buffer);
    *buffer = NULL;
}

static void format(void *data, uint32_t id, const struct spa_pod *param) {
    PortalStream *p = data;
    if (id != SPA_PARAM_Format) return;
    give_back(p, &p->held);
    give_back(p, &p->lent);
    if (!param) return;
    if (spa_format_video_raw_parse(param, &p->info) < 0) {
        p->failed = true;
        pw_thread_loop_signal(p->loop, false);
        return;
    }
    bool on_card = spa_pod_find_prop(param, NULL, SPA_FORMAT_VIDEO_modifier);
    int kinds = on_card ? 1<<SPA_DATA_DmaBuf : (1<<SPA_DATA_MemFd)|(1<<SPA_DATA_MemPtr);
    uint8_t storage[512];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(storage, sizeof(storage));
    const struct spa_pod *mem = spa_pod_builder_add_object(&b,
        SPA_TYPE_OBJECT_ParamBuffers, SPA_PARAM_Buffers,
        SPA_PARAM_BUFFERS_buffers, SPA_POD_CHOICE_RANGE_Int(4,2,16),
        SPA_PARAM_BUFFERS_dataType, SPA_POD_CHOICE_FLAGS_Int(kinds));
    pw_stream_update_params(p->stream, &mem, 1);
}

static void changed(void *data, enum pw_stream_state old, enum pw_stream_state state, const char *reason) {
    (void)old;
    (void)reason;
    PortalStream *p = data;
    if (state == PW_STREAM_STATE_STREAMING) p->streaming = true;
    if (state == PW_STREAM_STATE_ERROR || (state == PW_STREAM_STATE_UNCONNECTED && p->streaming)) {
        p->failed = true;
        pw_thread_loop_signal(p->loop, false);
    }
}

static void process(void *data) {
    PortalStream *p = data;
    struct pw_buffer *buf;
    while ((buf = pw_stream_dequeue_buffer(p->stream))) {
        if (buf->buffer->n_datas == 0 || !buf->buffer->datas[0].chunk || !buf->buffer->datas[0].chunk->size) {
            pw_stream_queue_buffer(p->stream, buf);
            continue;
        }
        p->overwritten += p->held != NULL;
        give_back(p, &p->held);
        p->held = buf;
    }
    if (p->held) pw_thread_loop_signal(p->loop, false);
}

static const struct pw_stream_events events = {
    PW_VERSION_STREAM_EVENTS, .state_changed = changed, .param_changed = format, .process = process,
};

void rd_pw_close(PortalStream *p) {
    if (!p) return;
    if (p->running) pw_thread_loop_stop(p->loop);
    give_back(p, &p->held);
    give_back(p, &p->lent);
    if (p->stream) pw_stream_destroy(p->stream);
    if (p->core) pw_core_disconnect(p->core);
    if (p->context) pw_context_destroy(p->context);
    if (p->loop) pw_thread_loop_destroy(p->loop);
    free(p);
}

static void initialize(void) { pw_init(NULL,NULL); }

// Pictures on the card come first if they are of use, so the compositor prefers them.
static uint32_t wanted_formats(PortalStream *p, struct spa_pod_builder *b, const struct spa_pod **params) {
    // Give the compositor 40% headroom for uneven refreshes. At 60 fps this
    // allows a new sample after 11.9 ms. Keep only the latest buffer and let
    // the capture worker pace encoding at the requested rate.
    uint32_t source_fps = p->fps + (p->fps * 2 + 4) / 5, count = 0;
    for (int card = p->layouts > 0; card >= 0; card--) {
        struct spa_pod_frame format;
        spa_pod_builder_push_object(b, &format, SPA_TYPE_OBJECT_Format, SPA_PARAM_EnumFormat);
        spa_pod_builder_add(b,
            SPA_FORMAT_mediaType, SPA_POD_Id(SPA_MEDIA_TYPE_video),
            SPA_FORMAT_mediaSubtype, SPA_POD_Id(SPA_MEDIA_SUBTYPE_raw), 0);
        if (card) {
            spa_pod_builder_add(b, SPA_FORMAT_VIDEO_format, SPA_POD_CHOICE_ENUM_Id(3,
                SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRA), 0);
            spa_pod_builder_prop(b, SPA_FORMAT_VIDEO_modifier,
                SPA_POD_PROP_FLAG_MANDATORY | SPA_POD_PROP_FLAG_DONT_FIXATE);
            struct spa_pod_frame choice;
            spa_pod_builder_push_choice(b, &choice, SPA_CHOICE_Enum, 0);
            spa_pod_builder_long(b, layouts[0]);
            for (uint32_t i = 0; i < p->layouts; i++) spa_pod_builder_long(b, layouts[i]);
            spa_pod_builder_pop(b, &choice);
        } else {
            spa_pod_builder_add(b, SPA_FORMAT_VIDEO_format, SPA_POD_CHOICE_ENUM_Id(7,
                SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRx, SPA_VIDEO_FORMAT_BGRA,
                SPA_VIDEO_FORMAT_RGBx, SPA_VIDEO_FORMAT_RGBA, SPA_VIDEO_FORMAT_RGB, SPA_VIDEO_FORMAT_BGR), 0);
        }
        spa_pod_builder_add(b,
            SPA_FORMAT_VIDEO_size, SPA_POD_CHOICE_RANGE_Rectangle(&SPA_RECTANGLE(1920,1080), &SPA_RECTANGLE(16,16), &SPA_RECTANGLE(8192,8192)),
            SPA_FORMAT_VIDEO_framerate, SPA_POD_CHOICE_RANGE_Fraction(&SPA_FRACTION(0,1), &SPA_FRACTION(0,1), &SPA_FRACTION(240,1)),
            SPA_FORMAT_VIDEO_maxFramerate, SPA_POD_CHOICE_RANGE_Fraction(&SPA_FRACTION(source_fps,1), &SPA_FRACTION(1,1), &SPA_FRACTION(source_fps,1)), 0);
        params[count++] = spa_pod_builder_pop(b, &format);
    }
    return count;
}

PortalStream *rd_pw_open(int fd, uint32_t node, uint32_t fps) {
    static pthread_once_t once = PTHREAD_ONCE_INIT;
    pthread_once(&once, initialize);
    PortalStream *p = calloc(1,sizeof(*p));
    if (!p) goto fail;
    p->fps = fps;
    p->loop = pw_thread_loop_new("raydesk-screen", NULL);
    if (!p->loop) goto fail;
    p->context = pw_context_new(pw_thread_loop_get_loop(p->loop), NULL, 0);
    if (!p->context) goto fail;
    p->core = pw_context_connect_fd(p->context, fd, NULL, 0);
    fd = -1;
    if (!p->core) goto fail;
    p->stream = pw_stream_new(p->core, "Raydesk", pw_properties_new(
        PW_KEY_MEDIA_TYPE,"Video", PW_KEY_MEDIA_CATEGORY,"Capture", PW_KEY_MEDIA_ROLE,"Screen",NULL));
    if (!p->stream) goto fail;
    pw_stream_add_listener(p->stream, &p->listener, &events, p);
    uint8_t storage[2048];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(storage,sizeof(storage));
    const struct spa_pod *params[2];
    uint32_t count = wanted_formats(p, &b, params);
    if (pw_stream_connect(p->stream, PW_DIRECTION_INPUT, node,
            PW_STREAM_FLAG_AUTOCONNECT | PW_STREAM_FLAG_MAP_BUFFERS | PW_STREAM_FLAG_DONT_RECONNECT, params, count) < 0)
        goto fail;
    if (pw_thread_loop_start(p->loop) < 0) goto fail;
    p->running = true;
    return p;
fail:
    if (fd>=0) close(fd);
    rd_pw_close(p);
    return NULL;
}

// The compositor agrees on the format anew, and the stream goes on meanwhile.
int rd_pw_agree(PortalStream *p, uint32_t fps, uint32_t layouts) {
    uint8_t storage[2048];
    struct spa_pod_builder b = SPA_POD_BUILDER_INIT(storage,sizeof(storage));
    const struct spa_pod *params[2];
    pw_thread_loop_lock(p->loop);
    p->fps = fps;
    p->layouts = layouts;
    uint32_t count = wanted_formats(p, &b, params);
    int result = pw_stream_update_params(p->stream, params, count);
    pw_thread_loop_unlock(p->loop);
    return result;
}

// Hold the loop lock only while the Rust owner copies one frame. No borrowed
// pointers escape to the encoder, and stale buffers never accumulate.
// A picture on the card is lent without the lock until the next one.
int rd_pw_acquire(PortalStream *p, int64_t wait_ns, const uint8_t **data, uint32_t *w, uint32_t *h, int32_t *stride, Shared *shared) {
    pw_thread_loop_lock(p->loop);
    if (!p->held && !p->failed && wait_ns > 0) {
        struct timespec deadline;
        if (pw_thread_loop_get_time(p->loop, &deadline, wait_ns) < 0) goto error;
        while (!p->held && !p->failed) {
            // Waiting releases the loop lock so the stream can publish a buffer.
            int result = pw_thread_loop_timed_wait_full(p->loop, &deadline);
            if (result == -ETIMEDOUT) break;
            if (result < 0) goto error;
        }
    }
    if (p->failed) goto error;
    if (!p->held) {
        pw_thread_loop_unlock(p->loop);
        return 0;
    }
    const struct spa_data *d = &p->held->buffer->datas[0];
    const struct spa_chunk *c = d->chunk;
    int format;
    switch(p->info.format) {
        case SPA_VIDEO_FORMAT_BGRx: case SPA_VIDEO_FORMAT_BGRA: format = 4; break;
        case SPA_VIDEO_FORMAT_RGBx: case SPA_VIDEO_FORMAT_RGBA: format = 5; break;
        case SPA_VIDEO_FORMAT_BGR: format = 3; break;
        case SPA_VIDEO_FORMAT_RGB: format = 2; break;
        default: goto error;
    }
    *w = p->info.size.width;
    *h = p->info.size.height;
    if (*w<16 || *h<16 || *w>8192 || *h>8192 || (uint64_t)*w * *h>4096*2304) goto error;
    if (d->type == SPA_DATA_DmaBuf) {
        uint32_t count = p->held->buffer->n_datas;
        if (format != 4 || count > 4) goto error;
        // The owner closes its own descriptors, as the compositor may take the buffer away.
        *shared = (Shared){.modifier = p->info.modifier};
        for (uint32_t i = 0; i < count; i++) {
            int fd = fcntl(d[i].fd, F_DUPFD_CLOEXEC, 3);
            if (fd < 0) goto error;
            shared->fds[shared->count++] = fd;
            shared->offsets[i] = d[i].chunk->offset;
            shared->strides[i] = d[i].chunk->stride;
        }
        give_back(p, &p->lent);
        p->lent = p->held;
        p->held = NULL;
        pw_thread_loop_unlock(p->loop);
        return 6;
    }
    *stride = c->stride;
    int64_t row = llabs((int64_t)c->stride);
    if (!d->data || row<*w*(format<4?3:4) || row>65536 ||
        c->offset>d->maxsize || c->size>d->maxsize-c->offset || row * *h>c->size) goto error;
    *data = (const uint8_t *)d->data + c->offset;
    return format;
error:
    pw_thread_loop_unlock(p->loop);
    return -1;
}

void rd_pw_release(PortalStream *p) {
    give_back(p, &p->held);
    pw_thread_loop_unlock(p->loop);
}

uint32_t rd_pw_take_overwritten(PortalStream *p) {
    pw_thread_loop_lock(p->loop);
    uint32_t count = p->overwritten;
    p->overwritten = 0;
    pw_thread_loop_unlock(p->loop);
    return count;
}

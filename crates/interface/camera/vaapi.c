// The decoder accepts JPEG only when libavcodec selects VA-API. The video
// processor converts the driver's decode surface (possibly tiled or 4:2:2)
// directly into an exportable linear NV12 surface. No CPU fallback or pipe.
#include <libavcodec/avcodec.h>
#include <libavcodec/version.h>
#include <libavutil/version.h>
#include <libavutil/hwcontext.h>
#include <libavutil/hwcontext_vaapi.h>
#include <va/va_drmcommon.h>
#include <va/va_vpp.h>
#include <linux/dma-buf.h>
#include <sys/ioctl.h>
#include <sys/mman.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <stdio.h>
#include <fcntl.h>
#include <unistd.h>
#include <dlfcn.h>
#include <pthread.h>

// Public FFmpeg structures are accessed below. Bind only the header ABI,
// even on distributions that install several versions side by side.
#define STRINGIFY_INNER(n) #n
#define STRINGIFY(n) STRINGIFY_INNER(n)
#define CODEC_LIBRARY "libavcodec.so." STRINGIFY(LIBAVCODEC_VERSION_MAJOR)
#define UTIL_LIBRARY "libavutil.so." STRINGIFY(LIBAVUTIL_VERSION_MAJOR)
#define VA_LIBRARY "libva.so.2"
#define CAMERA_SYMBOLS(X) \
    X(codec, avcodec_version) X(codec, avcodec_find_decoder) X(codec, avcodec_get_hw_config) \
    X(codec, avcodec_alloc_context3) X(codec, avcodec_free_context) X(codec, avcodec_open2) \
    X(codec, avcodec_send_packet) X(codec, avcodec_receive_frame) X(codec, avcodec_flush_buffers) \
    X(codec, av_packet_alloc) X(codec, av_new_packet) X(codec, av_packet_free) \
    X(util, avutil_version) X(util, av_buffer_ref) X(util, av_buffer_unref) \
    X(util, av_frame_alloc) X(util, av_frame_free) X(util, av_hwdevice_ctx_create) \
    X(va, vaCreateConfig) X(va, vaDestroyConfig) X(va, vaQueryVendorString) \
    X(va, vaCreateSurfaces) X(va, vaDestroySurfaces) X(va, vaSyncSurface) \
    X(va, vaCreateContext) X(va, vaDestroyContext) X(va, vaExportSurfaceHandle) \
    X(va, vaCreateBuffer) X(va, vaDestroyBuffer) \
    X(va, vaBeginPicture) X(va, vaRenderPicture) X(va, vaEndPicture)

static pthread_once_t once = PTHREAD_ONCE_INIT;
static struct {
#define DECLARE(lib, fn) __typeof__(&fn) fn;
    CAMERA_SYMBOLS(DECLARE)
#undef DECLARE
    int ready;
} api;

static void load_camera_api(void) {
    void *va = dlopen(VA_LIBRARY, RTLD_NOW | RTLD_LOCAL);
    void *util = dlopen(UTIL_LIBRARY, RTLD_NOW | RTLD_LOCAL);
    void *codec = dlopen(CODEC_LIBRARY, RTLD_NOW | RTLD_LOCAL);
    if (!va || !util || !codec || VA_MAJOR_VERSION != 1) goto fail;
#define BIND(lib, fn) \
    api.fn = (__typeof__(api.fn))dlsym(lib, #fn); \
    if (!api.fn) goto fail;
    CAMERA_SYMBOLS(BIND)
#undef BIND
    if ((api.avcodec_version() >> 16) != LIBAVCODEC_VERSION_MAJOR ||
        (api.avutil_version() >> 16) != LIBAVUTIL_VERSION_MAJOR) goto fail;
    // pthread_once publishes the complete table. Keep all successful dlopen
    // references for the process lifetime, including concurrent camera closes.
    api.ready = 1;
    return;
fail:
    if (codec) dlclose(codec);
    if (util) dlclose(util);
    if (va) dlclose(va);
}

static int supports_va(const AVCodec *codec) {
    if (!codec) return 0;
    for (int i = 0;; ++i) {
        const AVCodecHWConfig *config = api.avcodec_get_hw_config(codec, i);
        if (!config) return 0;
        if (config->device_type == AV_HWDEVICE_TYPE_VAAPI && config->pix_fmt == AV_PIX_FMT_VAAPI &&
            (config->methods & AV_CODEC_HW_CONFIG_METHOD_HW_DEVICE_CTX)) return 1;
    }
}

struct camera {
    AVBufferRef *device;
    AVCodecContext *codec;
    VADisplay display;
    VAConfigID vpp;
};

struct picture {
    int fd;
    uint32_t width, height, pitch, y, uv, length;
};

static enum AVPixelFormat choose_va(AVCodecContext *ctx, const enum AVPixelFormat *formats) {
    (void)ctx;
    for (; *formats != AV_PIX_FMT_NONE; ++formats)
        if (*formats == AV_PIX_FMT_VAAPI) return *formats;
    return AV_PIX_FMT_NONE;
}

void lince_va_close(struct camera *camera) {
    if (!camera) return;
    if (camera->vpp != VA_INVALID_ID) api.vaDestroyConfig(camera->display, camera->vpp);
    api.avcodec_free_context(&camera->codec);
    api.av_buffer_unref(&camera->device);
    free(camera);
}

struct camera *lince_va_open(char *vendor, size_t capacity) {
    if (pthread_once(&once, load_camera_api) != 0 || !api.ready) {
        snprintf(vendor, capacity, "Camera needs compatible " CODEC_LIBRARY ", " UTIL_LIBRARY " and " VA_LIBRARY);
        return NULL;
    }
    const AVCodec *codec = api.avcodec_find_decoder(AV_CODEC_ID_MJPEG);
    if (!supports_va(codec)) {
        snprintf(vendor, capacity, "No VA-API JPEG decoder in " CODEC_LIBRARY);
        return NULL;
    }
    struct camera *camera = calloc(1, sizeof(*camera));
    if (!camera) return NULL;
    camera->vpp = VA_INVALID_ID;
    if (api.av_hwdevice_ctx_create(&camera->device, AV_HWDEVICE_TYPE_VAAPI, NULL, NULL, 0) < 0 ||
        !camera->device || !camera->device->data) goto fail;
    AVHWDeviceContext *device = (AVHWDeviceContext *)camera->device->data;
    if (!device->hwctx) goto fail;
    camera->display = ((AVVAAPIDeviceContext *)device->hwctx)->display;
    if (!camera->display) goto fail;
    if (api.vaCreateConfig(camera->display, VAProfileNone, VAEntrypointVideoProc, NULL, 0,
                           &camera->vpp) != VA_STATUS_SUCCESS) goto fail;
    camera->codec = api.avcodec_alloc_context3(codec);
    if (!camera->codec) goto fail;
    camera->codec->hw_device_ctx = api.av_buffer_ref(camera->device);
    camera->codec->get_format = choose_va;
    camera->codec->thread_count = 1;
    camera->codec->max_pixels = 1920 * 1088;
    if (!camera->codec->hw_device_ctx || api.avcodec_open2(camera->codec, codec, NULL) < 0) goto fail;
    const char *name = api.vaQueryVendorString(camera->display);
    snprintf(vendor, capacity, "VA-API JPEG / %s", name ? name : "unknown driver");
    return camera;
fail:
    lince_va_close(camera);
    return NULL;
}

static int linear_nv12(struct camera *camera, AVFrame *frame, struct picture *out) {
    VADisplay display = camera->display;
    const int w = frame->width, h = frame->height;
    VASurfaceID src = (VASurfaceID)(uintptr_t)frame->data[3], dst = VA_INVALID_ID;
    VAContextID context = VA_INVALID_ID;
    VABufferID pipeline = VA_INVALID_ID;
    VADRMPRIMESurfaceDescriptor prime = {0};
    VASurfaceAttrib attrs[4] = {0};
    attrs[0].type = VASurfaceAttribPixelFormat;
    attrs[0].flags = VA_SURFACE_ATTRIB_SETTABLE;
    attrs[0].value.type = VAGenericValueTypeInteger;
    attrs[0].value.value.i = VA_FOURCC_NV12;
    attrs[1].type = VASurfaceAttribUsageHint;
    attrs[1].flags = VA_SURFACE_ATTRIB_SETTABLE;
    attrs[1].value.type = VAGenericValueTypeInteger;
    attrs[1].value.value.i = VA_SURFACE_ATTRIB_USAGE_HINT_EXPORT;
    unsigned count = 2;
#if VA_CHECK_VERSION(1, 13, 0)
    uint64_t linear = 0;
    VADRMFormatModifierList modifiers = {.num_modifiers = 1, .modifiers = &linear};
    attrs[2].type = VASurfaceAttribDRMFormatModifiers;
    attrs[2].flags = VA_SURFACE_ATTRIB_SETTABLE;
    attrs[2].value.type = VAGenericValueTypePointer;
    attrs[2].value.value.p = &modifiers;
    count = 3;
#endif
    // iHD 24.1 ignores the DRM modifier list for driver-owned NV12.
    // VA memory with a descriptor and no tiling flag requests linear
    // storage. Still validate the driver's actual export before using it.
    VASurfaceAttribExternalBuffers layout = {
        .pixel_format = VA_FOURCC_NV12, .width = (uint32_t)w, .height = (uint32_t)h,
    };
    const char *driver = api.vaQueryVendorString(display);
    if (driver && strstr(driver, "Intel iHD")) {
        attrs[2].type = VASurfaceAttribMemoryType;
        attrs[2].flags = VA_SURFACE_ATTRIB_SETTABLE;
        attrs[2].value.type = VAGenericValueTypeInteger;
        attrs[2].value.value.i = VA_SURFACE_ATTRIB_MEM_TYPE_VA;
        attrs[3].type = VASurfaceAttribExternalBufferDescriptor;
        attrs[3].flags = VA_SURFACE_ATTRIB_SETTABLE;
        attrs[3].value.type = VAGenericValueTypePointer;
        attrs[3].value.value.p = &layout;
        count = 4;
    }
    int result = -2;
    if (api.vaSyncSurface(display, src) != VA_STATUS_SUCCESS) goto done;
    if (api.vaCreateSurfaces(display, VA_RT_FORMAT_YUV420, w, h, &dst, 1, attrs, count) != VA_STATUS_SUCCESS) {
        dst = VA_INVALID_ID;
        if (count == 2 || api.vaCreateSurfaces(display, VA_RT_FORMAT_YUV420, w, h, &dst, 1, attrs, 2) != VA_STATUS_SUCCESS)
            goto done;
    }
    if (api.vaCreateContext(display, camera->vpp, w, h, VA_PROGRESSIVE, &dst, 1, &context) != VA_STATUS_SUCCESS)
        goto done;
    VAProcPipelineParameterBuffer params = {0};
    VARectangle region = {0, 0, (uint16_t)w, (uint16_t)h};
    params.surface = src;
    params.surface_region = &region;
    params.output_region = &region;
    if (api.vaCreateBuffer(display, context, VAProcPipelineParameterBufferType, sizeof(params), 1,
                       &params, &pipeline) != VA_STATUS_SUCCESS) goto done;
    if (api.vaBeginPicture(display, context, dst) != VA_STATUS_SUCCESS) goto done;
    VAStatus rendered = api.vaRenderPicture(display, context, &pipeline, 1);
    if (api.vaEndPicture(display, context) != VA_STATUS_SUCCESS || rendered != VA_STATUS_SUCCESS ||
        api.vaSyncSurface(display, dst) != VA_STATUS_SUCCESS) goto done;
    if (api.vaExportSurfaceHandle(display, dst, VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
            VA_EXPORT_SURFACE_READ_ONLY | VA_EXPORT_SURFACE_COMPOSED_LAYERS, &prime) != VA_STATUS_SUCCESS)
        goto done;
    result = -3;
    if (prime.fourcc == VA_FOURCC_NV12 && prime.num_objects == 1 && prime.num_layers == 1 &&
        prime.objects[0].drm_format_modifier == 0 && prime.layers[0].num_planes == 2 &&
        prime.layers[0].object_index[0] == 0 && prime.layers[0].object_index[1] == 0 &&
        prime.layers[0].pitch[0] == prime.layers[0].pitch[1] && prime.layers[0].pitch[0] % 64 == 0 &&
        fcntl(prime.objects[0].fd, F_SETFD, FD_CLOEXEC) == 0) {
        *out = (struct picture){prime.objects[0].fd, (uint32_t)w, (uint32_t)h,
            prime.layers[0].pitch[0], prime.layers[0].offset[0], prime.layers[0].offset[1],
            prime.objects[0].size};
        result = 0;
    } else {
        for (unsigned i = 0; i < prime.num_objects && i < 4; i++) close(prime.objects[i].fd);
    }
done:
    if (pipeline != VA_INVALID_ID) api.vaDestroyBuffer(display, pipeline);
    if (context != VA_INVALID_ID) api.vaDestroyContext(display, context);
    if (dst != VA_INVALID_ID) api.vaDestroySurfaces(display, &dst, 1);
    return result;
}

int lince_va_decode(struct camera *camera, const uint8_t *input, size_t bytes, struct picture *out) {
    if (!bytes || bytes > 524288) return -1;
    AVPacket *packet = api.av_packet_alloc();
    AVFrame *frame = api.av_frame_alloc();
    int result = -1;
    if (!frame || !packet || api.av_new_packet(packet, (int)bytes) < 0) goto done;
    memcpy(packet->data, input, bytes);
    if (api.avcodec_send_packet(camera->codec, packet) < 0 ||
        api.avcodec_receive_frame(camera->codec, frame) < 0 ||
        frame->format != AV_PIX_FMT_VAAPI || frame->width < 1 || frame->width > 1920 ||
        frame->height < 1 || frame->height > 1080) goto done;
    result = linear_nv12(camera, frame, out);
done:
    if (result) api.avcodec_flush_buffers(camera->codec);
    api.av_frame_free(&frame);
    api.av_packet_free(&packet);
    return result;
}

// Only small observations need CPU access. Sample from the shared mapping
// directly and respect the DMA-BUF CPU synchronization protocol.
int lince_va_sample(const struct picture *img, uint32_t x, uint32_t y, uint32_t w, uint32_t h,
                    uint8_t *out, uint32_t cols, uint32_t rows) {
    if (!cols || !rows || !w || !h || (uint64_t)x+w > img->width || (uint64_t)y+h > img->height ||
        img->pitch < img->width || (uint64_t)img->y+(uint64_t)img->pitch*img->height > img->length)
        return -1;
    uint8_t *map = mmap(NULL, img->length, PROT_READ, MAP_SHARED, img->fd, 0);
    if (map == MAP_FAILED) return -1;
    struct dma_buf_sync sync = {.flags = DMA_BUF_SYNC_START | DMA_BUF_SYNC_READ};
    int result = ioctl(img->fd, DMA_BUF_IOCTL_SYNC, &sync);
    if (!result) {
        for (uint32_t j = 0; j < rows; j++) {
            size_t offset = img->y + (y + (uint64_t)j*h/rows) * img->pitch;
            for (uint32_t i = 0; i < cols; i++)
                out[(size_t)j*cols+i] = map[offset+x+(uint64_t)i*w/cols];
        }
        sync.flags = DMA_BUF_SYNC_END | DMA_BUF_SYNC_READ;
        result = ioctl(img->fd, DMA_BUF_IOCTL_SYNC, &sync);
    }
    munmap(map, img->length);
    return result;
}

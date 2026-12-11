// The decoder accepts JPEG only when libavcodec selects VA-API. The video
// processor converts the driver's decode surface (possibly tiled or 4:2:2)
// directly into an exportable linear NV12 surface. No CPU fallback or pipe.
#include <libavcodec/avcodec.h>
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
    if (camera->vpp != VA_INVALID_ID) vaDestroyConfig(camera->display, camera->vpp);
    avcodec_free_context(&camera->codec);
    av_buffer_unref(&camera->device);
    free(camera);
}

struct camera *lince_va_open(char *vendor, size_t capacity) {
    struct camera *camera = calloc(1, sizeof(*camera));
    if (!camera) return NULL;
    camera->vpp = VA_INVALID_ID;
    const AVCodec *codec = avcodec_find_decoder(AV_CODEC_ID_MJPEG);
    if (!codec || av_hwdevice_ctx_create(&camera->device, AV_HWDEVICE_TYPE_VAAPI,
                                          NULL, NULL, 0) < 0) goto fail;
    AVHWDeviceContext *device = (AVHWDeviceContext *)camera->device->data;
    camera->display = ((AVVAAPIDeviceContext *)device->hwctx)->display;
    if (vaCreateConfig(camera->display, VAProfileNone, VAEntrypointVideoProc, NULL, 0,
                       &camera->vpp) != VA_STATUS_SUCCESS) goto fail;
    camera->codec = avcodec_alloc_context3(codec);
    if (!camera->codec) goto fail;
    camera->codec->hw_device_ctx = av_buffer_ref(camera->device);
    camera->codec->get_format = choose_va;
    camera->codec->thread_count = 1;
    camera->codec->max_pixels = 1920 * 1088;
    if (!camera->codec->hw_device_ctx || avcodec_open2(camera->codec, codec, NULL) < 0) goto fail;
    const char *name = vaQueryVendorString(camera->display);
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
    VASurfaceAttrib attrs[3] = {0};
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
    int result = -2;
    if (vaSyncSurface(display, src) != VA_STATUS_SUCCESS) goto done;
    if (vaCreateSurfaces(display, VA_RT_FORMAT_YUV420, w, h, &dst, 1, attrs, count) != VA_STATUS_SUCCESS) {
        dst = VA_INVALID_ID;
        if (count == 2 || vaCreateSurfaces(display, VA_RT_FORMAT_YUV420, w, h, &dst, 1, attrs, 2) != VA_STATUS_SUCCESS)
            goto done;
    }
    if (vaCreateContext(display, camera->vpp, w, h, VA_PROGRESSIVE, &dst, 1, &context) != VA_STATUS_SUCCESS)
        goto done;
    VAProcPipelineParameterBuffer params = {0};
    VARectangle region = {0, 0, (uint16_t)w, (uint16_t)h};
    params.surface = src;
    params.surface_region = &region;
    params.output_region = &region;
    if (vaCreateBuffer(display, context, VAProcPipelineParameterBufferType, sizeof(params), 1,
                       &params, &pipeline) != VA_STATUS_SUCCESS) goto done;
    if (vaBeginPicture(display, context, dst) != VA_STATUS_SUCCESS) goto done;
    VAStatus rendered = vaRenderPicture(display, context, &pipeline, 1);
    if (vaEndPicture(display, context) != VA_STATUS_SUCCESS || rendered != VA_STATUS_SUCCESS ||
        vaSyncSurface(display, dst) != VA_STATUS_SUCCESS) goto done;
    if (vaExportSurfaceHandle(display, dst, VA_SURFACE_ATTRIB_MEM_TYPE_DRM_PRIME_2,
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
    if (pipeline != VA_INVALID_ID) vaDestroyBuffer(display, pipeline);
    if (context != VA_INVALID_ID) vaDestroyContext(display, context);
    if (dst != VA_INVALID_ID) vaDestroySurfaces(display, &dst, 1);
    return result;
}

int lince_va_decode(struct camera *camera, const uint8_t *input, size_t bytes, struct picture *out) {
    if (!bytes || bytes > 524288) return -1;
    AVPacket *packet = av_packet_alloc();
    AVFrame *frame = av_frame_alloc();
    int result = -1;
    if (!frame || !packet || av_new_packet(packet, (int)bytes) < 0) goto done;
    memcpy(packet->data, input, bytes);
    if (avcodec_send_packet(camera->codec, packet) < 0 ||
        avcodec_receive_frame(camera->codec, frame) < 0 ||
        frame->format != AV_PIX_FMT_VAAPI || frame->width < 1 || frame->width > 1920 ||
        frame->height < 1 || frame->height > 1080) goto done;
    result = linear_nv12(camera, frame, out);
done:
    if (result) avcodec_flush_buffers(camera->codec);
    av_frame_free(&frame);
    av_packet_free(&packet);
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

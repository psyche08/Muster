#include "remote_video.h"
#include <cstring>
#include <multimedia/player_framework/native_avbuffer.h>
#include <multimedia/player_framework/native_avformat.h>
#include <native_window/external_window.h>

RemoteVideo::~RemoteVideo() {
    stop();
    if (window_) OH_NativeWindow_DestroyNativeWindow(window_);
}

void RemoteVideo::fail() {
    failed_ = true;
    ready_.notify_all();
}
void RemoteVideo::onError(OH_AVCodec *, int32_t, void *ctx) {
    static_cast<RemoteVideo *>(ctx)->fail();
}
void RemoteVideo::onFormat(OH_AVCodec *, OH_AVFormat *format, void *ctx) {
    auto *self = static_cast<RemoteVideo *>(ctx);
    int w = 0, h = 0;
    OH_AVFormat_GetIntValue(format, OH_MD_KEY_VIDEO_PIC_WIDTH, &w);
    OH_AVFormat_GetIntValue(format, OH_MD_KEY_VIDEO_PIC_HEIGHT, &h);
    if (w < 2 || h < 2 || w > 2560 || h > 2560) {
        self->fail();
        return;
    }
    self->size_ = (static_cast<uint32_t>(w) << 16) | static_cast<uint32_t>(h);
}
void RemoteVideo::onInput(OH_AVCodec *, uint32_t index, OH_AVBuffer *buffer, void *ctx) {
    auto *self = static_cast<RemoteVideo *>(ctx);
    std::lock_guard<std::mutex> lock(self->inputMutex_);
    self->inputs_.emplace_back(index, buffer);
    self->ready_.notify_one();
}
void RemoteVideo::onOutput(OH_AVCodec *codec, uint32_t index, OH_AVBuffer *, void *ctx) {
    auto *self = static_cast<RemoteVideo *>(ctx);
    if (self->visible_ && !self->failed_) {
        OH_VideoDecoder_RenderOutputBuffer(codec, index);
    } else {
        OH_VideoDecoder_FreeOutputBuffer(codec, index);
    }
}
void RemoteVideo::stop() {
    visible_ = false;
    if (codec_) OH_VideoDecoder_Destroy(codec_);
    codec_ = nullptr;
    if (offscreen_) OH_NativeImage_Destroy(&offscreen_);
    std::lock_guard<std::mutex> lock(inputMutex_);
    inputs_.clear();
    size_ = 0;
    failed_ = false;
}
bool RemoteVideo::setWindow() {
    visible_ = false;
    bool show = window_ && session_ == surfaceSession_;
    auto *target = show ? window_ : OH_NativeImage_AcquireNativeWindow(offscreen_);
    if (!target || OH_VideoDecoder_SetSurface(codec_, target) != AV_ERR_OK) return false;
    visible_ = show;
    return true;
}
bool RemoteVideo::start() {
    codec_ = OH_VideoDecoder_CreateByMime("video/avc");
    offscreen_ = OH_ConsumerSurface_Create();
    if (!codec_ || !offscreen_) return false;
    OH_AVCodecCallback callbacks{onError, onFormat, onInput, onOutput};
    if (OH_VideoDecoder_RegisterCallback(codec_, callbacks, this) != AV_ERR_OK) return false;
    // The codec reads the visible dimensions from the stream's SPS.
    auto *format = OH_AVFormat_CreateVideoFormat("video/avc", 1280, 720);
    if (!format) return false;
    OH_AVFormat_SetIntValue(format, OH_MD_KEY_MAX_INPUT_SIZE, 4 * 1024 * 1024);
    auto configured = OH_VideoDecoder_Configure(codec_, format);
    OH_AVFormat_Destroy(format);
    return configured == AV_ERR_OK && setWindow() &&
           OH_VideoDecoder_Prepare(codec_) == AV_ERR_OK && OH_VideoDecoder_Start(codec_) == AV_ERR_OK;
}

void RemoteVideo::submit(uint64_t session, const uint8_t *data, size_t length) {
    std::lock_guard<std::mutex> lock(mutex_);
    if (!length) {
        if (session == session_) { stop(); session_ = 0; }
        return;
    }
    if (session != session_) {
        stop();
        session_ = session;
        if (!start()) fail();
    }
    if (failed_) return;
    std::unique_lock<std::mutex> inputLock(inputMutex_);
    if (!ready_.wait_for(inputLock, std::chrono::milliseconds(250),
                         [this] { return failed_ || !inputs_.empty(); }) || failed_) {
        fail();
        return;
    }
    auto [index, buffer] = inputs_.front();
    inputs_.pop_front();
    inputLock.unlock();
    int capacity = OH_AVBuffer_GetCapacity(buffer);
    auto *address = OH_AVBuffer_GetAddr(buffer);
    if (!address || capacity < 0 || length > static_cast<size_t>(capacity)) { fail(); return; }
    memcpy(address, data, length);
    OH_AVCodecBufferAttr attr{};
    attr.pts = std::chrono::duration_cast<std::chrono::microseconds>(
        std::chrono::steady_clock::now().time_since_epoch()).count();
    attr.size = static_cast<int32_t>(length);
    if (OH_AVBuffer_SetBufferAttr(buffer, &attr) != AV_ERR_OK ||
        OH_VideoDecoder_PushInputBuffer(codec_, index) != AV_ERR_OK) fail();
}
void RemoteVideo::surface(uint64_t session, uint64_t id) {
    std::lock_guard<std::mutex> lock(mutex_);
    if (!id && session != surfaceSession_) return;
    OHNativeWindow *next = nullptr;
    if (id && OH_NativeWindow_CreateNativeWindowFromSurfaceId(id, &next) != 0) return;
    auto *previous = window_;
    surfaceSession_ = session;
    window_ = next;
    if (codec_ && !failed_ && !setWindow()) fail();
    if (previous) OH_NativeWindow_DestroyNativeWindow(previous);
}
std::pair<int, int> RemoteVideo::extent(uint64_t session) {
    std::lock_guard<std::mutex> lock(mutex_);
    if (session != session_) return {0, 0};
    if (failed_) return {-1, -1};
    auto size = size_.load();
    return {size >> 16, size & 0xffff};
}

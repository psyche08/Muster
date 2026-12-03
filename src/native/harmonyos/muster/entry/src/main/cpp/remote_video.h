#pragma once
#include <atomic>
#include <chrono>
#include <condition_variable>
#include <cstdint>
#include <deque>
#include <mutex>
#include <utility>
#include <multimedia/player_framework/native_avcodec_videodecoder.h>
#include <native_image/native_image.h>

class RemoteVideo {
public:
    ~RemoteVideo();
    void submit(uint64_t session, const uint8_t *data, size_t length);
    void surface(uint64_t session, uint64_t id);
    std::pair<int, int> extent(uint64_t session);

private:
    bool start();
    void stop();
    bool setWindow();
    void fail();
    static void onError(OH_AVCodec *, int32_t, void *);
    static void onFormat(OH_AVCodec *, OH_AVFormat *, void *);
    static void onInput(OH_AVCodec *, uint32_t, OH_AVBuffer *, void *);
    static void onOutput(OH_AVCodec *, uint32_t, OH_AVBuffer *, void *);

    std::mutex mutex_;
    uint64_t session_ = 0;
    uint64_t surfaceSession_ = 0;
    OHNativeWindow *window_ = nullptr;
    OH_NativeImage *offscreen_ = nullptr;
    OH_AVCodec *codec_ = nullptr;
    std::mutex inputMutex_;
    std::condition_variable ready_;
    std::deque<std::pair<uint32_t, OH_AVBuffer *>> inputs_;
    std::atomic<bool> failed_{false}, visible_{false};
    std::atomic<uint32_t> size_{0};
};

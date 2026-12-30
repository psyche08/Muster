// Called on a worker. No Rust pointers escape into asynchronous callbacks.
#import <AVFoundation/AVFoundation.h>
#import <Foundation/Foundation.h>
#import <Speech/Speech.h>

static bool waitFor(dispatch_semaphore_t done, uint32_t ms) {
    return dispatch_semaphore_wait(done, dispatch_time(DISPATCH_TIME_NOW, (int64_t)ms * NSEC_PER_MSEC)) == 0;
}

int32_t mg_permission(bool speech) {
    @autoreleasepool {
        NSBundle *bundle = NSBundle.mainBundle;
        if (![bundle objectForInfoDictionaryKey:@"NSMicrophoneUsageDescription"] ||
            (speech && ![bundle objectForInfoDictionaryKey:@"NSSpeechRecognitionUsageDescription"])) return -1;
        AVAuthorizationStatus mic = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        if (mic == AVAuthorizationStatusNotDetermined) {
            dispatch_semaphore_t done = dispatch_semaphore_create(0);
            [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL ok) { (void)ok;
                dispatch_semaphore_signal(done);
            }];
            if (!waitFor(done, 60000)) return 1;
            mic = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
        }
        if (mic != AVAuthorizationStatusAuthorized) return 1;
        if (!speech) return 0;
        if ([SFSpeechRecognizer authorizationStatus] == SFSpeechRecognizerAuthorizationStatusNotDetermined) {
            dispatch_semaphore_t done = dispatch_semaphore_create(0);
            [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status) { (void)status;
                dispatch_semaphore_signal(done);
            }];
            if (!waitFor(done, 60000)) return 2;
        }
        return [SFSpeechRecognizer authorizationStatus] == SFSpeechRecognizerAuthorizationStatusAuthorized ? 0 : 2;
    }
}

typedef struct {
    int32_t authorization;
    bool recognizer, supports, available, local, final, timeout;
    int64_t code;
    char *domain, *text;
} MGFacts;

void mg_recognize(const int16_t *samples, uint32_t count, const char *locale,
                  bool fallback, uint32_t timeout, MGFacts *facts) {
    @autoreleasepool {
        facts->authorization = (int32_t)[SFSpeechRecognizer authorizationStatus];
        if (facts->authorization != SFSpeechRecognizerAuthorizationStatusAuthorized) return;
        NSLocale *language = [[NSLocale alloc] initWithLocaleIdentifier:@(locale)];
        SFSpeechRecognizer *recognizer = [[SFSpeechRecognizer alloc] initWithLocale:language];
        facts->recognizer = recognizer != nil;
        facts->supports = recognizer.supportsOnDeviceRecognition;
        facts->available = recognizer.available;
        if (!facts->available || (!facts->supports && !fallback)) return;

        AVAudioFormat *format = [[AVAudioFormat alloc] initWithCommonFormat:AVAudioPCMFormatInt16
                                                                sampleRate:16000 channels:1 interleaved:NO];
        AVAudioPCMBuffer *audio = [[AVAudioPCMBuffer alloc] initWithPCMFormat:format frameCapacity:count];
        if (!audio.int16ChannelData) return;
        audio.frameLength = count;
        memcpy(audio.int16ChannelData[0], samples, count * sizeof(int16_t));
        SFSpeechAudioBufferRecognitionRequest *request = [SFSpeechAudioBufferRecognitionRequest new];
        facts->local = facts->supports;
        request.requiresOnDeviceRecognition = facts->local;
        request.shouldReportPartialResults = NO;
        if (@available(macOS 13, *)) request.addsPunctuation = YES;
        dispatch_semaphore_t done = dispatch_semaphore_create(0);
        __block NSString *text = nil;
        __block NSError *failure = nil;
        SFSpeechRecognitionTask *task = [recognizer recognitionTaskWithRequest:request
            resultHandler:^(SFSpeechRecognitionResult *result, NSError *error) {
                if (!result.isFinal && !error) return;
                @synchronized (done) {
                    if (text || failure) return;
                    if (result.isFinal) text = result.bestTranscription.formattedString ?: @"";
                    else failure = error;
                    dispatch_semaphore_signal(done);
                }
            }];
        [request appendAudioPCMBuffer:audio];
        [request endAudio];
        if (!waitFor(done, timeout)) {
            facts->timeout = true;
            [task cancel];
            return;
        }
        @synchronized (done) {
            facts->final = text != nil;
            if (text) facts->text = strdup(text.UTF8String);
            if (failure) {
                facts->code = failure.code;
                facts->domain = strdup(failure.domain.UTF8String);
            }
        }
    }
}

// Each worker owns its own synthesizer. A late stop cannot cancel another
// utterance, and an unsupported locale cannot silently select a wrong voice.
void *mg_speak(const char *const *languages, const char *const *texts, size_t count) {
    @autoreleasepool {
        NSMutableArray *queue = [NSMutableArray arrayWithCapacity:count];
        for (size_t i = 0; i < count; i++) {
            AVSpeechSynthesisVoice *voice = [AVSpeechSynthesisVoice voiceWithLanguage:@(languages[i])];
            if (!voice) return NULL;
            AVSpeechUtterance *line = [AVSpeechUtterance speechUtteranceWithString:@(texts[i])];
            line.voice = voice;
            [queue addObject:line];
        }
        __block AVSpeechSynthesizer *synth = nil;
        dispatch_sync(dispatch_get_main_queue(), ^{
            synth = [AVSpeechSynthesizer new];
            for (AVSpeechUtterance *line in queue) [synth speakUtterance:line];
        });
        return (__bridge_retained void *)synth;
    }
}

bool mg_speaking(void *handle) {
    __block bool playing;
    dispatch_sync(dispatch_get_main_queue(), ^{
        playing = [(__bridge AVSpeechSynthesizer *)handle isSpeaking];
    });
    return playing;
}

void mg_stop(void *handle) {
    dispatch_sync(dispatch_get_main_queue(), ^{
        AVSpeechSynthesizer *synth = (__bridge_transfer AVSpeechSynthesizer *)handle;
        [synth stopSpeakingAtBoundary:AVSpeechBoundaryImmediate];
    });
}

void mg_free(char *s) { free(s); }

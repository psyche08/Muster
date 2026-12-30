#import <LocalAuthentication/LocalAuthentication.h>
#include <stdint.h>

// One OS request per effect. Never reuse an authenticated context. The
// completion block may run after the Rust task has stopped watching.
@interface MGOwnerCheck : NSObject
@property(nonatomic, strong) LAContext *context;
@property(atomic) int32_t outcome;
@end
@implementation MGOwnerCheck
@end

void *mg_owner_begin(const char *reason) {
    @autoreleasepool {
        NSString *prompt = [NSString stringWithUTF8String:reason];
        if (!prompt.length) return NULL;
        MGOwnerCheck *check = [MGOwnerCheck new];
        check.context = [LAContext new];
        check.context.touchIDAuthenticationAllowableReuseDuration = 0;
        if (![check.context canEvaluatePolicy:LAPolicyDeviceOwnerAuthentication error:NULL])
            return NULL;
        __weak MGOwnerCheck *observer = check;
        [check.context evaluatePolicy:LAPolicyDeviceOwnerAuthentication localizedReason:prompt
                                reply:^(BOOL success, NSError *error) {
            observer.outcome = (success && !error) ? 1 : -1;
        }];
        return (__bridge_retained void *)check;
    }
}

int32_t mg_owner_poll(void *ptr) {
    return ((__bridge MGOwnerCheck *)ptr).outcome;
}

void mg_owner_end(void *ptr) {
    MGOwnerCheck *check = (__bridge_transfer MGOwnerCheck *)ptr;
    [check.context invalidate];
}

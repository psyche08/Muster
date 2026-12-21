// What musterd needs from the OS for the owner's own API keys and for Screen
// Recording: musterd's own login-keychain items (voice input, ADR 0010; the AX
// agent, ADR 0024) and the Screen Recording permission musterd itself holds.
// Buffers handed to Rust are freed with muster_secret_free, which clears them
// first.
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <Security/Security.h>

bool muster_capture_allowed(void) { return CGPreflightScreenCaptureAccess(); }

// Shows the system prompt once; afterwards the person changes it in System
// Settings. Returns whether access is granted now.
bool muster_capture_request(void) { return CGRequestScreenCaptureAccess(); }

static void copy_out(NSData *data, uint8_t **out, size_t *len) {
    *out = malloc(data.length);
    if (!*out) return;
    memcpy(*out, data.bytes, data.length);
    *len = data.length;
}

void muster_secret_free(uint8_t *buffer, size_t len) {
    if (!buffer) return;
    memset_s(buffer, len, 0, len);
    free(buffer);
}

// The file-based login keychain, not the data-protection keychain: musterd has
// no keychain access group. The item's access list trusts the process that
// created it, so only musterd reads it back without a prompt.
static NSMutableDictionary *item_query(const char *service, const char *account) {
    return [@{
        (__bridge id)kSecClass : (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService : @(service),
        (__bridge id)kSecAttrAccount : @(account),
    } mutableCopy];
}

// `label` is what Keychain Access shows: each caller names its own feature.
// An update sets it too, so an item an older build labelled under another
// feature's name is renamed the next time its own key is saved.
int32_t muster_secret_set(const char *service, const char *account, const char *label,
                          const uint8_t *secret, size_t len) {
    @autoreleasepool {
        if (!service || !account || !label || !secret) return errSecParam;
        NSData *data = [NSData dataWithBytes:secret length:len];
        NSString *name = @(label);
        NSMutableDictionary *query = item_query(service, account);
        OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query,
                                        (__bridge CFDictionaryRef) @{
                                            (__bridge id)kSecValueData : data,
                                            (__bridge id)kSecAttrLabel : name,
                                        });
        if (status != errSecItemNotFound) return status;
        query[(__bridge id)kSecValueData] = data;
        query[(__bridge id)kSecAttrLabel] = name;
        return SecItemAdd((__bridge CFDictionaryRef)query, NULL);
    }
}

// Whether the item exists, without reading the secret (no access prompt).
int32_t muster_secret_exists(const char *service, const char *account) {
    @autoreleasepool {
        if (!service || !account) return errSecParam;
        NSMutableDictionary *query = item_query(service, account);
        query[(__bridge id)kSecReturnAttributes] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
        CFTypeRef found = NULL;
        OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &found);
        if (found) CFRelease(found);
        return status;
    }
}

// `interactive` false fails instead of showing an access prompt nobody may
// be at the Mac to answer.
int32_t muster_secret_get(const char *service, const char *account, bool interactive,
                          uint8_t **out, size_t *len) {
    @autoreleasepool {
        *out = NULL;
        *len = 0;
        if (!service || !account) return errSecParam;
        NSMutableDictionary *query = item_query(service, account);
        query[(__bridge id)kSecReturnData] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
        if (!interactive) {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
            query[(__bridge id)kSecUseAuthenticationUI] = (__bridge id)kSecUseAuthenticationUIFail;
#pragma clang diagnostic pop
        }
        CFTypeRef found = NULL;
        OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &found);
        if (status != errSecSuccess) return status;
        NSData *data = CFBridgingRelease(found);
        if (![data isKindOfClass:NSData.class]) return errSecDecode;
        copy_out(data, out, len);
        return *out ? errSecSuccess : errSecAllocate;
    }
}

int32_t muster_secret_delete(const char *service, const char *account) {
    @autoreleasepool {
        if (!service || !account) return errSecParam;
        return SecItemDelete((__bridge CFDictionaryRef)item_query(service, account));
    }
}

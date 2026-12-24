// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Displays/DisplayModel.swift and DisplayController.swift
// (enumeration with NSScreen names, the reconfiguration callback),
// PrivateSymbols.swift (DisplayServices and IOAVService through dlsym),
// DDC.swift (finding a display's IOAVService by its EDID identity) and
// DisplayConfigurator.swift (the display configuration transaction that
// disconnects and reconnects a display, for the session only), under the
// MIT License; the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt. The registry-location route to a
// display's IOAVService and the MCDP29xx provider class come from Muster's
// own DDC adapter of archived ADR 0222
// (`git show 1826043a:src/native/apple/MusterMacShim/Sources/LockedUse/Dimming.m`).
//
// OS adapters only: the display calls of the monitors helper,
// `muster-panel --monitors` (ADR 0017). Rust decides everything:
// which display to read or write and when (muster-monitors, in musterd), the
// DDC/CI frames and whether a reply counts (muster-monitors::ddc), whether a
// level verified (muster-platform's monitors_helper), and whether a display
// may be disconnected (muster-monitors::disconnect, in the helper). Nothing
// here keeps a level, retries or sleeps.
//
// Threads: the helper's main thread makes every call here, except
// muster_monitors_ddc_open, _ddc_provider, _ddc_close and the
// muster_monitors_i2c_* calls, which need only IOKit and run on the helper's
// one serial DDC worker thread. Only they create or use an IOAVService; the
// main thread's muster_monitors_ddc_found looks in the I/O Registry alone.
// The reconfiguration callback is registered on the main thread and arrives
// on its run loop.
//
// Every private symbol is looked up at run time, so a macOS without one
// reports that control as unavailable instead of failing to load.
#import <AppKit/AppKit.h>
#import <ColorSync/ColorSync.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Foundation/Foundation.h>
#import <IOKit/IOKitLib.h>
#import <dlfcn.h>
#import <math.h>
#import <stdlib.h>
#import <string.h>

#define MUSTER_MONITORS_MAX 32

typedef CFTypeRef IOAVServiceRef;

static struct {
    IOAVServiceRef (*av_create)(CFAllocatorRef, io_service_t);
    IOReturn (*av_read)(IOAVServiceRef, uint32_t, uint32_t, void *, uint32_t);
    IOReturn (*av_write)(IOAVServiceRef, uint32_t, uint32_t, void *, uint32_t);
    CFDictionaryRef (*display_info)(CGDirectDisplayID);
    bool (*ds_can)(CGDirectDisplayID);
    int (*ds_get)(CGDirectDisplayID, float *);
    int (*ds_set)(CGDirectDisplayID, float);
    CGError (*configure_enabled)(CGDisplayConfigRef, CGDirectDisplayID, bool);
} api;

static void load(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        void *iokit = dlopen("/System/Library/Frameworks/IOKit.framework/IOKit", RTLD_NOW | RTLD_LOCAL);
        if (iokit) {
            api.av_create = dlsym(iokit, "IOAVServiceCreateWithService");
            api.av_read = dlsym(iokit, "IOAVServiceReadI2C");
            api.av_write = dlsym(iokit, "IOAVServiceWriteI2C");
        }
        void *core = dlopen("/System/Library/Frameworks/CoreDisplay.framework/CoreDisplay", RTLD_NOW | RTLD_LOCAL);
        if (core) api.display_info = dlsym(core, "CoreDisplay_DisplayCreateInfoDictionary");
        void *services = dlopen("/System/Library/PrivateFrameworks/DisplayServices.framework/DisplayServices",
                                RTLD_NOW | RTLD_LOCAL);
        if (services) {
            api.ds_can = dlsym(services, "DisplayServicesCanChangeBrightness");
            api.ds_get = dlsym(services, "DisplayServicesGetBrightness");
            api.ds_set = dlsym(services, "DisplayServicesSetBrightness");
        }
        // The private CoreGraphics call display utilities use to take a
        // display out of the window server's layout as if its cable were
        // pulled, and to put it back. CoreGraphics is loaded already.
        api.configure_enabled = dlsym(RTLD_DEFAULT, "CGSConfigureDisplayEnabled");
    });
}

// ColorSync's display lookups assert that the process is already connected
// to the window server and do not connect it themselves; a CoreGraphics
// display call does (ADR 0004).
static void connect_window_server(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{ (void)CGMainDisplayID(); });
}

// MARK: - The helper's main thread

// Makes this process a background AppKit application: no Dock icon, no menu
// bar, never active, no windows. NSScreen's names stay current only while
// AppKit runs its event loop. Main thread only.
//
// An executable outside a bundle already starts as a prohibited application,
// and AppKit answers NO when asked for the policy it has, so the answer is
// not a failure.
bool muster_monitors_prepare(void) {
    load();
    connect_window_server();
    [NSApplication sharedApplication];
    if (NSApp.activationPolicy != NSApplicationActivationPolicyProhibited) {
        [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
    }
    [NSApp finishLaunching];
    return NSApp != nil;
}

// Runs the main thread's event loop until muster_monitors_stop.
void muster_monitors_run(void) {
    @autoreleasepool {
        [NSApp run];
    }
}

// Ends muster_monitors_run. Any thread.
void muster_monitors_stop(void) {
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSApp stop:nil];
        // `stop:` takes effect after the next event; post one.
        [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined location:NSZeroPoint
                                       modifierFlags:0 timestamp:0 windowNumber:0 context:nil
                                             subtype:0 data1:0 data2:0]
                 atStart:NO];
    });
}

// Runs `work(context)` on the main thread. Any thread.
void muster_monitors_on_main(void *context, void (*work)(void *)) {
    dispatch_async_f(dispatch_get_main_queue(), context, work);
}

// Runs `work(context)` on the main thread after `delay_ns`. Any thread.
void muster_monitors_on_main_after(uint64_t delay_ns, void *context, void (*work)(void *)) {
    int64_t delay = delay_ns > INT64_MAX ? INT64_MAX : (int64_t)delay_ns;
    dispatch_after_f(dispatch_time(DISPATCH_TIME_NOW, delay), dispatch_get_main_queue(), context, work);
}

// MARK: - The reconfiguration callback

typedef void (*MusterReconfigured)(uint32_t display, uint32_t flags, void *context);

static MusterReconfigured reconfigured;
static void *reconfigured_context;
static uint32_t registrations;

static void on_reconfiguration(CGDirectDisplayID display, CGDisplayChangeSummaryFlags flags, void *info) {
    (void)info;
    MusterReconfigured callback = reconfigured;
    if (callback) callback(display, (uint32_t)flags, reconfigured_context);
}

// Registers the reconfiguration callback. It is registered once: a second
// call while it is registered changes nothing. CoreGraphics calls it before
// and after each change, several times for one cable event; Rust decides
// which calls matter. True while it is registered.
bool muster_monitors_watch(MusterReconfigured callback, void *context) {
    if (registrations > 0) return true;
    connect_window_server();
    reconfigured = callback;
    reconfigured_context = context;
    if (CGDisplayRegisterReconfigurationCallback(on_reconfiguration, NULL) != kCGErrorSuccess) {
        reconfigured = NULL;
        reconfigured_context = NULL;
        return false;
    }
    registrations = 1;
    return true;
}

// How many times the callback is registered now: 0 or 1.
uint32_t muster_monitors_watching(void) {
    return registrations;
}

// Removes the callback, if it is registered.
void muster_monitors_unwatch(void) {
    if (registrations == 0) return;
    CGDisplayRemoveReconfigurationCallback(on_reconfiguration, NULL);
    registrations = 0;
    reconfigured = NULL;
    reconfigured_context = NULL;
}

// MARK: - Enumeration

// One online display. Rust mirrors this layout (`RawMonitor`).
typedef struct {
    uint32_t id;
    char uuid[48];
    char name[256];
    bool named;
    bool built_in;
    bool main;
    bool active;
    bool asleep;
    uint32_t points_width;
    uint32_t points_height;
    uint32_t pixels_width;
    uint32_t pixels_height;
    double refresh_hz;
    double width_mm;
    double height_mm;
    uint32_t vendor;
    uint32_t model;
    uint32_t serial;
} MusterMonitor;

static bool uuid_of(CGDirectDisplayID display, char *out, size_t size) {
    CFUUIDRef uuid = CGDisplayCreateUUIDFromDisplayID(display);
    if (!uuid) return false;
    CFStringRef text = CFUUIDCreateString(kCFAllocatorDefault, uuid);
    CFRelease(uuid);
    if (!text) return false;
    bool ok = CFStringGetCString(text, out, (CFIndex)size, kCFStringEncodingASCII);
    CFRelease(text);
    return ok;
}

// Copies as much of `text` as fits, whole characters only.
static bool copy_utf8(NSString *text, char *out, size_t size) {
    if (![text isKindOfClass:NSString.class] || size == 0) return false;
    NSUInteger used = 0;
    [text getBytes:out maxLength:size - 1 usedLength:&used encoding:NSUTF8StringEncoding
           options:0 range:NSMakeRange(0, text.length) remainingRange:NULL];
    out[used] = 0;
    return used > 0;
}

static uint32_t clamp_u32(double value) {
    if (!(value > 0)) return 0;
    if (value >= (double)UINT32_MAX) return UINT32_MAX;
    return (uint32_t)llround(value);
}

static bool listed(CGDirectDisplayID display, const CGDirectDisplayID *displays, uint32_t count) {
    for (uint32_t i = 0; i < count; i++) {
        if (displays[i] == display) return true;
    }
    return false;
}

// Describes up to `capacity` online displays into `out`; returns how many.
// `NSScreen.localizedName` is the only human-readable name, and NSScreen is
// keyed by its own identifiers, so the two are joined through the screen's
// `NSScreenNumber`. A display with no screen (asleep, mirrored, disconnected)
// has no name; Rust's caller supplies a fallback. Main thread only.
uint32_t muster_monitors_list(MusterMonitor *out, uint32_t capacity) {
    @autoreleasepool {
        connect_window_server();
        CGDirectDisplayID online[MUSTER_MONITORS_MAX];
        CGDisplayCount count = 0;
        if (CGGetOnlineDisplayList(MUSTER_MONITORS_MAX, online, &count) != kCGErrorSuccess) return 0;
        CGDirectDisplayID active[MUSTER_MONITORS_MAX];
        CGDisplayCount active_count = 0;
        if (CGGetActiveDisplayList(MUSTER_MONITORS_MAX, active, &active_count) != kCGErrorSuccess) active_count = 0;
        NSMutableDictionary<NSNumber *, NSString *> *names = [NSMutableDictionary dictionary];
        for (NSScreen *screen in NSScreen.screens) {
            NSNumber *number = screen.deviceDescription[@"NSScreenNumber"];
            NSString *name = screen.localizedName;
            if ([number isKindOfClass:NSNumber.class] && name) names[number] = name;
        }
        uint32_t written = 0;
        for (uint32_t i = 0; i < count && written < capacity; i++) {
            CGDirectDisplayID display = online[i];
            MusterMonitor *monitor = &out[written];
            memset(monitor, 0, sizeof *monitor);
            if (!uuid_of(display, monitor->uuid, sizeof monitor->uuid)) continue;
            monitor->id = display;
            monitor->named = copy_utf8(names[@(display)], monitor->name, sizeof monitor->name);
            monitor->built_in = CGDisplayIsBuiltin(display) != 0;
            monitor->main = CGDisplayIsMain(display) != 0;
            monitor->active = listed(display, active, active_count);
            monitor->asleep = CGDisplayIsAsleep(display) != 0;
            CGSize points = CGDisplayBounds(display).size;
            CGSize pixels = points;
            CGDisplayModeRef mode = CGDisplayCopyDisplayMode(display);
            if (mode) {
                points = CGSizeMake(CGDisplayModeGetWidth(mode), CGDisplayModeGetHeight(mode));
                pixels = CGSizeMake(CGDisplayModeGetPixelWidth(mode), CGDisplayModeGetPixelHeight(mode));
                monitor->refresh_hz = CGDisplayModeGetRefreshRate(mode);
                CGDisplayModeRelease(mode);
            }
            monitor->points_width = clamp_u32(points.width);
            monitor->points_height = clamp_u32(points.height);
            monitor->pixels_width = clamp_u32(pixels.width);
            monitor->pixels_height = clamp_u32(pixels.height);
            CGSize physical = CGDisplayScreenSize(display);
            monitor->width_mm = physical.width;
            monitor->height_mm = physical.height;
            monitor->vendor = CGDisplayVendorNumber(display);
            monitor->model = CGDisplayModelNumber(display);
            monitor->serial = CGDisplaySerialNumber(display);
            written++;
        }
        return written;
    }
}

// The display CoreGraphics knows by this UUID, online or not, or 0. A
// display this process disconnected may no longer resolve (device step M6).
uint32_t muster_monitors_display_any(const char *uuid_text) {
    if (!uuid_text) return 0;
    connect_window_server();
    CFStringRef text = CFStringCreateWithCString(kCFAllocatorDefault, uuid_text, kCFStringEncodingASCII);
    if (!text) return 0;
    CFUUIDRef uuid = CFUUIDCreateFromString(kCFAllocatorDefault, text);
    CFRelease(text);
    if (!uuid) return 0;
    CGDirectDisplayID display = CGDisplayGetDisplayIDFromUUID(uuid);
    CFRelease(uuid);
    return display;
}

// The online display with this UUID, or 0. A display ID is only a live
// handle, so every operation resolves it again.
uint32_t muster_monitors_display(const char *uuid_text) {
    CGDirectDisplayID display = muster_monitors_display_any(uuid_text);
    if (display == kCGNullDirectDisplay) return 0;
    CGDirectDisplayID online[MUSTER_MONITORS_MAX];
    CGDisplayCount count = 0;
    if (CGGetOnlineDisplayList(MUSTER_MONITORS_MAX, online, &count) != kCGErrorSuccess) return 0;
    return listed(display, online, count) ? display : 0;
}

// The UUID CoreGraphics gives this display ID, written into `out`. False
// when it knows no display by that ID. Main thread only.
bool muster_monitors_uuid(uint32_t display, char *out, size_t size) {
    if (size == 0) return false;
    out[0] = 0;
    connect_window_server();
    return uuid_of(display, out, size);
}

// Writes up to `capacity` active display IDs into `out`, read now; returns
// how many. Main thread only.
uint32_t muster_monitors_active(uint32_t *out, uint32_t capacity) {
    connect_window_server();
    CGDirectDisplayID active[MUSTER_MONITORS_MAX];
    CGDisplayCount count = 0;
    if (CGGetActiveDisplayList(MUSTER_MONITORS_MAX, active, &count) != kCGErrorSuccess) return 0;
    uint32_t written = 0;
    for (uint32_t i = 0; i < count && written < capacity; i++) out[written++] = active[i];
    return written;
}

// MARK: - Display configuration

// Whether the display configuration call could be found.
bool muster_monitors_configuration_loaded(void) {
    load();
    return api.configure_enabled != NULL;
}

// Where muster_monitors_configure stopped.
enum {
    MUSTER_CONFIGURE_MISSING = 0,
    MUSTER_CONFIGURE_BEGIN = 1,
    MUSTER_CONFIGURE_ENABLE = 2,
    MUSTER_CONFIGURE_COMPLETE = 3,
};

// Takes `display` out of the window server's layout (`enabled` false) or
// puts it back (`enabled` true) in one display configuration transaction,
// completed for this login session only: a logout or a restart brings every
// display back, which is the safe way to be wrong. Returns kCGErrorSuccess
// or the failing call's CGError, with `*step` naming that call; a call that
// fails before completion cancels the transaction. Rust decides whether the
// call may be made (the last-display guard); nothing here checks. Main
// thread only.
int32_t muster_monitors_configure(uint32_t display, bool enabled, uint32_t *step) {
    load();
    *step = MUSTER_CONFIGURE_MISSING;
    if (!api.configure_enabled) return kCGErrorNotImplemented;
    connect_window_server();
    *step = MUSTER_CONFIGURE_BEGIN;
    CGDisplayConfigRef config = NULL;
    CGError error = CGBeginDisplayConfiguration(&config);
    if (error != kCGErrorSuccess) return error;
    if (!config) return kCGErrorFailure;
    *step = MUSTER_CONFIGURE_ENABLE;
    error = api.configure_enabled(config, display, enabled);
    if (error != kCGErrorSuccess) {
        CGCancelDisplayConfiguration(config);
        return error;
    }
    *step = MUSTER_CONFIGURE_COMPLETE;
    return CGCompleteDisplayConfiguration(config, kCGConfigureForSession);
}

// MARK: - DisplayServices

// Whether DisplayServices could be loaded at all.
bool muster_monitors_ds_loaded(void) {
    load();
    return api.ds_get && api.ds_set;
}

// Whether DisplayServices can set this display's level. A macOS without
// DisplayServicesCanChangeBrightness falls back to the built-in display, and
// only when it answers a read.
bool muster_monitors_ds_can(uint32_t display) {
    load();
    if (!api.ds_get || !api.ds_set) return false;
    if (api.ds_can) return api.ds_can(display);
    float level = 0;
    return CGDisplayIsBuiltin(display) && api.ds_get(display, &level) == 0;
}

bool muster_monitors_ds_get(uint32_t display, float *level) {
    load();
    return api.ds_get && api.ds_get(display, level) == 0;
}

bool muster_monitors_ds_set(uint32_t display, float level) {
    load();
    return api.ds_set && api.ds_set(display, level) == 0;
}

// MARK: - Gamma

// How many entries the display's transfer table takes; 0 without one.
uint32_t muster_monitors_gamma_capacity(uint32_t display) {
    return CGDisplayGammaTableCapacity(display);
}

// The display's live transfer table, up to `capacity` entries per channel.
bool muster_monitors_gamma_read(uint32_t display, float *red, float *green, float *blue, uint32_t capacity,
                                uint32_t *count) {
    *count = 0;
    return CGGetDisplayTransferByTable(display, capacity, red, green, blue, count) == kCGErrorSuccess &&
        *count > 0;
}

// Sets the display's transfer table. macOS puts the ColorSync table back
// when this process ends, however it ends (archived ADR 0223 decision 4).
bool muster_monitors_gamma_write(uint32_t display, const float *red, const float *green, const float *blue,
                                 uint32_t count) {
    return CGSetDisplayTransferByTable(display, count, red, green, blue) == kCGErrorSuccess;
}

// MARK: - DDC/CI over IOAVService

// Whether the IOAVService I2C calls could be loaded at all.
bool muster_monitors_ddc_loaded(void) {
    load();
    return api.av_create && api.av_read && api.av_write;
}

// What the DDC worker needs to find a display's I2C channel without a
// display call: where its framebuffer sits in the I/O Registry (CoreDisplay,
// a display call), its EDID identity, and whether it is the only external
// display online. False for the built-in display or without IOAVService.
// Main thread only.
bool muster_monitors_ddc_route(uint32_t display, char *location, size_t size, uint32_t *vendor,
                               uint32_t *model, uint32_t *serial, bool *sole_external) {
    load();
    if (size > 0) location[0] = 0;
    *vendor = *model = *serial = 0;
    *sole_external = false;
    if (!muster_monitors_ddc_loaded() || CGDisplayIsBuiltin(display)) return false;
    @autoreleasepool {
        if (api.display_info) {
            NSDictionary *info = CFBridgingRelease(api.display_info(display));
            NSString *path = [info isKindOfClass:NSDictionary.class] ? info[@"IODisplayLocation"] : nil;
            if ([path isKindOfClass:NSString.class] &&
                ![path getCString:location maxLength:size encoding:NSUTF8StringEncoding] && size > 0) {
                location[0] = 0;
            }
        }
    }
    *vendor = CGDisplayVendorNumber(display);
    *model = CGDisplayModelNumber(display);
    *serial = CGDisplaySerialNumber(display);
    CGDirectDisplayID online[MUSTER_MONITORS_MAX];
    CGDisplayCount count = 0;
    if (CGGetOnlineDisplayList(MUSTER_MONITORS_MAX, online, &count) == kCGErrorSuccess) {
        uint32_t external = 0;
        bool found = false;
        for (uint32_t i = 0; i < count; i++) {
            if (CGDisplayIsBuiltin(online[i])) continue;
            external++;
            found = found || online[i] == display;
        }
        *sole_external = found && external == 1;
    }
    return true;
}

typedef struct {
    IOAVServiceRef service;
    char provider[64];
} MusterDdc;

static bool string_property(io_registry_entry_t entry, CFStringRef key, CFStringRef wanted) {
    CFTypeRef value = IORegistryEntryCreateCFProperty(entry, key, kCFAllocatorDefault, 0);
    bool equal = value && CFGetTypeID(value) == CFStringGetTypeID() &&
        CFStringCompare(value, wanted, 0) == kCFCompareEqualTo;
    if (value) CFRelease(value);
    return equal;
}

static bool external_proxy(io_service_t proxy) {
    return string_property(proxy, CFSTR("Location"), CFSTR("External"));
}

// The EPICProviderClass of the proxy's parent: Rust picks the chip address
// from it (0xB7 behind an MCDP29xx bridge).
static void proxy_provider(io_service_t proxy, char *out, size_t size) {
    out[0] = 0;
    io_registry_entry_t parent = MACH_PORT_NULL;
    if (IORegistryEntryGetParentEntry(proxy, kIOServicePlane, &parent) != KERN_SUCCESS) return;
    CFTypeRef provider = IORegistryEntryCreateCFProperty(parent, CFSTR("EPICProviderClass"),
                                                         kCFAllocatorDefault, 0);
    if (provider && CFGetTypeID(provider) == CFStringGetTypeID() &&
        !CFStringGetCString(provider, out, (CFIndex)size, kCFStringEncodingUTF8)) {
        out[0] = 0;
    }
    if (provider) CFRelease(provider);
    IOObjectRelease(parent);
}

static MusterDdc *channel_for(io_service_t proxy) {
    IOAVServiceRef service = api.av_create(kCFAllocatorDefault, proxy);
    if (!service) return NULL;
    MusterDdc *ddc = calloc(1, sizeof(MusterDdc));
    if (!ddc) {
        CFRelease(service);
        return NULL;
    }
    ddc->service = service;
    proxy_provider(proxy, ddc->provider, sizeof ddc->provider);
    return ddc;
}

// ADR 0004's route: the framebuffer at `location`, then the external
// DCPAVServiceProxy that follows it in the service plane. Returns the proxy,
// retained, or MACH_PORT_NULL.
static io_service_t proxy_at_location(const char *location) {
    CFStringRef path = CFStringCreateWithCString(kCFAllocatorDefault, location, kCFStringEncodingUTF8);
    if (!path) return MACH_PORT_NULL;
    io_registry_entry_t adapter = IORegistryEntryCopyFromPath(kIOMainPortDefault, path);
    CFRelease(path);
    if (adapter == MACH_PORT_NULL) return MACH_PORT_NULL;
    uint64_t wanted = 0;
    kern_return_t found_adapter = IORegistryEntryGetRegistryEntryID(adapter, &wanted);
    IOObjectRelease(adapter);
    if (found_adapter != KERN_SUCCESS) return MACH_PORT_NULL;
    io_registry_entry_t root = IORegistryGetRootEntry(kIOMainPortDefault);
    io_iterator_t entries = MACH_PORT_NULL;
    kern_return_t iterating = IORegistryEntryCreateIterator(root, kIOServicePlane,
                                                            kIORegistryIterateRecursively, &entries);
    IOObjectRelease(root);
    if (iterating != KERN_SUCCESS) return MACH_PORT_NULL;
    io_service_t proxy = MACH_PORT_NULL;
    bool under = false;
    io_service_t entry;
    while (proxy == MACH_PORT_NULL && (entry = IOIteratorNext(entries)) != MACH_PORT_NULL) {
        if (IOObjectConformsTo(entry, "IOMobileFramebuffer")) {
            uint64_t id = 0;
            under = IORegistryEntryGetRegistryEntryID(entry, &id) == KERN_SUCCESS && id == wanted;
        } else if (under) {
            io_name_t name;
            if (IORegistryEntryGetName(entry, name) == KERN_SUCCESS && strcmp(name, "DCPAVServiceProxy") == 0 &&
                external_proxy(entry)) {
                proxy = entry;
                continue;
            }
        }
        IOObjectRelease(entry);
    }
    IOObjectRelease(entries);
    return proxy;
}

// Every external AV service proxy, in registry order. The caller releases
// each entry and frees the array.
static io_service_t *external_proxies(uint32_t *count) {
    *count = 0;
    io_iterator_t iterator = MACH_PORT_NULL;
    if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching("DCPAVServiceProxy"), &iterator) !=
        KERN_SUCCESS) {
        return NULL;
    }
    uint32_t capacity = 8;
    io_service_t *found = calloc(capacity, sizeof(io_service_t));
    io_service_t entry;
    while (found && (entry = IOIteratorNext(iterator)) != MACH_PORT_NULL) {
        if (!external_proxy(entry)) {
            IOObjectRelease(entry);
            continue;
        }
        if (*count == capacity) {
            io_service_t *grown = realloc(found, 2 * capacity * sizeof(io_service_t));
            if (!grown) {
                IOObjectRelease(entry);
                break;
            }
            found = grown;
            capacity *= 2;
        }
        found[(*count)++] = entry;
    }
    IOObjectRelease(iterator);
    return found;
}

static void release_all(io_service_t *entries, uint32_t count) {
    for (uint32_t i = 0; i < count; i++) IOObjectRelease(entries[i]);
    free(entries);
}

static bool descends_from(io_registry_entry_t entry, io_registry_entry_t ancestor) {
    io_registry_entry_t cursor = entry;
    IOObjectRetain(cursor);
    while (cursor != MACH_PORT_NULL) {
        if (IOObjectIsEqualTo(cursor, ancestor)) {
            IOObjectRelease(cursor);
            return true;
        }
        io_registry_entry_t parent = MACH_PORT_NULL;
        kern_return_t up = IORegistryEntryGetParentEntry(cursor, kIOServicePlane, &parent);
        IOObjectRelease(cursor);
        if (up != KERN_SUCCESS) return false;
        cursor = parent;
    }
    return false;
}

// The framebuffer whose EDID identity matches, when exactly one does.
// Plenty of panels report no serial, and CoreGraphics then reports 0; a
// serial is compared only when both sides have one.
static io_registry_entry_t framebuffer_matching(uint32_t vendor, uint32_t model, uint32_t serial) {
    const char *classes[] = {"AppleCLCD2", "IOMobileFramebufferShim", "AppleCLCD"};
    for (size_t c = 0; c < sizeof classes / sizeof classes[0]; c++) {
        io_iterator_t iterator = MACH_PORT_NULL;
        if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching(classes[c]), &iterator) !=
            KERN_SUCCESS) {
            continue;
        }
        io_registry_entry_t match = MACH_PORT_NULL;
        uint32_t matches = 0;
        io_registry_entry_t entry;
        while ((entry = IOIteratorNext(iterator)) != MACH_PORT_NULL) {
            bool matched = false;
            @autoreleasepool {
                NSDictionary *attributes = CFBridgingRelease(IORegistryEntryCreateCFProperty(
                    entry, CFSTR("DisplayAttributes"), kCFAllocatorDefault, 0));
                NSDictionary *product =
                    [attributes isKindOfClass:NSDictionary.class] ? attributes[@"ProductAttributes"] : nil;
                if ([product isKindOfClass:NSDictionary.class]) {
                    NSNumber *product_id = product[@"ProductID"];
                    NSNumber *manufacturer = product[@"LegacyManufacturerID"];
                    NSNumber *serial_number = product[@"SerialNumber"];
                    bool product_matches =
                        [product_id isKindOfClass:NSNumber.class] && product_id.unsignedIntValue == model;
                    bool vendor_matches = ![manufacturer isKindOfClass:NSNumber.class] ||
                        manufacturer.unsignedIntValue == vendor;
                    bool serial_matches = ![serial_number isKindOfClass:NSNumber.class] || serial == 0 ||
                        serial_number.unsignedIntValue == serial;
                    matched = product_matches && vendor_matches && serial_matches;
                }
            }
            if (matched && matches++ == 0) {
                match = entry;
            } else {
                IOObjectRelease(entry);
            }
        }
        IOObjectRelease(iterator);
        if (matches == 1) return match;
        if (match != MACH_PORT_NULL) IOObjectRelease(match);
        // Identical panels cannot be told apart this way.
        if (matches > 1) return MACH_PORT_NULL;
    }
    return MACH_PORT_NULL;
}

// Flowbar's route: the external AV service in the framebuffer's
// display-controller subtree. The framebuffer and its proxy are siblings
// under one node, so the search starts at the framebuffer and widens up to
// four levels; two candidates at one level are ambiguous. Returns the proxy,
// retained, or MACH_PORT_NULL.
static io_service_t proxy_by_identity(uint32_t vendor, uint32_t model, uint32_t serial) {
    io_registry_entry_t framebuffer = framebuffer_matching(vendor, model, serial);
    if (framebuffer == MACH_PORT_NULL) return MACH_PORT_NULL;
    uint32_t count = 0;
    io_service_t *proxies = external_proxies(&count);
    io_service_t proxy = MACH_PORT_NULL;
    io_registry_entry_t cursor = framebuffer;
    for (int level = 0; level < 4 && proxies && cursor != MACH_PORT_NULL; level++) {
        io_service_t found = MACH_PORT_NULL;
        uint32_t matches = 0;
        for (uint32_t i = 0; i < count; i++) {
            if (descends_from(proxies[i], cursor)) {
                matches++;
                found = proxies[i];
            }
        }
        if (matches > 1) break;
        if (matches == 1) {
            IOObjectRetain(found);
            proxy = found;
            break;
        }
        io_registry_entry_t parent = MACH_PORT_NULL;
        kern_return_t up = IORegistryEntryGetParentEntry(cursor, kIOServicePlane, &parent);
        IOObjectRelease(cursor);
        cursor = up == KERN_SUCCESS ? parent : MACH_PORT_NULL;
    }
    if (cursor != MACH_PORT_NULL) IOObjectRelease(cursor);
    if (proxies) release_all(proxies, count);
    return proxy;
}

// The last resort: the only external display and the only external AV
// service belong together. Registry order cannot tell identical monitors
// apart, so it is used only when both sides are unique. Returns the proxy,
// retained, or MACH_PORT_NULL.
static io_service_t proxy_sole(void) {
    uint32_t count = 0;
    io_service_t *proxies = external_proxies(&count);
    io_service_t proxy = MACH_PORT_NULL;
    if (proxies && count == 1) {
        IOObjectRetain(proxies[0]);
        proxy = proxies[0];
    }
    if (proxies) release_all(proxies, count);
    return proxy;
}

// Takes a retained proxy from one of the routes above.
static bool release_found(io_service_t proxy) {
    if (proxy == MACH_PORT_NULL) return false;
    IOObjectRelease(proxy);
    return true;
}

// Takes a retained proxy from one of the routes above.
static MusterDdc *channel_from(io_service_t proxy) {
    if (proxy == MACH_PORT_NULL) return NULL;
    MusterDdc *ddc = channel_for(proxy);
    IOObjectRelease(proxy);
    return ddc;
}

// Whether a display, described by a muster_monitors_ddc_route, has an
// external AV service proxy: the routes of muster_monitors_ddc_open, looked
// up in the I/O Registry only. No IOAVService is created and no I2C traffic
// is sent, so the main thread may ask while it lists the displays.
bool muster_monitors_ddc_found(const char *location, uint32_t vendor, uint32_t model, uint32_t serial,
                               bool sole_external) {
    if (!muster_monitors_ddc_loaded()) return false;
    bool found = false;
    @autoreleasepool {
        if (location && location[0]) found = release_found(proxy_at_location(location));
        if (!found && model != 0) found = release_found(proxy_by_identity(vendor, model, serial));
        if (!found && sole_external) found = release_found(proxy_sole());
    }
    return found;
}

// The display's DDC/CI channel, found from a muster_monitors_ddc_route, or
// NULL. A waking display creates its I2C service again and the old handle
// stops answering; opening again finds the new one once it exists. No I2C
// traffic. Any thread, but it creates an IOAVService, so the helper calls it
// only on its DDC worker.
void *muster_monitors_ddc_open(const char *location, uint32_t vendor, uint32_t model, uint32_t serial,
                               bool sole_external) {
    if (!muster_monitors_ddc_loaded()) return NULL;
    MusterDdc *ddc = NULL;
    @autoreleasepool {
        if (location && location[0]) ddc = channel_from(proxy_at_location(location));
        if (!ddc && model != 0) ddc = channel_from(proxy_by_identity(vendor, model, serial));
        if (!ddc && sole_external) ddc = channel_from(proxy_sole());
    }
    return ddc;
}

// The channel's provider class, empty when it has none.
bool muster_monitors_ddc_provider(void *handle, char *out, size_t size) {
    MusterDdc *ddc = handle;
    if (!ddc || size == 0) return false;
    strlcpy(out, ddc->provider, size);
    return true;
}

void muster_monitors_ddc_close(void *handle) {
    MusterDdc *ddc = handle;
    if (!ddc) return;
    CFRelease(ddc->service);
    free(ddc);
}

// One I2C write of `bytes` to `chip` at `data_address`. Returns the IOReturn.
int32_t muster_monitors_i2c_write(void *handle, uint32_t chip, uint32_t data_address, const uint8_t *bytes,
                                  uint32_t length) {
    MusterDdc *ddc = handle;
    if (!ddc || !api.av_write) return kIOReturnNotOpen;
    return api.av_write(ddc->service, chip, data_address, (void *)bytes, length);
}

// One I2C read of `length` bytes from `chip` at `data_address`. Returns the
// IOReturn.
int32_t muster_monitors_i2c_read(void *handle, uint32_t chip, uint32_t data_address, uint8_t *bytes,
                                 uint32_t length) {
    MusterDdc *ddc = handle;
    if (!ddc || !api.av_read) return kIOReturnNotOpen;
    return api.av_read(ddc->service, chip, data_address, bytes, length);
}

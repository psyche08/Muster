// Notifications are hints only. Never retain a window or read a conversation.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>

typedef void (*DiscoveryWake)(int32_t, const char *);
static DiscoveryWake wake;

// One subscription for the lifetime of the daemon, shared across bridge restarts.
void muster_discovery_start(DiscoveryWake callback) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        wake = callback;
        NSNotificationCenter *center = NSWorkspace.sharedWorkspace.notificationCenter;
        for (NSString *name in @[NSWorkspaceDidLaunchApplicationNotification,
                                 NSWorkspaceDidTerminateApplicationNotification,
                                 NSWorkspaceDidActivateApplicationNotification,
                                 NSWorkspaceDidUnhideApplicationNotification]) {
            [center addObserverForName:name object:nil queue:nil usingBlock:^(NSNotification *note) {
                NSRunningApplication *app = note.userInfo[NSWorkspaceApplicationKey];
                if (app.processIdentifier > 0)
                    callback(app.processIdentifier, app.executableURL.fileSystemRepresentation ?: "");
            }];
        }
    });
}

static void windowChanged(AXObserverRef observer, AXUIElementRef element,
                          CFStringRef name, void *context) {
    // Only the numeric PID crosses the callback. No borrowed context can
    // outlive deregistration, even if a callback is already in flight.
    wake((int32_t)(intptr_t)context, NULL);
}

AXObserverRef muster_discovery_observe(int32_t pid) {
    AXObserverRef observer = NULL;
    if (!wake || pid <= 0 || AXObserverCreate(pid, windowChanged, &observer) != kAXErrorSuccess)
        return NULL;
    AXUIElementRef app = AXUIElementCreateApplication(pid);
    if (!app) {
        CFRelease(observer);
        return NULL;
    }
    AXUIElementSetMessagingTimeout(app, 0.25);
    CFStringRef names[] = { kAXWindowCreatedNotification, kAXFocusedWindowChangedNotification,
                            kAXMainWindowChangedNotification, kAXUIElementDestroyedNotification,
                            kAXTitleChangedNotification, kAXSelectedChildrenChangedNotification };
    for (size_t i = 0; i < sizeof(names) / sizeof(names[0]); ++i) {
        AXError result = AXObserverAddNotification(observer, app, names[i], (void *)(intptr_t)pid);
        // Require creation and focus. Other notifications vary across apps.
        if (i < 2 && result != kAXErrorSuccess) {
            CFRelease(app);
            CFRelease(observer);
            return NULL;
        }
    }
    CFRelease(app);
    CFRunLoopAddSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), kCFRunLoopCommonModes);
    return observer;
}

void muster_discovery_remove(AXObserverRef observer) {
    CFRunLoopRemoveSource(CFRunLoopGetMain(), AXObserverGetRunLoopSource(observer), kCFRunLoopCommonModes);
    CFRelease(observer);
}

// AppKit owns placement, tinting and the secondary-click menu. All text,
// badge choices and sharing actions come from the projected model.
#import <AppKit/AppKit.h>

typedef struct {
    int32_t command;
    uint32_t display;
    double x, y, height;
    uint64_t revision;
} StatusEvent;

typedef void (*StatusCallback)(void *, StatusEvent);

@interface MusterGPUIStatus: NSObject
@property(nonatomic, strong) NSStatusItem *item;
@property(nonatomic, strong) NSMenu *menu;
@property(nonatomic) void *context;
@property(nonatomic) StatusCallback send;
@property(nonatomic) uint64_t revision;
@end

@implementation MusterGPUIStatus
- (void)command:(NSMenuItem *)entry {
    if (!self.context) return;
    self.send(self.context, (StatusEvent){ .command = (int32_t)entry.tag,
                                         .revision = [entry.representedObject unsignedLongLongValue] });
}
- (void)press:(NSStatusBarButton *)button {
    if (!self.context) return;
    NSEvent *event = NSApp.currentEvent;
    if (event.type == NSEventTypeRightMouseUp ||
        (event.modifierFlags & NSEventModifierFlagControl)) {
        [self.menu popUpMenuPositioningItem:nil atLocation:NSMakePoint(0, button.bounds.size.height)
                                   inView:button];
        return;
    }
    NSWindow *window = button.window;
    NSScreen *screen = window.screen;
    if (!screen) return;
    NSRect visible = screen.visibleFrame;
    CGFloat left = NSMinX(visible) + 6;
    CGFloat right = MAX(left, NSMaxX(visible) - 366);
    CGFloat top = MIN(NSMinY(window.frame), NSMaxY(visible)) - 4;
    self.send(self.context, (StatusEvent){
        .display = [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue],
        .x = MIN(right, MAX(left, NSMidX(window.frame) - 180)) - NSMinX(screen.frame),
        .y = NSMaxY(screen.frame) - top,
        .height = MIN(604, MAX(160, top - NSMinY(visible) - 6))
    });
}
@end

void *muster_status_create(void *context, StatusCallback send) {
    MusterGPUIStatus *s = [MusterGPUIStatus new];
    s.context = context;
    s.send = send;
    s.item = [NSStatusBar.systemStatusBar statusItemWithLength:NSSquareStatusItemLength];
    if (!s.item.button) return NULL;
    s.item.button.target = s;
    s.item.button.action = @selector(press:);
    [s.item.button sendActionOn:NSEventMaskLeftMouseUp | NSEventMaskRightMouseUp];
    return (__bridge_retained void *)s;
}

void muster_status_destroy(void *handle) {
    MusterGPUIStatus *s = (__bridge_transfer MusterGPUIStatus *)handle;
    s.context = NULL;
    s.item.button.target = nil;
    [s.menu cancelTracking];
    [NSStatusBar.systemStatusBar removeStatusItem:s.item];
}

void muster_status_press(void *handle) {
    MusterGPUIStatus *s = (__bridge MusterGPUIStatus *)handle;
    [s press:s.item.button];
}

static void entry(MusterGPUIStatus *s, const char *title, NSInteger tag) {
    if (!*title) return;
    NSString *label = [NSString stringWithUTF8String:title];
    NSMenuItem *item = [s.menu addItemWithTitle:label action:@selector(command:) keyEquivalent:@""];
    item.tag = tag;
    item.representedObject = @(s.revision);
    item.target = s;
}

void muster_status_update(void *handle, const char *label, const char *open, const char *settings,
                          const char *sharing, const char *quit, uint64_t revision) {
    MusterGPUIStatus *s = (__bridge MusterGPUIStatus *)handle;
    NSString *text = [NSString stringWithUTF8String:label];
    s.item.button.toolTip = text;
    s.item.button.accessibilityLabel = text;
    [s.menu cancelTracking];
    s.revision = revision;
    s.menu = [NSMenu new];
    entry(s, open, 1);
    entry(s, settings, 2);
    entry(s, sharing, 3);
    [s.menu addItem:NSMenuItem.separatorItem];
    entry(s, quit, 4);
}

typedef struct { const uint8_t *bytes; size_t len; } Glyph;
void muster_status_icon(void *handle, const Glyph *glyphs) {
    MusterGPUIStatus *s = (__bridge MusterGPUIStatus *)handle;
    NSMutableArray<NSImage *> *layers = [NSMutableArray new];
    for (int i = 0; i < 5; i++) {
        if (!glyphs[i].len) continue;
        NSData *data = [NSData dataWithBytes:glyphs[i].bytes length:glyphs[i].len];
        NSImage *layer = [[NSImage alloc] initWithData:data];
        if (!layer) return;
        [layers addObject:layer];
    }
    NSImage *image = [NSImage imageWithSize:NSMakeSize(18, 18) flipped:NO drawingHandler:^BOOL(NSRect rect) {
        NSUInteger i = 0;
        for (NSImage *layer in layers) {
            [layer drawInRect:rect fromRect:NSZeroRect
                    operation:(i++ % 2 ? NSCompositingOperationDestinationOut : NSCompositingOperationSourceOver)
                     fraction:1.0];
        }
        return YES;
    }];
    image.template = YES;
    s.item.button.image = image;
}

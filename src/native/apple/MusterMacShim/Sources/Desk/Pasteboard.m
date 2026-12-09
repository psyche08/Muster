// Portions of this file are ported from Flowbar's
// Sources/Flowbar/Universal/DeskClipboard.swift (`DeskPasteboard`: reading
// each pasteboard item's representations by type, and writing a received
// clip as new pasteboard items after clearing the board), under the MIT
// License; the copyright notice and license text are in
// docs/third-party/flowbar-MIT.txt.
//
// OS adapters only: the pasteboard calls of the desk's pasteboard helper,
// `muster-panel --desk-pasteboard` (ADR 0431). Rust decides everything in
// muster-desk's `clipboard` module: when to read, which types to read and
// whether to send them, what to write and the marker on a remote write.
// Nothing here filters, keeps a value, retries or waits.
//
// Threads: the helper's main thread makes every call. A board is an
// NSPasteboard retained by the handle `muster_pasteboard_open` returns: the
// general pasteboard, or a named one (tests use a private name, never the
// general board). Strings and bytes reach Rust through callbacks that copy
// them before returning. No Objective-C exception crosses into Rust: a call
// that raises answers as if it found nothing.
#import <AppKit/AppKit.h>
#import <stdbool.h>
#import <stdint.h>

typedef void (*muster_pasteboard_string_fn)(void *context, const char *utf8);
typedef void (*muster_pasteboard_bytes_fn)(void *context, const uint8_t *bytes, size_t length);

static NSPasteboard *board_of(void *board) {
    return (__bridge NSPasteboard *)board;
}

// The general pasteboard for a NULL or empty name, else the named one.
// Release it with muster_pasteboard_close.
void *muster_pasteboard_open(const char *name) {
    @autoreleasepool {
        @try {
            NSPasteboard *board;
            if (name && name[0]) {
                NSString *named = [NSString stringWithUTF8String:name];
                if (!named) return NULL;
                board = [NSPasteboard pasteboardWithName:named];
            } else {
                board = NSPasteboard.generalPasteboard;
            }
            return board ? (void *)CFBridgingRetain(board) : NULL;
        } @catch (NSException *exception) {
            return NULL;
        }
    }
}

void muster_pasteboard_close(void *board) {
    if (board) CFBridgingRelease(board);
}

// Frees a named board everywhere once every process released it. Tests
// only: the general pasteboard is never released.
void muster_pasteboard_release_globally(void *board) {
    @autoreleasepool {
        @try {
            NSPasteboard *pasteboard = board_of(board);
            if (![pasteboard.name isEqualToString:NSPasteboardNameGeneral]) [pasteboard releaseGlobally];
        } @catch (NSException *exception) {
        }
    }
}

int64_t muster_pasteboard_change_count(void *board) {
    @autoreleasepool {
        @try {
            return (int64_t)board_of(board).changeCount;
        } @catch (NSException *exception) {
            return -1;
        }
    }
}

static void each_type(NSArray<NSPasteboardType> *types, muster_pasteboard_string_fn each, void *context) {
    for (NSPasteboardType type in types) {
        const char *utf8 = type.UTF8String;
        if (utf8) each(context, utf8);
    }
}

// The types the board itself lists.
void muster_pasteboard_types(void *board, muster_pasteboard_string_fn each, void *context) {
    @autoreleasepool {
        @try {
            each_type(board_of(board).types ?: @[], each, context);
        } @catch (NSException *exception) {
        }
    }
}

uint32_t muster_pasteboard_item_count(void *board) {
    @autoreleasepool {
        @try {
            NSUInteger count = board_of(board).pasteboardItems.count;
            return count > UINT32_MAX ? UINT32_MAX : (uint32_t)count;
        } @catch (NSException *exception) {
            return 0;
        }
    }
}

static NSPasteboardItem *item_at(void *board, uint32_t index) {
    NSArray<NSPasteboardItem *> *items = board_of(board).pasteboardItems;
    return index < items.count ? items[index] : nil;
}

// One item's types, in the board's order. False past the last item.
bool muster_pasteboard_item_types(void *board, uint32_t index, muster_pasteboard_string_fn each, void *context) {
    @autoreleasepool {
        @try {
            NSPasteboardItem *item = item_at(board, index);
            if (!item) return false;
            each_type(item.types ?: @[], each, context);
            return true;
        } @catch (NSException *exception) {
            return false;
        }
    }
}

// One representation's bytes, handed to `got` once. False if the item or
// its owner has none. A lazy owner may take long to answer: the helper's
// client bounds every call.
bool muster_pasteboard_data(void *board, uint32_t index, const char *type, muster_pasteboard_bytes_fn got,
                            void *context) {
    @autoreleasepool {
        @try {
            NSString *uti = type ? [NSString stringWithUTF8String:type] : nil;
            NSPasteboardItem *item = item_at(board, index);
            if (!uti || !item) return false;
            NSData *data = [item dataForType:uti];
            if (!data) return false;
            got(context, data.bytes, data.length);
            return true;
        } @catch (NSException *exception) {
            return false;
        }
    }
}

// Clears the board and writes `items` new items. Item i has counts[i]
// representations, taken in order from `types`, `bytes` and `lengths`.
bool muster_pasteboard_write(void *board, uint32_t items, const uint32_t *counts, const char *const *types,
                             const uint8_t *const *bytes, const size_t *lengths) {
    @autoreleasepool {
        @try {
            NSMutableArray<NSPasteboardItem *> *objects = [NSMutableArray arrayWithCapacity:items];
            size_t next = 0;
            for (uint32_t i = 0; i < items; i++) {
                NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
                for (uint32_t j = 0; j < counts[i]; j++, next++) {
                    NSString *uti = [NSString stringWithUTF8String:types[next]];
                    NSData *data = [NSData dataWithBytes:bytes[next] length:lengths[next]];
                    if (!uti || ![item setData:data forType:uti]) return false;
                }
                [objects addObject:item];
            }
            NSPasteboard *pasteboard = board_of(board);
            [pasteboard clearContents];
            return [pasteboard writeObjects:objects];
        } @catch (NSException *exception) {
            return false;
        }
    }
}

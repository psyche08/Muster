// Desk input shim (ADR 0424): OS calls only. Rust decides modes, routing,
// keys and safety policy (R8, R9); this file adds only the safety mechanisms
// of R10 that must keep working while the engine is stalled.
//
// Clean-room implementation of docs/DESK_INPUT_SPEC.md sections 2.3, 4 and
// the shim side of section 5. Threads:
// - the engine thread (Rust) calls every function with a handle (R37);
// - T1, the tap thread, runs the event tap and is the only ring producer;
// - T2, a private serial queue, runs the watchdog and performs restores.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <Carbon/Carbon.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/hidsystem/IOHIDLib.h>
#import <IOKit/hidsystem/IOHIDParameter.h>
#import <IOKit/hidsystem/IOHIDShared.h>
#import <IOKit/hidsystem/IOLLEvent.h>
#import <dispatch/dispatch.h>
#import <math.h>
#import <pthread.h>
#import <stdatomic.h>
#import <stdlib.h>
#import <string.h>
#import <time.h>
#import <unistd.h>

// The test build defines MUSTER_INPUT_TEST_SEAM on the command line; the
// library build does not, so it exports no muster_input_test_* symbol.
#import "DeskInput.h"
// R74: the session dictionary reading shared with LockedUse/Console.m.
#import "../LockedUse/ConsoleSession.h"

// Every OS call with an effect, so that tests can replace them (spec 8.2).
typedef struct {
  void *ctx;
  void (*post)(void *ctx, CGEventRef event);
  int32_t (*warp)(void *ctx, double x, double y);
  int32_t (*associate)(void *ctx, bool connected);
  int32_t (*hide)(void *ctx);
  int32_t (*show)(void *ctx);
  void (*location)(void *ctx, double *x, double *y);
  void (*console)(void *ctx, mi_console *out);
  bool (*caps_get)(void *ctx, bool *on);
  bool (*caps_set)(void *ctx, bool on);
  CFMachPortRef (*tap_create)(void *ctx, CGEventTapLocation loc, CGEventTapOptions opt,
                              CGEventMask mask, CGEventTapCallBack callback, void *refcon);
  void (*tap_enable)(void *ctx, CFMachPortRef tap, bool enable);
  bool (*tap_is_enabled)(void *ctx, CFMachPortRef tap);
  uint64_t (*tap_mask)(void *ctx, CFMachPortRef tap, uint64_t requested);
} mi_os;

// MARK: - Constants

enum {
  MI_KEYS = 128,           // virtual key codes tracked in bitmaps (R61)
  MI_BUTTONS = 32,         // CG button numbers 0..31 (R58)
  MI_MOTION_RESERVE = 64,  // slots kept for discrete events (R53)
  MI_LAT_WINDOW = 4096,    // callbacks covered by the percentiles (R82)
  MI_LAT_BUCKETS = 513,    // 1 us buckets 0..511, then >= 512 us
  MI_NOTICE_MAX = 16,
  MI_TAP_LIST = 256,       // CGGetEventTapList entries read on T1 setup (R44)
};

static const uint64_t kMs = 1000000ull;
static const uint64_t kWaitT1Ns = 2000000000ull;          // R41, R42: 2 s
static const uint64_t kTickPeriodNs = 200000000ull;      // R81: 200 ms
static const uint64_t kStallNs = 1000000000ull;           // R81: 1 s
static const uint64_t kEnableCheckNs = 1000000000ull;     // R86: once per second
static const uint64_t kConsoleMaxAgeNs = 50000000ull;     // R63, R66: 50 ms

static const uint64_t kMods4 = kCGEventFlagMaskShift | kCGEventFlagMaskControl |
                               kCGEventFlagMaskAlternate | kCGEventFlagMaskCommand;
static const uint64_t kDeviceBits = NX_DEVICELCTLKEYMASK | NX_DEVICELSHIFTKEYMASK |
                                    NX_DEVICERSHIFTKEYMASK | NX_DEVICELCMDKEYMASK |
                                    NX_DEVICERCMDKEYMASK | NX_DEVICELALTKEYMASK |
                                    NX_DEVICERALTKEYMASK | NX_DEVICERCTLKEYMASK;
// R22: the only bits the engine may put on an injected event.
static const uint64_t kAllowedFlags = kCGEventFlagMaskAlphaShift | kMods4 |
                                      kCGEventFlagMaskNumericPad |
                                      kCGEventFlagMaskSecondaryFn | kDeviceBits;
static const uint64_t kMarkerHigh = 0x4D555354ull; // 'MUST' (R38 mi_config.marker)

// R20: the modifier sides. Used by T1's physical tracking (F4) and by
// release_all's shrinking flags (R62); the engine owns every other mapping.
typedef struct {
  uint8_t keycode;
  uint64_t independent;
  uint64_t dependent;
} mi_side;
static const mi_side kSides[] = {
    {0x36, kCGEventFlagMaskCommand, NX_DEVICERCMDKEYMASK},     // kVK_RightCommand
    {0x37, kCGEventFlagMaskCommand, NX_DEVICELCMDKEYMASK},     // kVK_Command
    {0x38, kCGEventFlagMaskShift, NX_DEVICELSHIFTKEYMASK},     // kVK_Shift
    {0x3A, kCGEventFlagMaskAlternate, NX_DEVICELALTKEYMASK},   // kVK_Option
    {0x3B, kCGEventFlagMaskControl, NX_DEVICELCTLKEYMASK},     // kVK_Control
    {0x3C, kCGEventFlagMaskShift, NX_DEVICERSHIFTKEYMASK},     // kVK_RightShift
    {0x3D, kCGEventFlagMaskAlternate, NX_DEVICERALTKEYMASK},   // kVK_RightOption
    {0x3E, kCGEventFlagMaskControl, NX_DEVICERCTLKEYMASK},     // kVK_RightControl
    {0x3F, kCGEventFlagMaskSecondaryFn, 0},                    // kVK_Function
};
enum { MI_SIDES = sizeof(kSides) / sizeof(kSides[0]) };

static const mi_side *mi_side_of(uint16_t keycode) {
  for (int i = 0; i < MI_SIDES; i++)
    if (kSides[i].keycode == keycode) return &kSides[i];
  return NULL;
}

// MARK: - Handle

typedef struct {
  uint32_t count;
  double dx, dy, udx, udy, x, y;
  uint64_t flags, t_cg, t_capture, mode_gen;
  uint32_t cg_type;
  uint8_t button, disposition;
} mi_motion_acc;

struct mi_handle {
  // Configuration, immutable after create (R39).
  uint32_t capacity, cap_mask;
  uint32_t heartbeat_timeout_ms, watchdog_period_ms;
  uint64_t marker;
  int32_t inject_state_id;
  uint32_t chord_count;
  mi_chord chords[4];
  mi_notify_fn notify;
  void *notify_ctx;
  pid_t pid;
  mi_os os; // the real OS calls unless a test replaced them

  // Published decision state (R46, R85).
  _Atomic uint64_t mode_word;    // generation << 1 | mode
  _Atomic uint64_t latch_word;   // restore id << 1 | latched
  _Atomic uint64_t restore_done; // last restore id whose restore completed

  // T1-owned decision state (F4, F5). The physical bitmaps are atomics
  // because key_state and button_state read them from the engine thread.
  uint64_t t1_applied;
  _Atomic uint64_t phys_keys[2];
  _Atomic uint32_t phys_buttons;
  uint64_t pre_keys[2], post_keys[2], chord_keys[2];
  uint32_t pre_buttons;
  mi_motion_acc acc;
  uint64_t next_seq;

  // Ring (R51): T1 produces, the engine thread consumes.
  mi_event *ring;
  _Atomic uint64_t head __attribute__((aligned(64)));
  _Atomic uint64_t tail __attribute__((aligned(64)));
  void *ready_sem; // dispatch_semaphore_t

  // Sticky notices (R54).
  _Atomic uint32_t notice_bits;
  _Atomic uint64_t notice_arg[MI_NOTICE_MAX];

  // Counters (R82).
  _Atomic uint64_t c_recorded, c_dropped_pass, c_lost_motion, c_suppressed, c_passed_preheld,
      c_other_synthetic, c_ours_seen, c_marker_pid_mismatch, c_postheld_suppressed,
      c_t1_stall_restores, c_tap_disabled_timeout, c_tap_disabled_user, c_tap_reenabled,
      c_watchdog_trips, c_overflow_escapes, c_chord_hits, c_restore_lock_failures;

  // Callback latency (R47, R82): T1 writes, status reads.
  uint16_t lat_ring[MI_LAT_WINDOW];
  uint32_t lat_pos, lat_n;
  _Atomic uint32_t lat_counts[MI_LAT_BUCKETS];
  _Atomic uint32_t lat_max;

  // Injection (R56-R65), guarded by inject_lock. The tap callback never
  // takes it.
  pthread_mutex_t inject_lock;
  CGEventSourceRef source;
  uint64_t inj_keys[2];
  uint32_t inj_buttons;
  bool scroll_open, momentum_open;
  _Atomic bool inj_any; // mirror of "anything injected held", read by T2
  _Atomic bool inhibit;
  mi_console console;
  uint64_t console_at;
  bool console_valid;
  io_connect_t hid;

  // Cursor (R67, R68).
  _Atomic bool hidden, dissociated;

  // Heartbeat and watchdog (R80-R86).
  _Atomic uint64_t heartbeat_ns;
  _Atomic bool wd_armed;
  _Atomic uint64_t fake_now;
  void *wd_queue, *wd_timer, *restore_source; // dispatch objects
  _Atomic uint32_t restore_requests;          // trigger notice bits
  // T2-owned.
  bool wd_restored, wd_raised;
  uint64_t wd_beat; // the heartbeat whose expiry wd_raised/wd_restored describe
  uint64_t t2_last_tick, t2_tick_seen_at, t2_enable_checked_at;
  bool t2_stalled;

  // T1 lifecycle (R40-R45). t1_exists and tap_listen_only belong to the
  // engine thread; tap and the effective mask are written by T1 before it
  // signals t1_ready.
  pthread_t t1;
  bool t1_exists, tap_listen_only;
  _Atomic bool t1_stop, tap_alive, tap_enabled, t1_tick_frozen;
  _Atomic(void *) t1_loop; // CFRunLoopRef, retained
  CFMachPortRef tap;
  void *t1_ready, *t1_exited; // dispatch_semaphore_t
  mi_status t1_result;
  CGEventTapLocation t1_loc;
  CGEventTapOptions t1_opt;
  uint64_t t1_mask;
  _Atomic uint64_t effective_mask;
  _Atomic uint64_t t1_tick;
};

#define MI_OBJ(type, ptr) ((__bridge type)(ptr))

// R38: no Objective-C or C++ exception crosses into Rust.
#define MI_TRY                                                                                   \
  @autoreleasepool {                                                                           \
    @try {
#define MI_CATCH                                                                                 \
  }                                                                                            \
  @catch (...) {                                                                               \
    return MI_E_INTERNAL;                                                                      \
  }                                                                                            \
  }                                                                                            \
  return MI_E_INTERNAL;

// MARK: - Small helpers

static inline uint64_t mi_real_now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }

// R13: CLOCK_UPTIME_RAW; tests may fix it (spec section 8.2, injected clock).
static inline uint64_t mi_now(mi_handle *h) {
  uint64_t fake = atomic_load_explicit(&h->fake_now, memory_order_relaxed);
  return fake ? fake : mi_real_now();
}

static inline bool bit_get(const uint64_t *w, uint32_t i) { return (w[i >> 6] >> (i & 63)) & 1; }
static inline void bit_set(uint64_t *w, uint32_t i) { w[i >> 6] |= 1ull << (i & 63); }
static inline void bit_clear(uint64_t *w, uint32_t i) { w[i >> 6] &= ~(1ull << (i & 63)); }

static inline bool phys_key(mi_handle *h, uint32_t k) {
  return (atomic_load_explicit(&h->phys_keys[k >> 6], memory_order_relaxed) >> (k & 63)) & 1;
}
// T1 is the only writer, so a load and a store suffice.
static inline void phys_key_put(mi_handle *h, uint32_t k, bool down) {
  uint64_t w = atomic_load_explicit(&h->phys_keys[k >> 6], memory_order_relaxed);
  w = down ? (w | 1ull << (k & 63)) : (w & ~(1ull << (k & 63)));
  atomic_store_explicit(&h->phys_keys[k >> 6], w, memory_order_relaxed);
}

static inline void count(_Atomic uint64_t *c) { atomic_fetch_add_explicit(c, 1, memory_order_relaxed); }

static inline bool mi_finite(double v) { return isfinite(v); }

static inline bool mi_is_motion(uint32_t t) { return t == 5 || t == 6 || t == 7 || t == 27; }
static inline bool mi_is_mouse(uint32_t t) { return (t >= 1 && t <= 7) || (t >= 25 && t <= 27); }
static inline bool mi_is_key(uint32_t t) { return t == 10 || t == 11 || t == 12; }
// F11: gestures, mouse-cancelled and tablet events are never forwarded.
static inline bool mi_is_gesture(uint32_t t) {
  return t == 18 || (t >= 29 && t <= 34) || t == 40 || t == 23 || t == 24;
}

static inline uint64_t mi_latched(mi_handle *h) {
  return atomic_load_explicit(&h->latch_word, memory_order_seq_cst) & 1;
}
static inline bool mi_mode_suppress(mi_handle *h) {
  return atomic_load_explicit(&h->mode_word, memory_order_seq_cst) & 1;
}

// MARK: - Default OS calls

static void os_post(void *ctx, CGEventRef e) { CGEventPost(kCGHIDEventTap, e); } // R56
static int32_t os_warp(void *ctx, double x, double y) {
  return CGWarpMouseCursorPosition(CGPointMake(x, y));
}
static int32_t os_associate(void *ctx, bool connected) {
  return CGAssociateMouseAndMouseCursorPosition(connected);
}
static int32_t os_hide(void *ctx) { return CGDisplayHideCursor(kCGNullDirectDisplay); }
static int32_t os_show(void *ctx) { return CGDisplayShowCursor(kCGNullDirectDisplay); }
// R71: the location of a null event.
static void os_location(void *ctx, double *x, double *y) {
  CGEventRef e = CGEventCreate(NULL);
  CGPoint p = e ? CGEventGetLocation(e) : CGPointZero;
  if (e) CFRelease(e);
  *x = p.x;
  *y = p.y;
}
static void mi_console_parse(CFDictionaryRef session, uint32_t uid, mi_console *out);
static void os_console(void *ctx, mi_console *out) {
  CFDictionaryRef session = CGSessionCopyCurrentDictionary();
  mi_console_parse(session, getuid(), out);
  if (session) CFRelease(session);
}
// R76: Caps Lock through the IOHIDSystem parameter connection.
static bool os_caps_get(void *ctx, bool *on) {
  mi_handle *h = ctx;
  if (!h->hid) return false;
  bool state = false;
  if (IOHIDGetModifierLockState(h->hid, kIOHIDCapsLockState, &state) != KERN_SUCCESS) return false;
  *on = state;
  return true;
}
static bool os_caps_set(void *ctx, bool on) {
  mi_handle *h = ctx;
  return h->hid && IOHIDSetModifierLockState(h->hid, kIOHIDCapsLockState, on) == KERN_SUCCESS;
}
// R42: head insert, at the location and with the option Rust chose.
static CFMachPortRef os_tap_create(void *ctx, CGEventTapLocation loc, CGEventTapOptions opt,
                                   CGEventMask mask, CGEventTapCallBack callback, void *refcon) {
  return CGEventTapCreate(loc, kCGHeadInsertEventTap, opt, mask, callback, refcon);
}
static void os_tap_enable(void *ctx, CFMachPortRef tap, bool enable) { CGEventTapEnable(tap, enable); }
static bool os_tap_is_enabled(void *ctx, CFMachPortRef tap) { return CGEventTapIsEnabled(tap); }
// R44: the measured mask of this process's tap with the same point and
// options; the highest tap id when several match. Runs once on T1 setup.
static uint64_t os_tap_mask(void *ctx, CFMachPortRef tap, uint64_t requested) {
  mi_handle *h = ctx;
  CGEventTapInformation list[MI_TAP_LIST];
  uint32_t n = 0;
  if (CGGetEventTapList(MI_TAP_LIST, list, &n) != kCGErrorSuccess) return 0;
  uint64_t mask = 0;
  uint32_t best = 0;
  bool found = false;
  for (uint32_t i = 0; i < n && i < MI_TAP_LIST; i++) {
    if (list[i].tappingProcess != h->pid || list[i].tapPoint != h->t1_loc ||
        list[i].options != h->t1_opt)
      continue;
    if (!found || list[i].eventTapID > best) {
      found = true;
      best = list[i].eventTapID;
      mask = list[i].eventsOfInterest;
    }
  }
  return mask;
}

#ifdef MUSTER_INPUT_TEST_SEAM
// A test that replaces the OS never falls back to a real side effect.
static void noop_post(void *ctx, CGEventRef e) {}
static int32_t noop_warp(void *ctx, double x, double y) { return kCGErrorSuccess; }
static int32_t noop_associate(void *ctx, bool c) { return kCGErrorSuccess; }
static int32_t noop_cursor(void *ctx) { return kCGErrorSuccess; }
static void noop_location(void *ctx, double *x, double *y) { *x = 0, *y = 0; }
static void closed_console(void *ctx, mi_console *out) { *out = (mi_console){false, false, true, false}; }
static bool noop_caps_get(void *ctx, bool *on) { return false; }
static bool noop_caps_set(void *ctx, bool on) { return false; }
static CFMachPortRef null_tap(void *ctx, CGEventTapLocation l, CGEventTapOptions o, CGEventMask m,
                              CGEventTapCallBack cb, void *r) {
  return NULL;
}
static void noop_tap_enable(void *ctx, CFMachPortRef t, bool e) {}
static bool noop_tap_is_enabled(void *ctx, CFMachPortRef t) { return false; }
static uint64_t noop_tap_mask(void *ctx, CFMachPortRef t, uint64_t r) { return 0; }
#endif

// MARK: - Console sample (R74)

// R74: one reading of the session dictionary, shared with the Locked Use
// sampler muster_console_sample (LockedUse/ConsoleSession.h), so the two
// never disagree. Fail closed: NULL, or any present key of the wrong type,
// reads as not on console and locked.
static void mi_console_parse(CFDictionaryRef session, uint32_t uid, mi_console *out) {
  muster_console_session s;
  muster_console_session_parse(session, uid, &s);
  *out = (mi_console){s.on_console, s.login_done, s.screen_locked, s.uid_matches};
}

// R63: the sample the gate uses; refreshed when older than max_age_ns (0 =
// always). Caller holds inject_lock.
static mi_console mi_console_sample(mi_handle *h, uint64_t max_age_ns) {
  uint64_t now = mi_now(h);
  if (!h->console_valid || max_age_ns == 0 || now - h->console_at > max_age_ns) {
    h->os.console(h->os.ctx, &h->console);
    h->console_at = now;
    h->console_valid = true;
  }
  return h->console;
}

// MARK: - Notices and wakeups (R51, R54, R55)

static void mi_wake(mi_handle *h) {
  dispatch_semaphore_signal(MI_OBJ(dispatch_semaphore_t, h->ready_sem));
  if (h->notify) h->notify(h->notify_ctx);
}

// Sticky: a notice raised again before the drain keeps one record with the
// latest argument. Callable from T1 (restore paths), T2 and the display
// callback.
static void mi_raise(mi_handle *h, uint16_t notice, uint64_t arg) {
  atomic_store_explicit(&h->notice_arg[notice], arg, memory_order_relaxed);
  uint32_t prev = atomic_fetch_or_explicit(&h->notice_bits, 1u << notice, memory_order_release);
  if (prev == 0) mi_wake(h);
}

// MARK: - Mode word and latch (R46, R85)

// Clears the mode bit, keeping the generation. Returns the resulting word.
static uint64_t mi_force_pass(mi_handle *h) {
  uint64_t cur = atomic_load(&h->mode_word);
  while ((cur & 1) && !atomic_compare_exchange_weak(&h->mode_word, &cur, cur & ~1ull)) {
  }
  return cur & ~1ull;
}

// R84 step 2 / R85: sets the latch with a new restore id. Every flip to Pass
// by T1 or T2 sets the latch first, so a racing set_mode(SUPPRESS) is either
// refused or undone.
static uint64_t mi_latch_new(mi_handle *h) {
  uint64_t cur = atomic_load(&h->latch_word);
  uint64_t next;
  do {
    next = (((cur >> 1) + 1) << 1) | 1;
  } while (!atomic_compare_exchange_weak(&h->latch_word, &cur, next));
  return next >> 1;
}

static void mi_request_restore(mi_handle *h, uint16_t trigger) {
  atomic_fetch_or(&h->restore_requests, 1u << trigger);
  dispatch_source_merge_data(MI_OBJ(dispatch_source_t, h->restore_source), 1);
}

// R84: something the restore would undo.
static bool mi_something_to_restore(mi_handle *h) {
  return mi_mode_suppress(h) || atomic_load(&h->hidden) || atomic_load(&h->dissociated) ||
         atomic_load(&h->inj_any);
}

static void mi_arm_watchdog(mi_handle *h) {
  if (atomic_load_explicit(&h->wd_armed, memory_order_relaxed)) return;
  if (atomic_exchange(&h->wd_armed, true)) return;
  uint64_t none = 0;
  atomic_compare_exchange_strong(&h->heartbeat_ns, &none, mi_now(h));
  dispatch_activate(MI_OBJ(dispatch_source_t, h->wd_timer));
}

// MARK: - T1: recording (R50-R53)

static void t1_fill(mi_event *r, uint32_t type, CGEventRef e) {
  CGPoint p = CGEventGetLocation(e);
  r->x = p.x;
  r->y = p.y;
  r->flags = CGEventGetFlags(e);
  r->t_cg = CGEventGetTimestamp(e);
  r->cg_type = type;
  if (mi_is_key(type)) {
    int64_t k = CGEventGetIntegerValueField(e, kCGKeyboardEventKeycode);
    r->keycode = (uint16_t)(k < 0 ? 0 : (k > UINT16_MAX ? UINT16_MAX : k));
    r->autorepeat = CGEventGetIntegerValueField(e, kCGKeyboardEventAutorepeat) != 0;
    int64_t kt = CGEventGetIntegerValueField(e, kCGKeyboardEventKeyboardType);
    r->keyboard_type = (uint32_t)(kt < 0 ? 0 : (kt > UINT32_MAX ? UINT32_MAX : kt));
  } else if (mi_is_mouse(type)) {
    int64_t b = CGEventGetIntegerValueField(e, kCGMouseEventButtonNumber);
    r->button = (uint8_t)(b < 0 ? 0 : (b > 31 ? 31 : b));
    int64_t c = CGEventGetIntegerValueField(e, kCGMouseEventClickState);
    r->click_state = (uint8_t)(c < 0 ? 0 : (c > 255 ? 255 : c));
    r->dx = CGEventGetDoubleValueField(e, kCGMouseEventDeltaX);
    r->dy = CGEventGetDoubleValueField(e, kCGMouseEventDeltaY);
    r->udx = CGEventGetDoubleValueField(e, kCGEventUnacceleratedPointerMovementX);
    r->udy = CGEventGetDoubleValueField(e, kCGEventUnacceleratedPointerMovementY);
  } else if (type == kCGEventScrollWheel) {
    r->line_dy = CGEventGetDoubleValueField(e, kCGScrollWheelEventFixedPtDeltaAxis1);
    r->line_dx = CGEventGetDoubleValueField(e, kCGScrollWheelEventFixedPtDeltaAxis2);
    r->px_dy = CGEventGetDoubleValueField(e, kCGScrollWheelEventPointDeltaAxis1);
    r->px_dx = CGEventGetDoubleValueField(e, kCGScrollWheelEventPointDeltaAxis2);
    int64_t w1 = CGEventGetIntegerValueField(e, kCGScrollWheelEventDeltaAxis1);
    int64_t w2 = CGEventGetIntegerValueField(e, kCGScrollWheelEventDeltaAxis2);
    r->wheel_dy = (int32_t)(w1 < INT32_MIN ? INT32_MIN : (w1 > INT32_MAX ? INT32_MAX : w1));
    r->wheel_dx = (int32_t)(w2 < INT32_MIN ? INT32_MIN : (w2 > INT32_MAX ? INT32_MAX : w2));
    r->continuous = CGEventGetIntegerValueField(e, kCGScrollWheelEventIsContinuous) != 0;
    r->scroll_phase = (uint8_t)CGEventGetIntegerValueField(e, kCGScrollWheelEventScrollPhase);
    r->momentum_phase = (uint8_t)CGEventGetIntegerValueField(e, kCGScrollWheelEventMomentumPhase);
  }
}

static void t1_flush_motion(mi_handle *h, uint64_t *head) {
  mi_event r = {0};
  r.kind = MI_REC_EVENT;
  r.seq = ++h->next_seq;
  r.t_capture_ns = h->acc.t_capture;
  r.t_cg = h->acc.t_cg;
  r.flags = h->acc.flags;
  r.mode_gen = h->acc.mode_gen;
  r.x = h->acc.x;
  r.y = h->acc.y;
  r.dx = h->acc.dx;
  r.dy = h->acc.dy;
  r.udx = h->acc.udx;
  r.udy = h->acc.udy;
  r.cg_type = h->acc.cg_type;
  r.button = h->acc.button;
  r.lost_motion = h->acc.count;
  r.origin = MI_ORIGIN_HARDWARE;
  r.disposition = h->acc.disposition;
  h->ring[*head & h->cap_mask] = r;
  (*head)++;
  count(&h->c_recorded);
  h->acc = (mi_motion_acc){0};
}

static void t1_merge_motion(mi_handle *h, uint32_t type, CGEventRef e, uint8_t disposition,
                            uint64_t gen, uint64_t now) {
  CGPoint p = CGEventGetLocation(e);
  h->acc.dx += CGEventGetDoubleValueField(e, kCGMouseEventDeltaX);
  h->acc.dy += CGEventGetDoubleValueField(e, kCGMouseEventDeltaY);
  h->acc.udx += CGEventGetDoubleValueField(e, kCGEventUnacceleratedPointerMovementX);
  h->acc.udy += CGEventGetDoubleValueField(e, kCGEventUnacceleratedPointerMovementY);
  h->acc.x = p.x;
  h->acc.y = p.y;
  h->acc.flags = CGEventGetFlags(e);
  h->acc.t_cg = CGEventGetTimestamp(e);
  h->acc.t_capture = now;
  h->acc.mode_gen = gen;
  h->acc.cg_type = type;
  int64_t b = CGEventGetIntegerValueField(e, kCGMouseEventButtonNumber);
  h->acc.button = (uint8_t)(b < 0 ? 0 : (b > 31 ? 31 : b));
  h->acc.disposition = disposition;
  h->acc.count++;
  count(&h->c_lost_motion);
}

// R52, R53. Returns true when the event was recorded or merged into the
// motion accumulator, false when the ring had no slot for it.
static bool t1_record(mi_handle *h, uint32_t type, CGEventRef e, uint8_t disposition, uint64_t now) {
  uint64_t start = atomic_load_explicit(&h->head, memory_order_relaxed);
  uint64_t tail = atomic_load_explicit(&h->tail, memory_order_acquire);
  uint64_t head = start;
  uint32_t space = h->capacity - (uint32_t)(head - tail);
  uint64_t gen = h->t1_applied >> 1;
  bool ok = false;
  if (mi_is_motion(type) && space < MI_MOTION_RESERVE) {
    // R53: motion never starves discrete events; merge it instead.
    bool other = h->acc.count && (h->acc.mode_gen != gen || h->acc.disposition != disposition);
    if (other && space > 0) {
      t1_flush_motion(h, &head);
      space--;
      other = false;
    }
    if (!other) {
      t1_merge_motion(h, type, e, disposition, gen, now);
      ok = true;
    }
  } else {
    if (h->acc.count && space > 0) {
      t1_flush_motion(h, &head);
      space--;
    }
    if (!h->acc.count && space > 0) {
      mi_event r = {0};
      r.kind = MI_REC_EVENT;
      r.seq = ++h->next_seq;
      r.t_capture_ns = now;
      r.mode_gen = gen;
      r.origin = MI_ORIGIN_HARDWARE;
      r.disposition = disposition;
      t1_fill(&r, type, e);
      h->ring[head & h->cap_mask] = r;
      head++;
      count(&h->c_recorded);
      ok = true;
    }
  }
  if (head != start) {
    atomic_store_explicit(&h->head, head, memory_order_release);
    // R51, R55: wake on empty to non-empty, judged by the tail as it is
    // after the publish, not by the one read on entry: a drain that ran in
    // between and left the ring empty would otherwise never hear of these
    // records, and the engine would sleep until its timeout. The fence
    // pairs with the one in mi_drain: either that drain's re-check sees
    // this head, or this load sees its tail.
    atomic_thread_fence(memory_order_seq_cst);
    if (atomic_load_explicit(&h->tail, memory_order_relaxed) == start) mi_wake(h);
  }
  return ok;
}

// A decided event that passed locally but found no slot: its sequence
// number becomes a gap counted in dropped_pass, which the engine reconciles
// (R49, R143).
static void t1_lost(mi_handle *h) {
  h->next_seq++;
  count(&h->c_dropped_pass);
}

// MARK: - T1: decision table (R46-R49, R88)

// F5: applies a mode change at the first hardware event after it. The
// snapshots use the physical state from before the current event, the state
// at the moment the change took effect (R121).
static void t1_apply(mi_handle *h, uint64_t word) {
  bool was = h->t1_applied & 1, now = word & 1;
  if (!was && now) {
    h->pre_keys[0] = atomic_load_explicit(&h->phys_keys[0], memory_order_relaxed);
    h->pre_keys[1] = atomic_load_explicit(&h->phys_keys[1], memory_order_relaxed);
    h->pre_buttons = atomic_load_explicit(&h->phys_buttons, memory_order_relaxed);
    h->post_keys[0] = h->post_keys[1] = 0;
  } else if (was && !now) {
    for (int i = 0; i < 2; i++) {
      uint64_t p = atomic_load_explicit(&h->phys_keys[i], memory_order_relaxed);
      h->post_keys[i] = p & ~h->pre_keys[i];
      h->pre_keys[i] = 0;
    }
    h->pre_buttons = 0;
  }
  h->t1_applied = word;
}

// F6, F12, R86: flip to Pass on T1, latch, and ask T2 for the restore.
static void t1_escape(mi_handle *h, uint16_t notice, uint64_t arg) {
  mi_latch_new(h);
  uint64_t word = mi_force_pass(h);
  if (word != h->t1_applied) t1_apply(h, word);
  mi_raise(h, notice, arg);
  mi_request_restore(h, notice);
}

// R89: exact on Shift, Control, Option and Command; Caps Lock, Fn and
// NumericPad (and the device bits) are ignored.
static int t1_chord(mi_handle *h, uint16_t keycode, uint64_t flags) {
  for (uint32_t i = 0; i < h->chord_count; i++)
    if (h->chords[i].keycode == keycode && (flags & kMods4) == h->chords[i].required_flags)
      return (int)i;
  return -1;
}

// F4: physical-held bitmaps from hardware events.
static void t1_track(mi_handle *h, uint32_t type, uint32_t key, bool repeat, int button,
                     uint64_t flags) {
  if (type == kCGEventKeyDown && key < MI_KEYS) {
    if (!repeat) {
      // A fresh down ends any earlier press of this key whose up was missed.
      bit_clear(h->pre_keys, key);
      bit_clear(h->post_keys, key);
      bit_clear(h->chord_keys, key);
    }
    phys_key_put(h, key, true);
  } else if (type == kCGEventKeyUp && key < MI_KEYS) {
    phys_key_put(h, key, false);
  } else if (type == kCGEventFlagsChanged && key < MI_KEYS) {
    // The side named by the event's key code follows its device bit; an
    // event without device bits falls back to the device-independent bit.
    // Caps Lock is a lock, not a held modifier (R18).
    const mi_side *side = mi_side_of((uint16_t)key);
    if (side) {
      bool held = side->dependent && (flags & kDeviceBits) ? (flags & side->dependent) != 0
                                                            : (flags & side->independent) != 0;
      phys_key_put(h, key, held);
    }
  } else if (button >= 0) {
    uint32_t b = atomic_load_explicit(&h->phys_buttons, memory_order_relaxed);
    bool down = type == kCGEventLeftMouseDown || type == kCGEventRightMouseDown ||
                type == kCGEventOtherMouseDown;
    b = down ? (b | 1u << button) : (b & ~(1u << button));
    atomic_store_explicit(&h->phys_buttons, b, memory_order_relaxed);
  }
}

// The button of a button down or up, -1 for every other event.
static int t1_button(uint32_t type, CGEventRef e) {
  switch (type) {
  case kCGEventLeftMouseDown:
  case kCGEventLeftMouseUp:
    return 0;
  case kCGEventRightMouseDown:
  case kCGEventRightMouseUp:
    return 1;
  case kCGEventOtherMouseDown:
  case kCGEventOtherMouseUp: {
    int64_t b = CGEventGetIntegerValueField(e, kCGMouseEventButtonNumber);
    return b >= 0 && b < MI_BUTTONS ? (int)b : -1;
  }
  default:
    return -1;
  }
}

// R48: Ours by marker first, then Hardware by PID 0, otherwise Other.
static uint8_t t1_classify(mi_handle *h, CGEventRef e, bool *pid_mismatch) {
  int64_t user = CGEventGetIntegerValueField(e, kCGEventSourceUserData);
  int64_t pid = CGEventGetIntegerValueField(e, kCGEventSourceUnixProcessID);
  if (user == (int64_t)h->marker) {
    *pid_mismatch = pid != (int64_t)h->pid;
    return MI_ORIGIN_OURS;
  }
  *pid_mismatch = false;
  return pid == 0 ? MI_ORIGIN_HARDWARE : MI_ORIGIN_OTHER;
}

// F1, R86: macOS disabled the tap.
static void t1_tap_disabled(mi_handle *h, uint32_t type) {
  bool timeout = type == kCGEventTapDisabledByTimeout;
  count(timeout ? &h->c_tap_disabled_timeout : &h->c_tap_disabled_user);
  uint16_t notice = timeout ? MI_NOTICE_TAP_DISABLED_TIMEOUT : MI_NOTICE_TAP_DISABLED_USER;
  bool enabled = false;
  if (h->tap) {
    h->os.tap_enable(h->os.ctx, h->tap, true);
    enabled = h->os.tap_is_enabled(h->os.ctx, h->tap);
  }
  atomic_store(&h->tap_enabled, enabled);
  if (enabled) count(&h->c_tap_reenabled);
  // Events reached local apps while the tap was off: the stream is no
  // longer trustworthy, so a suppressing tap restores local input.
  if (mi_mode_suppress(h) || (h->t1_applied & 1))
    t1_escape(h, notice, 0);
  else
    mi_raise(h, notice, 0);
  if (!enabled) mi_raise(h, MI_NOTICE_TAP_REENABLE_FAILED, 0);
}

// R49: the per-event decision. Returns true to pass the event. Runs on T1
// within the budget of R47: CGEvent accessors, the clock and atomics, plus
// the restore paths' dispatch_source_merge_data, the wakeups of R51/R55 and
// CGEventTapEnable/IsEnabled on tap-disabled events.
static bool t1_decide(mi_handle *h, uint32_t type, CGEventRef e, uint64_t now) {
  // F1
  if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
    t1_tap_disabled(h, type);
    return true;
  }
  if (!e) return true;
  bool pid_mismatch = false;
  uint8_t origin = t1_classify(h, e, &pid_mismatch);
  if (origin == MI_ORIGIN_OURS) { // F2, R117
    count(&h->c_ours_seen);
    if (pid_mismatch) count(&h->c_marker_pid_mismatch);
    return true;
  }
  if (origin == MI_ORIGIN_OTHER) { // F3, R138
    count(&h->c_other_synthetic);
    return true;
  }

  uint32_t key = UINT32_MAX;
  bool repeat = false;
  if (mi_is_key(type)) {
    int64_t k = CGEventGetIntegerValueField(e, kCGKeyboardEventKeycode);
    if (k >= 0 && k < MI_KEYS) key = (uint32_t)k;
    repeat = type == kCGEventKeyDown &&
             CGEventGetIntegerValueField(e, kCGKeyboardEventAutorepeat) != 0;
  }
  int button = t1_button(type, e);
  uint64_t flags = CGEventGetFlags(e);
  bool keyed = key < MI_KEYS;
  bool repeat_or_up = keyed && ((type == kCGEventKeyDown && repeat) || type == kCGEventKeyUp);

  // F5 (before F4: the snapshot is the state when the change took effect).
  uint64_t word = atomic_load_explicit(&h->mode_word, memory_order_acquire);
  if (word != h->t1_applied) t1_apply(h, word);
  // F4
  t1_track(h, type, key, repeat, button, flags);
  bool suppress = h->t1_applied & 1;

  // F6, R88: the chord flips to Pass before this callback returns.
  if (suppress && type == kCGEventKeyDown && !repeat && keyed) {
    int chord = t1_chord(h, (uint16_t)key, flags);
    if (chord >= 0) {
      bit_set(h->chord_keys, key);
      count(&h->c_chord_hits);
      count(&h->c_suppressed);
      t1_escape(h, MI_NOTICE_CHORD, (uint64_t)chord);
      return false;
    }
  }
  // F7: the chord key's repeats and up are never forwarded.
  if (repeat_or_up && bit_get(h->chord_keys, key)) {
    if (type == kCGEventKeyUp) {
      bit_clear(h->chord_keys, key);
      bit_clear(h->post_keys, key);
    }
    count(&h->c_suppressed);
    return false;
  }
  // F7b, R121: post-held keys do not type into the source's apps.
  if (!suppress && repeat_or_up && bit_get(h->post_keys, key)) {
    count(&h->c_postheld_suppressed);
    if (type == kCGEventKeyUp) {
      bit_clear(h->post_keys, key);
      if (!t1_record(h, type, e, MI_DISP_SUPPRESSED, now)) t1_lost(h);
    }
    return false;
  }
  // F8
  if (!suppress) {
    if (!t1_record(h, type, e, MI_DISP_PASSED, now)) t1_lost(h);
    return true;
  }
  // F9, R121: releases of what was held before suppression began.
  bool preheld_release = false;
  if (type == kCGEventKeyUp && keyed && bit_get(h->pre_keys, key)) {
    preheld_release = true;
  } else if (type == kCGEventFlagsChanged && keyed && mi_side_of((uint16_t)key) &&
             !phys_key(h, key) && bit_get(h->pre_keys, key)) {
    preheld_release = true;
  }
  if (preheld_release) bit_clear(h->pre_keys, key);
  if (!preheld_release && button >= 0 && (h->pre_buttons & (1u << button)) &&
      (type == kCGEventLeftMouseUp || type == kCGEventRightMouseUp ||
       type == kCGEventOtherMouseUp)) {
    preheld_release = true;
    h->pre_buttons &= ~(1u << button);
  }
  if (preheld_release) {
    count(&h->c_passed_preheld);
    if (!t1_record(h, type, e, MI_DISP_PASSED_PREHELD, now)) t1_lost(h);
    return true;
  }
  // F10
  if (type == kCGEventKeyDown && repeat && keyed && bit_get(h->pre_keys, key)) {
    count(&h->c_suppressed);
    return false;
  }
  // F11
  if (mi_is_gesture(type)) {
    count(&h->c_suppressed);
    return false;
  }
  // F12
  if (t1_record(h, type, e, MI_DISP_SUPPRESSED, now)) {
    count(&h->c_suppressed);
    return false;
  }
  // Overflow (R53, R54): nothing may be lost while suppressing, so local
  // input comes back and this event passes. Having passed without a slot,
  // it is a Pass-mode drop: its number becomes a gap counted in
  // dropped_pass like any other (R143: a gap the engine can reconcile).
  t1_lost(h);
  count(&h->c_overflow_escapes);
  t1_escape(h, MI_NOTICE_OVERFLOW, 0);
  if (type == kCGEventKeyDown && keyed) bit_clear(h->post_keys, key); // its down passes
  return true;
}

// R82: callback time from entry to return, kept for the last 4096 callbacks.
static void t1_latency(mi_handle *h, uint64_t ns) {
  uint64_t us64 = (ns + 999) / 1000;
  uint32_t us = us64 > UINT32_MAX ? UINT32_MAX : (uint32_t)us64;
  uint16_t bucket = us < MI_LAT_BUCKETS - 1 ? (uint16_t)us : MI_LAT_BUCKETS - 1;
  if (h->lat_n == MI_LAT_WINDOW)
    atomic_fetch_sub_explicit(&h->lat_counts[h->lat_ring[h->lat_pos]], 1, memory_order_relaxed);
  else
    h->lat_n++;
  h->lat_ring[h->lat_pos] = bucket;
  atomic_fetch_add_explicit(&h->lat_counts[bucket], 1, memory_order_relaxed);
  h->lat_pos = (h->lat_pos + 1) & (MI_LAT_WINDOW - 1);
  if (us > atomic_load_explicit(&h->lat_max, memory_order_relaxed))
    atomic_store_explicit(&h->lat_max, us, memory_order_relaxed);
}

static bool t1_handle(mi_handle *h, uint32_t type, CGEventRef e) {
  uint64_t start = mi_now(h);
  bool pass = t1_decide(h, type, e, start);
  t1_latency(h, mi_now(h) - start);
  return pass;
}

// R46: never waits for Rust.
static CGEventRef t1_callback(CGEventTapProxy proxy, CGEventType type, CGEventRef event,
                              void *refcon) {
  return t1_handle((mi_handle *)refcon, (uint32_t)type, event) ? event : NULL;
}

// MARK: - Display reconfiguration (R73)

// The callback's thread is not documented, so it finds its handle through a
// registry that destroy leaves before freeing the handle.
static pthread_mutex_t g_display_lock = PTHREAD_MUTEX_INITIALIZER;
static mi_handle *g_display_handles[16];
static uint32_t g_display_tokens[16];
static uint32_t g_display_next = 1;

static uint32_t mi_display_register(mi_handle *h) {
  uint32_t token = 0;
  pthread_mutex_lock(&g_display_lock);
  for (int i = 0; i < 16; i++) {
    if (!g_display_handles[i]) {
      token = g_display_next++;
      if (g_display_next == 0) g_display_next = 1;
      g_display_handles[i] = h;
      g_display_tokens[i] = token;
      break;
    }
  }
  pthread_mutex_unlock(&g_display_lock);
  return token;
}

static void mi_display_unregister(uint32_t token) {
  pthread_mutex_lock(&g_display_lock);
  for (int i = 0; i < 16; i++) {
    if (g_display_handles[i] && g_display_tokens[i] == token) {
      g_display_handles[i] = NULL;
      g_display_tokens[i] = 0;
    }
  }
  pthread_mutex_unlock(&g_display_lock);
}

static void mi_display_changed(CGDirectDisplayID display, CGDisplayChangeSummaryFlags flags,
                               void *info) {
  if (flags & kCGDisplayBeginConfigurationFlag) return;
  uint32_t token = (uint32_t)(uintptr_t)info;
  pthread_mutex_lock(&g_display_lock);
  for (int i = 0; i < 16; i++)
    if (g_display_handles[i] && g_display_tokens[i] == token)
      mi_raise(g_display_handles[i], MI_NOTICE_DISPLAYS_CHANGED, 0);
  pthread_mutex_unlock(&g_display_lock);
}

// MARK: - T1 thread (R40, R42, R44, R81)

static void t1_tick(CFRunLoopTimerRef timer, void *info) {
  mi_handle *h = info;
  if (!atomic_load_explicit(&h->t1_tick_frozen, memory_order_relaxed))
    atomic_fetch_add_explicit(&h->t1_tick, 1, memory_order_relaxed);
}

static void *t1_main(void *arg) {
  mi_handle *h = arg;
  @autoreleasepool {
    pthread_setname_np("muster.desk-input.tap");
    CFMachPortRef tap =
        h->os.tap_create(h->os.ctx, h->t1_loc, h->t1_opt, h->t1_mask, t1_callback, h);
    if (!tap) {
      h->t1_result = MI_E_TAP;
      dispatch_semaphore_signal(MI_OBJ(dispatch_semaphore_t, h->t1_ready));
      dispatch_semaphore_signal(MI_OBJ(dispatch_semaphore_t, h->t1_exited));
      return NULL;
    }
    uint64_t effective = h->os.tap_mask(h->os.ctx, tap, h->t1_mask);
    CFRunLoopRef loop = CFRunLoopGetCurrent();
    CFRunLoopSourceRef source = CFMachPortCreateRunLoopSource(NULL, tap, 0);
    CFRunLoopAddSource(loop, source, kCFRunLoopCommonModes);
    CFRunLoopTimerContext context = {0, h, NULL, NULL, NULL};
    CFRunLoopTimerRef timer = CFRunLoopTimerCreate(
        NULL, CFAbsoluteTimeGetCurrent() + kTickPeriodNs / 1e9, kTickPeriodNs / 1e9, 0, 0, t1_tick,
        &context);
    CFRunLoopAddTimer(loop, timer, kCFRunLoopCommonModes);
    uint32_t token = mi_display_register(h);
    if (token) CGDisplayRegisterReconfigurationCallback(mi_display_changed, (void *)(uintptr_t)token);
    h->os.tap_enable(h->os.ctx, tap, true);
    h->tap = tap;
    atomic_store(&h->tap_enabled, h->os.tap_is_enabled(h->os.ctx, tap));
    atomic_store(&h->effective_mask, effective);
    atomic_store(&h->t1_loop, (void *)CFRetain(loop));
    h->t1_result = MI_OK;
    dispatch_semaphore_signal(MI_OBJ(dispatch_semaphore_t, h->t1_ready));

    while (!atomic_load(&h->t1_stop)) CFRunLoopRunInMode(kCFRunLoopDefaultMode, 1.0, false);

    // R45: disable and invalidate the tap.
    h->os.tap_enable(h->os.ctx, tap, false);
    atomic_store(&h->tap_enabled, false);
    if (token) {
      CGDisplayRemoveReconfigurationCallback(mi_display_changed, (void *)(uintptr_t)token);
      mi_display_unregister(token);
    }
    CFRunLoopTimerInvalidate(timer);
    CFRelease(timer);
    CFRunLoopRemoveSource(loop, source, kCFRunLoopCommonModes);
    CFRelease(source);
    CFMachPortInvalidate(tap);
    CFRelease(tap);
    h->tap = NULL;
  }
  dispatch_semaphore_signal(MI_OBJ(dispatch_semaphore_t, h->t1_exited));
  return NULL;
}

// Stops T1 and joins it within timeout_ns; MI_E_THREAD when it did not exit.
static mi_status t1_join(mi_handle *h, uint64_t timeout_ns) {
  atomic_store(&h->t1_stop, true);
  CFRunLoopRef loop = atomic_load(&h->t1_loop);
  if (loop) {
    CFRunLoopStop(loop);
    CFRunLoopWakeUp(loop);
  }
  if (dispatch_semaphore_wait(MI_OBJ(dispatch_semaphore_t, h->t1_exited),
                              dispatch_time(DISPATCH_TIME_NOW, (int64_t)timeout_ns)) != 0)
    return MI_E_THREAD;
  pthread_join(h->t1, NULL);
  loop = atomic_exchange(&h->t1_loop, NULL);
  if (loop) CFRelease(loop);
  // A signal left by a start that timed out must not satisfy the next one.
  while (dispatch_semaphore_wait(MI_OBJ(dispatch_semaphore_t, h->t1_ready), DISPATCH_TIME_NOW) == 0) {
  }
  h->t1_exists = false;
  return MI_OK;
}

// MARK: - Injection (R56-R65)

static bool mi_flags_valid(uint64_t flags) { return (flags & ~kAllowedFlags) == 0; }

static void mi_update_any(mi_handle *h) {
  atomic_store(&h->inj_any, h->inj_keys[0] || h->inj_keys[1] || h->inj_buttons ||
                                h->scroll_open || h->momentum_open);
}

// R63: inhibit, then console, then latch. Caller holds inject_lock.
static mi_status mi_gate(mi_handle *h, uint64_t console_max_age_ns) {
  if (atomic_load(&h->inhibit)) return MI_E_INHIBITED;
  mi_console c = mi_console_sample(h, console_max_age_ns);
  if (!c.on_console || !c.login_done || c.screen_locked || !c.uid_matches) return MI_E_LOCKED;
  if (mi_latched(h)) return MI_E_LATCHED;
  return MI_OK;
}

// R56: every posted event carries the marker (also set on the source).
static void mi_post(mi_handle *h, CGEventRef e, uint64_t flags) {
  CGEventSetFlags(e, (CGEventFlags)flags);
  CGEventSetIntegerValueField(e, kCGEventSourceUserData, (int64_t)h->marker);
  h->os.post(h->os.ctx, e);
}

static CGPoint mi_point_or_cursor(mi_handle *h, double x, double y) {
  if (isnan(x) || isnan(y)) {
    double cx = 0, cy = 0;
    h->os.location(h->os.ctx, &cx, &cy);
    return CGPointMake(cx, cy);
  }
  return CGPointMake(x, y);
}

static bool mi_post_key_event(mi_handle *h, uint16_t keycode, bool down, uint64_t flags) {
  CGEventRef e = CGEventCreateKeyboardEvent(h->source, (CGKeyCode)keycode, down);
  if (!e) return false;
  mi_post(h, e, flags);
  CFRelease(e);
  return true;
}

static bool mi_post_button_event(mi_handle *h, uint32_t button, bool down, CGPoint p,
                                 uint8_t click_state, uint64_t flags) {
  CGEventType type = button == 0   ? (down ? kCGEventLeftMouseDown : kCGEventLeftMouseUp)
                     : button == 1 ? (down ? kCGEventRightMouseDown : kCGEventRightMouseUp)
                                   : (down ? kCGEventOtherMouseDown : kCGEventOtherMouseUp);
  CGEventRef e = CGEventCreateMouseEvent(h->source, type, p, (CGMouseButton)button);
  if (!e) return false;
  CGEventSetIntegerValueField(e, kCGMouseEventButtonNumber, button);
  CGEventSetIntegerValueField(e, kCGMouseEventClickState, click_state);
  mi_post(h, e, flags);
  CFRelease(e);
  return true;
}

static bool mi_post_scroll_event(mi_handle *h, CGPoint p, bool continuous, double line_dy,
                                 double line_dx, double px_dy, double px_dx, uint8_t phase,
                                 uint8_t momentum, uint64_t flags) {
  double primary_dy = continuous ? px_dy : line_dy;
  double primary_dx = continuous ? px_dx : line_dx;
  CGEventRef e = CGEventCreateScrollWheelEvent2(
      h->source, continuous ? kCGScrollEventUnitPixel : kCGScrollEventUnitLine, 2,
      (int32_t)lround(primary_dy), (int32_t)lround(primary_dx), 0);
  if (!e) return false;
  CGEventSetIntegerValueField(e, kCGScrollWheelEventIsContinuous, continuous ? 1 : 0);
  CGEventSetDoubleValueField(e, kCGScrollWheelEventFixedPtDeltaAxis1, line_dy);
  CGEventSetDoubleValueField(e, kCGScrollWheelEventFixedPtDeltaAxis2, line_dx);
  // Fields 96 and 97 hold whole points; round rather than truncate.
  CGEventSetIntegerValueField(e, kCGScrollWheelEventPointDeltaAxis1, llround(px_dy));
  CGEventSetIntegerValueField(e, kCGScrollWheelEventPointDeltaAxis2, llround(px_dx));
  CGEventSetIntegerValueField(e, kCGScrollWheelEventScrollPhase, phase);
  CGEventSetIntegerValueField(e, kCGScrollWheelEventMomentumPhase, momentum);
  CGEventSetLocation(e, p);
  mi_post(h, e, flags);
  CFRelease(e);
  return true;
}

static uint64_t mi_caps_flag(mi_handle *h) {
  bool on = false;
  return h->os.caps_get(h->os.ctx, &on) && on ? kCGEventFlagMaskAlphaShift : 0;
}

static uint64_t mi_held_modifier_flags(mi_handle *h) {
  uint64_t flags = 0;
  for (int i = 0; i < MI_SIDES; i++)
    if (bit_get(h->inj_keys, kSides[i].keycode)) flags |= kSides[i].independent | kSides[i].dependent;
  return flags;
}

// R62: other keys, then modifiers, then buttons, then open scroll phases.
// Flags shrink with the held set and end at the Caps Lock state. Caller
// holds inject_lock. Releases pass every gate (R63).
static uint32_t mi_release_all_locked(mi_handle *h, double x, double y) {
  uint32_t posted = 0;
  uint64_t caps = mi_caps_flag(h);
  uint64_t mods = mi_held_modifier_flags(h);
  for (uint32_t k = 0; k < MI_KEYS; k++) {
    if (!bit_get(h->inj_keys, k) || mi_side_of((uint16_t)k)) continue;
    bit_clear(h->inj_keys, k);
    if (mi_post_key_event(h, (uint16_t)k, false, mods | caps)) posted++;
  }
  for (int i = 0; i < MI_SIDES; i++) {
    uint8_t k = kSides[i].keycode;
    if (!bit_get(h->inj_keys, k)) continue;
    bit_clear(h->inj_keys, k);
    mods = mi_held_modifier_flags(h);
    if (mi_post_key_event(h, k, false, mods | caps)) posted++;
  }
  if (h->inj_buttons) {
    CGPoint p = mi_point_or_cursor(h, x, y);
    for (uint32_t b = 0; b < MI_BUTTONS; b++) {
      if (!(h->inj_buttons & (1u << b))) continue;
      h->inj_buttons &= ~(1u << b);
      if (mi_post_button_event(h, b, false, p, 1, caps)) posted++;
    }
  }
  if (h->scroll_open || h->momentum_open) {
    CGPoint p = mi_point_or_cursor(h, x, y);
    if (h->scroll_open && mi_post_scroll_event(h, p, true, 0, 0, 0, 0, kCGScrollPhaseCancelled,
                                               kCGMomentumScrollPhaseNone, caps))
      posted++;
    if (h->momentum_open && mi_post_scroll_event(h, p, true, 0, 0, 0, 0, 0,
                                                 kCGMomentumScrollPhaseEnd, caps))
      posted++;
    h->scroll_open = h->momentum_open = false;
  }
  h->inj_keys[0] = h->inj_keys[1] = 0;
  h->inj_buttons = 0;
  mi_update_any(h);
  return posted;
}

// MARK: - T2: restore and watchdog (R81, R83, R84, R86)

// R84 steps 1-6. trigger_bits are the notices that asked for it (already
// raised by their requester).
static void t2_restore(mi_handle *h, uint32_t trigger_bits, bool raise) {
  mi_force_pass(h);                                    // (1)
  uint64_t id = atomic_load(&h->latch_word) >> 1;      // (2) set by the requester
  if (atomic_exchange(&h->dissociated, false))         // (3)
    h->os.associate(h->os.ctx, true);
  if (atomic_exchange(&h->hidden, false)) h->os.show(h->os.ctx); // (4)
  bool released = false;                                         // (5)
  for (int attempt = 0; attempt <= 20; attempt++) {
    if (pthread_mutex_trylock(&h->inject_lock) == 0) {
      mi_release_all_locked(h, NAN, NAN);
      pthread_mutex_unlock(&h->inject_lock);
      released = true;
      break;
    }
    if (attempt < 20) usleep(10000);
  }
  if (!released) count(&h->c_restore_lock_failures);
  atomic_store(&h->restore_done, id);
  if (raise) mi_raise(h, MI_NOTICE_RESTORED, id); // (6)
  (void)trigger_bits;
}

static void t2_process_requests(mi_handle *h) {
  uint32_t triggers = atomic_exchange(&h->restore_requests, 0);
  if (triggers) t2_restore(h, triggers, true);
}

// T2 itself decides a restore: latch, trigger notice, restore.
static void t2_escape(mi_handle *h, uint16_t notice, uint64_t arg) {
  mi_latch_new(h);
  mi_force_pass(h);
  mi_raise(h, notice, arg);
  atomic_fetch_or(&h->restore_requests, 1u << notice);
  t2_process_requests(h);
}

static void t2_tick(mi_handle *h, bool manual) {
  if (!manual && atomic_load(&h->fake_now)) return; // tests drive the clock
  uint64_t now = mi_now(h);
  t2_process_requests(h);

  // R83, R84: heartbeat expiry.
  uint64_t beat = atomic_load(&h->heartbeat_ns);
  if (beat && now > beat && now - beat > (uint64_t)h->heartbeat_timeout_ms * kMs) {
    if (h->wd_beat != beat) { // a heartbeat came since the last expiry
      h->wd_beat = beat;
      h->wd_raised = h->wd_restored = false;
    }
    if (!h->wd_raised) {
      h->wd_raised = true;
      count(&h->c_watchdog_trips);
      mi_raise(h, MI_NOTICE_WATCHDOG_EXPIRED, 0);
    }
    if (!h->wd_restored && mi_something_to_restore(h)) {
      h->wd_restored = true;
      t2_escape(h, MI_NOTICE_WATCHDOG_EXPIRED, 0);
    }
  } else {
    h->wd_raised = h->wd_restored = false;
  }

  if (!atomic_load(&h->tap_alive)) {
    h->t2_tick_seen_at = 0;
    h->t2_stalled = false;
    return;
  }
  // R81: T1 liveness.
  uint64_t tick = atomic_load(&h->t1_tick);
  if (h->t2_tick_seen_at == 0 || tick != h->t2_last_tick) {
    h->t2_last_tick = tick;
    h->t2_tick_seen_at = now;
    h->t2_stalled = false;
  } else if (!h->t2_stalled && now - h->t2_tick_seen_at >= kStallNs) {
    h->t2_stalled = true;
    if (mi_something_to_restore(h)) {
      count(&h->c_t1_stall_restores);
      t2_escape(h, MI_NOTICE_TAP_THREAD_EXITED, 0);
    } else {
      mi_raise(h, MI_NOTICE_TAP_THREAD_EXITED, 0);
    }
  }
  // R86: a tap can be disabled without the callback seeing the event.
  if (now - h->t2_enable_checked_at >= kEnableCheckNs) {
    h->t2_enable_checked_at = now;
    CFMachPortRef tap = h->tap; // stable while tap_alive: tap_stop syncs with T2 first
    if (tap && !h->os.tap_is_enabled(h->os.ctx, tap)) {
      count(&h->c_tap_disabled_timeout);
      h->os.tap_enable(h->os.ctx, tap, true);
      bool enabled = h->os.tap_is_enabled(h->os.ctx, tap);
      atomic_store(&h->tap_enabled, enabled);
      if (enabled) count(&h->c_tap_reenabled);
      if (mi_mode_suppress(h))
        t2_escape(h, MI_NOTICE_TAP_DISABLED_TIMEOUT, 1);
      else
        mi_raise(h, MI_NOTICE_TAP_DISABLED_TIMEOUT, 1);
      if (!enabled) mi_raise(h, MI_NOTICE_TAP_REENABLE_FAILED, 0);
    }
  }
}

// MARK: - Lifecycle (R34, R39, R41)

uint32_t muster_input_abi_version(void) { return MI_ABI_VERSION; }

static bool mi_config_valid(const mi_config *c) {
  if (c->abi_version != MI_ABI_VERSION) return false;
  uint32_t q = c->queue_capacity;
  if (q < 256 || q > 4096 || (q & (q - 1))) return false;
  if (c->heartbeat_timeout_ms < 500 || c->heartbeat_timeout_ms > 5000) return false;
  if (c->watchdog_period_ms < 20 || c->watchdog_period_ms > 500 ||
      c->watchdog_period_ms > c->heartbeat_timeout_ms / 4)
    return false;
  if ((c->marker >> 32) != kMarkerHigh) return false;
  if (c->inject_state_id != kCGEventSourceStateHIDSystemState &&
      c->inject_state_id != kCGEventSourceStatePrivate)
    return false;
  if (c->chord_count < 1 || c->chord_count > 4) return false;
  for (uint32_t i = 0; i < c->chord_count; i++) {
    const mi_chord *k = &c->chords[i];
    if (k->keycode >= MI_KEYS || k->reserved[0] || k->reserved[1] || k->reserved[2]) return false;
    if (k->required_flags & ~kMods4) return false;
  }
  return true;
}

static void mi_free(mi_handle *h) {
  if (h->wd_timer) (void)(__bridge_transfer id)h->wd_timer;
  if (h->restore_source) (void)(__bridge_transfer id)h->restore_source;
  if (h->wd_queue) (void)(__bridge_transfer id)h->wd_queue;
  if (h->ready_sem) (void)(__bridge_transfer id)h->ready_sem;
  if (h->t1_ready) (void)(__bridge_transfer id)h->t1_ready;
  if (h->t1_exited) (void)(__bridge_transfer id)h->t1_exited;
  if (h->source) CFRelease(h->source);
  if (h->hid) IOServiceClose(h->hid);
  pthread_mutex_destroy(&h->inject_lock);
  free(h->ring);
  free(h);
}

static mi_status mi_create(const mi_config *cfg, mi_handle **out) {
  if (!cfg || !out || !mi_config_valid(cfg)) return MI_E_ARG;
  mi_handle *h = NULL;
  if (posix_memalign((void **)&h, 64, sizeof *h) != 0 || !h) return MI_E_INTERNAL;
  memset(h, 0, sizeof *h);
  pthread_mutex_init(&h->inject_lock, NULL);
  h->capacity = cfg->queue_capacity;
  h->cap_mask = cfg->queue_capacity - 1;
  h->heartbeat_timeout_ms = cfg->heartbeat_timeout_ms;
  h->watchdog_period_ms = cfg->watchdog_period_ms;
  h->marker = cfg->marker;
  h->inject_state_id = cfg->inject_state_id;
  h->chord_count = cfg->chord_count;
  memcpy(h->chords, cfg->chords, sizeof h->chords);
  h->notify = cfg->notify;
  h->notify_ctx = cfg->notify_ctx;
  h->pid = getpid();
  h->os = (mi_os){h,           os_post,     os_warp,       os_associate,  os_hide,
                  os_show,     os_location, os_console,    os_caps_get,   os_caps_set,
                  os_tap_create, os_tap_enable, os_tap_is_enabled, os_tap_mask};

  // R99: the ring and every bitmap are allocated now; nothing grows later.
  h->ring = calloc(h->capacity, sizeof(mi_event));
  if (!h->ring) {
    mi_free(h);
    return MI_E_INTERNAL;
  }

  // R60: one injection source that never suppresses local input.
  h->source = CGEventSourceCreate((CGEventSourceStateID)h->inject_state_id);
  if (!h->source) {
    mi_free(h);
    return MI_E_CG;
  }
  CGEventSourceSetUserData(h->source, (int64_t)h->marker);
  CGEventSourceSetLocalEventsFilterDuringSuppressionState(
      h->source, kCGEventFilterMaskPermitAllEvents, kCGEventSuppressionStateSuppressionInterval);
  CGEventSourceSetLocalEventsFilterDuringSuppressionState(
      h->source, kCGEventFilterMaskPermitAllEvents, kCGEventSuppressionStateRemoteMouseDrag);
  CGEventSourceSetLocalEventsSuppressionInterval(h->source, 0);

  // R76: a failure leaves hid at 0 and Caps Lock calls answer MI_E_CG.
  io_service_t service =
      IOServiceGetMatchingService(kIOMainPortDefault, IOServiceMatching(kIOHIDSystemClass));
  if (service) {
    if (IOServiceOpen(service, mach_task_self(), kIOHIDParamConnectType, &h->hid) != KERN_SUCCESS)
      h->hid = 0;
    IOObjectRelease(service);
  }

  h->ready_sem = (__bridge_retained void *)dispatch_semaphore_create(0);
  h->t1_ready = (__bridge_retained void *)dispatch_semaphore_create(0);
  h->t1_exited = (__bridge_retained void *)dispatch_semaphore_create(0);

  // R40: T2, a private serial queue with a timer and a data source. The
  // timer stays inactive until the watchdog is armed.
  dispatch_queue_attr_t attr = dispatch_queue_attr_make_with_qos_class(
      DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INTERACTIVE, 0);
  dispatch_queue_t queue = dispatch_queue_create("muster.desk-input.watchdog", attr);
  h->wd_queue = (__bridge_retained void *)queue;
  dispatch_source_t timer = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, queue);
  uint64_t period = (uint64_t)h->watchdog_period_ms * kMs;
  dispatch_source_set_timer(timer, dispatch_time(DISPATCH_TIME_NOW, (int64_t)period), period,
                            period / 10);
  dispatch_source_set_event_handler(timer, ^{
    t2_tick(h, false);
  });
  h->wd_timer = (__bridge_retained void *)timer;
  dispatch_source_t restore = dispatch_source_create(DISPATCH_SOURCE_TYPE_DATA_OR, 0, 0, queue);
  dispatch_source_set_event_handler(restore, ^{
    t2_process_requests(h);
  });
  dispatch_activate(restore);
  h->restore_source = (__bridge_retained void *)restore;
  *out = h;
  return MI_OK;
}

mi_status muster_input_create(const mi_config *cfg, mi_handle **out) {
  MI_TRY
  return mi_create(cfg, out);
  MI_CATCH
}

static mi_status mi_destroy(mi_handle *h) {
  if (!h) return MI_E_ARG;
  // R41: full local restore first, on T2 like every restore.
  atomic_store(&h->tap_alive, false);
  dispatch_queue_t queue = MI_OBJ(dispatch_queue_t, h->wd_queue);
  dispatch_sync(queue, ^{
    t2_restore(h, 0, false);
  });
  mi_status rc = MI_OK;
  if (h->t1_exists) rc = t1_join(h, kWaitT1Ns);
  dispatch_source_t timer = MI_OBJ(dispatch_source_t, h->wd_timer);
  dispatch_source_cancel(timer);
  if (!atomic_exchange(&h->wd_armed, true)) dispatch_activate(timer); // an inactive source cannot be released
  dispatch_source_cancel(MI_OBJ(dispatch_source_t, h->restore_source));
  dispatch_sync(queue, ^{
  });
  // T1 may still run on this handle; keep it (the process is expected to exit).
  if (rc != MI_OK) return MI_E_THREAD;
  mi_free(h);
  return MI_OK;
}

mi_status muster_input_destroy(mi_handle *h) {
  MI_TRY
  return mi_destroy(h);
  MI_CATCH
}

// MARK: - Capture tap (R42-R45)

// R43: allowed event types per tap option.
static bool mi_mask_valid(mi_tap_option opt, uint64_t mask) {
  if (mask == 0) return false;
  if (opt == MI_TAP_LISTEN_ONLY) return mask == (1ull << kCGEventMouseMoved);
  static const uint8_t allowed[] = {1,  2,  3,  4,  5,  6,  7,  10, 11, 12, 22, 25,
                                    26, 27, 23, 24, 18, 29, 30, 31, 32, 33, 34, 40};
  uint64_t all = 0;
  for (size_t i = 0; i < sizeof allowed; i++) all |= 1ull << allowed[i];
  return (mask & ~all) == 0;
}

static mi_status mi_tap_start(mi_handle *h, mi_tap_location loc, mi_tap_option opt,
                              uint64_t requested, uint64_t *effective) {
  if (!h || !effective) return MI_E_ARG;
  // kCGHIDEventTap (0) is root-only and refused (R42).
  if (loc != MI_TAP_SESSION && loc != MI_TAP_ANNOTATED_SESSION) return MI_E_ARG;
  if (opt != MI_TAP_FILTER && opt != MI_TAP_LISTEN_ONLY) return MI_E_ARG;
  if (!mi_mask_valid(opt, requested)) return MI_E_ARG;
  if (h->t1_exists) return MI_E_STATE;

  // A new tap starts in Pass with empty T1 bitmaps.
  h->t1_applied = atomic_load(&h->mode_word);
  atomic_store(&h->phys_keys[0], 0);
  atomic_store(&h->phys_keys[1], 0);
  atomic_store(&h->phys_buttons, 0);
  memset(h->pre_keys, 0, sizeof h->pre_keys);
  memset(h->post_keys, 0, sizeof h->post_keys);
  memset(h->chord_keys, 0, sizeof h->chord_keys);
  h->pre_buttons = 0;
  h->acc = (mi_motion_acc){0};
  h->t1_loc = loc == MI_TAP_SESSION ? kCGSessionEventTap : kCGAnnotatedSessionEventTap;
  h->t1_opt = opt == MI_TAP_FILTER ? kCGEventTapOptionDefault : kCGEventTapOptionListenOnly;
  h->t1_mask = requested;
  h->t1_result = MI_E_THREAD;
  atomic_store(&h->t1_stop, false);

  pthread_attr_t attr;
  pthread_attr_init(&attr);
  pthread_attr_set_qos_class_np(&attr, QOS_CLASS_USER_INTERACTIVE, 0);
  int created = pthread_create(&h->t1, &attr, t1_main, h);
  pthread_attr_destroy(&attr);
  if (created != 0) return MI_E_THREAD;
  h->t1_exists = true;
  if (dispatch_semaphore_wait(MI_OBJ(dispatch_semaphore_t, h->t1_ready),
                              dispatch_time(DISPATCH_TIME_NOW, (int64_t)kWaitT1Ns)) != 0) {
    atomic_store(&h->t1_stop, true); // T1 exits when its setup ends; tap_stop or destroy joins
    return MI_E_THREAD;
  }
  if (h->t1_result != MI_OK) {
    mi_status rc = h->t1_result;
    t1_join(h, kWaitT1Ns);
    return rc;
  }
  h->tap_listen_only = opt == MI_TAP_LISTEN_ONLY;
  atomic_store(&h->tap_alive, true);
  mi_arm_watchdog(h);
  *effective = atomic_load(&h->effective_mask);
  return MI_OK;
}

mi_status muster_input_tap_start(mi_handle *h, mi_tap_location loc, mi_tap_option opt,
                                 uint64_t requested_mask, uint64_t *effective_mask) {
  MI_TRY
  return mi_tap_start(h, loc, opt, requested_mask, effective_mask);
  MI_CATCH
}

static mi_status mi_tap_stop(mi_handle *h) {
  if (!h) return MI_E_ARG;
  if (!h->t1_exists) return MI_E_STATE;
  atomic_store(&h->tap_alive, false);
  dispatch_sync(MI_OBJ(dispatch_queue_t, h->wd_queue), ^{
                }); // T2 no longer looks at the tap
  // R45: the capture part of a local restore.
  mi_force_pass(h);
  if (atomic_exchange(&h->dissociated, false)) h->os.associate(h->os.ctx, true);
  if (atomic_exchange(&h->hidden, false)) h->os.show(h->os.ctx);
  return t1_join(h, kWaitT1Ns);
}

mi_status muster_input_tap_stop(mi_handle *h) {
  MI_TRY
  return mi_tap_stop(h);
  MI_CATCH
}

// MARK: - Mode and latch (R46, R85)

static mi_status mi_set_mode(mi_handle *h, mi_mode mode, uint64_t generation) {
  if (!h || (mode != MI_MODE_PASS && mode != MI_MODE_SUPPRESS) || generation > (UINT64_MAX >> 1))
    return MI_E_ARG;
  // R85 first; then suppressing needs a filter tap: a listen-only tap cannot
  // suppress, and without a tap nothing would be captured.
  if (mode == MI_MODE_SUPPRESS && mi_latched(h)) return MI_E_LATCHED;
  if (mode == MI_MODE_SUPPRESS && (!atomic_load(&h->tap_alive) || h->tap_listen_only))
    return MI_E_STATE;
  uint64_t cur = atomic_load(&h->mode_word);
  for (;;) {
    if (generation < (cur >> 1)) return MI_E_STALE;
    if (mode == MI_MODE_SUPPRESS && mi_latched(h)) return MI_E_LATCHED;
    uint64_t next = (generation << 1) | (uint64_t)mode;
    if (atomic_compare_exchange_weak(&h->mode_word, &cur, next)) break;
  }
  // A restore that latched while this call ran wins.
  if (mode == MI_MODE_SUPPRESS && mi_latched(h)) {
    mi_force_pass(h);
    return MI_E_LATCHED;
  }
  return MI_OK;
}

mi_status muster_input_set_mode(mi_handle *h, mi_mode mode, uint64_t generation) {
  MI_TRY
  return mi_set_mode(h, mode, generation);
  MI_CATCH
}

static mi_status mi_ack_restore(mi_handle *h, uint64_t restore_id) {
  if (!h) return MI_E_ARG;
  for (;;) {
    uint64_t cur = atomic_load(&h->latch_word);
    uint64_t id = cur >> 1;
    if (restore_id == 0 || restore_id > id) return MI_E_ARG;
    if (restore_id < id) return MI_E_STALE;
    if (!(cur & 1)) return MI_NOOP;
    if (atomic_load(&h->restore_done) != restore_id) return MI_E_STATE; // still restoring
    if (atomic_compare_exchange_strong(&h->latch_word, &cur, restore_id << 1)) return MI_OK;
  }
}

mi_status muster_input_ack_restore(mi_handle *h, uint64_t restore_id) {
  MI_TRY
  return mi_ack_restore(h, restore_id);
  MI_CATCH
}

// MARK: - Queue (R51, R54)

static bool mi_ready(mi_handle *h) {
  return atomic_load(&h->notice_bits) != 0 ||
         atomic_load_explicit(&h->head, memory_order_acquire) !=
             atomic_load_explicit(&h->tail, memory_order_relaxed);
}

static mi_status mi_drain(mi_handle *h, mi_event *buf, uint32_t cap, uint32_t *count_out) {
  if (!h || !count_out || (cap && !buf)) return MI_E_ARG;
  uint32_t n = 0;
  if (cap) {
    // Notices first (R54).
    uint32_t bits = atomic_exchange(&h->notice_bits, 0);
    uint32_t keep = 0;
    uint64_t now = mi_now(h);
    for (uint16_t code = 1; code < MI_NOTICE_MAX; code++) {
      if (!(bits & (1u << code))) continue;
      if (n == cap) {
        keep |= 1u << code;
        continue;
      }
      uint64_t arg = atomic_load(&h->notice_arg[code]);
      mi_event r = {0};
      r.kind = MI_REC_NOTICE;
      r.t_capture_ns = now;
      r.notice = code;
      r.notice_arg = (uint32_t)arg;
      if (code == MI_NOTICE_RESTORED) r.mode_gen = arg;
      buf[n++] = r;
    }
    if (keep) atomic_fetch_or(&h->notice_bits, keep);
    uint64_t tail = atomic_load_explicit(&h->tail, memory_order_relaxed);
    for (;;) {
      uint64_t head = atomic_load_explicit(&h->head, memory_order_acquire);
      uint64_t take = head - tail;
      if (take > cap - n) take = cap - n;
      for (uint64_t i = 0; i < take; i++) buf[n++] = h->ring[(tail + i) & h->cap_mask];
      tail += take;
      atomic_store_explicit(&h->tail, tail, memory_order_release);
      // R51, R55: re-check after publishing the tail (the fence pairs with
      // t1_record's). A drain that returns less than cap therefore saw the
      // ring empty at a point T1 also sees, so the engine may sleep on the
      // notify: T1 wakes it for every record published after that point.
      atomic_thread_fence(memory_order_seq_cst);
      if (n == cap || atomic_load_explicit(&h->head, memory_order_relaxed) == tail) break;
    }
  }
  *count_out = n;
  return MI_OK;
}

mi_status muster_input_drain(mi_handle *h, mi_event *buf, uint32_t cap, uint32_t *count) {
  MI_TRY
  return mi_drain(h, buf, cap, count);
  MI_CATCH
}

static mi_status mi_wait(mi_handle *h, uint32_t timeout_ms) {
  if (!h) return MI_E_ARG;
  uint64_t deadline = mi_real_now() + (uint64_t)timeout_ms * kMs;
  for (;;) {
    if (mi_ready(h)) return MI_OK;
    uint64_t now = mi_real_now();
    if (now >= deadline) return MI_NOOP;
    dispatch_semaphore_wait(MI_OBJ(dispatch_semaphore_t, h->ready_sem),
                            dispatch_time(DISPATCH_TIME_NOW, (int64_t)(deadline - now)));
  }
}

mi_status muster_input_wait(mi_handle *h, uint32_t timeout_ms) {
  MI_TRY
  return mi_wait(h, timeout_ms);
  MI_CATCH
}

// MARK: - Posting (R56-R65)

static mi_status mi_post_motion(mi_handle *h, double x, double y, double dx, double dy,
                                int32_t drag_button, uint8_t click_state, uint64_t flags) {
  if (!h || !mi_finite(x) || !mi_finite(y) || !mi_finite(dx) || !mi_finite(dy) ||
      fabs(dx) > 1e6 || fabs(dy) > 1e6 || drag_button < -1 || drag_button > 31 ||
      !mi_flags_valid(flags))
    return MI_E_ARG;
  if (drag_button >= 0 && !(h->inj_buttons & (1u << drag_button))) return MI_E_ARG; // R11
  mi_status rc = mi_gate(h, kConsoleMaxAgeNs);
  if (rc != MI_OK) return rc;
  CGEventType type = drag_button < 0    ? kCGEventMouseMoved
                     : drag_button == 0 ? kCGEventLeftMouseDragged
                     : drag_button == 1 ? kCGEventRightMouseDragged
                                        : kCGEventOtherMouseDragged;
  // R57
  CGEventRef e = CGEventCreateMouseEvent(h->source, type, CGPointMake(x, y),
                                         (CGMouseButton)(drag_button < 0 ? 0 : drag_button));
  if (!e) return MI_E_CG;
  if (drag_button >= 0) {
    CGEventSetIntegerValueField(e, kCGMouseEventButtonNumber, drag_button);
    CGEventSetIntegerValueField(e, kCGMouseEventClickState, click_state);
  }
  // Fields 4 and 5 hold whole points; round rather than truncate.
  CGEventSetIntegerValueField(e, kCGMouseEventDeltaX, llround(dx));
  CGEventSetIntegerValueField(e, kCGMouseEventDeltaY, llround(dy));
  mi_post(h, e, flags);
  CFRelease(e);
  return MI_OK;
}

// Runs fn under the injection mutex; a thrown exception still unlocks.
#define MI_LOCKED(h, expr)                                                                       \
  do {                                                                                         \
    pthread_mutex_lock(&(h)->inject_lock);                                                     \
    @try {                                                                                     \
      return (expr);                                                                           \
    } @finally {                                                                               \
      pthread_mutex_unlock(&(h)->inject_lock);                                                 \
    }                                                                                          \
  } while (0)

mi_status muster_input_post_motion(mi_handle *h, double x, double y, double dx, double dy,
                                   int32_t drag_button, uint8_t click_state, uint64_t flags) {
  MI_TRY
  if (!h) return MI_E_ARG;
  mi_arm_watchdog(h);
  MI_LOCKED(h, mi_post_motion(h, x, y, dx, dy, drag_button, click_state, flags));
  MI_CATCH
}

static mi_status mi_post_button(mi_handle *h, uint8_t button, bool down, double x, double y,
                                uint8_t click_state, uint64_t flags) {
  if (button >= MI_BUTTONS || !mi_finite(x) || !mi_finite(y) || !mi_flags_valid(flags))
    return MI_E_ARG;
  bool held = h->inj_buttons & (1u << button);
  if (down == held) return MI_NOOP; // R58: repeated down, or up of nothing held
  mi_status rc = down ? mi_gate(h, 0) : (atomic_load(&h->inhibit) ? MI_E_INHIBITED : MI_OK);
  if (rc != MI_OK) return rc;
  if (!mi_post_button_event(h, button, down, CGPointMake(x, y), click_state, flags)) return MI_E_CG;
  if (down)
    h->inj_buttons |= 1u << button;
  else
    h->inj_buttons &= ~(1u << button);
  mi_update_any(h);
  return MI_OK;
}

mi_status muster_input_post_button(mi_handle *h, uint8_t button, bool down, double x, double y,
                                   uint8_t click_state, uint64_t flags) {
  MI_TRY
  if (!h) return MI_E_ARG;
  mi_arm_watchdog(h);
  MI_LOCKED(h, mi_post_button(h, button, down, x, y, click_state, flags));
  MI_CATCH
}

static bool mi_scroll_phase_valid(uint8_t phase) {
  return phase == 0 || phase == kCGScrollPhaseBegan || phase == kCGScrollPhaseChanged ||
         phase == kCGScrollPhaseEnded || phase == kCGScrollPhaseCancelled ||
         phase == kCGScrollPhaseMayBegin;
}

static mi_status mi_post_scroll(mi_handle *h, double x, double y, bool continuous, double line_dy,
                                double line_dx, double px_dy, double px_dx, uint8_t phase,
                                uint8_t momentum, uint64_t flags) {
  double v[] = {x, y, line_dy, line_dx, px_dy, px_dx};
  for (size_t i = 0; i < 6; i++)
    if (!mi_finite(v[i])) return MI_E_ARG;
  // The integer wheel values must not overflow.
  for (size_t i = 2; i < 6; i++)
    if (fabs(v[i]) > 1e6) return MI_E_ARG;
  if (!mi_scroll_phase_valid(phase) || momentum > kCGMomentumScrollPhaseEnd ||
      !mi_flags_valid(flags))
    return MI_E_ARG;
  mi_status rc = mi_gate(h, 0);
  if (rc != MI_OK) return rc;
  if (!mi_post_scroll_event(h, CGPointMake(x, y), continuous, line_dy, line_dx, px_dy, px_dx,
                            phase, momentum, flags))
    return MI_E_CG;
  // R59: what release_all must close.
  if (phase == kCGScrollPhaseBegan || phase == kCGScrollPhaseChanged) h->scroll_open = true;
  if (phase == kCGScrollPhaseEnded || phase == kCGScrollPhaseCancelled) h->scroll_open = false;
  if (momentum == kCGMomentumScrollPhaseBegin || momentum == kCGMomentumScrollPhaseContinue)
    h->momentum_open = true;
  if (momentum == kCGMomentumScrollPhaseEnd) h->momentum_open = false;
  mi_update_any(h);
  return MI_OK;
}

mi_status muster_input_post_scroll(mi_handle *h, double x, double y, bool continuous,
                                   double line_dy, double line_dx, double px_dy, double px_dx,
                                   uint8_t phase, uint8_t momentum, uint64_t flags) {
  MI_TRY
  if (!h) return MI_E_ARG;
  mi_arm_watchdog(h);
  MI_LOCKED(h, mi_post_scroll(h, x, y, continuous, line_dy, line_dx, px_dy, px_dx, phase,
                              momentum, flags));
  MI_CATCH
}

static mi_status mi_post_key(mi_handle *h, uint16_t keycode, bool down, bool autorepeat,
                             uint64_t flags, uint8_t keyboard_type) {
  if (keycode >= MI_KEYS || (autorepeat && !down) || !mi_flags_valid(flags)) return MI_E_ARG;
  bool held = bit_get(h->inj_keys, keycode);
  // R61: a repeat or an up for a key not injected, or a second down.
  if ((autorepeat && !held) || (!down && !held) || (down && !autorepeat && held)) return MI_NOOP;
  mi_status rc = down ? mi_gate(h, 0) : (atomic_load(&h->inhibit) ? MI_E_INHIBITED : MI_OK);
  if (rc != MI_OK) return rc;
  // For a modifier key code this creates a flags-changed event (SDK).
  CGEventRef e = CGEventCreateKeyboardEvent(h->source, (CGKeyCode)keycode, down);
  if (!e) return MI_E_CG;
  CGEventSetIntegerValueField(e, kCGKeyboardEventAutorepeat, autorepeat ? 1 : 0);
  CGEventSetIntegerValueField(e, kCGKeyboardEventKeyboardType, keyboard_type); // R27
  mi_post(h, e, flags);
  CFRelease(e);
  if (down)
    bit_set(h->inj_keys, keycode);
  else
    bit_clear(h->inj_keys, keycode);
  mi_update_any(h);
  return MI_OK;
}

mi_status muster_input_post_key(mi_handle *h, uint16_t keycode, bool down, bool autorepeat,
                                uint64_t flags, uint8_t keyboard_type) {
  MI_TRY
  if (!h) return MI_E_ARG;
  mi_arm_watchdog(h);
  MI_LOCKED(h, mi_post_key(h, keycode, down, autorepeat, flags, keyboard_type));
  MI_CATCH
}

static mi_status mi_release_all(mi_handle *h, double x, double y, uint32_t *released) {
  if (!released || isinf(x) || isinf(y)) return MI_E_ARG;
  uint32_t n = mi_release_all_locked(h, x, y);
  *released = n;
  return n ? MI_OK : MI_NOOP;
}

mi_status muster_input_release_all(mi_handle *h, double x, double y, uint32_t *released) {
  MI_TRY
  if (!h) return MI_E_ARG;
  MI_LOCKED(h, mi_release_all(h, x, y, released));
  MI_CATCH
}

// R64: inhibit releases everything first, then refuses every post and warp.
static mi_status mi_set_inhibit(mi_handle *h, bool inhibit) {
  if (inhibit) {
    mi_release_all_locked(h, NAN, NAN);
    atomic_store(&h->inhibit, true);
  } else {
    atomic_store(&h->inhibit, false);
  }
  return MI_OK;
}

mi_status muster_input_set_inhibit(mi_handle *h, bool inhibit) {
  MI_TRY
  if (!h) return MI_E_ARG;
  MI_LOCKED(h, mi_set_inhibit(h, inhibit));
  MI_CATCH
}

static mi_status mi_injected_state(mi_handle *h, uint8_t keys[16], uint32_t *buttons) {
  if (!keys || !buttons) return MI_E_ARG;
  for (int i = 0; i < 16; i++) keys[i] = (uint8_t)(h->inj_keys[i / 8] >> ((i % 8) * 8));
  *buttons = h->inj_buttons;
  return MI_OK;
}

mi_status muster_input_injected_state(mi_handle *h, uint8_t keys_bitmap[16], uint32_t *buttons) {
  MI_TRY
  if (!h) return MI_E_ARG;
  MI_LOCKED(h, mi_injected_state(h, keys_bitmap, buttons));
  MI_CATCH
}

// R65: exactly one up, bookkeeping untouched; passes the gate as a release.
static mi_status mi_post_repair_up(mi_handle *h, mi_repair_kind kind, uint16_t code, double x,
                                   double y, uint64_t flags) {
  if (!mi_flags_valid(flags) || isinf(x) || isinf(y)) return MI_E_ARG;
  if (kind == MI_REPAIR_KEY) {
    if (code >= MI_KEYS) return MI_E_ARG;
  } else if (kind == MI_REPAIR_BUTTON) {
    if (code >= MI_BUTTONS) return MI_E_ARG;
  } else {
    return MI_E_ARG;
  }
  if (atomic_load(&h->inhibit)) return MI_E_INHIBITED;
  bool ok = kind == MI_REPAIR_KEY
                ? mi_post_key_event(h, code, false, flags)
                : mi_post_button_event(h, code, false, mi_point_or_cursor(h, x, y), 1, flags);
  return ok ? MI_OK : MI_E_CG;
}

mi_status muster_input_post_repair_up(mi_handle *h, mi_repair_kind kind, uint16_t code, double x,
                                      double y, uint64_t flags) {
  MI_TRY
  if (!h) return MI_E_ARG;
  MI_LOCKED(h, mi_post_repair_up(h, kind, code, x, y, flags));
  MI_CATCH
}

// MARK: - Cursor (R66-R71)

static mi_status mi_warp(mi_handle *h, double x, double y, bool reassociate, int32_t *cg_error) {
  if (!cg_error || !mi_finite(x) || !mi_finite(y)) return MI_E_ARG;
  if (atomic_load(&h->inhibit)) return MI_E_INHIBITED;
  // A session off the console never moves the console user's cursor; a
  // locked console on console accepts placement (R92).
  mi_console c = mi_console_sample(h, kConsoleMaxAgeNs);
  if (!c.on_console || !c.login_done || !c.uid_matches) return MI_E_LOCKED;
  int32_t err = h->os.warp(h->os.ctx, x, y);
  if (err == kCGErrorSuccess && reassociate) {
    err = h->os.associate(h->os.ctx, true);
    if (err == kCGErrorSuccess) atomic_store(&h->dissociated, false);
  }
  *cg_error = err;
  return err == kCGErrorSuccess ? MI_OK : MI_E_CG;
}

mi_status muster_input_warp(mi_handle *h, double x, double y, bool reassociate, int32_t *cg_error) {
  MI_TRY
  if (!h) return MI_E_ARG;
  MI_LOCKED(h, mi_warp(h, x, y, reassociate, cg_error));
  MI_CATCH
}

static mi_status mi_associate(mi_handle *h, bool connected, int32_t *cg_error) {
  if (!h || !cg_error) return MI_E_ARG;
  if (connected) {
    int32_t err = h->os.associate(h->os.ctx, true);
    if (err == kCGErrorSuccess) atomic_store(&h->dissociated, false);
    *cg_error = err;
    return err == kCGErrorSuccess ? MI_OK : MI_E_CG;
  }
  // R67: refused while latched (every latch also flips to Pass, so check it
  // first) and unless suppressing.
  if (mi_latched(h)) return MI_E_LATCHED;
  if (!mi_mode_suppress(h)) return MI_E_STATE;
  if (atomic_load(&h->dissociated)) {
    *cg_error = kCGErrorSuccess;
    return MI_NOOP;
  }
  int32_t err = h->os.associate(h->os.ctx, false);
  if (err != kCGErrorSuccess) {
    *cg_error = err;
    return MI_E_CG;
  }
  atomic_store(&h->dissociated, true);
  // A restore that latched meanwhile may have missed the flag: undo.
  if (mi_latched(h)) {
    if (atomic_exchange(&h->dissociated, false)) h->os.associate(h->os.ctx, true);
    return MI_E_LATCHED;
  }
  *cg_error = kCGErrorSuccess;
  return MI_OK;
}

mi_status muster_input_associate(mi_handle *h, bool connected, int32_t *cg_error) {
  MI_TRY
  return mi_associate(h, connected, cg_error);
  MI_CATCH
}

// R68: the shim changes the hide count by at most one.
static mi_status mi_cursor_hide(mi_handle *h, int32_t *cg_error) {
  if (!h || !cg_error) return MI_E_ARG;
  if (mi_latched(h)) return MI_E_LATCHED;
  if (!mi_mode_suppress(h)) return MI_E_STATE;
  if (atomic_load(&h->hidden)) {
    *cg_error = kCGErrorSuccess;
    return MI_NOOP;
  }
  int32_t err = h->os.hide(h->os.ctx);
  if (err != kCGErrorSuccess) {
    *cg_error = err;
    return MI_E_CG;
  }
  atomic_store(&h->hidden, true);
  if (mi_latched(h)) {
    if (atomic_exchange(&h->hidden, false)) h->os.show(h->os.ctx);
    return MI_E_LATCHED;
  }
  *cg_error = kCGErrorSuccess;
  return MI_OK;
}

mi_status muster_input_cursor_hide(mi_handle *h, int32_t *cg_error) {
  MI_TRY
  return mi_cursor_hide(h, cg_error);
  MI_CATCH
}

static mi_status mi_cursor_show(mi_handle *h, int32_t *cg_error) {
  if (!h || !cg_error) return MI_E_ARG;
  if (!atomic_exchange(&h->hidden, false)) {
    *cg_error = kCGErrorSuccess;
    return MI_NOOP;
  }
  int32_t err = h->os.show(h->os.ctx);
  *cg_error = err;
  return err == kCGErrorSuccess ? MI_OK : MI_E_CG;
}

mi_status muster_input_cursor_show(mi_handle *h, int32_t *cg_error) {
  MI_TRY
  return mi_cursor_show(h, cg_error);
  MI_CATCH
}

mi_status muster_input_cursor_location(double *x, double *y) {
  MI_TRY
  if (!x || !y) return MI_E_ARG;
  CGEventRef e = CGEventCreate(NULL);
  if (!e) return MI_E_CG;
  CGPoint p = CGEventGetLocation(e);
  CFRelease(e);
  *x = p.x;
  *y = p.y;
  return MI_OK;
  MI_CATCH
}

// MARK: - Displays (R72, R73)

static mi_status mi_displays(mi_display *buf, uint32_t cap, uint32_t *count_out) {
  if (!buf || !count_out || cap == 0) return MI_E_ARG;
  CGDirectDisplayID ids[MI_MAX_DISPLAYS];
  uint32_t n = 0;
  if (CGGetActiveDisplayList(MI_MAX_DISPLAYS, ids, &n) != kCGErrorSuccess) return MI_E_CG;
  if (n > MI_MAX_DISPLAYS) n = MI_MAX_DISPLAYS;
  if (n > cap) return MI_E_FULL;
  for (uint32_t i = 0; i < n; i++) {
    mi_display d;
    memset(&d, 0, sizeof d);
    d.id = ids[i];
    CFUUIDRef uuid = CGDisplayCreateUUIDFromDisplayID(ids[i]);
    if (uuid) {
      CFStringRef text = CFUUIDCreateString(NULL, uuid);
      if (text) {
        if (!CFStringGetCString(text, d.uuid, sizeof d.uuid, kCFStringEncodingASCII)) d.uuid[0] = 0;
        CFRelease(text);
      }
      CFRelease(uuid);
    }
    d.is_main = CGDisplayIsMain(ids[i]) ? 1 : 0;
    d.is_builtin = CGDisplayIsBuiltin(ids[i]) ? 1 : 0;
    d.is_mirror_secondary = CGDisplayMirrorsDisplay(ids[i]) != kCGNullDirectDisplay ? 1 : 0;
    CGRect b = CGDisplayBounds(ids[i]);
    d.x = b.origin.x;
    d.y = b.origin.y;
    d.width = b.size.width;
    d.height = b.size.height;
    buf[i] = d;
  }
  *count_out = n;
  return MI_OK;
}

mi_status muster_input_displays(mi_display *buf, uint32_t cap, uint32_t *count) {
  MI_TRY
  return mi_displays(buf, cap, count);
  MI_CATCH
}

// MARK: - System state (R74-R78, R122, R147)

mi_status muster_input_console(mi_console *out) {
  MI_TRY
  if (!out) return MI_E_ARG;
  os_console(NULL, out);
  return MI_OK;
  MI_CATCH
}

mi_status muster_input_secure_input(bool *enabled) {
  MI_TRY
  if (!enabled) return MI_E_ARG;
  *enabled = IsSecureEventInputEnabled();
  return MI_OK;
  MI_CATCH
}

mi_status muster_input_caps_lock(mi_handle *h, bool *on) {
  MI_TRY
  if (!h || !on) return MI_E_ARG;
  bool state = false;
  if (!h->os.caps_get(h->os.ctx, &state)) return MI_E_CG;
  *on = state;
  return MI_OK;
  MI_CATCH
}

static mi_status mi_set_caps_lock(mi_handle *h, bool on) {
  mi_status rc = mi_gate(h, 0); // R76: subject to R63's gate
  if (rc != MI_OK) return rc;
  return h->os.caps_set(h->os.ctx, on) ? MI_OK : MI_E_CG;
}

mi_status muster_input_set_caps_lock(mi_handle *h, bool on) {
  MI_TRY
  if (!h) return MI_E_ARG;
  MI_LOCKED(h, mi_set_caps_lock(h, on));
  MI_CATCH
}

mi_status muster_input_double_click_interval_ms(uint32_t *ms) {
  MI_TRY
  if (!ms) return MI_E_ARG;
  double value = [NSEvent doubleClickInterval] * 1000.0;
  if (!isfinite(value) || value < 100 || value > 5000) value = 500;
  *ms = (uint32_t)llround(value);
  return MI_OK;
  MI_CATCH
}

// R78: KBGetLayoutType is documented as not thread safe.
static pthread_mutex_t g_layout_lock = PTHREAD_MUTEX_INITIALIZER;

mi_status muster_input_keyboard_layout_class(uint32_t keyboard_type, uint32_t *ostype) {
  MI_TRY
  if (!ostype || keyboard_type > 255) return MI_E_ARG;
  pthread_mutex_lock(&g_layout_lock);
  PhysicalKeyboardLayoutType type = KBGetLayoutType((SInt16)keyboard_type);
  pthread_mutex_unlock(&g_layout_lock);
  *ostype = (uint32_t)type;
  return MI_OK;
  MI_CATCH
}

// R122: the injection source's own state table, and T1's physical bitmap.
mi_status muster_input_key_state(mi_handle *h, uint16_t keycode, bool *down, bool *physically_down) {
  MI_TRY
  if (!h || !down || !physically_down || keycode >= MI_KEYS) return MI_E_ARG;
  *down = CGEventSourceKeyState(CGEventSourceGetSourceStateID(h->source), (CGKeyCode)keycode);
  *physically_down = phys_key(h, keycode);
  return MI_OK;
  MI_CATCH
}

mi_status muster_input_button_state(mi_handle *h, uint8_t button, bool *down, bool *physically_down) {
  MI_TRY
  if (!h || !down || !physically_down || button >= MI_BUTTONS) return MI_E_ARG;
  *down = CGEventSourceButtonState(CGEventSourceGetSourceStateID(h->source), (CGMouseButton)button);
  *physically_down = (atomic_load(&h->phys_buttons) >> button) & 1;
  return MI_OK;
  MI_CATCH
}

// R147: the smaller of the HID-system and combined-session idle times.
mi_status muster_input_idle_seconds(double *seconds) {
  MI_TRY
  if (!seconds) return MI_E_ARG;
  double hid = CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateHIDSystemState,
                                                      kCGAnyInputEventType);
  double session = CGEventSourceSecondsSinceLastEventType(kCGEventSourceStateCombinedSessionState,
                                                          kCGAnyInputEventType);
  *seconds = fmin(hid, session);
  return MI_OK;
  MI_CATCH
}

// MARK: - Permissions (R79)

static mi_access mi_hid_access(IOHIDRequestType type) {
  switch (IOHIDCheckAccess(type)) {
  case kIOHIDAccessTypeGranted:
    return MI_ACCESS_GRANTED;
  case kIOHIDAccessTypeDenied:
    return MI_ACCESS_DENIED;
  default:
    return MI_ACCESS_UNKNOWN;
  }
}

static void mi_read_permissions(mi_permissions *p) {
  NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @NO};
  p->accessibility = AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options)
                         ? MI_ACCESS_GRANTED
                         : MI_ACCESS_DENIED;
  p->input_monitoring = mi_hid_access(kIOHIDRequestTypeListenEvent);
  p->hid_post = mi_hid_access(kIOHIDRequestTypePostEvent);
  p->listen_event = CGPreflightListenEventAccess() ? MI_ACCESS_GRANTED : MI_ACCESS_DENIED;
  p->post_event = CGPreflightPostEventAccess() ? MI_ACCESS_GRANTED : MI_ACCESS_DENIED;
}

mi_status muster_input_permissions(mi_permissions *out) {
  MI_TRY
  if (!out) return MI_E_ARG;
  mi_read_permissions(out);
  return MI_OK;
  MI_CATCH
}

mi_status muster_input_request(mi_request which, mi_permissions *after) {
  MI_TRY
  if (!after) return MI_E_ARG;
  switch (which) {
  case MI_REQ_ACCESSIBILITY: {
    NSDictionary *options = @{(__bridge NSString *)kAXTrustedCheckOptionPrompt : @YES};
    AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
    break;
  }
  case MI_REQ_INPUT_MONITORING:
    IOHIDRequestAccess(kIOHIDRequestTypeListenEvent);
    break;
  case MI_REQ_LISTEN_EVENT:
    CGRequestListenEventAccess();
    break;
  case MI_REQ_POST_EVENT:
    CGRequestPostEventAccess();
    break;
  default:
    return MI_E_ARG;
  }
  mi_read_permissions(after);
  return MI_OK;
  MI_CATCH
}

// MARK: - Heartbeat and status (R80, R82)

mi_status muster_input_heartbeat(mi_handle *h) {
  MI_TRY
  if (!h) return MI_E_ARG;
  atomic_store(&h->heartbeat_ns, mi_now(h));
  mi_arm_watchdog(h);
  return MI_OK;
  MI_CATCH
}

static uint32_t mi_percentile(const uint32_t *counts, uint32_t total, uint32_t pct, uint32_t max) {
  if (total == 0) return 0;
  uint64_t need = ((uint64_t)total * pct + 99) / 100;
  uint64_t seen = 0;
  for (uint32_t b = 0; b < MI_LAT_BUCKETS; b++) {
    seen += counts[b];
    if (seen >= need) return b == MI_LAT_BUCKETS - 1 ? max : b;
  }
  return max;
}

static mi_status mi_status_read(mi_handle *h, mi_status_report *o) {
  if (!h || !o) return MI_E_ARG;
  mi_status_report r;
  memset(&r, 0, sizeof r);
  r.tap_enabled = atomic_load(&h->tap_alive) && atomic_load(&h->tap_enabled);
  r.effective_mask = atomic_load(&h->effective_mask);
  uint64_t head = atomic_load(&h->head), tail = atomic_load(&h->tail);
  r.queue_depth = (uint32_t)(head - tail);
  r.queue_capacity = h->capacity;
#define LOAD(field) atomic_load_explicit(&h->c_##field, memory_order_relaxed)
  r.recorded = LOAD(recorded);
  r.dropped_pass = LOAD(dropped_pass);
  r.lost_motion = LOAD(lost_motion);
  r.suppressed = LOAD(suppressed);
  r.passed_preheld = LOAD(passed_preheld);
  r.other_synthetic = LOAD(other_synthetic);
  r.ours_seen = LOAD(ours_seen);
  r.marker_pid_mismatch = LOAD(marker_pid_mismatch);
  r.postheld_suppressed = LOAD(postheld_suppressed);
  r.t1_stall_restores = LOAD(t1_stall_restores);
  r.tap_disabled_timeout = LOAD(tap_disabled_timeout);
  r.tap_disabled_user = LOAD(tap_disabled_user);
  r.tap_reenabled = LOAD(tap_reenabled);
  r.watchdog_trips = LOAD(watchdog_trips);
  r.overflow_escapes = LOAD(overflow_escapes);
  r.chord_hits = LOAD(chord_hits);
#undef LOAD
  uint64_t beat = atomic_load(&h->heartbeat_ns), now = mi_now(h);
  r.last_heartbeat_age_ms = beat && now > beat ? (now - beat) / kMs : 0;
  r.t1_tick = atomic_load(&h->t1_tick);
  uint32_t counts[MI_LAT_BUCKETS], total = 0;
  for (uint32_t b = 0; b < MI_LAT_BUCKETS; b++) {
    counts[b] = atomic_load_explicit(&h->lat_counts[b], memory_order_relaxed);
    total += counts[b];
  }
  uint32_t max = atomic_load(&h->lat_max);
  r.callback_p50_us = mi_percentile(counts, total, 50, max);
  r.callback_p99_us = mi_percentile(counts, total, 99, max);
  r.callback_max_us = max;
  uint64_t latch = atomic_load(&h->latch_word);
  r.latched = latch & 1;
  r.restore_id = latch >> 1;
  r.hidden_by_shim = atomic_load(&h->hidden);
  r.dissociated_by_shim = atomic_load(&h->dissociated);
  r.inhibit = atomic_load(&h->inhibit);
  *o = r;
  return MI_OK;
}

mi_status muster_input_status(mi_handle *h, mi_status_report *out) {
  MI_TRY
  return mi_status_read(h, out);
  MI_CATCH
}

// MARK: - Test seam (spec section 8.2)

#ifdef MUSTER_INPUT_TEST_SEAM
_Static_assert(sizeof(muster_input_test_os) == sizeof(mi_os), "test seam mirrors mi_os");

void muster_input_test_set_os(mi_handle *h, const muster_input_test_os *os) {
  mi_os o;
  memcpy(&o, os, sizeof o);
  if (!o.post) o.post = noop_post;
  if (!o.warp) o.warp = noop_warp;
  if (!o.associate) o.associate = noop_associate;
  if (!o.hide) o.hide = noop_cursor;
  if (!o.show) o.show = noop_cursor;
  if (!o.location) o.location = noop_location;
  if (!o.console) o.console = closed_console;
  if (!o.caps_get) o.caps_get = noop_caps_get;
  if (!o.caps_set) o.caps_set = noop_caps_set;
  if (!o.tap_create) o.tap_create = null_tap;
  if (!o.tap_enable) o.tap_enable = noop_tap_enable;
  if (!o.tap_is_enabled) o.tap_is_enabled = noop_tap_is_enabled;
  if (!o.tap_mask) o.tap_mask = noop_tap_mask;
  pthread_mutex_lock(&h->inject_lock);
  h->os = o;
  h->console_valid = false;
  pthread_mutex_unlock(&h->inject_lock);
}

void muster_input_test_set_clock(mi_handle *h, uint64_t now_ns) {
  atomic_store(&h->fake_now, now_ns);
}

bool muster_input_test_callback(mi_handle *h, uint32_t type, CGEventRef event) {
  return t1_handle(h, type, event);
}

uint8_t muster_input_test_classify(mi_handle *h, CGEventRef event) {
  bool mismatch = false;
  return t1_classify(h, event, &mismatch);
}

void muster_input_test_t2_tick(mi_handle *h) {
  dispatch_sync(MI_OBJ(dispatch_queue_t, h->wd_queue), ^{
    t2_tick(h, true);
  });
}

void muster_input_test_t2_sync(mi_handle *h) {
  dispatch_sync(MI_OBJ(dispatch_queue_t, h->wd_queue), ^{
    t2_process_requests(h);
  });
}

void muster_input_test_freeze_t1_tick(mi_handle *h, bool frozen) {
  atomic_store(&h->t1_tick_frozen, frozen);
}

static void bytes_of(const uint64_t *w, uint8_t out[16]) {
  for (int i = 0; i < 16; i++) out[i] = (uint8_t)(w[i / 8] >> ((i % 8) * 8));
}

void muster_input_test_t1_state(mi_handle *h, muster_input_test_t1_bits *out) {
  uint64_t phys[2] = {atomic_load(&h->phys_keys[0]), atomic_load(&h->phys_keys[1])};
  bytes_of(phys, out->physical);
  bytes_of(h->pre_keys, out->pre_held);
  bytes_of(h->post_keys, out->post_held);
  bytes_of(h->chord_keys, out->chord);
  out->physical_buttons = atomic_load(&h->phys_buttons);
  out->pre_held_buttons = h->pre_buttons;
  out->applied_word = h->t1_applied;
}

void muster_input_test_console_parse(CFDictionaryRef session, uint32_t uid, mi_console *out) {
  mi_console_parse(session, uid, out);
}

uint64_t muster_input_test_restore_lock_failures(mi_handle *h) {
  return atomic_load(&h->c_restore_lock_failures);
}
#endif // MUSTER_INPUT_TEST_SEAM

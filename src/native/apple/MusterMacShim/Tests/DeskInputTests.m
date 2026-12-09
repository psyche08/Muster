// Desk input shim tests that need no TCC (ADR 0424; spec section 8.2, R140
// items 1-16 and the origin test). Build with DeskInput.m and run:
//
//   mkdir -p "$CARGO_TARGET_DIR/shim-tests" && xcrun clang -mmacosx-version-min=14.0 -fobjc-arc \
//     -DMUSTER_INPUT_TEST_SEAM \
//     src/native/apple/MusterMacShim/Tests/DeskInputTests.m \
//     src/native/apple/MusterMacShim/Sources/Input/DeskInput.m \
//     -framework AppKit -framework ApplicationServices -framework IOKit -framework Carbon \
//     -framework CoreGraphics -o "$CARGO_TARGET_DIR/shim-tests/desk-input" \
//     && "$CARGO_TARGET_DIR/shim-tests/desk-input"
//
// Every OS call with an effect goes through fakes (muster_input_test_set_os):
// no event is posted, no event tap is created, the cursor never moves and
// Caps Lock is never touched. CGEvent objects are only created and read.
// The real calls left are read-only queries (displays, console, Secure
// Input, permissions without prompting, idle time, cursor location).
#import <Foundation/Foundation.h>
#import <ApplicationServices/ApplicationServices.h>
#import <IOKit/hidsystem/IOLLEvent.h>
#import <mach/mach.h>
#import <malloc/malloc.h>
#import <pthread.h>
#import <stdatomic.h>
#import <stdio.h>
#import <stdlib.h>
#import <unistd.h>

#ifndef MUSTER_INPUT_TEST_SEAM
#error "build with -DMUSTER_INPUT_TEST_SEAM for both files (see above)"
#endif
#import "../Sources/Input/DeskInput.h"

static int g_checks;
#define CHECK(cond)                                                                              \
  do {                                                                                         \
    g_checks++;                                                                                \
    if (!(cond)) {                                                                             \
      fprintf(stderr, "%s:%d: check failed: %s\n", __FILE__, __LINE__, #cond);                \
      exit(1);                                                                                 \
    }                                                                                          \
  } while (0)
#define CHECK_EQ(a, b)                                                                           \
  do {                                                                                         \
    g_checks++;                                                                                \
    long long _a = (long long)(a), _b = (long long)(b);                                        \
    if (_a != _b) {                                                                            \
      fprintf(stderr, "%s:%d: %s == %lld, expected %s == %lld\n", __FILE__, __LINE__, #a, _a, \
              #b, _b);                                                                         \
      exit(1);                                                                                 \
    }                                                                                          \
  } while (0)

static const uint64_t kMs = 1000000ull;
static const uint64_t kT0 = 1000000000000ull; // fake CLOCK_UPTIME_RAW origin
static const uint64_t kMarker = 0x4D555354A1B2C3D4ull;
static const uint64_t kCtl = kCGEventFlagMaskControl, kOpt = kCGEventFlagMaskAlternate,
                      kSft = kCGEventFlagMaskShift, kCmd = kCGEventFlagMaskCommand;

// MARK: - Fake OS

typedef struct {
  pthread_mutex_t lock;
  CFMutableArrayRef posted;
  int warps, assoc_true, assoc_false, hides, shows;
  double warp_x, warp_y, loc_x, loc_y;
  mi_console console;
  bool caps, tap_enabled, tap_create_fails;
  int taps_created;
} fake_os;

static void f_post(void *ctx, CGEventRef e) {
  fake_os *f = ctx;
  CGEventRef copy = CGEventCreateCopy(e);
  pthread_mutex_lock(&f->lock);
  CFArrayAppendValue(f->posted, copy);
  pthread_mutex_unlock(&f->lock);
  CFRelease(copy);
}
static int32_t f_warp(void *ctx, double x, double y) {
  fake_os *f = ctx;
  f->warps++;
  f->warp_x = x;
  f->warp_y = y;
  return kCGErrorSuccess;
}
static int32_t f_associate(void *ctx, bool connected) {
  fake_os *f = ctx;
  if (connected)
    f->assoc_true++;
  else
    f->assoc_false++;
  return kCGErrorSuccess;
}
static int32_t f_hide(void *ctx) {
  ((fake_os *)ctx)->hides++;
  return kCGErrorSuccess;
}
static int32_t f_show(void *ctx) {
  ((fake_os *)ctx)->shows++;
  return kCGErrorSuccess;
}
static void f_location(void *ctx, double *x, double *y) {
  fake_os *f = ctx;
  *x = f->loc_x;
  *y = f->loc_y;
}
static void f_console(void *ctx, mi_console *out) { *out = ((fake_os *)ctx)->console; }
static bool f_caps_get(void *ctx, bool *on) {
  *on = ((fake_os *)ctx)->caps;
  return true;
}
static bool f_caps_set(void *ctx, bool on) {
  ((fake_os *)ctx)->caps = on;
  return true;
}
static void port_callout(CFMachPortRef port, void *msg, CFIndex size, void *info) {}
// A plain Mach port stands in for the tap: T1 runs its real run loop on it,
// but no event ever arrives through it.
static CFMachPortRef f_tap_create(void *ctx, CGEventTapLocation loc, CGEventTapOptions opt,
                                  CGEventMask mask, CGEventTapCallBack cb, void *refcon) {
  fake_os *f = ctx;
  if (f->tap_create_fails) return NULL;
  f->taps_created++;
  CFMachPortContext context = {0, NULL, NULL, NULL, NULL};
  return CFMachPortCreate(NULL, port_callout, &context, NULL);
}
static void f_tap_enable(void *ctx, CFMachPortRef tap, bool enable) {}
static bool f_tap_is_enabled(void *ctx, CFMachPortRef tap) { return ((fake_os *)ctx)->tap_enabled; }
static uint64_t f_tap_mask(void *ctx, CFMachPortRef tap, uint64_t requested) { return requested; }

static const mi_console kUnlocked = {true, true, false, true};
static const mi_console kLocked = {true, true, true, true};
static const mi_console kOffConsole = {false, true, false, true};

static void fake_init(fake_os *f) {
  memset(f, 0, sizeof *f);
  pthread_mutex_init(&f->lock, NULL);
  f->posted = CFArrayCreateMutable(NULL, 0, &kCFTypeArrayCallBacks);
  f->console = kUnlocked;
  f->tap_enabled = true;
  f->loc_x = 100;
  f->loc_y = 200;
}
static void fake_free(fake_os *f) {
  CFRelease(f->posted);
  pthread_mutex_destroy(&f->lock);
}
static CFIndex posted_count(fake_os *f) {
  pthread_mutex_lock(&f->lock);
  CFIndex n = CFArrayGetCount(f->posted);
  pthread_mutex_unlock(&f->lock);
  return n;
}
static CGEventRef posted_at(fake_os *f, CFIndex i) {
  pthread_mutex_lock(&f->lock);
  CGEventRef e = (CGEventRef)CFArrayGetValueAtIndex(f->posted, i);
  pthread_mutex_unlock(&f->lock);
  return e;
}
static void posted_clear(fake_os *f) {
  pthread_mutex_lock(&f->lock);
  CFArrayRemoveAllValues(f->posted);
  pthread_mutex_unlock(&f->lock);
}

static mi_config base_config(void) {
  mi_config c;
  memset(&c, 0, sizeof c);
  c.abi_version = MI_ABI_VERSION;
  c.queue_capacity = 256;
  c.heartbeat_timeout_ms = 1000;
  c.watchdog_period_ms = 100;
  c.marker = kMarker;
  c.inject_state_id = kCGEventSourceStateHIDSystemState;
  c.chord_count = 1;
  c.chords[0].keycode = 0x07; // kVK_ANSI_X
  c.chords[0].required_flags = kCtl | kOpt | kSft;
  return c;
}

static uint64_t g_now;
// Every handle runs on a fixed clock, so the real watchdog timer never acts;
// tests advance time explicitly.
static mi_handle *make_with(fake_os *f, mi_config c) {
  mi_handle *h = NULL;
  CHECK_EQ(muster_input_create(&c, &h), MI_OK);
  CHECK(h != NULL);
  muster_input_test_os os = {f,          f_post,       f_warp,     f_associate,     f_hide,
                             f_show,     f_location,   f_console,  f_caps_get,      f_caps_set,
                             f_tap_create, f_tap_enable, f_tap_is_enabled, f_tap_mask};
  muster_input_test_set_os(h, &os);
  g_now = kT0;
  muster_input_test_set_clock(h, g_now);
  return h;
}
static mi_handle *make(fake_os *f) { return make_with(f, base_config()); }
static void advance(mi_handle *h, uint64_t ns) {
  g_now += ns;
  muster_input_test_set_clock(h, g_now);
}
// The console sample is cached for 50 ms (R63); moving the clock past that
// makes the next gate read the new fake state.
static void set_console(mi_handle *h, fake_os *f, mi_console c) {
  f->console = c;
  advance(h, 60 * kMs);
}

static void start_tap(mi_handle *h) {
  uint64_t eff = 0;
  uint64_t mask = (1ull << 1) | (1ull << 2) | (1ull << 3) | (1ull << 4) | (1ull << 5) |
                  (1ull << 6) | (1ull << 7) | (1ull << 10) | (1ull << 11) | (1ull << 12) |
                  (1ull << 22) | (1ull << 25) | (1ull << 26) | (1ull << 27);
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_FILTER, mask, &eff), MI_OK);
  CHECK_EQ(eff, mask);
}

static mi_status_report status_of(mi_handle *h) {
  mi_status_report r;
  CHECK_EQ(muster_input_status(h, &r), MI_OK);
  return r;
}

// MARK: - Hardware event builders (field 41 = 0, no marker)

static CGEventRef hw(CGEventRef e) {
  CGEventSetIntegerValueField(e, kCGEventSourceUnixProcessID, 0);
  return e;
}
static CGEventRef hw_key(uint16_t key, bool down, bool repeat, uint64_t flags) {
  CGEventRef e = CGEventCreateKeyboardEvent(NULL, key, down);
  CGEventSetIntegerValueField(e, kCGKeyboardEventAutorepeat, repeat ? 1 : 0);
  CGEventSetFlags(e, flags);
  return hw(e);
}
static CGEventRef hw_mouse(CGEventType type, double x, double y, int button) {
  CGEventRef e = CGEventCreateMouseEvent(NULL, type, CGPointMake(x, y), (CGMouseButton)button);
  CGEventSetIntegerValueField(e, kCGMouseEventButtonNumber, button);
  return hw(e);
}
static CGEventRef hw_motion(double x, double y, int64_t dx, int64_t dy) {
  CGEventRef e = hw_mouse(kCGEventMouseMoved, x, y, 0);
  CGEventSetIntegerValueField(e, kCGMouseEventDeltaX, dx);
  CGEventSetIntegerValueField(e, kCGMouseEventDeltaY, dy);
  return e;
}
static CGEventRef hw_typed(uint32_t type) {
  CGEventRef e = CGEventCreate(NULL);
  CGEventSetType(e, (CGEventType)type);
  return hw(e);
}
static CGEventRef hw_scroll(void) {
  return hw(CGEventCreateScrollWheelEvent2(NULL, kCGScrollEventUnitPixel, 2, 1, 0, 0));
}
// Synthetic input from a process (here: this one) without the marker.
static CGEventRef synthetic(CGEventRef e) {
  CGEventSetIntegerValueField(e, kCGEventSourceUnixProcessID, getpid());
  return e;
}
// Feeds one event to the tap's decision on this thread; consumes the event.
static bool feed(mi_handle *h, CGEventRef e) {
  bool pass = muster_input_test_callback(h, CGEventGetType(e), e);
  CFRelease(e);
  return pass;
}

// MARK: - Drain helpers

typedef struct {
  mi_event events[512];
  uint32_t n_events;
  uint32_t notices; // bit per notice code
  uint64_t notice_arg[16];
} drained;

static drained drain_all(mi_handle *h) {
  drained d;
  memset(&d, 0, sizeof d);
  mi_event buf[64];
  for (;;) {
    uint32_t n = 0;
    CHECK_EQ(muster_input_drain(h, buf, 64, &n), MI_OK);
    if (n == 0) break;
    for (uint32_t i = 0; i < n; i++) {
      if (buf[i].kind == MI_REC_NOTICE) {
        CHECK_EQ(buf[i].seq, 0);
        d.notices |= 1u << buf[i].notice;
        d.notice_arg[buf[i].notice] =
            buf[i].notice == MI_NOTICE_RESTORED ? buf[i].mode_gen : buf[i].notice_arg;
      } else {
        CHECK_EQ(buf[i].kind, MI_REC_EVENT);
        CHECK(d.n_events < 512);
        d.events[d.n_events++] = buf[i];
      }
    }
  }
  return d;
}

// Exactly one event record with this type and disposition, and returns it.
static mi_event expect_one(mi_handle *h, uint32_t type, uint8_t disposition) {
  drained d = drain_all(h);
  CHECK_EQ(d.n_events, 1);
  CHECK_EQ(d.events[0].cg_type, type);
  CHECK_EQ(d.events[0].disposition, disposition);
  CHECK_EQ(d.events[0].origin, MI_ORIGIN_HARDWARE);
  return d.events[0];
}
static void expect_none(mi_handle *h) { CHECK_EQ(drain_all(h).n_events, 0); }

static bool bit16(const uint8_t b[16], unsigned i) { return (b[i / 8] >> (i % 8)) & 1; }
static muster_input_test_t1_bits t1_bits(mi_handle *h) {
  muster_input_test_t1_bits s;
  muster_input_test_t1_state(h, &s);
  return s;
}

// Acks the latest restore after T2 performed it.
static void restore_and_ack(mi_handle *h, uint32_t expect_notice) {
  muster_input_test_t2_sync(h);
  drained d = drain_all(h);
  CHECK(d.notices & (1u << MI_NOTICE_RESTORED));
  if (expect_notice) CHECK(d.notices & (1u << expect_notice));
  CHECK_EQ(muster_input_ack_restore(h, d.notice_arg[MI_NOTICE_RESTORED]), MI_OK);
}

// MARK: - R140 item 1: ring

typedef struct {
  mi_handle *h;
  uint32_t n;
  _Atomic bool done;
} producer_args;

static void *producer(void *arg) {
  producer_args *a = arg;
  CGEventRef e = hw_key(0x00, true, false, 0);
  for (uint32_t i = 0; i < a->n; i++) {
    CGEventSetLocation(e, CGPointMake(i, 0));
    muster_input_test_callback(a->h, kCGEventKeyDown, e);
  }
  CFRelease(e);
  atomic_store(&a->done, true);
  return NULL;
}

static void test_ring(void) {
  // Single producer, single consumer under load: order, and every lost
  // record shows as a sequence gap counted in dropped_pass. The consumer
  // is slowed down so that the smallest ring overflows while passing.
  {
    fake_os f;
    fake_init(&f);
    mi_handle *h = make(&f); // 256 records
    producer_args a = {h, 200000, false};
    pthread_t t;
    pthread_create(&t, NULL, producer, &a);
    uint64_t last = 0, received = 0, gaps = 0;
    mi_event buf[64];
    for (;;) {
      bool done = atomic_load(&a.done);
      uint32_t n = 0;
      CHECK_EQ(muster_input_drain(h, buf, 64, &n), MI_OK);
      for (uint32_t i = 0; i < n; i++) {
        if (buf[i].kind != MI_REC_EVENT) continue;
        CHECK(buf[i].seq > last);
        CHECK_EQ(buf[i].seq, (uint64_t)buf[i].x + 1); // the producer's order
        gaps += buf[i].seq - last - 1;
        last = buf[i].seq;
        received++;
      }
      if (done && n == 0) break;
      usleep(20);
    }
    pthread_join(t, NULL);
    mi_status_report r = status_of(h);
    gaps += a.n - last; // drops after the last record
    CHECK_EQ(received + r.dropped_pass, a.n);
    CHECK_EQ(gaps, r.dropped_pass);
    printf("  ring stress: %llu records, %llu dropped while passing\n", received, r.dropped_pass);
    CHECK_EQ(muster_input_destroy(h), MI_OK);
    fake_free(&f);
  }
  // R53: motion reserve, merged motion record, full ring in Pass.
  {
    fake_os f;
    fake_init(&f);
    mi_handle *h = make(&f); // 256 records
    for (int i = 0; i < 192; i++) CHECK(feed(h, hw_key(0x00, i % 2 == 0, false, 0)));
    CHECK(feed(h, hw_motion(1, 1, 1, 0))); // 64 free: still recorded
    CHECK_EQ(status_of(h).queue_depth, 193);
    for (int i = 1; i <= 10; i++) CHECK(feed(h, hw_motion(10 + i, 20, i, -i)));
    CHECK_EQ(status_of(h).queue_depth, 193); // merged, not recorded
    CHECK_EQ(status_of(h).lost_motion, 10);
    CHECK(feed(h, hw_key(0x01, true, false, 0))); // discrete: flush first
    CHECK_EQ(status_of(h).queue_depth, 195);
    drained d = drain_all(h);
    CHECK_EQ(d.n_events, 195);
    for (uint32_t i = 0; i < d.n_events; i++) CHECK_EQ(d.events[i].seq, i + 1);
    mi_event m = d.events[193];
    CHECK_EQ(m.cg_type, kCGEventMouseMoved);
    CHECK_EQ(m.lost_motion, 10);
    CHECK(m.dx == 55 && m.dy == -55);
    CHECK(m.x == 20 && m.y == 20);
    CHECK_EQ(m.disposition, MI_DISP_PASSED);
    CHECK_EQ(d.events[194].cg_type, kCGEventKeyDown);
    CHECK_EQ(d.events[194].keycode, 0x01);
    // Completely full in Pass: a discrete event passes, is dropped and
    // leaves a gap; motion still merges.
    for (int i = 0; i < 256; i++) CHECK(feed(h, hw_key(0x02, i % 2 == 0, false, 0)));
    CHECK_EQ(status_of(h).queue_depth, 256);
    CHECK(feed(h, hw_key(0x03, true, false, 0)));
    CHECK_EQ(status_of(h).dropped_pass, 1);
    CHECK(feed(h, hw_motion(5, 5, 2, 2)));
    d = drain_all(h);
    CHECK_EQ(d.n_events, 256);
    CHECK(feed(h, hw_key(0x03, false, false, 0)));
    d = drain_all(h);
    CHECK_EQ(d.n_events, 2);
    CHECK_EQ(d.events[0].lost_motion, 1);              // the merged motion
    CHECK_EQ(d.events[0].seq, 195 + 256 + 1 + 1);      // after the gap of the dropped key
    CHECK_EQ(d.events[1].seq, d.events[0].seq + 1);
    CHECK_EQ(muster_input_destroy(h), MI_OK);
    fake_free(&f);
  }
  // Full ring while suppressing: the overflow escape (F12, R54).
  {
    fake_os f;
    fake_init(&f);
    mi_handle *h = make(&f);
    start_tap(h);
    CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
    for (int i = 0; i < 256; i++) CHECK(!feed(h, hw_key(0x04, i % 2 == 0, false, 0)));
    CHECK_EQ(status_of(h).queue_depth, 256);
    CHECK(feed(h, hw_key(0x05, true, false, 0))); // passes on overflow
    mi_status_report r = status_of(h);
    CHECK_EQ(r.overflow_escapes, 1);
    // It passed without a slot: a Pass-mode drop, so its gap is one the
    // engine can reconcile (R143).
    CHECK_EQ(r.dropped_pass, 1);
    CHECK(r.latched);
    CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_E_LATCHED);
    CHECK(feed(h, hw_key(0x05, false, false, 0))); // Pass now; its up is not swallowed
    CHECK_EQ(status_of(h).dropped_pass, 2);         // and finds the ring still full
    muster_input_test_t2_sync(h);
    drained d = drain_all(h);
    CHECK(d.notices & (1u << MI_NOTICE_OVERFLOW));
    CHECK(d.notices & (1u << MI_NOTICE_RESTORED));
    CHECK_EQ(d.n_events, 256);
    for (uint32_t i = 0; i < 256; i++) CHECK_EQ(d.events[i].disposition, MI_DISP_SUPPRESSED);
    CHECK(feed(h, hw_key(0x06, true, false, 0)));
    d = drain_all(h);
    CHECK_EQ(d.n_events, 1);
    // Every number between the last suppressed record and this one is
    // accounted for in dropped_pass.
    CHECK_EQ(d.events[0].seq - 256 - 1, status_of(h).dropped_pass);
    CHECK_EQ(muster_input_destroy(h), MI_OK);
    fake_free(&f);
  }
  puts("ok 1 ring");
}

// MARK: - R140 item 2: classification

static void test_classification(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  CHECK_EQ(muster_input_post_key(h, 0x00, true, false, 0, 40), MI_OK);
  CHECK_EQ(posted_count(&f), 1);
  CGEventRef ours = posted_at(&f, 0);
  CHECK_EQ(CGEventGetIntegerValueField(ours, kCGEventSourceUserData), (int64_t)kMarker);
  CHECK_EQ(CGEventGetIntegerValueField(ours, kCGEventSourceUnixProcessID), getpid());
  CHECK_EQ(muster_input_test_classify(h, ours), MI_ORIGIN_OURS);
  CHECK(muster_input_test_callback(h, kCGEventKeyDown, ours));
  CHECK_EQ(status_of(h).ours_seen, 1);
  CHECK_EQ(status_of(h).marker_pid_mismatch, 0);

  CGEventRef zero = CGEventCreateCopy(ours);
  CGEventSetIntegerValueField(zero, kCGEventSourceUnixProcessID, 0);
  CHECK_EQ(muster_input_test_classify(h, zero), MI_ORIGIN_OURS);
  CHECK(feed(h, zero));
  CGEventRef other_pid = CGEventCreateCopy(ours);
  CGEventSetIntegerValueField(other_pid, kCGEventSourceUnixProcessID, 4242);
  CHECK_EQ(muster_input_test_classify(h, other_pid), MI_ORIGIN_OURS);
  CHECK(feed(h, other_pid));
  CHECK_EQ(status_of(h).ours_seen, 3);
  CHECK_EQ(status_of(h).marker_pid_mismatch, 2);

  CGEventRef hardware = hw_key(0x00, true, false, 0);
  CHECK_EQ(muster_input_test_classify(h, hardware), MI_ORIGIN_HARDWARE);
  CFRelease(hardware);
  CGEventRef other = synthetic(CGEventCreateKeyboardEvent(NULL, 0x00, true));
  CHECK_EQ(muster_input_test_classify(h, other), MI_ORIGIN_OTHER);
  CGEventSetIntegerValueField(other, kCGEventSourceUnixProcessID, 4242);
  CHECK_EQ(muster_input_test_classify(h, other), MI_ORIGIN_OTHER);
  CHECK(feed(h, other));
  CHECK_EQ(status_of(h).other_synthetic, 1);
  expect_none(h); // F2 and F3 never record
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 2 classification");
}

// MARK: - R140 item 3: decision table

static void test_decision_table(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  start_tap(h);

  // Pass. F8 records PASSED; a chord in Pass is an ordinary key (R88).
  CHECK(feed(h, hw_key(0x00, true, false, 0)));
  CHECK_EQ(expect_one(h, kCGEventKeyDown, MI_DISP_PASSED).mode_gen, 0);
  CHECK(feed(h, hw_key(0x07, true, false, kCtl | kOpt | kSft)));
  expect_one(h, kCGEventKeyDown, MI_DISP_PASSED);
  CHECK(feed(h, hw_key(0x07, false, false, kCtl | kOpt | kSft)));
  expect_one(h, kCGEventKeyUp, MI_DISP_PASSED);
  CHECK_EQ(status_of(h).chord_hits, 0);
  CHECK(!status_of(h).latched);

  // Held while suppression begins: 'b', left Shift and the left button.
  CHECK(feed(h, hw_key(0x0B, true, false, 0)));
  CHECK(feed(h, hw_key(0x38, true, false, kSft | NX_DEVICELSHIFTKEYMASK)));
  CHECK(feed(h, hw_mouse(kCGEventLeftMouseDown, 5, 5, 0)));
  drain_all(h);

  // F5: the change applies at the first hardware event after it.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
  CHECK_EQ(t1_bits(h).applied_word, 0);
  CHECK(!feed(h, hw_motion(6, 5, 1, 0))); // F12
  CHECK_EQ(expect_one(h, kCGEventMouseMoved, MI_DISP_SUPPRESSED).mode_gen, 1);
  muster_input_test_t1_bits s = t1_bits(h);
  CHECK_EQ(s.applied_word, (1 << 1) | 1);
  CHECK(bit16(s.pre_held, 0x00) && bit16(s.pre_held, 0x0B) && bit16(s.pre_held, 0x38));
  CHECK_EQ(s.pre_held_buttons, 1);

  // F10: a repeat of a pre-held key is suppressed and not recorded.
  CHECK(!feed(h, hw_key(0x0B, true, true, 0)));
  expect_none(h);
  // F9: releases of pre-held keys, modifiers and buttons pass.
  CHECK(feed(h, hw_key(0x0B, false, false, 0)));
  expect_one(h, kCGEventKeyUp, MI_DISP_PASSED_PREHELD);
  CHECK(feed(h, hw_key(0x38, false, false, 0)));
  expect_one(h, kCGEventFlagsChanged, MI_DISP_PASSED_PREHELD);
  CHECK(feed(h, hw_mouse(kCGEventLeftMouseUp, 6, 5, 0)));
  expect_one(h, kCGEventLeftMouseUp, MI_DISP_PASSED_PREHELD);
  CHECK_EQ(status_of(h).passed_preheld, 3);
  s = t1_bits(h);
  CHECK(!bit16(s.pre_held, 0x0B) && !bit16(s.pre_held, 0x38) && s.pre_held_buttons == 0);
  // A second up of a key that is no longer pre-held is suppressed.
  CHECK(!feed(h, hw_key(0x0B, false, false, 0)));
  expect_one(h, kCGEventKeyUp, MI_DISP_SUPPRESSED);

  // F12: everything else is recorded and suppressed, repeats included.
  CHECK(!feed(h, hw_key(0x08, true, false, 0)));
  expect_one(h, kCGEventKeyDown, MI_DISP_SUPPRESSED);
  CHECK(!feed(h, hw_key(0x08, true, true, 0)));
  CHECK_EQ(expect_one(h, kCGEventKeyDown, MI_DISP_SUPPRESSED).autorepeat, 1);
  CHECK(!feed(h, hw_mouse(kCGEventRightMouseDown, 6, 5, 1)));
  expect_one(h, kCGEventRightMouseDown, MI_DISP_SUPPRESSED);
  CHECK(!feed(h, hw_mouse(kCGEventRightMouseUp, 6, 5, 1)));
  expect_one(h, kCGEventRightMouseUp, MI_DISP_SUPPRESSED);
  CHECK(!feed(h, hw_scroll()));
  expect_one(h, kCGEventScrollWheel, MI_DISP_SUPPRESSED);
  CHECK(!feed(h, hw_key(0x3C, true, false, kSft | NX_DEVICERSHIFTKEYMASK)));
  expect_one(h, kCGEventFlagsChanged, MI_DISP_SUPPRESSED);

  // F11: gestures, mouse-cancelled and tablet events are suppressed unrecorded.
  uint32_t gestures[] = {18, 29, 30, 31, 32, 33, 34, 40, 23, 24};
  for (size_t i = 0; i < sizeof gestures / sizeof gestures[0]; i++)
    CHECK(!feed(h, hw_typed(gestures[i])));
  expect_none(h);

  // F2, F3 still pass while suppressing.
  CHECK(feed(h, synthetic(CGEventCreateKeyboardEvent(NULL, 0x09, true))));
  expect_none(h);

  // Back to Pass. 'a' was pre-held and stays out of post-held; 'c' and the
  // right Shift had their downs suppressed and become post-held.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_PASS, 1), MI_OK);
  CHECK(feed(h, hw_motion(7, 5, 1, 0)));
  expect_one(h, kCGEventMouseMoved, MI_DISP_PASSED);
  s = t1_bits(h);
  CHECK(bit16(s.post_held, 0x08) && bit16(s.post_held, 0x3C) && !bit16(s.post_held, 0x00));
  for (int i = 0; i < 16; i++) CHECK_EQ(s.pre_held[i], 0);
  CHECK_EQ(s.pre_held_buttons, 0);
  // F7b: repeats and the up of a post-held key do not reach local apps.
  CHECK(!feed(h, hw_key(0x08, true, true, 0)));
  expect_none(h);
  CHECK(!feed(h, hw_key(0x08, false, false, 0)));
  expect_one(h, kCGEventKeyUp, MI_DISP_SUPPRESSED);
  CHECK_EQ(status_of(h).postheld_suppressed, 2);
  CHECK(!bit16(t1_bits(h).post_held, 0x08));
  // Modifier releases are passed (they align local state with hardware).
  CHECK(feed(h, hw_key(0x3C, false, false, 0)));
  expect_one(h, kCGEventFlagsChanged, MI_DISP_PASSED);
  CHECK(feed(h, hw_key(0x00, false, false, 0)));
  expect_one(h, kCGEventKeyUp, MI_DISP_PASSED);
  // With nothing post-held, a repeat in Pass passes (F8).
  CHECK(feed(h, hw_key(0x0E, true, false, 0)));
  CHECK(feed(h, hw_key(0x0E, true, true, 0)));
  CHECK(feed(h, hw_key(0x0E, false, false, 0)));
  CHECK_EQ(drain_all(h).n_events, 3);

  // F6, F7: the chord while suppressing.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 2), MI_OK);
  CHECK(!feed(h, hw_key(0x3B, true, false, kCtl | NX_DEVICELCTLKEYMASK)));
  CHECK(!feed(h, hw_key(0x3A, true, false, kCtl | kOpt | NX_DEVICELCTLKEYMASK |
                                               NX_DEVICELALTKEYMASK)));
  uint64_t chord_flags = kCtl | kOpt | kSft | NX_DEVICELCTLKEYMASK | NX_DEVICELALTKEYMASK |
                         NX_DEVICELSHIFTKEYMASK;
  CHECK(!feed(h, hw_key(0x38, true, false, chord_flags)));
  CHECK_EQ(drain_all(h).n_events, 3);
  CHECK(!feed(h, hw_key(0x07, true, false,
                        chord_flags | kCGEventFlagMaskAlphaShift | kCGEventFlagMaskSecondaryFn |
                            kCGEventFlagMaskNumericPad)));
  mi_status_report r = status_of(h);
  CHECK_EQ(r.chord_hits, 1);
  CHECK(r.latched);
  CHECK(bit16(t1_bits(h).chord, 0x07));
  CHECK_EQ(t1_bits(h).applied_word & 1, 0); // Pass already, before the callback returned
  CHECK(!feed(h, hw_key(0x07, true, true, chord_flags))); // F7: repeat
  CHECK(!feed(h, hw_key(0x07, false, false, chord_flags))); // F7: up
  CHECK(!bit16(t1_bits(h).chord, 0x07));
  // The chord's modifiers are not suppressed retroactively: their releases pass.
  CHECK(feed(h, hw_key(0x38, false, false, kCtl | kOpt | NX_DEVICELCTLKEYMASK |
                                              NX_DEVICELALTKEYMASK)));
  muster_input_test_t2_sync(h);
  drained d = drain_all(h);
  CHECK(d.notices & (1u << MI_NOTICE_CHORD));
  CHECK_EQ(d.notice_arg[MI_NOTICE_CHORD], 0);
  CHECK(d.notices & (1u << MI_NOTICE_RESTORED));
  CHECK_EQ(d.n_events, 1); // only the Shift release; the chord key never records
  CHECK_EQ(d.events[0].cg_type, kCGEventFlagsChanged);
  CHECK_EQ(d.events[0].disposition, MI_DISP_PASSED);
  CHECK_EQ(muster_input_ack_restore(h, d.notice_arg[MI_NOTICE_RESTORED]), MI_OK);
  CHECK(feed(h, hw_key(0x3A, false, false, kCtl | NX_DEVICELCTLKEYMASK)));
  CHECK(feed(h, hw_key(0x3B, false, false, 0)));
  drain_all(h);

  // F1 in Pass: re-enabled, noticed, nothing latched.
  CHECK(muster_input_test_callback(h, kCGEventTapDisabledByTimeout, NULL));
  r = status_of(h);
  CHECK_EQ(r.tap_disabled_timeout, 1);
  CHECK_EQ(r.tap_reenabled, 1);
  CHECK(!r.latched);
  d = drain_all(h);
  CHECK(d.notices & (1u << MI_NOTICE_TAP_DISABLED_TIMEOUT));
  CHECK(!(d.notices & (1u << MI_NOTICE_TAP_REENABLE_FAILED)));
  // F1 while suppressing: restore, latch; a tap that stays off is reported.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 3), MI_OK);
  CHECK(!feed(h, hw_motion(8, 5, 1, 0)));
  f.tap_enabled = false;
  CGEventRef dummy = CGEventCreate(NULL);
  CHECK(muster_input_test_callback(h, kCGEventTapDisabledByUserInput, dummy));
  CFRelease(dummy);
  f.tap_enabled = true;
  r = status_of(h);
  CHECK_EQ(r.tap_disabled_user, 1);
  CHECK(r.latched);
  muster_input_test_t2_sync(h);
  d = drain_all(h);
  CHECK(d.notices & (1u << MI_NOTICE_TAP_DISABLED_USER));
  CHECK(d.notices & (1u << MI_NOTICE_TAP_REENABLE_FAILED));
  CHECK(d.notices & (1u << MI_NOTICE_RESTORED));
  CHECK(feed(h, hw_motion(9, 5, 1, 0))); // Pass again
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 3 decision table");
}

// MARK: - R140 item 4: chord matcher

static void test_chord_matcher(void) {
  fake_os f;
  fake_init(&f);
  mi_config c = base_config();
  c.chord_count = 4;
  c.chords[1] = (mi_chord){0x35, {0, 0, 0}, kCtl | kOpt | kCmd}; // kVK_Escape
  c.chords[2] = (mi_chord){0x7A, {0, 0, 0}, 0};                  // kVK_F1
  c.chords[3] = (mi_chord){0x31, {0, 0, 0}, kCmd};               // kVK_Space
  mi_handle *h = make_with(&f, c);
  start_tap(h);
  uint64_t gen = 1;
  struct {
    uint16_t key;
    uint64_t flags;
    bool repeat;
    int expect; // chord index, -1 for none
  } cases[] = {
      {0x07, kCtl | kOpt | kSft | NX_DEVICELCTLKEYMASK | kCGEventFlagMaskAlphaShift, false, 0},
      {0x07, kCtl | kOpt | kSft | kCGEventFlagMaskSecondaryFn | kCGEventFlagMaskNumericPad, false, 0},
      {0x07, kCtl | kOpt | kSft | kCmd, false, -1}, // extra modifier
      {0x07, kCtl | kOpt, false, -1},               // missing modifier
      {0x07, kCtl | kOpt | kSft, true, -1},         // autorepeat
      {0x35, kCtl | kOpt | kCmd, false, 1},
      {0x7A, kCGEventFlagMaskSecondaryFn, false, 2},
      {0x7A, kSft, false, -1},
      {0x31, kCmd | NX_DEVICERCMDKEYMASK, false, 3},
      {0x31, kCmd | kOpt, false, -1},
  };
  for (size_t i = 0; i < sizeof cases / sizeof cases[0]; i++) {
    CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, gen++), MI_OK);
    CHECK(!feed(h, hw_motion(1, 1, 1, 0)));
    CHECK(!feed(h, hw_key(cases[i].key, true, cases[i].repeat, cases[i].flags)));
    muster_input_test_t2_sync(h);
    drained d = drain_all(h);
    if (cases[i].expect >= 0) {
      CHECK(d.notices & (1u << MI_NOTICE_CHORD));
      CHECK_EQ(d.notice_arg[MI_NOTICE_CHORD], cases[i].expect);
      CHECK_EQ(muster_input_ack_restore(h, d.notice_arg[MI_NOTICE_RESTORED]), MI_OK);
      CHECK(!feed(h, hw_key(cases[i].key, false, false, 0))); // F7 clears the mark
    } else {
      CHECK(!(d.notices & (1u << MI_NOTICE_CHORD)));
      CHECK_EQ(d.events[d.n_events - 1].disposition, MI_DISP_SUPPRESSED);
      CHECK_EQ(muster_input_set_mode(h, MI_MODE_PASS, gen++), MI_OK);
      CHECK(!feed(h, hw_key(cases[i].key, false, false, 0))); // post-held up (F7b)
    }
    drain_all(h);
  }
  // No match while the applied mode is Pass.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_PASS, gen++), MI_OK);
  CHECK(feed(h, hw_key(0x07, true, false, kCtl | kOpt | kSft)));
  CHECK(!status_of(h).latched);
  CHECK_EQ(status_of(h).chord_hits, 5);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 4 chord matcher");
}

// MARK: - R140 item 5: watchdog

static void test_watchdog(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  advance(h, 500 * kMs);
  muster_input_test_t2_tick(h);
  CHECK_EQ(drain_all(h).notices, 0);
  // Expired with nothing to restore: one notice, nothing else.
  advance(h, 1000 * kMs);
  muster_input_test_t2_tick(h);
  drained d = drain_all(h);
  CHECK_EQ(d.notices, 1u << MI_NOTICE_WATCHDOG_EXPIRED);
  CHECK(!status_of(h).latched);
  CHECK_EQ(status_of(h).watchdog_trips, 1);
  advance(h, 100 * kMs);
  muster_input_test_t2_tick(h);
  CHECK_EQ(drain_all(h).notices, 0);

  // Something injected held: restore at the first check after 1000 ms.
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x00, true, false, 0, 40), MI_OK);
  posted_clear(&f);
  advance(h, 1000 * kMs);
  muster_input_test_t2_tick(h);
  CHECK(!status_of(h).latched);
  advance(h, 1);
  muster_input_test_t2_tick(h);
  mi_status_report r = status_of(h);
  CHECK(r.latched);
  CHECK_EQ(r.restore_id, 1);
  CHECK_EQ(r.watchdog_trips, 2);
  d = drain_all(h);
  CHECK(d.notices & (1u << MI_NOTICE_WATCHDOG_EXPIRED));
  CHECK(d.notices & (1u << MI_NOTICE_RESTORED));
  CHECK_EQ(d.notice_arg[MI_NOTICE_RESTORED], 1);
  CHECK_EQ(posted_count(&f), 1); // the injected key's up
  CHECK_EQ(CGEventGetType(posted_at(&f, 0)), kCGEventKeyUp);
  uint8_t keys[16];
  uint32_t buttons = 1;
  CHECK_EQ(muster_input_injected_state(h, keys, &buttons), MI_OK);
  CHECK_EQ(buttons, 0);
  for (int i = 0; i < 16; i++) CHECK_EQ(keys[i], 0);

  // Latched: no re-capture, no posts; acks need the right id.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_E_LATCHED);
  CHECK_EQ(muster_input_post_key(h, 0x01, true, false, 0, 40), MI_E_LATCHED);
  CHECK_EQ(muster_input_ack_restore(h, 2), MI_E_ARG);
  CHECK_EQ(muster_input_ack_restore(h, 0), MI_E_ARG);
  CHECK_EQ(muster_input_ack_restore(h, 1), MI_OK);
  CHECK(!status_of(h).latched);
  CHECK_EQ(muster_input_ack_restore(h, 1), MI_NOOP);

  // A second restore makes the first id stale.
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x02, true, false, 0, 40), MI_OK);
  advance(h, 1001 * kMs);
  muster_input_test_t2_tick(h);
  CHECK_EQ(status_of(h).restore_id, 2);
  d = drain_all(h);
  CHECK_EQ(d.notices, (1u << MI_NOTICE_WATCHDOG_EXPIRED) | (1u << MI_NOTICE_RESTORED));
  CHECK_EQ(d.notice_arg[MI_NOTICE_RESTORED], 2);
  CHECK_EQ(muster_input_ack_restore(h, 1), MI_E_STALE);
  CHECK_EQ(muster_input_ack_restore(h, 3), MI_E_ARG);
  CHECK_EQ(muster_input_ack_restore(h, 2), MI_OK);
  // A fresh heartbeat re-arms the watchdog.
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  advance(h, 900 * kMs);
  muster_input_test_t2_tick(h);
  CHECK(!(drain_all(h).notices & (1u << MI_NOTICE_WATCHDOG_EXPIRED)));
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 5 watchdog");
}

// MARK: - R140 item 6: mask validation

static void test_masks(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  uint64_t eff = 0;
  uint64_t bad[] = {0, 1ull << 19, 1ull << 20, 1ull << 0, 1ull << 8, 1ull << 13, 1ull << 41,
                    (1ull << 5) | (1ull << 19)};
  for (size_t i = 0; i < sizeof bad / sizeof bad[0]; i++)
    CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_FILTER, bad[i], &eff), MI_E_ARG);
  CHECK_EQ(muster_input_tap_start(h, 0 /* kCGHIDEventTap */, MI_TAP_FILTER, 1ull << 5, &eff),
           MI_E_ARG);
  CHECK_EQ(muster_input_tap_start(h, 3, MI_TAP_FILTER, 1ull << 5, &eff), MI_E_ARG);
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, 2, 1ull << 5, &eff), MI_E_ARG);
  // Listen-only: mouse moved and nothing else.
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_LISTEN_ONLY,
                                  (1ull << 5) | (1ull << 10), &eff),
           MI_E_ARG);
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_LISTEN_ONLY, 1ull << 1, &eff), MI_E_ARG);
  CHECK_EQ(f.taps_created, 0);
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_LISTEN_ONLY, 1ull << 5, &eff), MI_OK);
  CHECK_EQ(eff, 1ull << 5);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_E_STATE); // cannot suppress
  CHECK_EQ(muster_input_tap_stop(h), MI_OK);
  // Every allowed bit at once, on the annotated session too.
  uint64_t all = 0;
  uint8_t allowed[] = {1, 2, 3, 4, 5, 6, 7, 10, 11, 12, 22, 25, 26, 27, 23, 24, 18, 29, 30, 31,
                       32, 33, 34, 40};
  for (size_t i = 0; i < sizeof allowed; i++) all |= 1ull << allowed[i];
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_FILTER, all, &eff), MI_OK);
  CHECK_EQ(eff, all);
  CHECK(status_of(h).tap_enabled);
  CHECK_EQ(muster_input_tap_stop(h), MI_OK);
  CHECK(!status_of(h).tap_enabled);
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_ANNOTATED_SESSION, MI_TAP_FILTER, 1ull << 5, &eff),
           MI_OK);
  CHECK_EQ(muster_input_tap_stop(h), MI_OK);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 6 masks");
}

// MARK: - R140 item 7: physical modifiers

static void test_physical_modifiers(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  bool down = false, phys = false;
  CHECK(feed(h, hw_key(0x38, true, false, kSft | NX_DEVICELSHIFTKEYMASK)));
  CHECK(bit16(t1_bits(h).physical, 0x38));
  CHECK(feed(h, hw_key(0x3C, true, false,
                       kSft | NX_DEVICELSHIFTKEYMASK | NX_DEVICERSHIFTKEYMASK)));
  CHECK(bit16(t1_bits(h).physical, 0x38) && bit16(t1_bits(h).physical, 0x3C));
  CHECK(feed(h, hw_key(0x38, false, false, kSft | NX_DEVICERSHIFTKEYMASK)));
  CHECK(!bit16(t1_bits(h).physical, 0x38) && bit16(t1_bits(h).physical, 0x3C));
  CHECK_EQ(muster_input_key_state(h, 0x3C, &down, &phys), MI_OK);
  CHECK(phys);
  CHECK_EQ(muster_input_key_state(h, 0x38, &down, &phys), MI_OK);
  CHECK(!phys);
  CHECK(feed(h, hw_key(0x3C, false, false, kCGEventFlagMaskNonCoalesced)));
  CHECK(!bit16(t1_bits(h).physical, 0x3C));
  // Fn follows SecondaryFn; Caps Lock is a lock, never held.
  CHECK(feed(h, hw_key(0x3F, true, false, kCGEventFlagMaskSecondaryFn)));
  CHECK(bit16(t1_bits(h).physical, 0x3F));
  CHECK(feed(h, hw_key(0x3F, false, false, 0)));
  CHECK(!bit16(t1_bits(h).physical, 0x3F));
  CHECK(feed(h, hw_key(0x39, true, false, kCGEventFlagMaskAlphaShift)));
  CHECK(!bit16(t1_bits(h).physical, 0x39));
  // Without device bits the side falls back to its device-independent bit.
  CHECK(feed(h, hw_key(0x36, true, false, kCmd)));
  CHECK(bit16(t1_bits(h).physical, 0x36));
  CHECK(feed(h, hw_key(0x36, false, false, 0)));
  CHECK(!bit16(t1_bits(h).physical, 0x36));
  // Buttons 0..31 from downs and ups.
  CHECK(feed(h, hw_mouse(kCGEventOtherMouseDown, 1, 1, 7)));
  CHECK_EQ(t1_bits(h).physical_buttons, 1u << 7);
  CHECK_EQ(muster_input_button_state(h, 7, &down, &phys), MI_OK);
  CHECK(phys);
  CHECK(feed(h, hw_mouse(kCGEventOtherMouseUp, 1, 1, 7)));
  CHECK_EQ(t1_bits(h).physical_buttons, 0);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 7 physical modifiers");
}

// MARK: - R140 item 8: recording

static void test_recording(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  CGEventRef k = hw_key(0x0C, true, true, kSft | NX_DEVICELSHIFTKEYMASK);
  CGEventSetIntegerValueField(k, kCGKeyboardEventKeyboardType, 43);
  CGPoint kp = CGEventGetLocation(k);
  uint64_t kflags = CGEventGetFlags(k), kts = CGEventGetTimestamp(k);
  CHECK(feed(h, k));
  mi_event r = expect_one(h, kCGEventKeyDown, MI_DISP_PASSED);
  CHECK_EQ(r.keycode, 0x0C);
  CHECK_EQ(r.autorepeat, 1);
  CHECK_EQ(r.keyboard_type, 43);
  CHECK_EQ(r.flags, kflags);
  CHECK_EQ(r.t_cg, kts);
  CHECK_EQ(r.t_capture_ns, g_now);
  CHECK(r.x == kp.x && r.y == kp.y);
  CHECK_EQ(r.lost_motion, 0);

  CGEventRef m = hw_mouse(kCGEventMouseMoved, 10.5, 20.25, 0);
  CGEventSetIntegerValueField(m, kCGMouseEventDeltaX, 3);
  CGEventSetIntegerValueField(m, kCGMouseEventDeltaY, -4);
  CGEventSetIntegerValueField(m, kCGEventUnacceleratedPointerMovementX, 5);
  CGEventSetIntegerValueField(m, kCGEventUnacceleratedPointerMovementY, -6);
  CHECK(feed(h, m));
  r = expect_one(h, kCGEventMouseMoved, MI_DISP_PASSED);
  CHECK(r.x == 10.5 && r.y == 20.25 && r.dx == 3 && r.dy == -4 && r.udx == 5 && r.udy == -6);

  CGEventRef drag = hw_mouse(kCGEventLeftMouseDragged, 1, 2, 0);
  CGEventSetIntegerValueField(drag, kCGMouseEventClickState, 2);
  CGEventSetIntegerValueField(drag, kCGMouseEventDeltaX, 7);
  CHECK(feed(h, drag));
  r = expect_one(h, kCGEventLeftMouseDragged, MI_DISP_PASSED);
  CHECK(r.button == 0 && r.click_state == 2 && r.dx == 7);

  CGEventRef other = hw_mouse(kCGEventOtherMouseDown, 3, 4, 5);
  CGEventSetIntegerValueField(other, kCGMouseEventClickState, 300);
  CHECK(feed(h, other));
  r = expect_one(h, kCGEventOtherMouseDown, MI_DISP_PASSED);
  CHECK(r.button == 5 && r.click_state == 255);
  CGEventRef far = hw_mouse(kCGEventOtherMouseDragged, 3, 4, 40);
  CHECK(feed(h, far));
  CHECK_EQ(expect_one(h, kCGEventOtherMouseDragged, MI_DISP_PASSED).button, 31);

  CGEventRef s = hw(CGEventCreateScrollWheelEvent2(NULL, kCGScrollEventUnitPixel, 2, 3, -2, 0));
  CGEventSetDoubleValueField(s, kCGScrollWheelEventFixedPtDeltaAxis1, 1.5);
  CGEventSetDoubleValueField(s, kCGScrollWheelEventFixedPtDeltaAxis2, -0.25);
  CGEventSetIntegerValueField(s, kCGScrollWheelEventPointDeltaAxis1, 7);
  CGEventSetIntegerValueField(s, kCGScrollWheelEventPointDeltaAxis2, -3);
  CGEventSetIntegerValueField(s, kCGScrollWheelEventScrollPhase, kCGScrollPhaseChanged);
  CGEventSetIntegerValueField(s, kCGScrollWheelEventMomentumPhase, kCGMomentumScrollPhaseContinue);
  CGEventSetLocation(s, CGPointMake(30, 40));
  int64_t w1 = CGEventGetIntegerValueField(s, kCGScrollWheelEventDeltaAxis1);
  int64_t w2 = CGEventGetIntegerValueField(s, kCGScrollWheelEventDeltaAxis2);
  CHECK(feed(h, s));
  r = expect_one(h, kCGEventScrollWheel, MI_DISP_PASSED);
  CHECK(r.line_dy == 1.5 && r.line_dx == -0.25 && r.px_dy == 7 && r.px_dx == -3);
  CHECK(r.wheel_dy == w1 && r.wheel_dx == w2);
  CHECK(r.continuous == 1 && r.scroll_phase == 2 && r.momentum_phase == 2);
  CHECK(r.x == 30 && r.y == 40);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 8 recording");
}

// MARK: - R140 item 9: builders

static void expect_ours(mi_handle *h, CGEventRef e) {
  CHECK_EQ(CGEventGetIntegerValueField(e, kCGEventSourceUserData), (int64_t)kMarker);
  CHECK_EQ(muster_input_test_classify(h, e), MI_ORIGIN_OURS);
}

static void test_builders(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  uint64_t lshift = kSft | NX_DEVICELSHIFTKEYMASK;
  CHECK_EQ(muster_input_post_motion(h, 11, 22, 3.4, -2.6, -1, 0, lshift), MI_OK);
  CGEventRef e = posted_at(&f, 0);
  CHECK_EQ(CGEventGetType(e), kCGEventMouseMoved);
  CHECK(CGEventGetLocation(e).x == 11 && CGEventGetLocation(e).y == 22);
  CHECK_EQ(CGEventGetIntegerValueField(e, kCGMouseEventDeltaX), 3);
  CHECK_EQ(CGEventGetIntegerValueField(e, kCGMouseEventDeltaY), -3);
  CHECK_EQ(CGEventGetFlags(e), lshift);
  expect_ours(h, e);

  struct {
    uint8_t button;
    CGEventType down, up, drag;
  } buttons[] = {{0, kCGEventLeftMouseDown, kCGEventLeftMouseUp, kCGEventLeftMouseDragged},
                 {1, kCGEventRightMouseDown, kCGEventRightMouseUp, kCGEventRightMouseDragged},
                 {4, kCGEventOtherMouseDown, kCGEventOtherMouseUp, kCGEventOtherMouseDragged}};
  for (int i = 0; i < 3; i++) {
    CHECK_EQ(muster_input_post_motion(h, 5, 6, 1, 1, buttons[i].button, 2, 0), MI_E_ARG); // not held
    posted_clear(&f);
    CHECK_EQ(muster_input_post_button(h, buttons[i].button, true, 5, 6, 2, kCmd), MI_OK);
    CHECK_EQ(muster_input_post_motion(h, 7, 8, 2, 0, buttons[i].button, 2, kCmd), MI_OK);
    CHECK_EQ(muster_input_post_button(h, buttons[i].button, false, 7, 8, 2, 0), MI_OK);
    CHECK_EQ(posted_count(&f), 3);
    CGEventRef d = posted_at(&f, 0), g = posted_at(&f, 1), u = posted_at(&f, 2);
    CHECK_EQ(CGEventGetType(d), buttons[i].down);
    CHECK_EQ(CGEventGetType(g), buttons[i].drag);
    CHECK_EQ(CGEventGetType(u), buttons[i].up);
    for (int j = 0; j < 3; j++) {
      CGEventRef x = posted_at(&f, j);
      CHECK_EQ(CGEventGetIntegerValueField(x, kCGMouseEventButtonNumber), buttons[i].button);
      CHECK_EQ(CGEventGetIntegerValueField(x, kCGMouseEventClickState), 2);
      expect_ours(h, x);
    }
    CHECK(CGEventGetLocation(d).x == 5 && CGEventGetLocation(g).x == 7);
    CHECK_EQ(CGEventGetFlags(d), kCmd);
    CHECK_EQ(CGEventGetIntegerValueField(g, kCGMouseEventDeltaX), 2);
  }

  posted_clear(&f);
  CHECK_EQ(muster_input_post_scroll(h, 50, 60, true, 1.5, 0, 12.4, -3, kCGScrollPhaseBegan,
                                    kCGMomentumScrollPhaseNone, 0),
           MI_OK);
  CHECK_EQ(muster_input_post_scroll(h, 50, 60, false, 2, -1, 0, 0, 0, 0, 0), MI_OK);
  CGEventRef px = posted_at(&f, 0), ln = posted_at(&f, 1);
  CHECK_EQ(CGEventGetType(px), kCGEventScrollWheel);
  CHECK_EQ(CGEventGetIntegerValueField(px, kCGScrollWheelEventIsContinuous), 1);
  CHECK(CGEventGetDoubleValueField(px, kCGScrollWheelEventFixedPtDeltaAxis1) == 1.5);
  CHECK_EQ(CGEventGetIntegerValueField(px, kCGScrollWheelEventPointDeltaAxis1), 12);
  CHECK_EQ(CGEventGetIntegerValueField(px, kCGScrollWheelEventPointDeltaAxis2), -3);
  CHECK_EQ(CGEventGetIntegerValueField(px, kCGScrollWheelEventScrollPhase), kCGScrollPhaseBegan);
  CHECK_EQ(CGEventGetIntegerValueField(px, kCGScrollWheelEventMomentumPhase), 0);
  CHECK(CGEventGetLocation(px).x == 50 && CGEventGetLocation(px).y == 60);
  CHECK_EQ(CGEventGetIntegerValueField(ln, kCGScrollWheelEventIsContinuous), 0);
  CHECK_EQ(CGEventGetIntegerValueField(ln, kCGScrollWheelEventDeltaAxis1), 2);
  CHECK_EQ(CGEventGetIntegerValueField(ln, kCGScrollWheelEventDeltaAxis2), -1);
  CHECK(CGEventGetDoubleValueField(ln, kCGScrollWheelEventFixedPtDeltaAxis2) == -1);
  expect_ours(h, px);

  posted_clear(&f);
  CHECK_EQ(muster_input_post_key(h, 0x00, true, false, lshift, 43), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x00, true, true, lshift, 43), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x38, true, false, lshift, 43), MI_OK);
  CGEventRef kd = posted_at(&f, 0), kr = posted_at(&f, 1), mod = posted_at(&f, 2);
  CHECK_EQ(CGEventGetType(kd), kCGEventKeyDown);
  CHECK_EQ(CGEventGetIntegerValueField(kd, kCGKeyboardEventKeycode), 0x00);
  CHECK_EQ(CGEventGetIntegerValueField(kd, kCGKeyboardEventAutorepeat), 0);
  CHECK_EQ(CGEventGetIntegerValueField(kd, kCGKeyboardEventKeyboardType), 43);
  CHECK_EQ(CGEventGetFlags(kd), lshift);
  CHECK_EQ(CGEventGetIntegerValueField(kr, kCGKeyboardEventAutorepeat), 1);
  CHECK_EQ(CGEventGetType(mod), kCGEventFlagsChanged);
  expect_ours(h, kd);
  expect_ours(h, mod);

  // Argument validation (R11).
  CHECK_EQ(muster_input_post_key(h, 0x01, true, false, kCGEventFlagMaskHelp, 43), MI_E_ARG);
  CHECK_EQ(muster_input_post_key(h, 0x01, true, false, kCGEventFlagMaskNonCoalesced, 43), MI_E_ARG);
  CHECK_EQ(muster_input_post_key(h, 128, true, false, 0, 43), MI_E_ARG);
  CHECK_EQ(muster_input_post_key(h, 0x01, false, true, 0, 43), MI_E_ARG);
  CHECK_EQ(muster_input_post_motion(h, NAN, 0, 0, 0, -1, 0, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_motion(h, 0, INFINITY, 0, 0, -1, 0, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_motion(h, 0, 0, 0, 0, 32, 0, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_button(h, 32, true, 0, 0, 1, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_scroll(h, 0, 0, true, 0, 0, 0, 0, 3, 0, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_scroll(h, 0, 0, true, 0, 0, 0, 0, 0, 4, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_scroll(h, 0, 0, true, 0, 0, NAN, 0, 0, 0, 0), MI_E_ARG);
  uint32_t released = 0;
  CHECK_EQ(muster_input_release_all(h, NAN, NAN, &released), MI_OK);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 9 builders");
}

// MARK: - R140 item 10: bookkeeping and the gate

static void test_bookkeeping(void) {
  fake_os f;
  fake_init(&f);
  f.caps = true;
  mi_handle *h = make(&f);
  CHECK_EQ(muster_input_post_key(h, 0x00, true, false, 0, 40), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x0B, true, false, 0, 40), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x38, true, false, 0, 40), MI_OK); // left Shift
  CHECK_EQ(muster_input_post_key(h, 0x36, true, false, 0, 40), MI_OK); // right Command
  CHECK_EQ(muster_input_post_button(h, 0, true, 1, 1, 1, 0), MI_OK);
  CHECK_EQ(muster_input_post_button(h, 3, true, 1, 1, 1, 0), MI_OK);
  CHECK_EQ(muster_input_post_scroll(h, 1, 1, true, 0, 0, 5, 0, kCGScrollPhaseBegan, 0, 0), MI_OK);
  CHECK_EQ(muster_input_post_scroll(h, 1, 1, true, 0, 0, 5, 0, 0, kCGMomentumScrollPhaseBegin, 0),
           MI_OK);
  uint8_t keys[16];
  uint32_t buttons = 0;
  CHECK_EQ(muster_input_injected_state(h, keys, &buttons), MI_OK);
  CHECK(bit16(keys, 0x00) && bit16(keys, 0x0B) && bit16(keys, 0x38) && bit16(keys, 0x36));
  CHECK_EQ(buttons, (1u << 0) | (1u << 3));

  // R58, R61: nothing to do.
  CHECK_EQ(muster_input_post_key(h, 0x01, false, false, 0, 40), MI_NOOP);
  CHECK_EQ(muster_input_post_key(h, 0x01, true, true, 0, 40), MI_NOOP);
  CHECK_EQ(muster_input_post_key(h, 0x00, true, false, 0, 40), MI_NOOP);
  CHECK_EQ(muster_input_post_button(h, 2, false, 1, 1, 1, 0), MI_NOOP);
  CHECK_EQ(muster_input_post_button(h, 0, true, 1, 1, 1, 0), MI_NOOP);

  // R62: keys, modifiers, buttons, scroll; flags shrink to Caps Lock.
  posted_clear(&f);
  uint32_t released = 0;
  CHECK_EQ(muster_input_release_all(h, NAN, NAN, &released), MI_OK);
  CHECK_EQ(released, 8);
  CHECK_EQ(posted_count(&f), 8);
  uint64_t caps = kCGEventFlagMaskAlphaShift;
  uint64_t both = kSft | NX_DEVICELSHIFTKEYMASK | kCmd | NX_DEVICERCMDKEYMASK;
  struct {
    CGEventType type;
    int64_t code;
    uint64_t flags;
  } want[] = {
      {kCGEventKeyUp, 0x00, both | caps},
      {kCGEventKeyUp, 0x0B, both | caps},
      {kCGEventFlagsChanged, 0x36, kSft | NX_DEVICELSHIFTKEYMASK | caps},
      {kCGEventFlagsChanged, 0x38, caps},
      {kCGEventLeftMouseUp, 0, caps},
      {kCGEventOtherMouseUp, 3, caps},
  };
  for (int i = 0; i < 6; i++) {
    CGEventRef e = posted_at(&f, i);
    CHECK_EQ(CGEventGetType(e), want[i].type);
    int64_t code = i < 4 ? CGEventGetIntegerValueField(e, kCGKeyboardEventKeycode)
                         : CGEventGetIntegerValueField(e, kCGMouseEventButtonNumber);
    CHECK_EQ(code, want[i].code);
    CHECK_EQ(CGEventGetFlags(e), want[i].flags);
    expect_ours(h, e);
  }
  CHECK(CGEventGetLocation(posted_at(&f, 4)).x == 100); // at the cursor when x is NaN
  CHECK(CGEventGetLocation(posted_at(&f, 4)).y == 200);
  CHECK_EQ(CGEventGetIntegerValueField(posted_at(&f, 6), kCGScrollWheelEventScrollPhase),
           kCGScrollPhaseCancelled);
  CHECK_EQ(CGEventGetIntegerValueField(posted_at(&f, 6), kCGScrollWheelEventPointDeltaAxis1), 0);
  CHECK_EQ(CGEventGetIntegerValueField(posted_at(&f, 7), kCGScrollWheelEventMomentumPhase),
           kCGMomentumScrollPhaseEnd);
  CHECK_EQ(muster_input_injected_state(h, keys, &buttons), MI_OK);
  for (int i = 0; i < 16; i++) CHECK_EQ(keys[i], 0);
  CHECK_EQ(buttons, 0);
  CHECK_EQ(muster_input_release_all(h, 5, 5, &released), MI_NOOP); // idempotent
  CHECK_EQ(released, 0);
  CHECK_EQ(muster_input_release_all(h, INFINITY, 5, &released), MI_E_ARG);

  // Releases of held keys and buttons pass a locked console (R63).
  CHECK_EQ(muster_input_post_key(h, 0x02, true, false, 0, 40), MI_OK);
  CHECK_EQ(muster_input_post_button(h, 1, true, 1, 1, 1, 0), MI_OK);
  set_console(h, &f, kLocked);
  CHECK_EQ(muster_input_post_key(h, 0x03, true, false, 0, 40), MI_E_LOCKED);
  CHECK_EQ(muster_input_post_button(h, 2, true, 1, 1, 1, 0), MI_E_LOCKED);
  CHECK_EQ(muster_input_post_scroll(h, 1, 1, true, 0, 0, 1, 0, 0, 0, 0), MI_E_LOCKED);
  CHECK_EQ(muster_input_post_motion(h, 1, 1, 1, 1, -1, 0, 0), MI_E_LOCKED);
  CHECK_EQ(muster_input_set_caps_lock(h, false), MI_E_LOCKED);
  CHECK_EQ(muster_input_post_key(h, 0x02, false, false, 0, 40), MI_OK);
  CHECK_EQ(muster_input_post_button(h, 1, false, 1, 1, 1, 0), MI_OK);
  set_console(h, &f, kOffConsole);
  CHECK_EQ(muster_input_post_key(h, 0x03, true, false, 0, 40), MI_E_LOCKED);
  set_console(h, &f, (mi_console){true, false, false, true}); // login not done
  CHECK_EQ(muster_input_post_key(h, 0x03, true, false, 0, 40), MI_E_LOCKED);
  set_console(h, &f, (mi_console){true, true, false, false}); // another user's session
  CHECK_EQ(muster_input_post_key(h, 0x03, true, false, 0, 40), MI_E_LOCKED);

  // Gate order: inhibit, then locked, then latch. Latch through the watchdog.
  set_console(h, &f, kUnlocked);
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x04, true, false, 0, 40), MI_OK);
  advance(h, 1001 * kMs);
  muster_input_test_t2_tick(h);
  CHECK(status_of(h).latched);
  CHECK_EQ(muster_input_set_inhibit(h, true), MI_OK);
  set_console(h, &f, kLocked);
  CHECK_EQ(muster_input_post_key(h, 0x05, true, false, 0, 40), MI_E_INHIBITED);
  CHECK_EQ(muster_input_set_inhibit(h, false), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x05, true, false, 0, 40), MI_E_LOCKED);
  set_console(h, &f, kUnlocked);
  CHECK_EQ(muster_input_post_key(h, 0x05, true, false, 0, 40), MI_E_LATCHED);
  CHECK_EQ(muster_input_set_caps_lock(h, false), MI_E_LATCHED);
  restore_and_ack(h, MI_NOTICE_WATCHDOG_EXPIRED);
  CHECK_EQ(muster_input_set_caps_lock(h, false), MI_OK);
  CHECK(!f.caps);

  // R64: inhibit releases first, then refuses posts and warps.
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x06, true, false, 0, 40), MI_OK);
  posted_clear(&f);
  CHECK_EQ(muster_input_set_inhibit(h, true), MI_OK);
  CHECK_EQ(posted_count(&f), 1);
  CHECK_EQ(CGEventGetType(posted_at(&f, 0)), kCGEventKeyUp);
  CHECK(status_of(h).inhibit);
  int32_t err = 0;
  CHECK_EQ(muster_input_warp(h, 1, 1, false, &err), MI_E_INHIBITED);
  CHECK_EQ(muster_input_post_motion(h, 1, 1, 0, 0, -1, 0, 0), MI_E_INHIBITED);
  CHECK_EQ(muster_input_set_inhibit(h, false), MI_OK);
  CHECK_EQ(muster_input_post_motion(h, 1, 1, 0, 0, -1, 0, 0), MI_OK);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 10 bookkeeping and gate");
}

// MARK: - R140 item 11: cursor gates

static void test_cursor_gates(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  start_tap(h);
  int32_t err = -1;
  CHECK_EQ(muster_input_associate(h, false, &err), MI_E_STATE);
  CHECK_EQ(muster_input_cursor_hide(h, &err), MI_E_STATE);
  CHECK_EQ(f.assoc_false + f.hides, 0);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
  CHECK_EQ(muster_input_associate(h, false, &err), MI_OK);
  CHECK_EQ(err, 0);
  CHECK_EQ(muster_input_associate(h, false, &err), MI_NOOP);
  CHECK_EQ(muster_input_cursor_hide(h, &err), MI_OK);
  CHECK_EQ(muster_input_cursor_hide(h, &err), MI_NOOP);
  CHECK_EQ(f.assoc_false, 1);
  CHECK_EQ(f.hides, 1);
  mi_status_report r = status_of(h);
  CHECK(r.dissociated_by_shim && r.hidden_by_shim);
  // The chord restores: associate and show exactly once.
  CHECK(!feed(h, hw_key(0x07, true, false, kCtl | kOpt | kSft)));
  muster_input_test_t2_sync(h);
  CHECK_EQ(f.assoc_true, 1);
  CHECK_EQ(f.shows, 1);
  r = status_of(h);
  CHECK(!r.dissociated_by_shim && !r.hidden_by_shim && r.latched);
  CHECK_EQ(muster_input_associate(h, false, &err), MI_E_LATCHED);
  CHECK_EQ(muster_input_cursor_hide(h, &err), MI_E_LATCHED);
  CHECK_EQ(muster_input_cursor_show(h, &err), MI_NOOP); // the shim hid nothing now
  CHECK_EQ(f.shows, 1);
  // Warp and associate(true) stay allowed while latched (R85).
  CHECK_EQ(muster_input_warp(h, 12, 34, false, &err), MI_OK);
  CHECK(f.warps == 1 && f.warp_x == 12 && f.warp_y == 34);
  CHECK_EQ(muster_input_warp(h, 12, 34, true, &err), MI_OK);
  CHECK_EQ(f.assoc_true, 2);
  CHECK_EQ(muster_input_associate(h, true, &err), MI_OK);
  // R66: not on console or login not done refuses; locked on console allows.
  set_console(h, &f, kOffConsole);
  CHECK_EQ(muster_input_warp(h, 1, 1, false, &err), MI_E_LOCKED);
  set_console(h, &f, (mi_console){true, false, false, true});
  CHECK_EQ(muster_input_warp(h, 1, 1, false, &err), MI_E_LOCKED);
  set_console(h, &f, kLocked);
  CHECK_EQ(muster_input_warp(h, 5, 6, false, &err), MI_OK);
  CHECK_EQ(f.warps, 3);
  CHECK_EQ(muster_input_warp(h, NAN, 6, false, &err), MI_E_ARG);
  // The motion gate reuses a sample up to 50 ms old.
  set_console(h, &f, kUnlocked);
  CHECK_EQ(muster_input_warp(h, 5, 6, false, &err), MI_OK);
  f.console = kOffConsole;
  advance(h, 40 * kMs);
  CHECK_EQ(muster_input_warp(h, 5, 6, false, &err), MI_OK);
  advance(h, 20 * kMs);
  CHECK_EQ(muster_input_warp(h, 5, 6, false, &err), MI_E_LOCKED);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 11 cursor gates");
}

// MARK: - R140 item 12: API misuse

static void test_api_misuse(void) {
  CHECK_EQ(muster_input_abi_version(), 1);
  mi_handle *x = NULL;
  mi_config c = base_config();
  CHECK_EQ(muster_input_create(NULL, &x), MI_E_ARG);
  CHECK_EQ(muster_input_create(&c, NULL), MI_E_ARG);
  mi_config bad[15];
  for (int i = 0; i < 15; i++) bad[i] = base_config();
  bad[0].abi_version = 2;
  bad[1].queue_capacity = 300;
  bad[2].queue_capacity = 128;
  bad[3].queue_capacity = 8192;
  bad[4].heartbeat_timeout_ms = 400;
  bad[5].watchdog_period_ms = 10;
  bad[6].watchdog_period_ms = 300; // > 1000 / 4
  bad[7].marker = 0x12345678A1B2C3D4ull;
  bad[8].inject_state_id = kCGEventSourceStateCombinedSessionState;
  bad[9].chord_count = 0;
  bad[10].chord_count = 5;
  bad[11].chords[0].keycode = 200;
  bad[12].chords[0].reserved[1] = 1;
  bad[13].chords[0].required_flags |= kCGEventFlagMaskSecondaryFn;
  bad[14].heartbeat_timeout_ms = 6000;
  for (int i = 0; i < 15; i++) CHECK_EQ(muster_input_create(&bad[i], &x), MI_E_ARG);
  CHECK(x == NULL);

  // NULL handle.
  uint64_t u64 = 0;
  uint32_t u32 = 0;
  int32_t i32 = 0;
  bool b1 = false, b2 = false;
  uint8_t keys[16];
  mi_event ev[4];
  mi_status_report sr;
  CHECK_EQ(muster_input_destroy(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_tap_start(NULL, MI_TAP_SESSION, MI_TAP_FILTER, 1ull << 5, &u64), MI_E_ARG);
  CHECK_EQ(muster_input_tap_stop(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_set_mode(NULL, MI_MODE_PASS, 0), MI_E_ARG);
  CHECK_EQ(muster_input_ack_restore(NULL, 1), MI_E_ARG);
  CHECK_EQ(muster_input_drain(NULL, ev, 4, &u32), MI_E_ARG);
  CHECK_EQ(muster_input_wait(NULL, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_motion(NULL, 0, 0, 0, 0, -1, 0, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_button(NULL, 0, true, 0, 0, 1, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_scroll(NULL, 0, 0, true, 0, 0, 0, 0, 0, 0, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_key(NULL, 0, true, false, 0, 40), MI_E_ARG);
  CHECK_EQ(muster_input_release_all(NULL, 0, 0, &u32), MI_E_ARG);
  CHECK_EQ(muster_input_set_inhibit(NULL, true), MI_E_ARG);
  CHECK_EQ(muster_input_injected_state(NULL, keys, &u32), MI_E_ARG);
  CHECK_EQ(muster_input_post_repair_up(NULL, MI_REPAIR_KEY, 0, 0, 0, 0), MI_E_ARG);
  CHECK_EQ(muster_input_warp(NULL, 0, 0, false, &i32), MI_E_ARG);
  CHECK_EQ(muster_input_associate(NULL, true, &i32), MI_E_ARG);
  CHECK_EQ(muster_input_cursor_hide(NULL, &i32), MI_E_ARG);
  CHECK_EQ(muster_input_cursor_show(NULL, &i32), MI_E_ARG);
  CHECK_EQ(muster_input_caps_lock(NULL, &b1), MI_E_ARG);
  CHECK_EQ(muster_input_set_caps_lock(NULL, true), MI_E_ARG);
  CHECK_EQ(muster_input_key_state(NULL, 0, &b1, &b2), MI_E_ARG);
  CHECK_EQ(muster_input_button_state(NULL, 0, &b1, &b2), MI_E_ARG);
  CHECK_EQ(muster_input_heartbeat(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_status(NULL, &sr), MI_E_ARG);
  // NULL out parameters.
  CHECK_EQ(muster_input_cursor_location(NULL, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_displays(NULL, 32, &u32), MI_E_ARG);
  CHECK_EQ(muster_input_console(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_secure_input(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_double_click_interval_ms(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_keyboard_layout_class(40, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_keyboard_layout_class(256, &u32), MI_E_ARG);
  CHECK_EQ(muster_input_idle_seconds(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_permissions(NULL), MI_E_ARG);
  CHECK_EQ(muster_input_request(MI_REQ_ACCESSIBILITY, NULL), MI_E_ARG);

  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_FILTER, 1ull << 5, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_drain(h, NULL, 4, &u32), MI_E_ARG);
  CHECK_EQ(muster_input_drain(h, ev, 4, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_release_all(h, 0, 0, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_injected_state(h, NULL, &u32), MI_E_ARG);
  CHECK_EQ(muster_input_injected_state(h, keys, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_warp(h, 0, 0, false, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_associate(h, true, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_cursor_hide(h, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_cursor_show(h, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_caps_lock(h, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_key_state(h, 0, NULL, &b2), MI_E_ARG);
  CHECK_EQ(muster_input_key_state(h, 128, &b1, &b2), MI_E_ARG);
  CHECK_EQ(muster_input_button_state(h, 32, &b1, &b2), MI_E_ARG);
  CHECK_EQ(muster_input_status(h, NULL), MI_E_ARG);
  CHECK_EQ(muster_input_set_mode(h, 2, 0), MI_E_ARG);
  CHECK_EQ(muster_input_ack_restore(h, 1), MI_E_ARG); // never issued
  // Lifecycle states.
  CHECK_EQ(muster_input_tap_stop(h), MI_E_STATE);
  f.tap_create_fails = true;
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_FILTER, 1ull << 5, &u64), MI_E_TAP);
  CHECK_EQ(muster_input_tap_stop(h), MI_E_STATE);
  f.tap_create_fails = false;
  start_tap(h);
  CHECK_EQ(muster_input_tap_start(h, MI_TAP_SESSION, MI_TAP_FILTER, 1ull << 5, &u64), MI_E_STATE);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_PASS, 5), MI_OK);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_PASS, 4), MI_E_STALE);
  CHECK_EQ(muster_input_tap_stop(h), MI_OK);
  CHECK_EQ(muster_input_tap_stop(h), MI_E_STATE);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 6), MI_E_STATE); // no tap
  CHECK_EQ(muster_input_destroy(h), MI_OK);                           // after tap_stop

  // destroy from every other state; each restores what the shim changed.
  h = make(&f);
  CHECK_EQ(muster_input_destroy(h), MI_OK); // created
  h = make(&f);
  start_tap(h);
  CHECK_EQ(muster_input_destroy(h), MI_OK); // tapping
  h = make(&f);
  start_tap(h);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
  CHECK_EQ(muster_input_associate(h, false, &i32), MI_OK);
  CHECK_EQ(muster_input_cursor_hide(h, &i32), MI_OK);
  CHECK_EQ(muster_input_post_key(h, 0x38, true, false, kSft | NX_DEVICELSHIFTKEYMASK, 40), MI_OK);
  int shows = f.shows, assoc = f.assoc_true;
  posted_clear(&f);
  CHECK_EQ(muster_input_destroy(h), MI_OK); // suppressing, captured, holding Shift
  CHECK_EQ(f.shows, shows + 1);
  CHECK_EQ(f.assoc_true, assoc + 1);
  CHECK_EQ(posted_count(&f), 1); // Shift released
  h = make(&f);
  start_tap(h);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
  CHECK(!feed(h, hw_key(0x07, true, false, kCtl | kOpt | kSft)));
  CHECK_EQ(muster_input_destroy(h), MI_OK); // latched, restore pending
  h = make(&f);
  CHECK_EQ(muster_input_set_inhibit(h, true), MI_OK);
  CHECK_EQ(muster_input_destroy(h), MI_OK); // inhibited
  fake_free(&f);
  puts("ok 12 API misuse");
}

// MARK: - R140 item 13: fast-path hygiene
//
// The interposer replaces the allocation functions of every registered
// malloc zone (public <malloc/malloc.h> zone table) and counts allocations
// made on the measuring thread while a decision runs.

typedef struct {
  malloc_zone_t *zone;
  malloc_zone_t orig;
} hooked_zone;
static hooked_zone g_zones[32];
static _Atomic unsigned g_nzones;
static _Atomic int g_watch;
static pthread_t g_watch_thread;
static _Atomic uint64_t g_allocs;

static const malloc_zone_t *orig_of(malloc_zone_t *z) {
  unsigned n = atomic_load(&g_nzones);
  for (unsigned i = 0; i < n; i++)
    if (g_zones[i].zone == z) return &g_zones[i].orig;
  abort();
}
static inline void note_alloc(void) {
  if (atomic_load_explicit(&g_watch, memory_order_relaxed) && pthread_equal(pthread_self(), g_watch_thread))
    atomic_fetch_add(&g_allocs, 1);
}
static void *hk_malloc(malloc_zone_t *z, size_t s) {
  note_alloc();
  return orig_of(z)->malloc(z, s);
}
static void *hk_calloc(malloc_zone_t *z, size_t n, size_t s) {
  note_alloc();
  return orig_of(z)->calloc(z, n, s);
}
static void *hk_valloc(malloc_zone_t *z, size_t s) {
  note_alloc();
  return orig_of(z)->valloc(z, s);
}
static void *hk_realloc(malloc_zone_t *z, void *p, size_t s) {
  note_alloc();
  return orig_of(z)->realloc(z, p, s);
}
static void *hk_memalign(malloc_zone_t *z, size_t a, size_t s) {
  note_alloc();
  return orig_of(z)->memalign(z, a, s);
}
static unsigned hk_batch(malloc_zone_t *z, size_t s, void **r, unsigned n) {
  note_alloc();
  return orig_of(z)->batch_malloc(z, s, r, n);
}
static void *hk_with_options(malloc_zone_t *z, size_t a, size_t s, uint64_t o) {
  note_alloc();
  return orig_of(z)->malloc_with_options(z, a, s, o);
}
static void *hk_t_malloc(malloc_zone_t *z, size_t s, malloc_type_id_t t) {
  note_alloc();
  return orig_of(z)->malloc_type_malloc(z, s, t);
}
static void *hk_t_calloc(malloc_zone_t *z, size_t n, size_t s, malloc_type_id_t t) {
  note_alloc();
  return orig_of(z)->malloc_type_calloc(z, n, s, t);
}
static void *hk_t_realloc(malloc_zone_t *z, void *p, size_t s, malloc_type_id_t t) {
  note_alloc();
  return orig_of(z)->malloc_type_realloc(z, p, s, t);
}
static void *hk_t_memalign(malloc_zone_t *z, size_t a, size_t s, malloc_type_id_t t) {
  note_alloc();
  return orig_of(z)->malloc_type_memalign(z, a, s, t);
}
static void *hk_t_with_options(malloc_zone_t *z, size_t a, size_t s, uint64_t o, malloc_type_id_t t) {
  note_alloc();
  return orig_of(z)->malloc_type_malloc_with_options(z, a, s, o, t);
}

static bool hook_zone(malloc_zone_t *z) {
  unsigned n = atomic_load(&g_nzones);
  for (unsigned i = 0; i < n; i++)
    if (g_zones[i].zone == z) return true;
  if (n == 32) return false;
  vm_address_t start = trunc_page((vm_address_t)z);
  vm_size_t size = round_page((vm_address_t)z + sizeof(malloc_zone_t)) - start;
  if (vm_protect(mach_task_self(), start, size, false, VM_PROT_READ | VM_PROT_WRITE) != KERN_SUCCESS)
    return false;
  g_zones[n].zone = z;
  g_zones[n].orig = *z;
  atomic_store(&g_nzones, n + 1);
  if (z->malloc) z->malloc = hk_malloc;
  if (z->calloc) z->calloc = hk_calloc;
  if (z->valloc) z->valloc = hk_valloc;
  if (z->realloc) z->realloc = hk_realloc;
  if (z->batch_malloc) z->batch_malloc = hk_batch;
  if (z->version >= 5 && z->memalign) z->memalign = hk_memalign;
  if (z->version >= 15 && z->malloc_with_options) z->malloc_with_options = hk_with_options;
  if (z->version >= 16) {
    if (z->malloc_type_malloc) z->malloc_type_malloc = hk_t_malloc;
    if (z->malloc_type_calloc) z->malloc_type_calloc = hk_t_calloc;
    if (z->malloc_type_realloc) z->malloc_type_realloc = hk_t_realloc;
    if (z->malloc_type_memalign) z->malloc_type_memalign = hk_t_memalign;
    if (z->malloc_type_malloc_with_options)
      z->malloc_type_malloc_with_options = hk_t_with_options;
  }
  return true;
}

static unsigned install_interposer(void) {
  vm_address_t *zones = NULL;
  unsigned count = 0, hooked = 0;
  if (malloc_get_all_zones(mach_task_self(), NULL, &zones, &count) == KERN_SUCCESS)
    for (unsigned i = 0; i < count; i++) hooked += hook_zone((malloc_zone_t *)zones[i]);
  hooked += hook_zone(malloc_default_zone());
  return hooked;
}

static int cmp_u32(const void *a, const void *b) {
  uint32_t x = *(const uint32_t *)a, y = *(const uint32_t *)b;
  return x < y ? -1 : x > y;
}

static void test_fast_path(void) {
  enum { N = 1000000, KINDS = 12 };
  CHECK(install_interposer() > 0);
  g_watch_thread = pthread_self();
  // The interposer must see an allocation made where the decisions run.
  void *(*volatile alloc)(size_t) = malloc;
  atomic_store(&g_watch, 1);
  void *probe = alloc(48);
  atomic_store(&g_watch, 0);
  free(probe);
  CHECK(atomic_load(&g_allocs) > 0);
  atomic_store(&g_allocs, 0);

  fake_os f;
  fake_init(&f);
  mi_config c = base_config();
  c.queue_capacity = 1024;
  mi_handle *h = make_with(&f, c);
  start_tap(h);
  muster_input_test_set_clock(h, 0); // real CLOCK_UPTIME_RAW for the latencies
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  CGEventRef events[KINDS] = {
      hw_key(0x00, true, false, 0),
      hw_key(0x00, true, true, 0),
      hw_key(0x00, false, false, 0),
      hw_key(0x38, true, false, kSft | NX_DEVICELSHIFTKEYMASK),
      hw_key(0x38, false, false, 0),
      hw_motion(10, 10, 1, -1),
      hw_mouse(kCGEventLeftMouseDown, 10, 10, 0),
      hw_mouse(kCGEventLeftMouseDragged, 11, 10, 0),
      hw_mouse(kCGEventLeftMouseUp, 11, 10, 0),
      hw_scroll(),
      hw_typed(29),
      synthetic(CGEventCreateKeyboardEvent(NULL, 0x01, true)),
  };
  uint32_t *ns = calloc(N, sizeof(uint32_t));
  mi_event *buf = calloc(1024, sizeof(mi_event));
  uint32_t got = 0;
  // Warm up CoreGraphics' accessors before watching.
  for (int i = 0; i < 4096; i++) muster_input_test_callback(h, CGEventGetType(events[i % KINDS]), events[i % KINDS]);
  CHECK_EQ(muster_input_drain(h, buf, 1024, &got), MI_OK);
  for (uint32_t i = 0; i < N; i++) {
    if (i == N / 2) {
      CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
    }
    if ((i & 255) == 0) {
      CHECK_EQ(muster_input_drain(h, buf, 1024, &got), MI_OK);
      if ((i & 32767) == 0) CHECK_EQ(muster_input_heartbeat(h), MI_OK);
    }
    CGEventRef e = events[i % KINDS];
    CGEventType type = CGEventGetType(e);
    atomic_store_explicit(&g_watch, 1, memory_order_relaxed);
    uint64_t t0 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    muster_input_test_callback(h, type, e);
    uint64_t t1 = clock_gettime_nsec_np(CLOCK_UPTIME_RAW);
    atomic_store_explicit(&g_watch, 0, memory_order_relaxed);
    ns[i] = (uint32_t)(t1 - t0);
  }
  uint64_t allocs = atomic_load(&g_allocs);
  if (allocs) fprintf(stderr, "decision allocated %llu times\n", allocs);
  CHECK_EQ(allocs, 0);
  mi_status_report r = status_of(h);
  CHECK_EQ(r.overflow_escapes, 0);
  CHECK(!r.latched);
  qsort(ns, N, sizeof(uint32_t), cmp_u32);
  printf("  fast path: %d decisions, no allocation; p50 %u ns, p99 %u ns, max %u ns; "
         "shim status p50 %u us, p99 %u us\n",
         N, ns[N / 2], ns[N / 100 * 99], ns[N - 1], r.callback_p50_us, r.callback_p99_us);
  for (int i = 0; i < KINDS; i++) CFRelease(events[i]);
  free(ns);
  free(buf);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 13 fast path");
}

// MARK: - R140 item 14: tap-thread liveness

static void test_t1_liveness(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  start_tap(h);
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  // Nothing to restore: the notice only.
  muster_input_test_freeze_t1_tick(h, true);
  usleep(250000); // let a tick that was due land before the first check
  muster_input_test_t2_tick(h);
  advance(h, 999 * kMs);
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  muster_input_test_t2_tick(h);
  CHECK_EQ(drain_all(h).notices, 0);
  advance(h, 1 * kMs);
  muster_input_test_t2_tick(h);
  drained d = drain_all(h);
  CHECK_EQ(d.notices, 1u << MI_NOTICE_TAP_THREAD_EXITED);
  CHECK(!status_of(h).latched);
  // T1 alive again, then stalled while suppressing: restore.
  muster_input_test_freeze_t1_tick(h, false);
  uint64_t tick = status_of(h).t1_tick;
  for (int i = 0; i < 40 && status_of(h).t1_tick == tick; i++) usleep(50000);
  CHECK(status_of(h).t1_tick != tick);
  muster_input_test_t2_tick(h);
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
  muster_input_test_freeze_t1_tick(h, true);
  usleep(250000);
  muster_input_test_t2_tick(h);
  advance(h, 1000 * kMs);
  CHECK_EQ(muster_input_heartbeat(h), MI_OK);
  muster_input_test_t2_tick(h);
  mi_status_report r = status_of(h);
  CHECK(r.latched);
  CHECK_EQ(r.t1_stall_restores, 1);
  d = drain_all(h);
  CHECK(d.notices & (1u << MI_NOTICE_TAP_THREAD_EXITED));
  CHECK(d.notices & (1u << MI_NOTICE_RESTORED));
  CHECK(feed(h, hw_motion(1, 1, 1, 0))); // Pass after the restore
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 14 tap-thread liveness");
}

// MARK: - R140 item 15: repair ups

static void test_repair(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  CHECK_EQ(muster_input_post_key(h, 0x00, true, false, 0, 40), MI_OK);
  uint8_t before[16], after[16];
  uint32_t bb = 0, ba = 0;
  CHECK_EQ(muster_input_injected_state(h, before, &bb), MI_OK);
  posted_clear(&f);
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_KEY, 0x38, NAN, NAN, 0), MI_OK);
  CHECK_EQ(posted_count(&f), 1);
  CHECK_EQ(CGEventGetType(posted_at(&f, 0)), kCGEventFlagsChanged);
  CHECK_EQ(CGEventGetIntegerValueField(posted_at(&f, 0), kCGKeyboardEventKeycode), 0x38);
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_BUTTON, 2, 5, 6, 0), MI_OK);
  CHECK_EQ(posted_count(&f), 2);
  CGEventRef up = posted_at(&f, 1);
  CHECK_EQ(CGEventGetType(up), kCGEventOtherMouseUp);
  CHECK_EQ(CGEventGetIntegerValueField(up, kCGMouseEventButtonNumber), 2);
  CHECK(CGEventGetLocation(up).x == 5 && CGEventGetLocation(up).y == 6);
  expect_ours(h, up);
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_BUTTON, 0, NAN, 1, 0), MI_OK); // at the cursor
  CHECK(CGEventGetLocation(posted_at(&f, 2)).x == 100);
  // Even for a key the bitmaps hold, the bitmaps do not change.
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_KEY, 0x00, NAN, NAN, 0), MI_OK);
  CHECK_EQ(muster_input_injected_state(h, after, &ba), MI_OK);
  CHECK(memcmp(before, after, 16) == 0 && bb == ba);
  CHECK(bit16(after, 0x00));
  // A release: allowed on a locked console, refused while inhibited.
  set_console(h, &f, kLocked);
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_KEY, 0x01, NAN, NAN, 0), MI_OK);
  CHECK_EQ(muster_input_set_inhibit(h, true), MI_OK);
  posted_clear(&f);
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_KEY, 0x01, NAN, NAN, 0), MI_E_INHIBITED);
  CHECK_EQ(posted_count(&f), 0);
  CHECK_EQ(muster_input_set_inhibit(h, false), MI_OK);
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_KEY, 128, NAN, NAN, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_repair_up(h, MI_REPAIR_BUTTON, 32, NAN, NAN, 0), MI_E_ARG);
  CHECK_EQ(muster_input_post_repair_up(h, 2, 0, NAN, NAN, 0), MI_E_ARG);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok 15 repair ups");
}

// MARK: - R140 item 16: console fail-closed

static void test_console(void) {
  mi_console c;
  const mi_console closed = {false, false, true, false};
  muster_input_test_console_parse(NULL, getuid(), &c);
  CHECK(memcmp(&c, &closed, sizeof c) == 0);
  NSDictionary *good = @{
    @"kCGSSessionOnConsoleKey" : @YES,
    @"kCGSessionLoginDoneKey" : @YES,
    @"kCGSSessionUserIDKey" : @(getuid()),
  };
  muster_input_test_console_parse((__bridge CFDictionaryRef)good, getuid(), &c);
  CHECK(c.on_console && c.login_done && !c.screen_locked && c.uid_matches);
  NSMutableDictionary *locked = [good mutableCopy];
  locked[@"CGSSessionScreenIsLocked"] = @YES;
  muster_input_test_console_parse((__bridge CFDictionaryRef)locked, getuid(), &c);
  CHECK(c.on_console && c.screen_locked);
  muster_input_test_console_parse((__bridge CFDictionaryRef)good, getuid() + 1, &c);
  CHECK(!c.uid_matches);
  NSString *keys[] = {@"kCGSSessionOnConsoleKey", @"kCGSessionLoginDoneKey",
                      @"kCGSSessionUserIDKey", @"CGSSessionScreenIsLocked"};
  for (int i = 0; i < 4; i++) {
    NSMutableDictionary *wrong = [good mutableCopy];
    wrong[keys[i]] = @"yes";
    muster_input_test_console_parse((__bridge CFDictionaryRef)wrong, getuid(), &c);
    CHECK(memcmp(&c, &closed, sizeof c) == 0);
  }
  NSMutableDictionary *absent = [good mutableCopy];
  [absent removeObjectForKey:@"kCGSSessionUserIDKey"];
  muster_input_test_console_parse((__bridge CFDictionaryRef)absent, getuid(), &c);
  CHECK(c.on_console && !c.uid_matches);
  // The reading is the one Locked Use's muster_console_sample uses
  // (LockedUse/ConsoleSession.h), including its fallback spelling of the
  // user id key, which applies only when the public key is absent.
  absent[@"kCGSessionUserIDKey"] = @(getuid());
  muster_input_test_console_parse((__bridge CFDictionaryRef)absent, getuid(), &c);
  CHECK(c.on_console && c.uid_matches);
  NSMutableDictionary *both = [good mutableCopy];
  both[@"kCGSSessionUserIDKey"] = @(getuid() + 1);
  both[@"kCGSessionUserIDKey"] = @(getuid());
  muster_input_test_console_parse((__bridge CFDictionaryRef)both, getuid(), &c);
  CHECK(!c.uid_matches);
  muster_input_test_console_parse((__bridge CFDictionaryRef) @{}, getuid(), &c);
  CHECK(!c.on_console && !c.login_done && !c.uid_matches);
  puts("ok 16 console fail-closed");
}

// MARK: - Spec 8.2 origin test (shim half of Flowbar's
// nativeLocalEventsAreNotReinjectedAndRemoteHandoffsStillWork)

static void test_origin_handoff(void) {
  fake_os f;
  fake_init(&f);
  mi_handle *h = make(&f);
  start_tap(h);
  // Native: local events act locally once and say so (PASSED), so the
  // engine never re-injects them.
  CHECK(feed(h, hw_motion(50, 10, 2, 0)));
  expect_one(h, kCGEventMouseMoved, MI_DISP_PASSED);
  CHECK(feed(h, hw_key(0x00, true, false, 0)));
  CHECK(feed(h, hw_key(0x00, false, false, 0)));
  CHECK_EQ(drain_all(h).n_events, 2);
  CHECK_EQ(posted_count(&f), 0);
  // Handoff: the stream leaves this Mac; hardware input is suppressed and
  // recorded for forwarding.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_SUPPRESS, 1), MI_OK);
  CHECK(!feed(h, hw_motion(99, 10, 2, 0)));
  mi_event sent = expect_one(h, kCGEventMouseMoved, MI_DISP_SUPPRESSED);
  CHECK_EQ(sent.mode_gen, 1);
  // A suppressed event the engine routes home is re-injected; it comes back
  // through the tap as Ours, passes, and is never recorded again.
  CHECK_EQ(muster_input_post_motion(h, 89, 10, -10, 0, -1, 0, 0), MI_OK);
  CHECK_EQ(posted_count(&f), 1);
  CHECK(muster_input_test_callback(h, kCGEventMouseMoved, posted_at(&f, 0)));
  expect_none(h);
  CHECK_EQ(status_of(h).ours_seen, 1);
  // Back home: native again, still not re-injected.
  CHECK_EQ(muster_input_set_mode(h, MI_MODE_PASS, 2), MI_OK);
  CHECK(feed(h, hw_motion(50, 10, 2, 0)));
  CHECK_EQ(expect_one(h, kCGEventMouseMoved, MI_DISP_PASSED).mode_gen, 2);
  // Another process's synthetic input acts locally and never feeds a stream.
  CHECK(feed(h, synthetic(CGEventCreateMouseEvent(NULL, kCGEventMouseMoved, CGPointMake(1, 1), 0))));
  expect_none(h);
  CHECK_EQ(posted_count(&f), 1);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok origin: native events are not re-injected, handoffs still record");
}

// MARK: - Notify, wait, read-only queries

static _Atomic int g_notified;
static void count_notify(void *ctx) { atomic_fetch_add((_Atomic int *)ctx, 1); }

static void test_notify_and_wait(void) {
  fake_os f;
  fake_init(&f);
  mi_config c = base_config();
  c.notify = count_notify;
  c.notify_ctx = (void *)&g_notified;
  mi_handle *h = make_with(&f, c);
  CHECK_EQ(muster_input_wait(h, 10), MI_NOOP);
  CHECK(feed(h, hw_key(0x00, true, false, 0)));
  CHECK_EQ(atomic_load(&g_notified), 1);
  CHECK(feed(h, hw_key(0x00, false, false, 0))); // not empty: no second wakeup
  CHECK_EQ(atomic_load(&g_notified), 1);
  CHECK_EQ(muster_input_wait(h, 1000), MI_OK);
  CHECK_EQ(drain_all(h).n_events, 2);
  CHECK(feed(h, hw_key(0x00, true, false, 0)));
  CHECK_EQ(atomic_load(&g_notified), 2);
  drain_all(h);
  CHECK_EQ(muster_input_wait(h, 10), MI_NOOP); // stale signals are absorbed
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok notify and wait");
}

// R51, R55: no lost wakeup. The consumer behaves like the Rust engine
// thread: it drains once and, when that batch came back short, sleeps until
// the notify callback runs (the engine parks; here a semaphore stands in for
// the unpark token). A record published before the consumer went to sleep
// must wake it; one that does not shows as a sleep that times out while
// such a record waits.
typedef struct {
  mi_handle *h;
  uint32_t n;
  _Atomic uint32_t published; // callbacks that returned
  _Atomic uint32_t consumed;
} wake_args;

static void wake_token(void *ctx) { dispatch_semaphore_signal((__bridge dispatch_semaphore_t)ctx); }

static void *wake_producer(void *arg) {
  wake_args *a = arg;
  CGEventRef e = hw_key(0x00, true, false, 0);
  uint32_t seed = 0x0424;
  for (uint32_t i = 0; i < a->n; i++) {
    // Stay well inside the ring, so nothing is dropped.
    while (i - atomic_load(&a->consumed) >= 128) sched_yield();
    CGEventSetLocation(e, CGPointMake(i, 0));
    muster_input_test_callback(a->h, kCGEventKeyDown, e);
    atomic_store(&a->published, i + 1);
    // A short, varying pause, so publishes land at every point of a drain.
    seed = seed * 1103515245u + 12345u;
    for (volatile uint32_t spin = (seed >> 16) & 1023; spin; spin--) {
    }
  }
  CFRelease(e);
  return NULL;
}

static void test_no_lost_wakeup(void) {
  fake_os f;
  fake_init(&f);
  dispatch_semaphore_t token = dispatch_semaphore_create(0);
  mi_config c = base_config();
  c.notify = wake_token;
  c.notify_ctx = (__bridge void *)token;
  mi_handle *h = make_with(&f, c);
  wake_args a = {h, 200000, 0, 0};
  pthread_t t;
  pthread_create(&t, NULL, wake_producer, &a);
  mi_event buf[64];
  uint32_t received = 0, sleeps = 0;
  while (received < a.n) {
    uint32_t n = 0;
    CHECK_EQ(muster_input_drain(h, buf, 64, &n), MI_OK);
    for (uint32_t i = 0; i < n; i++) {
      CHECK_EQ(buf[i].kind, MI_REC_EVENT);
      CHECK_EQ(buf[i].seq, received + i + 1);
    }
    received += n;
    atomic_store(&a.consumed, received);
    if (n == 64) continue; // the batch was full: drain again at once
    uint32_t published = atomic_load(&a.published);
    sleeps++;
    long slept = dispatch_semaphore_wait(token, dispatch_time(DISPATCH_TIME_NOW, 200 * NSEC_PER_MSEC));
    // A timeout is fine only while the producer published nothing new;
    // records published before this sleep that no wakeup announced would
    // otherwise wait for the engine's idle timeout (100 ms).
    if (slept != 0) CHECK(published <= received);
  }
  pthread_join(t, NULL);
  CHECK_EQ(status_of(h).dropped_pass, 0);
  printf("  wakeup stress: %u records, %u sleeps, none missed\n", received, sleeps);
  CHECK_EQ(muster_input_destroy(h), MI_OK);
  fake_free(&f);
  puts("ok no lost wakeup");
}

static void test_queries(void) {
  mi_display displays[MI_MAX_DISPLAYS];
  uint32_t n = 0;
  CHECK_EQ(muster_input_displays(displays, MI_MAX_DISPLAYS, &n), MI_OK);
  for (uint32_t i = 0; i < n; i++) {
    size_t len = strlen(displays[i].uuid);
    CHECK(len == 0 || len == 36);
    CHECK(displays[i].width > 0 && displays[i].height > 0);
  }
  mi_console c;
  CHECK_EQ(muster_input_console(&c), MI_OK);
  bool secure = false;
  CHECK_EQ(muster_input_secure_input(&secure), MI_OK);
  uint32_t ms = 0, layout = 0;
  CHECK_EQ(muster_input_double_click_interval_ms(&ms), MI_OK);
  CHECK(ms >= 100 && ms <= 5000);
  CHECK_EQ(muster_input_keyboard_layout_class(40, &layout), MI_OK);
  double idle = -1, x = 0, y = 0;
  CHECK_EQ(muster_input_idle_seconds(&idle), MI_OK);
  CHECK(idle >= 0);
  CHECK_EQ(muster_input_cursor_location(&x, &y), MI_OK);
  mi_permissions p;
  CHECK_EQ(muster_input_permissions(&p), MI_OK); // never prompts
  CHECK(p.accessibility <= MI_ACCESS_UNKNOWN && p.input_monitoring <= MI_ACCESS_UNKNOWN);
  printf("  queries: %u displays, console %d/%d/%d/%d, double-click %u ms\n", n, c.on_console,
         c.login_done, c.screen_locked, c.uid_matches, ms);
  puts("ok read-only queries");
}

int main(void) {
  @autoreleasepool {
    test_ring();
    test_classification();
    test_decision_table();
    test_chord_matcher();
    test_watchdog();
    test_masks();
    test_physical_modifiers();
    test_recording();
    test_builders();
    test_bookkeeping();
    test_cursor_gates();
    test_api_misuse();
    test_t1_liveness();
    test_repair();
    test_console();
    test_origin_handoff();
    test_notify_and_wait();
    test_no_lost_wakeup();
    test_queries();
    test_fast_path(); // last: it leaves the malloc zones hooked
    printf("desk input shim: all tests passed (%d checks)\n", g_checks);
  }
  return 0;
}

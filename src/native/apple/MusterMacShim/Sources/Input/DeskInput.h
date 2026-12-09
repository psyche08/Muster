// Desk input shim: the C ABI between musterd's desk input engine (Rust,
// muster-platform/src/macos/desk_input.rs) and macOS (ADR 0424).
//
// Written clean-room from docs/DESK_INPUT_SPEC.md, sections 2.3 and 4; each
// item names the requirement (Rnn) it implements. The shim is mechanism only
// (R9): it captures, records, posts and reports. Every decision about modes,
// routing, keys and safety policy belongs to the Rust engine; the only
// decisions taken here are the safety mechanisms of R10.
//
// ABI rules (R33): every symbol is prefixed muster_input_, uses C linkage,
// and passes only fixed-width integers, double, bool and pointers to the
// structs below. Enumerations are fixed-width integer typedefs with named
// constants, so their size never depends on the compiler. No Core Foundation
// or Objective-C object and no heap string crosses the ABI.
#ifndef MUSTER_DESK_INPUT_H
#define MUSTER_DESK_INPUT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

// R34: Rust checks this once at startup and refuses to run on a mismatch.
#define MI_ABI_VERSION 1u

// R35: every function returns one of these. Out parameters are written only
// on MI_OK or MI_NOOP; a CGError out parameter is also written on MI_E_CG.
typedef int32_t mi_status;
enum {
  MI_OK = 0,
  MI_NOOP = 1,
  MI_E_ARG = -1,
  MI_E_STATE = -2,
  MI_E_TAP = -3,
  MI_E_DENIED = -4,
  MI_E_LOCKED = -5,
  MI_E_INHIBITED = -6,
  MI_E_LATCHED = -7,
  MI_E_STALE = -8,
  MI_E_CG = -9,
  MI_E_FULL = -10,
  MI_E_THREAD = -11,
  MI_E_INTERNAL = -12,
};

typedef struct mi_handle mi_handle;

// R55: called on the tap thread (T1) when the queue goes from empty to
// non-empty, and on T1 or the watchdog queue (T2) when a sticky notice is
// first raised. It must not block, allocate, lock, panic or call the shim.
typedef void (*mi_notify_fn)(void *ctx);

// R88, R89: one emergency chord, matched on T1 while suppressing (F6).
typedef struct {
  uint16_t keycode;        // macOS virtual key code, < 128
  uint16_t reserved[3];    // zero
  uint64_t required_flags; // subset of Shift|Control|Alternate|Command
} mi_chord;
_Static_assert(sizeof(mi_chord) == 16, "mi_chord is 16 bytes (R34)");

// R39: validated by muster_input_create. No field has an implicit default;
// Rust passes every value (the spec's defaults are in parentheses).
typedef struct {
  uint32_t abi_version;          // = MI_ABI_VERSION
  uint32_t queue_capacity;       // records, power of two, 256..4096 (1024)
  uint32_t heartbeat_timeout_ms; // 500..5000 (1000)
  uint32_t watchdog_period_ms;   // 20..500 and <= heartbeat_timeout_ms / 4 (100)
  uint64_t marker;               // high 32 bits 0x4D555354 ('MUST'); low 32
                                 // bits random per create (chosen by Rust)
  int32_t inject_state_id;       // CGEventSourceStateID: 1 HIDSystemState
                                 // (default) or -1 Private (OPEN-2)
  uint32_t chord_count;          // 1..4 (default configuration 1, R89)
  mi_chord chords[4];
  mi_notify_fn notify;           // may be NULL; then Rust uses muster_input_wait
  void *notify_ctx;              // caller-owned, valid until destroy returns
} mi_config;
_Static_assert(sizeof(mi_config) == 112, "mi_config is 112 bytes (R34)");
_Static_assert(offsetof(mi_config, chords) == 32, "mi_config.chords offset");
_Static_assert(offsetof(mi_config, notify) == 96, "mi_config.notify offset");

uint32_t muster_input_abi_version(void);
mi_status muster_input_create(const mi_config *cfg, mi_handle **out);
mi_status muster_input_destroy(mi_handle *h);

// R42, R43: capture tap.
typedef int32_t mi_tap_location;
enum { MI_TAP_SESSION = 1, MI_TAP_ANNOTATED_SESSION = 2 };
typedef int32_t mi_tap_option;
enum { MI_TAP_FILTER = 0, MI_TAP_LISTEN_ONLY = 1 };

mi_status muster_input_tap_start(mi_handle *h, mi_tap_location loc, mi_tap_option opt,
                                 uint64_t requested_mask, uint64_t *effective_mask);
mi_status muster_input_tap_stop(mi_handle *h);

// R46: the per-event decision follows the published mode and generation.
// set_mode(SUPPRESS) needs a running filter tap (MI_E_STATE otherwise).
typedef int32_t mi_mode;
enum { MI_MODE_PASS = 0, MI_MODE_SUPPRESS = 1 };

mi_status muster_input_set_mode(mi_handle *h, mi_mode mode, uint64_t generation);
mi_status muster_input_ack_restore(mi_handle *h, uint64_t restore_id);

// R50, R54: record kinds, origins, dispositions and notices.
enum { MI_REC_EVENT = 1, MI_REC_NOTICE = 2 };
// Only MI_ORIGIN_HARDWARE is ever recorded (R48, F2, F3).
enum { MI_ORIGIN_HARDWARE = 1, MI_ORIGIN_OURS = 2, MI_ORIGIN_OTHER = 3 };
enum { MI_DISP_PASSED = 1, MI_DISP_SUPPRESSED = 2, MI_DISP_PASSED_PREHELD = 3 };
enum {
  MI_NOTICE_TAP_DISABLED_TIMEOUT = 1, // arg 0: seen by the callback; 1: found by T2's check
  MI_NOTICE_TAP_DISABLED_USER = 2,
  MI_NOTICE_TAP_REENABLE_FAILED = 3,
  MI_NOTICE_TAP_THREAD_EXITED = 4,
  MI_NOTICE_CHORD = 5,                // arg = chord index
  MI_NOTICE_WATCHDOG_EXPIRED = 6,
  MI_NOTICE_OVERFLOW = 7,
  MI_NOTICE_DISPLAYS_CHANGED = 8,
  MI_NOTICE_RESTORED = 9,             // arg = restore id (also in mode_gen)
};

// R50, R52, R53: one record. Event records carry seq >= 1, increasing by one
// per record. An event that passed locally but found no slot consumes a
// number without a record and is counted in dropped_pass, so every gap is
// one the engine can reconcile (R143): a drop in mode Pass, and the event
// whose overflow ended suppression (F12), which passes too. Notice records
// (R54) carry seq 0, t_capture_ns of the drain, notice and notice_arg; for
// MI_NOTICE_RESTORED mode_gen holds the full restore id. Every other field
// of a notice is 0.
typedef struct {
  uint64_t seq;
  uint64_t t_capture_ns;      // CLOCK_UPTIME_RAW at callback entry (R13, R132)
  uint64_t t_cg;              // CGEventGetTimestamp, diagnostics only
  uint64_t flags;             // CGEventGetFlags
  uint64_t mode_gen;          // mode generation applied to this event
  double x, y;                // CGEventGetLocation, local coordinates
  double dx, dy;              // fields 4, 5
  double udx, udy;            // fields 170, 171, 0 if absent
  double line_dy, line_dx;    // fields 93, 94
  double px_dy, px_dx;        // fields 96, 97
  uint32_t kind;              // MI_REC_EVENT or MI_REC_NOTICE
  uint32_t cg_type;           // raw CGEventType
  uint32_t keyboard_type;     // field 10
  uint32_t notice_arg;
  int32_t wheel_dy, wheel_dx; // fields 11, 12
  uint32_t lost_motion;       // motion events merged into this record (R53)
  uint16_t keycode;           // field 9
  uint16_t notice;            // MI_NOTICE_*
  uint8_t button;             // field 3, clamped to 0..31
  uint8_t origin;             // MI_ORIGIN_HARDWARE
  uint8_t autorepeat;         // field 8
  uint8_t click_state;        // field 1, saturated to 255
  uint8_t continuous;         // field 88
  uint8_t scroll_phase;       // field 99, raw (0, 1, 2, 4, 8 or 128)
  uint8_t momentum_phase;     // field 123, raw 0..3
  uint8_t disposition;        // MI_DISP_*
} mi_event;
_Static_assert(sizeof(mi_event) == 160, "mi_event is 160 bytes (R34, R50)");
_Static_assert(offsetof(mi_event, kind) == 120, "mi_event.kind offset");
_Static_assert(offsetof(mi_event, keycode) == 148, "mi_event.keycode offset");
_Static_assert(offsetof(mi_event, disposition) == 159, "mi_event.disposition offset");

// R51: drain never blocks; wait returns MI_OK when records or notices are
// ready and MI_NOOP on timeout.
mi_status muster_input_drain(mi_handle *h, mi_event *buf, uint32_t cap, uint32_t *count);
mi_status muster_input_wait(mi_handle *h, uint32_t timeout_ms);

// R56-R65: injection. Flags are the engine's (R22): only the device
// independent modifier, Caps Lock, NumericPad and SecondaryFn bits and the
// eight device-dependent side bits are accepted.
mi_status muster_input_post_motion(mi_handle *h, double x, double y, double dx, double dy,
                                   int32_t drag_button, uint8_t click_state, uint64_t flags);
mi_status muster_input_post_button(mi_handle *h, uint8_t button, bool down, double x, double y,
                                   uint8_t click_state, uint64_t flags);
mi_status muster_input_post_scroll(mi_handle *h, double x, double y, bool continuous,
                                   double line_dy, double line_dx, double px_dy, double px_dx,
                                   uint8_t phase, uint8_t momentum, uint64_t flags);
mi_status muster_input_post_key(mi_handle *h, uint16_t keycode, bool down, bool autorepeat,
                                uint64_t flags, uint8_t keyboard_type);
mi_status muster_input_release_all(mi_handle *h, double x, double y, uint32_t *released);
mi_status muster_input_set_inhibit(mi_handle *h, bool inhibit);
mi_status muster_input_injected_state(mi_handle *h, uint8_t keys_bitmap[16], uint32_t *buttons);
typedef int32_t mi_repair_kind;
enum { MI_REPAIR_KEY = 0, MI_REPAIR_BUTTON = 1 };
mi_status muster_input_post_repair_up(mi_handle *h, mi_repair_kind kind, uint16_t code,
                                      double x, double y, uint64_t flags);

// R66-R71: cursor.
mi_status muster_input_warp(mi_handle *h, double x, double y, bool reassociate, int32_t *cg_error);
mi_status muster_input_associate(mi_handle *h, bool connected, int32_t *cg_error);
mi_status muster_input_cursor_hide(mi_handle *h, int32_t *cg_error);
mi_status muster_input_cursor_show(mi_handle *h, int32_t *cg_error);
mi_status muster_input_cursor_location(double *x, double *y);

// R72, R73: displays. uuid is empty when the display has none.
typedef struct {
  uint32_t id;      // CGDirectDisplayID, session-local
  char uuid[37];    // CFUUIDCreateString(CGDisplayCreateUUIDFromDisplayID(id))
  uint8_t is_main, is_builtin, is_mirror_secondary;
  double x, y, width, height; // CGDisplayBounds, points
} mi_display;
_Static_assert(sizeof(mi_display) == 80, "mi_display is 80 bytes (R34)");
_Static_assert(offsetof(mi_display, x) == 48, "mi_display.x offset");
#define MI_MAX_DISPLAYS 32u
mi_status muster_input_displays(mi_display *buf, uint32_t cap, uint32_t *count);

// R74-R78, R122, R147: system state.
typedef struct {
  bool on_console, login_done, screen_locked, uid_matches;
} mi_console;
_Static_assert(sizeof(mi_console) == 4, "mi_console is 4 bytes (R34)");
mi_status muster_input_console(mi_console *out);
mi_status muster_input_secure_input(bool *enabled);
mi_status muster_input_caps_lock(mi_handle *h, bool *on);
mi_status muster_input_set_caps_lock(mi_handle *h, bool on);
mi_status muster_input_double_click_interval_ms(uint32_t *ms);
mi_status muster_input_keyboard_layout_class(uint32_t keyboard_type, uint32_t *ostype);
mi_status muster_input_key_state(mi_handle *h, uint16_t keycode, bool *down, bool *physically_down);
mi_status muster_input_button_state(mi_handle *h, uint8_t button, bool *down, bool *physically_down);
mi_status muster_input_idle_seconds(double *seconds);

// R79: permissions. permissions never prompts; request prompts for one grant.
typedef int32_t mi_access;
enum { MI_ACCESS_GRANTED = 0, MI_ACCESS_DENIED = 1, MI_ACCESS_UNKNOWN = 2 };
typedef struct {
  mi_access accessibility;    // AXIsProcessTrustedWithOptions, prompt = false
  mi_access input_monitoring; // IOHIDCheckAccess(kIOHIDRequestTypeListenEvent)
  mi_access hid_post;         // IOHIDCheckAccess(kIOHIDRequestTypePostEvent), diagnostics
  mi_access listen_event;     // CGPreflightListenEventAccess
  mi_access post_event;       // CGPreflightPostEventAccess
} mi_permissions;
_Static_assert(sizeof(mi_permissions) == 20, "mi_permissions is 20 bytes (R34)");
typedef int32_t mi_request;
enum {
  MI_REQ_ACCESSIBILITY = 0,
  MI_REQ_INPUT_MONITORING = 1,
  MI_REQ_LISTEN_EVENT = 2,
  MI_REQ_POST_EVENT = 3,
};
mi_status muster_input_permissions(mi_permissions *out);
mi_status muster_input_request(mi_request which, mi_permissions *after);

// R80-R82: heartbeat and status. callback_max_us is the largest callback
// time since create; the percentiles cover the last 4096 callbacks.
mi_status muster_input_heartbeat(mi_handle *h);
typedef struct {
  bool tap_enabled;
  uint64_t effective_mask;
  uint32_t queue_depth, queue_capacity;
  uint64_t recorded, dropped_pass, lost_motion, suppressed, passed_preheld, other_synthetic, ours_seen;
  uint64_t marker_pid_mismatch, postheld_suppressed, t1_stall_restores;
  uint64_t tap_disabled_timeout, tap_disabled_user, tap_reenabled, watchdog_trips, overflow_escapes,
      chord_hits;
  uint64_t last_heartbeat_age_ms, t1_tick;
  uint32_t callback_p50_us, callback_p99_us, callback_max_us;
  bool latched;
  uint64_t restore_id;
  bool hidden_by_shim, dissociated_by_shim, inhibit;
} mi_status_report;
_Static_assert(sizeof(mi_status_report) == 200, "mi_status_report is 200 bytes (R34)");
_Static_assert(offsetof(mi_status_report, callback_p50_us) == 168,
               "mi_status_report.callback_p50_us offset");
_Static_assert(offsetof(mi_status_report, restore_id) == 184, "mi_status_report.restore_id offset");
mi_status muster_input_status(mi_handle *h, mi_status_report *out);

#ifdef MUSTER_INPUT_TEST_SEAM
// Test seam for Tests/DeskInputTests.m only (spec section 8.2): the decision
// table, recording, watchdog and builders run against fake OS calls so that
// no test needs TCC, posts an event or moves the cursor. Not part of the
// ABI: only a build that passes -DMUSTER_INPUT_TEST_SEAM for DeskInput.m
// (the standalone test) compiles these, and Rust never declares them.
#include <ApplicationServices/ApplicationServices.h>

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
} muster_input_test_os;

// Replaces every OS call above for this handle; call before tap_start.
void muster_input_test_set_os(mi_handle *h, const muster_input_test_os *os);
// A nonzero value fixes the shim's CLOCK_UPTIME_RAW reading for this handle
// and stops the real watchdog timer from acting; 0 restores the real clock.
void muster_input_test_set_clock(mi_handle *h, uint64_t now_ns);
// Runs the tap callback's decision (R46-R53) on the calling thread, which
// then plays T1. Returns true when the event passes.
bool muster_input_test_callback(mi_handle *h, uint32_t type, CGEventRef event);
// Origin classification (R48).
uint8_t muster_input_test_classify(mi_handle *h, CGEventRef event);
// One watchdog period on T2, synchronously (R81, R83, R84, R86).
void muster_input_test_t2_tick(mi_handle *h);
// Returns once every restore requested so far has been performed on T2.
void muster_input_test_t2_sync(mi_handle *h);
// Stops (true) or resumes (false) T1's 200 ms tick, as a blocked run loop.
void muster_input_test_freeze_t1_tick(mi_handle *h, bool frozen);
// T1's key and button bitmaps (physical, pre-held, post-held, chord keys).
typedef struct {
  uint8_t physical[16], pre_held[16], post_held[16], chord[16];
  uint32_t physical_buttons, pre_held_buttons;
  uint64_t applied_word;
} muster_input_test_t1_bits;
void muster_input_test_t1_state(mi_handle *h, muster_input_test_t1_bits *out);
// The console sample of R74 over a given session dictionary (NULL allowed).
void muster_input_test_console_parse(CFDictionaryRef session, uint32_t uid, mi_console *out);
// Restores whose release_all could not take the injection lock (R84 step 5).
uint64_t muster_input_test_restore_lock_failures(mi_handle *h);
#endif

#ifdef __cplusplus
}
#endif

#endif

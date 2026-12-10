// One reading of the console session dictionary, shared by the Locked Use
// sampler (Console.m, muster_console_sample) and the desk input shim
// (Input/DeskInput.m, muster_input_console), so that the two never disagree
// (docs/DESK_INPUT_SPEC.md R74, ADR 0424). Header-only: each translation
// unit that includes it gets its own internal copy, so the static library
// exports no new symbol.
#ifndef MUSTER_CONSOLE_SESSION_H
#define MUSTER_CONSOLE_SESSION_H

#include <CoreFoundation/CoreFoundation.h>
#include <CoreGraphics/CoreGraphics.h>
#include <stdbool.h>
#include <stdint.h>

typedef struct {
  bool on_console, login_done, screen_locked, uid_matches;
} muster_console_session;

// A boolean session value: a CFBoolean, or a CFNumber that is nonzero.
static inline bool muster_console_session_bool(CFTypeRef v, bool *out) {
  if (CFGetTypeID(v) == CFBooleanGetTypeID()) {
    *out = CFBooleanGetValue((CFBooleanRef)v);
    return true;
  }
  if (CFGetTypeID(v) == CFNumberGetTypeID()) {
    int64_t n = 0;
    if (!CFNumberGetValue((CFNumberRef)v, kCFNumberSInt64Type, &n)) return false;
    *out = n != 0;
    return true;
  }
  return false;
}

// R74: the public keys of CGSession.h through their macros, plus the
// screen-lock key CGSSessionScreenIsLocked, which the public header does not
// define (Muster's lock.rs relies on it too); absent means unlocked. Fail
// closed: a NULL session, or any present key of the wrong type, reads as not
// on console and locked. Absent on-console or login-done keys read false; an
// absent user id cannot match. The user id also falls back to the spelling
// "kCGSessionUserIDKey", which CGSession.h does not define, because the
// Locked Use sampler read it before this helper existed.
static inline void muster_console_session_parse(CFDictionaryRef session, uint32_t uid,
                                                muster_console_session *out) {
  const muster_console_session closed = {false, false, true, false};
  *out = closed;
  if (!session || CFGetTypeID(session) != CFDictionaryGetTypeID()) return;
  bool on = false, done = false, locked = false, matches = false;
  CFTypeRef v = CFDictionaryGetValue(session, kCGSessionOnConsoleKey);
  if (v && !muster_console_session_bool(v, &on)) return;
  v = CFDictionaryGetValue(session, kCGSessionLoginDoneKey);
  if (v && !muster_console_session_bool(v, &done)) return;
  v = CFDictionaryGetValue(session, kCGSessionUserIDKey);
  if (!v) v = CFDictionaryGetValue(session, CFSTR("kCGSessionUserIDKey"));
  if (v) {
    int64_t user = -1;
    if (CFGetTypeID(v) != CFNumberGetTypeID() ||
        !CFNumberGetValue((CFNumberRef)v, kCFNumberSInt64Type, &user))
      return;
    matches = user == (int64_t)uid;
  }
  v = CFDictionaryGetValue(session, CFSTR("CGSSessionScreenIsLocked"));
  if (v && !muster_console_session_bool(v, &locked)) return;
  *out = (muster_console_session){on, done, locked, matches};
}

#endif

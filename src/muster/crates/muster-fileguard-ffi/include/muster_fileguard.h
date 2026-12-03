/* muster-fileguard-ffi: the C ABI of Muster's Endpoint Security system
 * extension (ADR 0378). Shared Rust owns the rule set, its storage, the
 * decision for every event and the status; the extension only translates
 * es_message_t into these structs and answers the kernel with the verdict.
 * The layout is pinned by the Rust test the_c_layout_matches_the_header. */
#ifndef MUSTER_FILEGUARD_H
#define MUSTER_FILEGUARD_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct MusterFileGuard MusterFileGuard;

/* The events muster_fileguard_evaluate understands (not es_event_type_t). */
enum {
    MFG_EVENT_OPEN = 1,
    MFG_EVENT_UNLINK = 2,
    MFG_EVENT_RENAME = 3,
    MFG_EVENT_TRUNCATE = 4,
    MFG_EVENT_LINK = 5,
    MFG_EVENT_CREATE = 6,
    MFG_EVENT_CLONE = 7,
    MFG_EVENT_COPYFILE = 8,
    MFG_EVENT_EXCHANGEDATA = 9,
    MFG_EVENT_SETEXTATTR = 10,
    MFG_EVENT_DELETEEXTATTR = 11,
    MFG_EVENT_SETACL = 12,
    MFG_EVENT_SETMODE = 13,
    MFG_EVENT_SETOWNER = 14,
    MFG_EVENT_SETFLAGS = 15,
    MFG_EVENT_SETATTRLIST = 16,
};

/* The Endpoint Security client's state, for muster_fileguard_status. */
enum {
    MFG_CLIENT_STARTING = 0,
    MFG_CLIENT_RUNNING = 1,
    MFG_CLIENT_NOT_PERMITTED = 2, /* Full Disk Access missing */
    MFG_CLIENT_NOT_ENTITLED = 3,
    MFG_CLIENT_NOT_PRIVILEGED = 4,
    MFG_CLIENT_FAILED = 5,
};

enum { MFG_ALLOW = 0, MFG_DENY = 1, MFG_AUDIT = 2 };
enum { MFG_ROLE_SOURCE = 0, MFG_ROLE_DESTINATION = 1 };
enum { MFG_COUNT_DEADLINE = 1, MFG_COUNT_ERROR = 2 };

/* Borrowed bytes; ptr may be NULL when len is 0. */
typedef struct MfgBytes {
    const uint8_t *ptr;
    size_t len;
} MfgBytes;

/* Bytes Rust allocated; release with muster_fileguard_buffer_free. */
typedef struct MfgBuffer {
    uint8_t *ptr;
    size_t len;
} MfgBuffer;

typedef struct MfgProcess {
    MfgBytes executable;
    MfgBytes signing_id;
    MfgBytes team_id;
    const uint8_t *cdhash; /* 20 bytes, or NULL */
    uint32_t codesigning_flags;
    int32_t pid;
    bool platform_binary;
} MfgProcess;

/* An existing file: path. A new name: its directory in path, and name. */
typedef struct MfgTarget {
    MfgBytes path;
    MfgBytes name;
    uint32_t role;
    bool truncated;
} MfgTarget;

typedef struct MfgVerdict {
    uint32_t decision;         /* MFG_ALLOW, MFG_DENY or MFG_AUDIT */
    uint32_t authorized_flags; /* for es_respond_flags_result */
    uint32_t operation;        /* the objected operation's bit, 0 when none */
    bool cache;
} MfgVerdict;

_Static_assert(sizeof(MfgBytes) == 16, "MfgBytes layout");
_Static_assert(sizeof(MfgBuffer) == 16, "MfgBuffer layout");
_Static_assert(sizeof(MfgProcess) == 72, "MfgProcess layout");
_Static_assert(offsetof(MfgProcess, cdhash) == 48, "MfgProcess layout");
_Static_assert(offsetof(MfgProcess, platform_binary) == 64, "MfgProcess layout");
_Static_assert(sizeof(MfgTarget) == 40, "MfgTarget layout");
_Static_assert(offsetof(MfgTarget, truncated) == 36, "MfgTarget layout");
_Static_assert(sizeof(MfgVerdict) == 16, "MfgVerdict layout");
_Static_assert(offsetof(MfgVerdict, cache) == 12, "MfgVerdict layout");

/* Opens the stored rule set in state_dir (created 0700 when missing).
 * NULL only for a NULL or non-UTF-8 path. */
MusterFileGuard *muster_fileguard_open(const char *state_dir);
void muster_fileguard_close(MusterFileGuard *engine);

/* Decides one event without allocating unless it denies or audits. All
 * pointers are borrowed for the call. Fails open (MFG_ALLOW, uncached). */
MfgVerdict muster_fileguard_evaluate(const MusterFileGuard *engine, uint32_t event,
                                     int32_t open_flags, const MfgProcess *process,
                                     const MfgTarget *targets, size_t count);

/* Validates, stores atomically and activates a rule set (JSON). On failure
 * returns false and, when error is non-NULL, a UTF-8 message there. */
bool muster_fileguard_apply(const MusterFileGuard *engine, const uint8_t *rules, size_t len,
                            MfgBuffer *error);

/* The status for the app (JSON, opaque to Swift). detail may be NULL. */
MfgBuffer muster_fileguard_status(const MusterFileGuard *engine, uint32_t client_state,
                                  const char *detail);

/* The watch list: {"revision":N,"targets":[{"path":"…","kind":"prefix"|
 * "rename_literal"}]}. */
MfgBuffer muster_fileguard_targets(const MusterFileGuard *engine);

/* Counts an answer given without asking (MFG_COUNT_*). */
void muster_fileguard_count(const MusterFileGuard *engine, uint32_t what);

void muster_fileguard_buffer_free(MfgBuffer buffer);

#ifdef __cplusplus
}
#endif

#endif /* MUSTER_FILEGUARD_H */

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
    /* Two targets: the mount point (statfs f_mntonname, MFG_ROLE_SOURCE) and
     * what is mounted (f_mntfromname, MFG_ROLE_MOUNTED); detail is
     * MFG_MOUNT_* bits. */
    MFG_EVENT_MOUNT = 17,
    MFG_EVENT_CHROOT = 18, /* one target: the new root */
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
/* MFG_ROLE_MOUNTED: a mount's f_mntfromname, which is not always a path
 * (a device, a snapshot name@device, a server share). */
enum { MFG_ROLE_SOURCE = 0, MFG_ROLE_DESTINATION = 1, MFG_ROLE_MOUNTED = 2 };
/* A mount's detail: MNT_RDONLY, a nullfs view of another directory, and
 * APFS (whose name@device is a snapshot). */
enum { MFG_MOUNT_READ_ONLY = 1, MFG_MOUNT_NULLFS = 2, MFG_MOUNT_APFS = 4 };
enum { MFG_COUNT_DEADLINE = 1, MFG_COUNT_ERROR = 2 };
/* muster_fileguard_status flags. */
enum { MFG_STATUS_CACHE_PENDING = 1 }; /* rules changed, es_clear_cache not done yet */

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

/* The account asking over XPC: the peer's effective uid, its GeneratedUID
 * (mbr_uid_to_uuid; all zero when unknown) and whether it is a member of the
 * admin group. Rust decides what it may do. */
typedef struct MfgCaller {
    uint32_t uid;
    uint8_t guid[16];
    bool admin;
} MfgCaller;

typedef struct MfgVerdict {
    uint32_t decision;         /* MFG_ALLOW, MFG_DENY or MFG_AUDIT */
    uint32_t authorized_flags; /* for es_respond_flags_result */
    uint32_t operation;        /* the objected operation's bit, 0 when none */
    bool cache;
    /* An allowed mount is now followed as a view of protected files: add
     * muster_fileguard_view_targets to the kernel's watch list before
     * answering, so reads through it are delivered from the start, or
     * answer muster_fileguard_unfollow instead. */
    bool watch;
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
_Static_assert(offsetof(MfgVerdict, watch) == 13, "MfgVerdict layout");
_Static_assert(sizeof(MfgCaller) == 24, "MfgCaller layout");
_Static_assert(offsetof(MfgCaller, guid) == 4, "MfgCaller layout");
_Static_assert(offsetof(MfgCaller, admin) == 20, "MfgCaller layout");

/* Opens the stored rule set in state_dir (created 0700 when missing).
 * NULL only for a NULL or non-UTF-8 path. */
MusterFileGuard *muster_fileguard_open(const char *state_dir);
void muster_fileguard_close(MusterFileGuard *engine);

/* Decides one event without allocating unless it denies or audits. detail
 * is the open's fflag, a setattrlist's attrlist.commonattr (all bits set
 * when it also names volume, directory, file or fork attributes) or a
 * mount's MFG_MOUNT_* bits; 0 otherwise. All pointers are borrowed for the call. Fails open (MFG_ALLOW,
 * uncached). */
MfgVerdict muster_fileguard_evaluate(const MusterFileGuard *engine, uint32_t event, int32_t detail,
                                     const MfgProcess *process, const MfgTarget *targets,
                                     size_t count);

/* Validates, authorizes (caller must manage the rules), stores atomically
 * and activates a rule set (JSON). On failure returns false, changes
 * nothing and, when error is non-NULL, puts a UTF-8 message there. */
bool muster_fileguard_apply(const MusterFileGuard *engine, MfgCaller caller, const uint8_t *rules,
                            size_t len, MfgBuffer *error);

/* The status for the app (JSON, opaque to Swift) as caller may see it.
 * detail may be NULL; flags are MFG_STATUS_* bits. */
MfgBuffer muster_fileguard_status(const MusterFileGuard *engine, MfgCaller caller,
                                  uint32_t client_state, const char *detail, uint32_t flags);

/* The watch list: {"revision":N,"targets":[{"path":"…","kind":"prefix"|
 * "ancestor_literal"}]}. A prefix selects every subscribed event; an
 * ancestor literal only renames, unlinks, clones, copies and chroots of
 * that path. Mounts and unmounts are not selected by path: the kernel
 * delivers every one. The list includes the paths below and above every
 * view the engine follows. */
MfgBuffer muster_fileguard_targets(const MusterFileGuard *engine);

/* The watch-list entries the view followed at mount_point adds (an allowed
 * mount whose verdict says watch): each a kind byte (MFG_TARGET_PREFIX or
 * MFG_TARGET_ANCESTOR_LITERAL), the path, and a NUL. Never waits; safe on
 * the Endpoint Security handler. */
#define MFG_TARGET_PREFIX 1u
#define MFG_TARGET_ANCESTOR_LITERAL 2u
MfgBuffer muster_fileguard_view_targets(const MusterFileGuard *engine, MfgBytes mount_point);

/* The paths of a view just followed could not all be watched in time: stop
 * following it and answer this instead (a denial when a block rule covers
 * what the mount shows). Same arguments as muster_fileguard_evaluate. */
MfgVerdict muster_fileguard_unfollow(const MusterFileGuard *engine, uint32_t event, int32_t detail,
                                     const MfgProcess *process, const MfgTarget *targets,
                                     size_t count);

/* Whether a view mounted at mount_point (f_mntonname of
 * ES_EVENT_TYPE_NOTIFY_UNMOUNT) is followed. The event comes before the
 * kernel decides whether the unmount may happen and changes nothing: list
 * the mounts again soon with muster_fileguard_rescan. */
bool muster_fileguard_follows(const MusterFileGuard *engine, MfgBytes mount_point);

/* Brings the views the engine follows up to the mounts getfsstat lists: a
 * mount the extension never heard of, one no longer listed. A view followed
 * in the last MFG_SETTLING_SECONDS is kept while unlisted. Returns
 * MFG_RESCAN_SAME, MFG_RESCAN_DROPPED (bring the watch list up to date) or
 * MFG_RESCAN_ADDED (bring it up to date, then clear the kernel's cache). */
#define MFG_SETTLING_SECONDS 10
#define MFG_RESCAN_SAME 0u
#define MFG_RESCAN_DROPPED 1u
#define MFG_RESCAN_ADDED 2u
uint32_t muster_fileguard_rescan(const MusterFileGuard *engine);

/* Looks for a process whose root directory is a block rule's path, inside
 * it or above it, and puts what it finds in the status. Waits at most two
 * seconds: never call it on the Endpoint Security handler. True when the
 * status reports something. */
bool muster_fileguard_check_roots(const MusterFileGuard *engine);

/* Counts an answer given without asking (MFG_COUNT_*). */
void muster_fileguard_count(const MusterFileGuard *engine, uint32_t what);

void muster_fileguard_buffer_free(MfgBuffer buffer);

#ifdef __cplusplus
}
#endif

#endif /* MUSTER_FILEGUARD_H */

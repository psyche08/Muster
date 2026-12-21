/* muster-fileguard-ffi: the C ABI of Muster's Endpoint Security system
 * extension (ADR 0023). Shared Rust owns the rule set, its storage, the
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
/* A mount's detail: MNT_RDONLY, nullfs (which shows another directory),
 * and APFS (whose name@device is a snapshot). */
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
    /* audit_token_to_pidversion: every exec changes it. */
    uint32_t pidversion;
    /* The parent_audit_token's pid and pid version, for a process the
     * process tree does not hold yet (ADR 0023). */
    int32_t parent_pid;
    uint32_t parent_pidversion;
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
} MfgVerdict;

_Static_assert(sizeof(MfgBytes) == 16, "MfgBytes layout");
_Static_assert(sizeof(MfgBuffer) == 16, "MfgBuffer layout");
_Static_assert(sizeof(MfgProcess) == 80, "MfgProcess layout");
_Static_assert(offsetof(MfgProcess, cdhash) == 48, "MfgProcess layout");
_Static_assert(offsetof(MfgProcess, platform_binary) == 64, "MfgProcess layout");
_Static_assert(offsetof(MfgProcess, pidversion) == 68, "MfgProcess layout");
_Static_assert(offsetof(MfgProcess, parent_pidversion) == 76, "MfgProcess layout");
_Static_assert(sizeof(MfgTarget) == 40, "MfgTarget layout");
_Static_assert(offsetof(MfgTarget, truncated) == 36, "MfgTarget layout");
_Static_assert(sizeof(MfgVerdict) == 16, "MfgVerdict layout");
_Static_assert(offsetof(MfgVerdict, cache) == 12, "MfgVerdict layout");
_Static_assert(sizeof(MfgCaller) == 24, "MfgCaller layout");
_Static_assert(offsetof(MfgCaller, guid) == 4, "MfgCaller layout");
_Static_assert(offsetof(MfgCaller, admin) == 20, "MfgCaller layout");

/* Opens the stored rule set in state_dir (created 0700 when missing).
 * NULL only for a NULL or non-UTF-8 path. */
MusterFileGuard *muster_fileguard_open(const char *state_dir);
void muster_fileguard_close(MusterFileGuard *engine);

/* Decides one event without allocating unless it denies or audits, and
 * never waits for an apply's I/O or scan. detail is the open's fflag, a
 * setattrlist's attrlist.commonattr (all bits set when it also names
 * volume, directory, file or fork attributes) or a mount's MFG_MOUNT_*
 * bits; 0 otherwise. All pointers are borrowed for the call. Fails open
 * (MFG_ALLOW, uncached). */
MfgVerdict muster_fileguard_evaluate(const MusterFileGuard *engine, uint32_t event, int32_t detail,
                                     const MfgProcess *process, const MfgTarget *targets,
                                     size_t count);

/* Validates, authorizes (caller must manage the rules), stores atomically
 * and activates a rule set (JSON). On failure returns false, changes
 * nothing and, when error is non-NULL, puts a UTF-8 message there. A set
 * with a block rule at a path or scope the rules in force do not block
 * waits up to two seconds for the process roots: never call it on the
 * Endpoint Security handler. */
bool muster_fileguard_apply(const MusterFileGuard *engine, MfgCaller caller, const uint8_t *rules,
                            size_t len, MfgBuffer *error);

/* Applies the policy a configuration profile of an earlier build forces
 * (ADR 0023): its rule set (JSON) while present, none otherwise (no
 * profile forces a policy at all); a forced policy replaces the rules
 * whoever manages them and leaves with its profile. Returns 1 when the
 * rules in force changed, 0 when they did not, -1 when the policy was
 * refused and changed nothing (error, when non-NULL, says why). May wait
 * like muster_fileguard_apply: never call it on the Endpoint Security
 * handler. */
int32_t muster_fileguard_apply_managed(const MusterFileGuard *engine, const uint8_t *policy, size_t len,
                                       bool present, MfgBuffer *error);

/* Follows the policy file a configuration profile names (ADR 0023): path,
 * read again on every call. Its rule set replaces the rules like a forced
 * policy; the extension's own file is written by muster_fileguard_apply,
 * and created from the rules in force while missing. Returns 1 when the
 * rules in force changed, 0 when they did not, -1 when the file was
 * refused and changed nothing (error, when non-NULL, says why). May wait
 * like muster_fileguard_apply: never call it on the Endpoint Security
 * handler. */
int32_t muster_fileguard_apply_policy_file(const MusterFileGuard *engine, const char *path,
                                           MfgBuffer *error);

/* The status for the app (JSON, opaque to Swift) as caller may see it:
 * the records and notices only for the account that manages the rules.
 * detail may be NULL; flags are MFG_STATUS_* bits. */
MfgBuffer muster_fileguard_status(const MusterFileGuard *engine, MfgCaller caller,
                                  uint32_t client_state, const char *detail, uint32_t flags);

/* The watch list: {"revision":N,"targets":[{"path":"…","kind":"prefix"|
 * "ancestor_literal"}]}. A prefix selects every subscribed event; an
 * ancestor literal only renames, unlinks, clones, copies and chroots of
 * that path. Mounts are not selected by path: the kernel delivers every
 * one. */
MfgBuffer muster_fileguard_targets(const MusterFileGuard *engine);

/* Looks for a process whose root directory is a block rule's path, inside
 * it or above it, and puts what it finds in the status. Waits at most two
 * seconds: never call it on the Endpoint Security handler. True when the
 * status reports something. */
bool muster_fileguard_check_roots(const MusterFileGuard *engine);

/* Counts an answer given without asking (MFG_COUNT_*). */
void muster_fileguard_count(const MusterFileGuard *engine, uint32_t what);

/* The process tree (ADR 0023). A rule's tree: entries name an ancestor of
 * the process that touches a file; the extension feeds the tree only
 * while muster_fileguard_uses_ancestry is true, from a second
 * Endpoint Security client without path muting. Subscribe to the fork,
 * exec and exit notifications first, then call muster_fileguard_backfill
 * to add the processes already running. None of these waits for I/O. */
bool muster_fileguard_uses_ancestry(const MusterFileGuard *engine);
void muster_fileguard_fork(const MusterFileGuard *engine, int32_t child, uint32_t child_version, int32_t parent,
                           uint32_t parent_version);
/* process is the exec's target (the new image, its new pid version and its
 * parent); old_version is the pid version before the exec. */
void muster_fileguard_exec(const MusterFileGuard *engine, const MfgProcess *process, uint32_t old_version);
void muster_fileguard_exit(const MusterFileGuard *engine, int32_t pid, uint32_t version);
/* Reads the process table and code signatures (as root); returns how many
 * processes the tree holds. Never call it on an AUTH handler. */
size_t muster_fileguard_backfill(const MusterFileGuard *engine);

void muster_fileguard_buffer_free(MfgBuffer buffer);

#ifdef __cplusplus
}
#endif

#endif /* MUSTER_FILEGUARD_H */

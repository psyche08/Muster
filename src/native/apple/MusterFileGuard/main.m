// Muster's file protection system extension (ADR 0378).
//
// An Endpoint Security client: for every AUTH event on a watched path it
// asks Shared Rust (muster-fileguard-ffi) for a verdict and answers the
// kernel with it. Rust owns the rules, their storage, every decision and the
// status; this file only translates es_message_t into the C ABI, keeps the
// kernel's watch list in step with the rules, and serves Muster.app over XPC.
// The design follows Santa's file access authorization (Apache-2.0); no
// Santa code is used.
//
// Failure policy: fail open. An event the engine cannot judge, a message
// that arrives too close to its deadline and every event while the client is
// down are allowed, because a stuck AUTH answer stalls the whole system and
// macOS kills a client that misses deadlines. For the same reason the
// handler never waits on gConfig or on anything else that can block: it
// takes only gWatchLock, and the engine's own locks, which nothing holds
// across file I/O.

#import <EndpointSecurity/EndpointSecurity.h>
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <bsm/libbsm.h>
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <membership.h>
#include <os/lock.h>
#include <os/log.h>
#include <stdatomic.h>

#include "muster_fileguard.h"

// Root-owned (0700) and protected by a built-in rule of the engine.
static const char *const kStateDir = "/Library/Application Support/dev.linsheng.muster.fileguard";
static NSString *const kAppIdentifier = @"dev.linsheng.muster";
static const gid_t kAdminGroup = 80;

static MusterFileGuard *gEngine;
static os_log_t gLog;
static uint64_t gHeadroom; // mach ticks a decision must leave before the deadline
static _Atomic uint32_t gClientState = MFG_CLIENT_STARTING;
// Bumped after every rule change: an answer decided before it is never
// cached, so a slow decision under the old rules cannot outlive the clear.
static _Atomic uint64_t gGeneration;
// Set from a rule change until es_clear_cache succeeds: nothing is cached.
static _Atomic bool gNoCache;
// Answers between reading the two above and reaching the kernel. A rule
// change waits for them before clearing the cache (see Respond).
static _Atomic uint32_t gResponding;

// The kernel's watch list as this process set it: entries (a kind byte,
// MFG_TARGET_*, the path and its NUL) the client selected. The handler adds
// a followed view's paths before it answers the mount; gConfig brings the
// list to the engine's. gWatchLock is held for set operations and, while
// gConfig removes an entry, across that one es_unmute call (a call into the
// kernel that waits on no file system and no queue); never across anything
// else.
static os_unfair_lock gWatchLock = OS_UNFAIR_LOCK_INIT;
static NSMutableSet<NSData *> *gWatched;
// Bumped by the handler before it adds a view's paths: a sync that read the
// engine's list before the bump may lack them, and the handler skips a path
// it finds already selected, so that sync must not remove anything.
static uint64_t gWatchEpoch;

// The rest belongs to gConfig, a serial queue.
static dispatch_queue_t gConfig;
static es_client_t *gClient;
static NSString *gClientDetail = @"";
static bool gClearScheduled;
static int64_t gClearDelayMs;
static bool gRescanScheduled;

// MARK: - Events

static const MfgVerdict kAllow = {MFG_ALLOW, UINT32_MAX, 0, false, false};

static const es_event_type_t kEvents[] = {
    ES_EVENT_TYPE_AUTH_OPEN,         ES_EVENT_TYPE_AUTH_UNLINK,        ES_EVENT_TYPE_AUTH_RENAME,
    ES_EVENT_TYPE_AUTH_TRUNCATE,     ES_EVENT_TYPE_AUTH_LINK,          ES_EVENT_TYPE_AUTH_CREATE,
    ES_EVENT_TYPE_AUTH_CLONE,        ES_EVENT_TYPE_AUTH_COPYFILE,      ES_EVENT_TYPE_AUTH_EXCHANGEDATA,
    ES_EVENT_TYPE_AUTH_SETEXTATTR,   ES_EVENT_TYPE_AUTH_DELETEEXTATTR, ES_EVENT_TYPE_AUTH_SETACL,
    ES_EVENT_TYPE_AUTH_SETMODE,      ES_EVENT_TYPE_AUTH_SETOWNER,      ES_EVENT_TYPE_AUTH_SETFLAGS,
    ES_EVENT_TYPE_AUTH_SETATTRLIST,
    // Mounting over a protected path, or a directory above it, replaces
    // what the path names; mounting a snapshot or a nullfs view of one shows
    // its files under another name. MOUNT has no target path to mute by, so
    // the kernel delivers every mount despite the inverted muting
    // (ESClient.h).
    ES_EVENT_TYPE_AUTH_MOUNT,
    // A root inside a protected path, or above it, makes every mount point
    // the process mounts relative to it.
    ES_EVENT_TYPE_AUTH_CHROOT,
    // May end a view of protected files the engine follows. Like MOUNT it
    // has no target path, so every unmount is delivered. It is sent before
    // the kernel decides whether the unmount may happen, so it only prompts
    // a look at the mount list (Rescan).
    ES_EVENT_TYPE_NOTIFY_UNMOUNT,
};

// Ancestors of a protected path: moving or removing one moves the path out
// of its rule, cloning one copies it, making one the root renames it.
static const es_event_type_t kAncestorEvents[] = {
    ES_EVENT_TYPE_AUTH_RENAME,
    ES_EVENT_TYPE_AUTH_UNLINK,
    ES_EVENT_TYPE_AUTH_CLONE,
    ES_EVENT_TYPE_AUTH_COPYFILE,
    ES_EVENT_TYPE_AUTH_CHROOT,
};
static const size_t kAncestorEventCount = sizeof(kAncestorEvents) / sizeof(kAncestorEvents[0]);

static inline MfgBytes Token(es_string_token_t token) {
    return (MfgBytes){(const uint8_t *)token.data, token.length};
}

static inline MfgTarget File(const es_file_t *file, uint32_t role) {
    return (MfgTarget){Token(file->path), {NULL, 0}, role, file->path_truncated};
}

static inline MfgTarget NewName(const es_file_t *dir, es_string_token_t name) {
    return (MfgTarget){Token(dir->path), Token(name), MFG_ROLE_DESTINATION, dir->path_truncated};
}

// A statfs name field (f_mntonname, f_mntfromname), which need not end in NUL.
static inline MfgTarget MountName(const char *name, size_t size, uint32_t role) {
    return (MfgTarget){{(const uint8_t *)name, strnlen(name, size)}, {NULL, 0}, role, false};
}

static void SyncWatchList(void);
static void Rescan(void);
static void ScheduleRescan(int64_t seconds);
static bool Select(es_client_t *client, NSData *entry, bool on);

// The events whose answers the kernel may cache (ESMessage.h).
static inline bool Cacheable(es_event_type_t type) {
    switch (type) {
    case ES_EVENT_TYPE_AUTH_OPEN:
    case ES_EVENT_TYPE_AUTH_SETMODE:
    case ES_EVENT_TYPE_AUTH_SETOWNER:
    case ES_EVENT_TYPE_AUTH_SETFLAGS:
        return true;
    default:
        return false;
    }
}

// Counted in gResponding before the cache state is read and until the
// kernel has the answer. All accesses are sequentially consistent, so for a
// rule change (which sets gNoCache, then reads gResponding) either this
// answer reads gNoCache as set and is not cached, or the change sees it in
// flight and waits for it before clearing the cache: an answer decided
// under the old rules never lands in the cache after the clear.
static void Respond(es_client_t *client, const es_message_t *message, MfgVerdict verdict,
                    uint64_t generation) {
    bool deny = verdict.decision == MFG_DENY;
    atomic_fetch_add(&gResponding, 1);
    bool cache = verdict.cache && Cacheable(message->event_type) && !atomic_load(&gNoCache) &&
                 atomic_load(&gGeneration) == generation;
    if (message->event_type == ES_EVENT_TYPE_AUTH_OPEN) {
        es_respond_flags_result(client, message, deny ? 0 : verdict.authorized_flags, cache);
    } else {
        es_respond_auth_result(client, message, deny ? ES_AUTH_RESULT_DENY : ES_AUTH_RESULT_ALLOW,
                               cache);
    }
    atomic_fetch_sub(&gResponding, 1);
}

// Selects the paths of the view now followed at point before the mount is
// answered, so the first read through it is delivered. Runs on the handler:
// es_* calls other than es_delete_client are thread-safe (ESClient.h), and
// nothing here waits on gConfig. False when a path could not be selected,
// or the deadline came within gHeadroom first.
static bool WatchView(es_client_t *client, const es_message_t *message, MfgBytes point) {
    os_unfair_lock_lock(&gWatchLock);
    gWatchEpoch++;
    os_unfair_lock_unlock(&gWatchLock);
    MfgBuffer buffer = muster_fileguard_view_targets(gEngine, point);
    bool ok = true;
    size_t at = 0;
    while (at < buffer.len) {
        const uint8_t *start = buffer.ptr + at;
        const uint8_t *nul = memchr(start, 0, buffer.len - at);
        if (!nul) {
            break;
        }
        size_t length = (size_t)(nul - start) + 1;
        at += length;
        if (mach_absolute_time() + gHeadroom >= message->deadline) {
            ok = false;
            break;
        }
        NSData *entry = [NSData dataWithBytes:start length:length];
        os_unfair_lock_lock(&gWatchLock);
        bool watched = [gWatched containsObject:entry];
        os_unfair_lock_unlock(&gWatchLock);
        if (watched) {
            continue;
        }
        if (!Select(client, entry, true)) {
            ok = false;
            break;
        }
        os_unfair_lock_lock(&gWatchLock);
        [gWatched addObject:entry];
        os_unfair_lock_unlock(&gWatchLock);
    }
    muster_fileguard_buffer_free(buffer);
    return ok;
}

// The hot path: no allocation here, and none in Rust unless it denies or
// audits (or a name has a character with more than three combining marks),
// except for a mount followed as a view.
// Every AUTH message is answered exactly once.
static void Judge(es_client_t *client, const es_message_t *message) {
    if (message->event_type == ES_EVENT_TYPE_NOTIFY_UNMOUNT) {
        const struct statfs *fs = message->event.unmount.statfs;
        MfgBytes point = {(const uint8_t *)fs->f_mntonname, strnlen(fs->f_mntonname, sizeof(fs->f_mntonname))};
        if (muster_fileguard_follows(gEngine, point)) {
            // The unmount may yet be refused: the view is dropped only once
            // the system no longer lists its mount.
            dispatch_async(gConfig, ^{
              ScheduleRescan(1);
            });
        }
        return;
    }
    if (message->action_type != ES_ACTION_TYPE_AUTH) {
        return;
    }
    // Read before the engine's rules are: see gGeneration.
    uint64_t generation = atomic_load(&gGeneration);
    if (mach_absolute_time() + gHeadroom >= message->deadline) {
        muster_fileguard_count(gEngine, MFG_COUNT_DEADLINE);
        Respond(client, message, kAllow, generation);
        return;
    }
    const es_events_t *e = &message->event;
    MfgTarget targets[2];
    size_t count = 1;
    uint32_t event;
    int32_t flags = 0;
    switch (message->event_type) {
    case ES_EVENT_TYPE_AUTH_OPEN:
        event = MFG_EVENT_OPEN;
        flags = e->open.fflag;
        targets[0] = File(e->open.file, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_UNLINK:
        event = MFG_EVENT_UNLINK;
        targets[0] = File(e->unlink.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_RENAME:
        event = MFG_EVENT_RENAME;
        targets[0] = File(e->rename.source, MFG_ROLE_SOURCE);
        targets[1] = e->rename.destination_type == ES_DESTINATION_TYPE_EXISTING_FILE
                         ? File(e->rename.destination.existing_file, MFG_ROLE_DESTINATION)
                         : NewName(e->rename.destination.new_path.dir,
                                   e->rename.destination.new_path.filename);
        count = 2;
        break;
    case ES_EVENT_TYPE_AUTH_TRUNCATE:
        event = MFG_EVENT_TRUNCATE;
        targets[0] = File(e->truncate.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_LINK:
        event = MFG_EVENT_LINK;
        targets[0] = File(e->link.source, MFG_ROLE_SOURCE);
        targets[1] = NewName(e->link.target_dir, e->link.target_filename);
        count = 2;
        break;
    case ES_EVENT_TYPE_AUTH_CREATE:
        event = MFG_EVENT_CREATE;
        targets[0] = e->create.destination_type == ES_DESTINATION_TYPE_EXISTING_FILE
                         ? File(e->create.destination.existing_file, MFG_ROLE_DESTINATION)
                         : NewName(e->create.destination.new_path.dir,
                                   e->create.destination.new_path.filename);
        break;
    case ES_EVENT_TYPE_AUTH_CLONE:
        event = MFG_EVENT_CLONE;
        targets[0] = File(e->clone.source, MFG_ROLE_SOURCE);
        targets[1] = NewName(e->clone.target_dir, e->clone.target_name);
        count = 2;
        break;
    case ES_EVENT_TYPE_AUTH_COPYFILE:
        event = MFG_EVENT_COPYFILE;
        targets[0] = File(e->copyfile.source, MFG_ROLE_SOURCE);
        targets[1] = e->copyfile.target_file
                         ? File(e->copyfile.target_file, MFG_ROLE_DESTINATION)
                         : NewName(e->copyfile.target_dir, e->copyfile.target_name);
        count = 2;
        break;
    case ES_EVENT_TYPE_AUTH_EXCHANGEDATA:
        event = MFG_EVENT_EXCHANGEDATA;
        targets[0] = File(e->exchangedata.file1, MFG_ROLE_SOURCE);
        targets[1] = File(e->exchangedata.file2, MFG_ROLE_DESTINATION);
        count = 2;
        break;
    case ES_EVENT_TYPE_AUTH_SETEXTATTR:
        event = MFG_EVENT_SETEXTATTR;
        targets[0] = File(e->setextattr.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_DELETEEXTATTR:
        event = MFG_EVENT_DELETEEXTATTR;
        targets[0] = File(e->deleteextattr.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_SETACL:
        event = MFG_EVENT_SETACL;
        targets[0] = File(e->setacl.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_SETMODE:
        event = MFG_EVENT_SETMODE;
        targets[0] = File(e->setmode.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_SETOWNER:
        event = MFG_EVENT_SETOWNER;
        targets[0] = File(e->setowner.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_SETFLAGS:
        event = MFG_EVENT_SETFLAGS;
        targets[0] = File(e->setflags.target, MFG_ROLE_SOURCE);
        break;
    case ES_EVENT_TYPE_AUTH_SETATTRLIST: {
        event = MFG_EVENT_SETATTRLIST;
        const struct attrlist *list = &e->setattrlist.attrlist;
        // Rust maps the common attributes; anything else counts as all.
        flags = (list->volattr | list->dirattr | list->fileattr | list->forkattr) != 0
                    ? -1
                    : (int32_t)list->commonattr;
        targets[0] = File(e->setattrlist.target, MFG_ROLE_SOURCE);
        break;
    }
    case ES_EVENT_TYPE_AUTH_MOUNT: {
        event = MFG_EVENT_MOUNT;
        const struct statfs *fs = e->mount.statfs;
        targets[0] = MountName(fs->f_mntonname, sizeof(fs->f_mntonname), MFG_ROLE_SOURCE);
        targets[1] = MountName(fs->f_mntfromname, sizeof(fs->f_mntfromname), MFG_ROLE_MOUNTED);
        count = 2;
        if (fs->f_flags & MNT_RDONLY) {
            flags |= MFG_MOUNT_READ_ONLY;
        }
        if (strncmp(fs->f_fstypename, "apfs", sizeof(fs->f_fstypename)) == 0) {
            flags |= MFG_MOUNT_APFS;
        }
        // The disposition is in the message from version 8 on.
        if (strncmp(fs->f_fstypename, "nullfs", sizeof(fs->f_fstypename)) == 0 ||
            (message->version >= 8 && e->mount.disposition == ES_MOUNT_DISPOSITION_NULLFS)) {
            flags |= MFG_MOUNT_NULLFS;
        }
        break;
    }
    case ES_EVENT_TYPE_AUTH_CHROOT:
        event = MFG_EVENT_CHROOT;
        targets[0] = File(e->chroot.target, MFG_ROLE_SOURCE);
        break;
    default:
        Respond(client, message, kAllow, generation);
        return;
    }
    const es_process_t *p = message->process;
    MfgProcess process = {
        .executable = Token(p->executable->path),
        .signing_id = Token(p->signing_id),
        .team_id = Token(p->team_id),
        .cdhash = p->cdhash,
        .codesigning_flags = p->codesigning_flags,
        .pid = audit_token_to_pid(p->audit_token),
        .platform_binary = p->is_platform_binary,
    };
    MfgVerdict verdict = muster_fileguard_evaluate(gEngine, event, flags, &process, targets, count);
    if (verdict.watch) {
        // A mount now followed as a view of protected files: the kernel must
        // deliver reads below it before it exists.
        if (!WatchView(client, message, targets[0].path)) {
            os_log_error(gLog, "could not watch a view in time; deciding the mount without it");
            verdict = muster_fileguard_unfollow(gEngine, event, flags, &process, targets, count);
            dispatch_async(gConfig, ^{
              SyncWatchList();
              ScheduleRescan(1);
            });
        }
        // The mount completes after the answer, if at all: once the engine
        // no longer keeps the view unlisted, check that it is listed.
        dispatch_time_t settled = dispatch_time(DISPATCH_TIME_NOW, (MFG_SETTLING_SECONDS + 1) * NSEC_PER_SEC);
        dispatch_after(settled, gConfig, ^{
          Rescan();
        });
    }
    if (verdict.decision == MFG_DENY) {
        os_log_info(gLog, "denied operation %{public}u by pid %d", verdict.operation, process.pid);
    }
    Respond(client, message, verdict, generation);
}

// MARK: - Watch list

static NSData *Take(MfgBuffer buffer) {
    NSData *data = buffer.ptr ? [NSData dataWithBytes:buffer.ptr length:buffer.len] : [NSData data];
    muster_fileguard_buffer_free(buffer);
    return data;
}

// With target-path muting inverted, a "muted" path is one the kernel
// delivers events for; an event is delivered when any of its paths is.
static bool Select(es_client_t *client, NSData *entry, bool on) {
    if (entry.length < 2) {
        return false;
    }
    const uint8_t *bytes = entry.bytes;
    const char *path = (const char *)bytes + 1;
    es_return_t result;
    if (bytes[0] == MFG_TARGET_ANCESTOR_LITERAL) {
        result = on ? es_mute_path_events(client, path, ES_MUTE_PATH_TYPE_TARGET_LITERAL, kAncestorEvents,
                                          kAncestorEventCount)
                    : es_unmute_path_events(client, path, ES_MUTE_PATH_TYPE_TARGET_LITERAL, kAncestorEvents,
                                            kAncestorEventCount);
    } else {
        result = on ? es_mute_path(client, path, ES_MUTE_PATH_TYPE_TARGET_PREFIX)
                    : es_unmute_path(client, path, ES_MUTE_PATH_TYPE_TARGET_PREFIX);
    }
    if (result != ES_RETURN_SUCCESS) {
        muster_fileguard_count(gEngine, MFG_COUNT_ERROR);
        os_log_error(gLog, "could not %{public}s watching a path", on ? "start" : "stop");
        return false;
    }
    return true;
}

// The engine's watch list as entries; nil when it cannot be read, so that
// nothing is unwatched for it.
static NSSet<NSData *> *EngineTargets(void) {
    NSData *json = Take(muster_fileguard_targets(gEngine));
    NSDictionary *list = [NSJSONSerialization JSONObjectWithData:json options:0 error:nil];
    NSArray *targets = [list isKindOfClass:NSDictionary.class] ? list[@"targets"] : nil;
    if (![targets isKindOfClass:NSArray.class]) {
        muster_fileguard_count(gEngine, MFG_COUNT_ERROR);
        return nil;
    }
    NSMutableSet<NSData *> *next = [NSMutableSet set];
    for (NSDictionary *target in targets) {
        if (![target isKindOfClass:NSDictionary.class]) {
            continue;
        }
        NSString *path = target[@"path"], *kind = target[@"kind"];
        if (![path isKindOfClass:NSString.class] || ![kind isKindOfClass:NSString.class] || !path.UTF8String) {
            continue;
        }
        uint8_t byte = [kind isEqualToString:@"ancestor_literal"] ? MFG_TARGET_ANCESTOR_LITERAL : MFG_TARGET_PREFIX;
        NSMutableData *entry = [NSMutableData dataWithBytes:&byte length:1];
        [entry appendBytes:path.UTF8String length:strlen(path.UTF8String) + 1];
        [next addObject:[entry copy]];
    }
    return next;
}

// Brings the kernel's watch list to the engine's (gConfig): new paths first,
// so a path both lists protect is never unwatched in between; then the stale
// ones, each only while no view was followed since the engine's list was
// read. Otherwise it starts over; a stale path left selected only delivers
// more.
static void SyncWatchList(void) {
    if (!gClient) {
        return;
    }
    for (int attempt = 0; attempt < 8; attempt++) {
        os_unfair_lock_lock(&gWatchLock);
        uint64_t epoch = gWatchEpoch;
        NSSet<NSData *> *before = [gWatched copy];
        os_unfair_lock_unlock(&gWatchLock);
        NSSet<NSData *> *next = EngineTargets();
        if (!next) {
            return;
        }
        for (NSData *entry in next) {
            if (![before containsObject:entry] && Select(gClient, entry, true)) {
                os_unfair_lock_lock(&gWatchLock);
                [gWatched addObject:entry];
                os_unfair_lock_unlock(&gWatchLock);
            }
        }
        bool current = true;
        for (NSData *entry in before) {
            if ([next containsObject:entry]) {
                continue;
            }
            os_unfair_lock_lock(&gWatchLock);
            current = gWatchEpoch == epoch;
            if (current && Select(gClient, entry, false)) {
                [gWatched removeObject:entry];
            }
            os_unfair_lock_unlock(&gWatchLock);
            if (!current) {
                break;
            }
        }
        if (current) {
            return;
        }
    }
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, NSEC_PER_SEC), gConfig, ^{
      SyncWatchList();
    });
}

// Answers cached under the old rules must not outlive them. es_clear_cache
// is rate limited, so a refused clear is retried, backing off up to five
// seconds, until it succeeds; until then gNoCache keeps every new answer
// out of the cache and the status reports the clear as pending.
static void ClearCache(void) {
    if (!gClient) {
        // The next es_new_client clears the cache by itself.
        return;
    }
    es_clear_cache_result_t result = es_clear_cache(gClient);
    if (result == ES_CLEAR_CACHE_RESULT_SUCCESS) {
        gClearDelayMs = 0;
        atomic_store(&gNoCache, false);
        return;
    }
    muster_fileguard_count(gEngine, MFG_COUNT_ERROR);
    os_log_error(gLog, "es_clear_cache failed: %d; retrying", (int)result);
    if (gClearScheduled) {
        return;
    }
    gClearScheduled = true;
    gClearDelayMs = gClearDelayMs ? MIN(gClearDelayMs * 2, 5000) : 250;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, gClearDelayMs * (int64_t)NSEC_PER_MSEC), gConfig, ^{
      gClearScheduled = false;
      if (atomic_load(&gNoCache)) {
          ClearCache();
      }
    });
}

// Answers the kernel cached may no longer hold: the rules changed, or a
// view is followed now whose paths were judged without it. Nothing decided
// before this is cached from now on, and the cache is cleared once answers
// already on their way (one at most: the handler is serial) have reached
// it, since clearing first would let one be cached after the clear. The
// handler never waits on gConfig, so the wait ends.
static void ForgetCachedAnswers(void) {
    atomic_store(&gNoCache, true);
    atomic_fetch_add(&gGeneration, 1);
    while (atomic_load(&gResponding) != 0) {
        usleep(50);
    }
    ClearCache();
}

// MARK: - Views (gConfig)

// Brings the followed views to the mounts the system lists: one mounted by a
// process the extension never hears from (the default mute set), one no
// longer listed, one whose mount never completed.
static void Rescan(void) {
    uint32_t changed = muster_fileguard_rescan(gEngine);
    if (changed == MFG_RESCAN_SAME) {
        return;
    }
    SyncWatchList();
    if (changed == MFG_RESCAN_ADDED) {
        ForgetCachedAnswers();
    }
}

static void ScheduleRescan(int64_t seconds) {
    if (gRescanScheduled) {
        return;
    }
    gRescanScheduled = true;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, seconds * (int64_t)NSEC_PER_SEC), gConfig, ^{
      gRescanScheduled = false;
      Rescan();
    });
}

// A process whose root is inside or above a protected path names what it
// mounts where the rules cannot see it. Waits at most two seconds.
static void CheckRoots(void) {
    if (muster_fileguard_check_roots(gEngine)) {
        os_log_error(gLog, "a process's root directory is inside or above a protected path");
    }
}

// MARK: - Client (gConfig)

static void SetState(uint32_t state, NSString *detail) {
    atomic_store(&gClientState, state);
    gClientDetail = detail ?: @"";
}

static void StartClient(void);

static void RetryClient(int64_t seconds) {
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, seconds * NSEC_PER_SEC), gConfig, ^{
      StartClient();
    });
}

static void StartClient(void) {
    es_client_t *client = NULL;
    es_new_client_result_t result = es_new_client(&client, ^(es_client_t *c, const es_message_t *m) {
      Judge(c, m);
    });
    switch (result) {
    case ES_NEW_CLIENT_RESULT_SUCCESS:
        break;
    case ES_NEW_CLIENT_RESULT_ERR_NOT_PERMITTED:
        // Full Disk Access is missing; it may be granted at any time.
        SetState(MFG_CLIENT_NOT_PERMITTED, @"");
        RetryClient(5);
        return;
    case ES_NEW_CLIENT_RESULT_ERR_NOT_ENTITLED:
        SetState(MFG_CLIENT_NOT_ENTITLED, @"");
        return;
    case ES_NEW_CLIENT_RESULT_ERR_NOT_PRIVILEGED:
        SetState(MFG_CLIENT_NOT_PRIVILEGED, [NSString stringWithFormat:@"uid %u", getuid()]);
        return;
    default:
        SetState(MFG_CLIENT_FAILED, [NSString stringWithFormat:@"es_new_client: %d", (int)result]);
        RetryClient(30);
        return;
    }
    // Our own file operations (the rules store) are never judged.
    audit_token_t token;
    mach_msg_type_number_t size = TASK_AUDIT_TOKEN_COUNT;
    if (task_info(mach_task_self(), TASK_AUDIT_TOKEN, (task_info_t)&token, &size) == KERN_SUCCESS) {
        es_mute_process(client, &token);
    }
    // Inversion must precede any AUTH subscription (ESClient.h).
    if (es_unmute_all_target_paths(client) != ES_RETURN_SUCCESS ||
        es_invert_muting(client, ES_MUTE_INVERSION_TYPE_TARGET_PATH) != ES_RETURN_SUCCESS) {
        es_delete_client(client);
        SetState(MFG_CLIENT_FAILED, @"could not select events by path");
        RetryClient(30);
        return;
    }
    gClient = client;
    os_unfair_lock_lock(&gWatchLock);
    [gWatched removeAllObjects];
    os_unfair_lock_unlock(&gWatchLock);
    // A new client starts with an empty cache (ESClient.h).
    atomic_store(&gNoCache, false);
    gClearDelayMs = 0;
    SyncWatchList();
    if (es_subscribe(client, kEvents, sizeof(kEvents) / sizeof(kEvents[0])) != ES_RETURN_SUCCESS) {
        es_delete_client(client);
        gClient = NULL;
        SetState(MFG_CLIENT_FAILED, @"es_subscribe failed");
        RetryClient(30);
        return;
    }
    SetState(MFG_CLIENT_RUNNING, @"");
    os_log(gLog, "file protection running");
    // A process may have taken its root before the extension started.
    dispatch_async(gConfig, ^{
      CheckRoots();
    });
}

// MARK: - XPC

// The app declares the same selectors in Sources/MusterUI/FileGuardAdapter.swift.
@protocol MusterFileGuardXPC
- (void)statusWithReply:(void (^)(NSData *status))reply;
- (void)apply:(NSData *)rules reply:(void (^)(BOOL ok, NSString *error))reply;
@end

// The account behind the current XPC message. The rules bind every account
// on the Mac, so Rust decides from the account, not only from the app's
// signature, who may change them or read their records. The GeneratedUID
// tells a new account apart from a deleted one whose user id it reuses.
static MfgCaller CurrentCaller(void) {
    MfgCaller caller = {UINT32_MAX, {0}, false}; // nobody
    NSXPCConnection *connection = NSXPCConnection.currentConnection;
    if (!connection) {
        return caller;
    }
    uid_t uid = connection.effectiveUserIdentifier;
    caller.uid = (uint32_t)uid;
    uuid_t user, admins;
    int member = 0;
    if (mbr_uid_to_uuid(uid, user) == 0) {
        memcpy(caller.guid, user, sizeof(caller.guid));
        caller.admin = mbr_gid_to_uuid(kAdminGroup, admins) == 0 &&
                       mbr_check_membership(user, admins, &member) == 0 && member != 0;
    }
    return caller;
}

@interface Service : NSObject <NSXPCListenerDelegate, MusterFileGuardXPC>
@property(nonatomic, copy) NSString *requirement;
@end

@implementation Service

- (BOOL)listener:(NSXPCListener *)listener shouldAcceptNewConnection:(NSXPCConnection *)connection {
    // Unsigned or team-less: nobody may change the rules.
    if (self.requirement.length == 0) {
        return NO;
    }
    // Every message must come from Muster.app signed by this extension's team.
    [connection setCodeSigningRequirement:self.requirement];
    connection.exportedInterface = [NSXPCInterface interfaceWithProtocol:@protocol(MusterFileGuardXPC)];
    connection.exportedObject = self;
    [connection resume];
    return YES;
}

- (void)statusWithReply:(void (^)(NSData *))reply {
    MfgCaller caller = CurrentCaller();
    dispatch_async(gConfig, ^{
      uint32_t flags = atomic_load(&gNoCache) ? MFG_STATUS_CACHE_PENDING : 0;
      reply(Take(muster_fileguard_status(gEngine, caller, atomic_load(&gClientState),
                                         gClientDetail.UTF8String, flags)));
    });
}

- (void)apply:(NSData *)rules reply:(void (^)(BOOL, NSString *))reply {
    MfgCaller caller = CurrentCaller();
    dispatch_async(gConfig, ^{
      MfgBuffer error = {NULL, 0};
      bool ok = muster_fileguard_apply(gEngine, caller, rules.bytes, rules.length, &error);
      NSData *message = Take(error);
      if (ok) {
          // The engine already decides by the new rules.
          SyncWatchList();
          ForgetCachedAnswers();
          // The engine looked at process roots before the new paths were
          // watched: a chroot in between was not delivered.
          dispatch_async(gConfig, ^{
            CheckRoots();
          });
      }
      reply(ok, ok ? @"" : [[NSString alloc] initWithData:message encoding:NSUTF8StringEncoding] ?: @"");
    });
}

@end

// The requirement Muster.app must meet: its identifier, signed by our team.
static NSString *ClientRequirement(void) {
    SecCodeRef code = NULL;
    SecStaticCodeRef staticCode = NULL;
    CFDictionaryRef info = NULL;
    NSString *requirement = nil;
    if (SecCodeCopySelf(kSecCSDefaultFlags, &code) == errSecSuccess &&
        SecCodeCopyStaticCode(code, kSecCSDefaultFlags, &staticCode) == errSecSuccess &&
        SecCodeCopySigningInformation(staticCode, kSecCSSigningInformation, &info) == errSecSuccess) {
        NSString *team = ((__bridge NSDictionary *)info)[(__bridge NSString *)kSecCodeInfoTeamIdentifier];
        if ([team isKindOfClass:NSString.class] && team.length > 0) {
            requirement = [NSString stringWithFormat:@"identifier \"%@\" and anchor apple generic and "
                                                     @"certificate leaf[subject.OU] = \"%@\"",
                                                     kAppIdentifier, team];
        }
    }
    if (info) CFRelease(info);
    if (staticCode) CFRelease(staticCode);
    if (code) CFRelease(code);
    return requirement;
}

int main(void) {
    @autoreleasepool {
        gLog = os_log_create("dev.linsheng.muster.fileguard", "fileguard");
        mach_timebase_info_data_t timebase;
        mach_timebase_info(&timebase);
        gHeadroom = NSEC_PER_SEC * (uint64_t)timebase.denom / timebase.numer; // one second
        gConfig = dispatch_queue_create("dev.linsheng.muster.fileguard.config", DISPATCH_QUEUE_SERIAL);
        gWatched = [NSMutableSet set];
        gEngine = muster_fileguard_open(kStateDir);
        if (!gEngine) {
            os_log_fault(gLog, "could not open the rules store");
            return 1;
        }
        NSString *machService = NSBundle.mainBundle.infoDictionary[@"NSEndpointSecurityMachServiceName"];
        Service *service = [Service new];
        service.requirement = ClientRequirement();
        NSXPCListener *listener = nil;
        if (machService.length > 0) {
            listener = [[NSXPCListener alloc] initWithMachServiceName:machService];
            listener.delegate = service;
            [listener resume];
        }
        dispatch_async(gConfig, ^{
          StartClient();
        });
        // Views mounted by a process the extension never hears from (the
        // default mute set), or unmounted since, are found here; so is a
        // root taken while its chroot was not delivered.
        dispatch_source_t rescan = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, gConfig);
        dispatch_source_set_timer(rescan, dispatch_time(DISPATCH_TIME_NOW, 30 * NSEC_PER_SEC),
                                  30 * NSEC_PER_SEC, NSEC_PER_SEC);
        dispatch_source_set_event_handler(rescan, ^{
          Rescan();
          CheckRoots();
        });
        dispatch_resume(rescan);
        dispatch_main();
    }
}

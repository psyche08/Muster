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
// macOS kills a client that misses deadlines.

#import <EndpointSecurity/EndpointSecurity.h>
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <bsm/libbsm.h>
#include <mach/mach.h>
#include <mach/mach_time.h>
#include <os/log.h>
#include <stdatomic.h>

#include "muster_fileguard.h"

// Root-owned (0700) and protected by a built-in rule of the engine.
static const char *const kStateDir = "/Library/Application Support/dev.linsheng.muster.fileguard";
static NSString *const kAppIdentifier = @"dev.linsheng.muster";

static MusterFileGuard *gEngine;
static os_log_t gLog;
static uint64_t gHeadroom; // mach ticks a decision must leave before the deadline
static _Atomic uint32_t gClientState = MFG_CLIENT_STARTING;

// The rest belongs to gConfig, a serial queue.
static dispatch_queue_t gConfig;
static es_client_t *gClient;
static NSString *gClientDetail = @"";
static NSSet<NSArray<NSString *> *> *gWatched;

// MARK: - Events

static const MfgVerdict kAllow = {MFG_ALLOW, UINT32_MAX, 0, false};

static const es_event_type_t kEvents[] = {
    ES_EVENT_TYPE_AUTH_OPEN,         ES_EVENT_TYPE_AUTH_UNLINK,        ES_EVENT_TYPE_AUTH_RENAME,
    ES_EVENT_TYPE_AUTH_TRUNCATE,     ES_EVENT_TYPE_AUTH_LINK,          ES_EVENT_TYPE_AUTH_CREATE,
    ES_EVENT_TYPE_AUTH_CLONE,        ES_EVENT_TYPE_AUTH_COPYFILE,      ES_EVENT_TYPE_AUTH_EXCHANGEDATA,
    ES_EVENT_TYPE_AUTH_SETEXTATTR,   ES_EVENT_TYPE_AUTH_DELETEEXTATTR, ES_EVENT_TYPE_AUTH_SETACL,
    ES_EVENT_TYPE_AUTH_SETMODE,      ES_EVENT_TYPE_AUTH_SETOWNER,      ES_EVENT_TYPE_AUTH_SETFLAGS,
    ES_EVENT_TYPE_AUTH_SETATTRLIST,
};

// Ancestors of a protected path are watched for renames only.
static const es_event_type_t kRenameOnly[] = {ES_EVENT_TYPE_AUTH_RENAME};

static inline MfgBytes Token(es_string_token_t token) {
    return (MfgBytes){(const uint8_t *)token.data, token.length};
}

static inline MfgTarget File(const es_file_t *file, uint32_t role) {
    return (MfgTarget){Token(file->path), {NULL, 0}, role, file->path_truncated};
}

static inline MfgTarget NewName(const es_file_t *dir, es_string_token_t name) {
    return (MfgTarget){Token(dir->path), Token(name), MFG_ROLE_DESTINATION, dir->path_truncated};
}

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

static void Respond(es_client_t *client, const es_message_t *message, MfgVerdict verdict) {
    bool deny = verdict.decision == MFG_DENY;
    bool cache = verdict.cache && Cacheable(message->event_type);
    if (message->event_type == ES_EVENT_TYPE_AUTH_OPEN) {
        es_respond_flags_result(client, message, deny ? 0 : verdict.authorized_flags, cache);
    } else {
        es_respond_auth_result(client, message, deny ? ES_AUTH_RESULT_DENY : ES_AUTH_RESULT_ALLOW,
                               cache);
    }
}

// The hot path: no allocation here, and none in Rust unless it denies or
// audits. Every AUTH message is answered exactly once.
static void Judge(es_client_t *client, const es_message_t *message) {
    if (message->action_type != ES_ACTION_TYPE_AUTH) {
        return;
    }
    if (mach_absolute_time() + gHeadroom >= message->deadline) {
        muster_fileguard_count(gEngine, MFG_COUNT_DEADLINE);
        Respond(client, message, kAllow);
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
    case ES_EVENT_TYPE_AUTH_SETATTRLIST:
        event = MFG_EVENT_SETATTRLIST;
        targets[0] = File(e->setattrlist.target, MFG_ROLE_SOURCE);
        break;
    default:
        Respond(client, message, kAllow);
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
    if (verdict.decision == MFG_DENY) {
        os_log_info(gLog, "denied operation %{public}u by pid %d", verdict.operation, process.pid);
    }
    Respond(client, message, verdict);
}

// MARK: - Watch list (gConfig)

static NSData *Take(MfgBuffer buffer) {
    NSData *data = buffer.ptr ? [NSData dataWithBytes:buffer.ptr length:buffer.len] : [NSData data];
    muster_fileguard_buffer_free(buffer);
    return data;
}

// With target-path muting inverted, a "muted" path is one the kernel
// delivers events for; an event is delivered when any of its paths is.
static bool Select(NSArray<NSString *> *target, bool on) {
    NSString *kind = target[0];
    const char *path = target[1].UTF8String;
    es_return_t result;
    if ([kind isEqualToString:@"rename_literal"]) {
        result = on ? es_mute_path_events(gClient, path, ES_MUTE_PATH_TYPE_TARGET_LITERAL, kRenameOnly, 1)
                    : es_unmute_path_events(gClient, path, ES_MUTE_PATH_TYPE_TARGET_LITERAL, kRenameOnly, 1);
    } else {
        result = on ? es_mute_path(gClient, path, ES_MUTE_PATH_TYPE_TARGET_PREFIX)
                    : es_unmute_path(gClient, path, ES_MUTE_PATH_TYPE_TARGET_PREFIX);
    }
    if (result != ES_RETURN_SUCCESS) {
        muster_fileguard_count(gEngine, MFG_COUNT_ERROR);
        os_log_error(gLog, "could not %{public}s watching a path", on ? "start" : "stop");
        return false;
    }
    return true;
}

// Brings the kernel's watch list to the engine's: new paths first, so a path
// both lists protect is never unwatched in between; then the stale ones.
static void SyncWatchList(void) {
    if (!gClient) {
        return;
    }
    NSData *json = Take(muster_fileguard_targets(gEngine));
    NSDictionary *list = [NSJSONSerialization JSONObjectWithData:json options:0 error:nil];
    NSMutableSet<NSArray<NSString *> *> *next = [NSMutableSet set];
    for (NSDictionary *target in list[@"targets"]) {
        NSString *path = target[@"path"], *kind = target[@"kind"];
        if ([path isKindOfClass:NSString.class] && [kind isKindOfClass:NSString.class]) {
            [next addObject:@[ kind, path ]];
        }
    }
    NSMutableSet<NSArray<NSString *> *> *watched = [NSMutableSet set];
    for (NSArray<NSString *> *target in next) {
        if ([gWatched containsObject:target] || Select(target, true)) {
            [watched addObject:target];
        }
    }
    for (NSArray<NSString *> *target in gWatched) {
        if (![next containsObject:target] && !Select(target, false)) {
            [watched addObject:target];
        }
    }
    gWatched = watched;
    // Answers cached under the old rules must not outlive them.
    if (es_clear_cache(gClient) != ES_CLEAR_CACHE_RESULT_SUCCESS) {
        muster_fileguard_count(gEngine, MFG_COUNT_ERROR);
        os_log_error(gLog, "es_clear_cache failed");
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
    gWatched = [NSSet set];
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
}

// MARK: - XPC

// The app declares the same selectors in Sources/MusterUI/FileGuardAdapter.swift.
@protocol MusterFileGuardXPC
- (void)statusWithReply:(void (^)(NSData *status))reply;
- (void)apply:(NSData *)rules reply:(void (^)(BOOL ok, NSString *error))reply;
@end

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
    dispatch_async(gConfig, ^{
      reply(Take(muster_fileguard_status(gEngine, atomic_load(&gClientState), gClientDetail.UTF8String)));
    });
}

- (void)apply:(NSData *)rules reply:(void (^)(BOOL, NSString *))reply {
    dispatch_async(gConfig, ^{
      MfgBuffer error = {NULL, 0};
      bool ok = muster_fileguard_apply(gEngine, rules.bytes, rules.length, &error);
      NSData *message = Take(error);
      if (ok) {
          SyncWatchList();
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
        dispatch_main();
    }
}

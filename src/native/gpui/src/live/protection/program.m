// Only inspect a file the owner picked. Return editable suggestions, never
// a trust decision. NSBundle reads metadata without loading the executable.
#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    char *executable;
    char *name;
    char *team;
} Program;

void mg_policy_program(const char *path, bool team, Program *result) {
    @autoreleasepool {
        NSString *selected = [NSString stringWithUTF8String:path];
        if (!selected) return;
        NSURL *url = [NSURL fileURLWithPath:selected];
        NSFileManager *files = NSFileManager.defaultManager;
        NSURL *exe = [NSBundle bundleWithURL:url].executableURL ?: url;
        exe = exe.URLByResolvingSymlinksInPath;
        NSNumber *regular;
        if (![exe getResourceValue:&regular forKey:NSURLIsRegularFileKey error:nil] ||
            !regular.boolValue || ![files isExecutableFileAtPath:exe.path]) return;
        // NSURL can abbreviate /private/tmp as /tmp. Present the same
        // absolute executable path as the core's canonical path resolver.
        result->executable = realpath(exe.fileSystemRepresentation, NULL);
        if (!result->executable) return;
        result->name = strdup([files displayNameAtPath:selected].UTF8String);
        if (!team) return;
        SecStaticCodeRef code = NULL;
        if (SecStaticCodeCreateWithPath((__bridge CFURLRef)exe, kSecCSDefaultFlags, &code) != errSecSuccess) return;
        CFDictionaryRef info = NULL;
        if (SecCodeCopySigningInformation(code, kSecCSSigningInformation, &info) == errSecSuccess) {
            NSDictionary *fields = CFBridgingRelease(info);
            NSString *identifier = fields[(__bridge NSString *)kSecCodeInfoTeamIdentifier];
            if ([identifier isKindOfClass:NSString.class] && identifier.length > 0) {
                result->team = strdup(identifier.UTF8String);
            }
        }
        CFRelease(code);
    }
}

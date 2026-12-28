// Only the downloaded ARM64 release fallback. Never reveals, executes, or installs.
#import <Foundation/Foundation.h>
#import <CoreServices/CoreServices.h>
#include <cerrno>
#include <cstdio>
#include <cstring>
#include <fcntl.h>
#include <initializer_list>
#include <sys/param.h>
#include <sys/stat.h>
#include <sys/xattr.h>
#include <unistd.h>

#if !(defined(__arm64__) || defined(__aarch64__))
#error PresSense direct Mac fallback is only scoped to the Apple Silicon release
#endif

namespace {
constexpr char QuarantineAttribute[] = "com.apple.quarantine"; // read-only corroboration

bool allowed_leaf(const char *name) {
    for (const char *leaf : {"PresSense.app", "pressense-desktop", "pressense",
                              "pressensectl", "pressense-tune", "uv"}) {
        if (std::strcmp(name, leaf) == 0) { return true; }
    }
    return false;
}

bool same_object(const struct stat &a, const struct stat &b, bool directory) {
    return (directory ? S_ISDIR(a.st_mode) && S_ISDIR(b.st_mode)
                      : S_ISREG(a.st_mode) && S_ISREG(b.st_mode) && a.st_nlink == 1 && b.st_nlink == 1)
        && a.st_dev == b.st_dev && a.st_ino == b.st_ino && a.st_uid == b.st_uid;
}

NSURL *visible_held_item(int parent, int item, const char *leaf, bool directory) {
    const uid_t uid = geteuid();
    if (uid == 0 || uid != getuid() || parent < 0 || item < 0 || parent == item) { return nil; }
    struct stat p{}, held{}, at{}, visible{}, visible_parent{};
    char parent_path[MAXPATHLEN]{}, held_path[MAXPATHLEN]{}, path[MAXPATHLEN]{};
    if (fstat(parent, &p) != 0 || fstat(item, &held) != 0
        || p.st_uid != uid || held.st_uid != uid
        || (p.st_mode & 07077) != 0 || (held.st_mode & 07077) != 0
        || p.st_dev != held.st_dev
        || fstatat(parent, leaf, &at, AT_SYMLINK_NOFOLLOW) != 0 || !same_object(held, at, directory)
        || fcntl(parent, F_GETPATH, parent_path) != 0
        || fcntl(item, F_GETPATH, held_path) != 0 || parent_path[0] != '/'
        || lstat(parent_path, &visible_parent) != 0 || !same_object(p, visible_parent, true)) {
        return nil;
    }
    const int n = std::snprintf(path, sizeof(path), "%s/%s", parent_path, leaf);
    if (n <= 0 || static_cast<size_t>(n) >= sizeof(path) || std::strcmp(path, held_path) != 0
        || lstat(path, &visible) != 0 || !same_object(held, visible, directory)) {
        return nil;
    }
    return [NSURL fileURLWithFileSystemRepresentation:path isDirectory:directory relativeToURL:nil];
}

NSURL *release_url(NSString *tag, NSString *asset) {
    if (tag == nil || tag.length > 64) { return nil; }
    // The owner supplies the exact canonical release tag. Repeat the narrow
    // format check before constructing either fixed-repo provenance URL.
    NSString *pattern = @"\\Av(0|[1-9][0-9]{0,8})\\.(0|[1-9][0-9]{0,8})\\.(0|[1-9][0-9]{0,8})(-(alpha|beta|rc)\\.[1-9][0-9]{0,8})?\\z";
    if ([tag rangeOfString:pattern options:NSRegularExpressionSearch].location == NSNotFound) {
        return nil;
    }
    NSString *base = @"https://github.com/JediRhymeTrix/PresSense/releases";
    return [NSURL URLWithString:(asset == nil ? [NSString stringWithFormat:@"%@/tag/%@", base, tag]
        : [NSString stringWithFormat:@"%@/download/%@/%@", base, tag, asset])];
}

bool exact_url_representation(id value, NSURL *expected) {
    if ([value isKindOfClass:[NSURL class]]) { return [value isEqual:expected]; }
    if ([value isKindOfClass:[NSString class]]) {
        return [value isEqualToString:expected.absoluteString];
    }
    return false;
}

bool matches_provenance(id property, NSURL *origin, NSURL *data) {
    if (![property isKindOfClass:[NSDictionary class]]) { return false; }
    NSDictionary *values = property;
    return [values[(__bridge NSString *)kLSQuarantineTypeKey]
                isEqual:(__bridge NSString *)kLSQuarantineTypeWebDownload]
        && [values[(__bridge NSString *)kLSQuarantineOriginURLKey] isEqual:origin]
        && [values[(__bridge NSString *)kLSQuarantineDataURLKey] isEqual:data]
        && [values[(__bridge NSString *)kLSQuarantineTimeStampKey] isKindOfClass:[NSDate class]];
}

// Existence only; never interpret or write the raw quarantine attribute.
ssize_t quarantine_size(int bundle) {
    return fgetxattr(bundle, QuarantineAttribute, nullptr, 0, 0, 0);
}

} // namespace

// Private Rust caller owns and closes the staged descriptors. Raw paths and
// arbitrary URLs do not cross the native ABI. Return one only on exact durable
// identity + quarantine readback; all other results deny. Negative stage codes contain no data.
extern "C" int ps_fallback_mac_quarantine(
    int parent, int item, const char *leaf, const char *tag, int verify_only,
    int (*live)(void *), void *opaque
) {
    if (parent < 0 || item < 0 || parent == item
        || leaf == nullptr || tag == nullptr || live == nullptr || opaque == nullptr
        || !allowed_leaf(leaf) || strnlen(tag, 65) > 64
        || (verify_only != 0 && verify_only != 1) || !live(opaque)) {
        return 0;
    }
    const bool directory = std::strcmp(leaf, "PresSense.app") == 0;
    @autoreleasepool {
        NSString *version = [NSString stringWithUTF8String:tag];
        NSURL *origin = release_url(version, nil);
        NSURL *data = release_url(version, [NSString stringWithFormat:@"PresSense-%@-macos-arm64.tar.gz", version]);
        NSURL *initial = visible_held_item(parent, item, leaf, directory);
        if (initial == nil || origin == nil || data == nil) { return -1; }
        id prior = nil;
        if (![initial getResourceValue:&prior forKey:NSURLQuarantinePropertiesKey error:nullptr]) { return -2; }
        const ssize_t previous_size = quarantine_size(item);
        const int previous_error = errno;
        if (prior != nil) {
            // A matching existing mark may be retained, but never written.
            if (previous_size <= 0 || !matches_provenance(prior, origin, data)) { return -3; }
        } else {
            if (verify_only || previous_size >= 0 || previous_error != ENOATTR
                || ![visible_held_item(parent, item, leaf, directory) isEqual:initial]) {
                return -4;
            }
            NSDictionary *properties = @{
                (__bridge NSString *)kLSQuarantineTypeKey: (__bridge NSString *)kLSQuarantineTypeWebDownload,
                (__bridge NSString *)kLSQuarantineOriginURLKey: origin,
                (__bridge NSString *)kLSQuarantineDataURLKey: data,
                (__bridge NSString *)kLSQuarantineTimeStampKey: [NSDate date],
            };
            // Stage is exclusively owned by this transaction. Do not overwrite
            // if a mark appeared since Foundation first reported absence.
            if (!live(opaque) || quarantine_size(item) >= 0 || errno != ENOATTR) {
                return -5;
            }
            if (![initial setResourceValue:properties forKey:NSURLQuarantinePropertiesKey error:nullptr]) {
                return -6;
            }
        }
        NSURL *fresh = visible_held_item(parent, item, leaf, directory);
        [fresh removeCachedResourceValueForKey:NSURLQuarantinePropertiesKey];
        id readback = nil;
        if (!live(opaque) || ![fresh isEqual:initial]) { return -7; }
        if (![fresh getResourceValue:&readback forKey:NSURLQuarantinePropertiesKey error:nullptr]) { return -8; }
        if (![readback isKindOfClass:[NSDictionary class]]) { return -12; }
        NSDictionary *values = readback;
        if (values[(__bridge NSString *)kLSQuarantineOriginURLKey] == nil
            || values[(__bridge NSString *)kLSQuarantineDataURLKey] == nil) { return -13; }
        if (!matches_provenance(values, origin, data)) {
            // Distinguish representation-only mismatch; still deny in this probe.
            if (exact_url_representation(values[(__bridge NSString *)kLSQuarantineOriginURLKey], origin)
                && exact_url_representation(values[(__bridge NSString *)kLSQuarantineDataURLKey], data)
                && [values[(__bridge NSString *)kLSQuarantineTypeKey]
                        isEqual:(__bridge NSString *)kLSQuarantineTypeWebDownload]
                && [values[(__bridge NSString *)kLSQuarantineTimeStampKey] isKindOfClass:[NSDate class]]) {
                return -14;
            }
            return -9;
        }
        if (quarantine_size(item) <= 0) { return -10; }
        if (![visible_held_item(parent, item, leaf, directory) isEqual:initial] || !live(opaque)) { return -11; }
        return 1;
    }
}

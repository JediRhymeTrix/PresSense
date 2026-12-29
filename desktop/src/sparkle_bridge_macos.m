// Opt-in link qualification only. Never start an updater for any current build.
#import <AppKit/AppKit.h>
#import <Sparkle/Sparkle.h>

@interface PSDisabledUpdaterDelegate : NSObject <SPUUpdaterDelegate>
@property (nonatomic, copy) NSSet<NSString *> *selectedChannels;
@end

@implementation PSDisabledUpdaterDelegate
- (NSSet<NSString *> *)allowedChannelsForUpdater:(SPUUpdater *)updater {
    (void)updater;
    return self.selectedChannels;
}
- (BOOL)updater:(SPUUpdater *)updater
mayPerformUpdateCheck:(SPUUpdateCheck)check
          error:(NSError * __autoreleasing *)error {
    (void)updater;
    (void)check;
    if (error != NULL) {
        *error = [NSError errorWithDomain:@"local.pressense.desktop.update" code:1
            userInfo:@{NSLocalizedDescriptionKey: @"Managed updates are disabled."}];
    }
    return NO;
}
- (BOOL)updater:(SPUUpdater *)updater
shouldProceedWithUpdate:(SUAppcastItem *)item
    updateCheck:(SPUUpdateCheck)check
          error:(NSError * __autoreleasing *)error {
    (void)item;
    return [self updater:updater mayPerformUpdateCheck:check error:error];
}
@end

// Support the same order as PresSense: Stable, Beta, Experimental. Sparkle
// always includes unmarked Stable items in addition to these channel filters.
static NSSet<NSString *> *PSSelectedChannels(unsigned channel) {
    switch (channel) {
    case 0: return [NSSet set];
    case 1: return [NSSet setWithObject:@"beta"];
    case 2: return [NSSet setWithObjects:@"beta", @"alpha", nil];
    default: return nil;
    }
}

// No environment, plist, UI, path, settings, package or feed can populate
// this gate. A future implementation must retain an independently approved
// signed-package enrollment and exact owner lifecycle, not add a Boolean
// setter or infer authority from code signing alone.
static BOOL PSHasProtectedApproval(void) { return NO; }

int ps_sparkle_enabled(void) {
    return PSHasProtectedApproval() ? 1 : 0;
}

int ps_sparkle_manual_check(unsigned channel) {
    if (![NSThread isMainThread] || !PSHasProtectedApproval()) { return 0; }
    NSSet<NSString *> *selected = PSSelectedChannels(channel);
    if (selected == nil) { return 0; }
    PSDisabledUpdaterDelegate *delegate = [PSDisabledUpdaterDelegate new];
    delegate.selectedChannels = selected;
    // Typecheck the documented initialization against the pinned framework.
    // Do not retain, start, check, or call the controller's installation API.
    SPUStandardUpdaterController *controller = [[SPUStandardUpdaterController alloc]
        initWithStartingUpdater:NO updaterDelegate:delegate userDriverDelegate:nil];
    (void)controller;
    return 0;
}

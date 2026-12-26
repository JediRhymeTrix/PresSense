#include "camera_mac.hpp"
#include "desktop_bridge.hpp"
#include "display_groups.hpp"
#include "session.hpp"
#include "posix_serial.hpp"
#include "recording_posix.hpp"

#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Carbon/Carbon.h>
#import <ColorSync/ColorSync.h>
#import <IOKit/IOKitLib.h>
#import <IOKit/pwr_mgt/IOPMLib.h>
#import <IOKit/serial/IOSerialKeys.h>
#import <dispatch/dispatch.h>

#include <chrono>
#include <csignal>
#include <cmath>
#include <fcntl.h>
#include <iostream>
#include <stdexcept>
#include <string>
#include <termios.h>
#include <unistd.h>

using namespace pressense;

@interface PresSenseView : NSView
- (void)applyShade:(Shade)shade;
@end

@implementation PresSenseView {
    Shade _shade;
}

- (BOOL)isFlipped { return YES; }

- (void)applyShade:(Shade)shade {
    _shade = shade;
    self.needsDisplay = YES;
}

- (void)drawRect:(NSRect)dirty {
    [NSColor.clearColor setFill];
    NSRectFillUsingOperation(dirty, NSCompositingOperationCopy);
    const auto bounds = self.bounds;
    [[NSColor colorWithWhite:0 alpha:_shade.opacity / 100.0] setFill];
    if (_shade.coverage == 1000) {
        NSRectFillUsingOperation(bounds, NSCompositingOperationCopy);
    } else if (_shade.pattern == Animation::crt) {
        const auto band = bounds.size.height * _shade.coverage / 2000.0;
        NSRectFillUsingOperation(NSMakeRect(0, 0, bounds.size.width, band), NSCompositingOperationCopy);
        NSRectFillUsingOperation(NSMakeRect(0, bounds.size.height - band, bounds.size.width, band),
                                 NSCompositingOperationCopy);
    } else {
        const auto mask = animation_mask(_shade.pattern, _shade.coverage);
        // Rounded shared cell boundaries avoid hairline gaps between adjacent tiles.
        for (int row = 0; row < mask_rows; ++row) {
            const auto top = std::floor(bounds.size.height * row / mask_rows);
            const auto bottom = std::floor(bounds.size.height * (row + 1) / mask_rows);
            for (int col = 0; col < mask_columns; ++col) {
                if (!mask[static_cast<std::size_t>(row * mask_columns + col)]) continue;
                const auto left = std::floor(bounds.size.width * col / mask_columns);
                const auto right = std::floor(bounds.size.width * (col + 1) / mask_columns);
                NSRectFillUsingOperation(NSMakeRect(left, top, right - left, bottom - top),
                                         NSCompositingOperationCopy);
            }
        }
    }
}
@end

@interface PresSenseCommands : NSObject
@property(nonatomic, copy) void (^togglePause)(void);
@property(nonatomic, copy) void (^reloadProfile)(void);
@property(nonatomic, copy) void (^openProfile)(void);
- (void)toggle:(id)sender;
- (void)reload:(id)sender;
- (void)openConfig:(id)sender;
@end

@implementation PresSenseCommands
- (void)toggle:(id)sender { (void)sender; self.togglePause(); }
- (void)reload:(id)sender { (void)sender; self.reloadProfile(); }
- (void)openConfig:(id)sender { (void)sender; self.openProfile(); }
@end

namespace {

Millis now_ms() {
    using namespace std::chrono;
    return static_cast<Millis>(duration_cast<milliseconds>(steady_clock::now().time_since_epoch()).count());
}

CGDirectDisplayID display_id(NSScreen* screen) {
    return [screen.deviceDescription[@"NSScreenNumber"] unsignedIntValue];
}

NSString* display_uuid(CGDirectDisplayID display) {
    if (const auto uuid = CGDisplayCreateUUIDFromDisplayID(display)) {
        NSString* value = CFBridgingRelease(CFUUIDCreateString(kCFAllocatorDefault, uuid));
        CFRelease(uuid);
        return value;
    }
    return nil;
}

class MacIdleAssertion {
public:
    explicit MacIdleAssertion(CFStringRef type) : type_(type) {}
    ~MacIdleAssertion() { (void)set(false); }
    MacIdleAssertion(const MacIdleAssertion&) = delete;
    MacIdleAssertion& operator=(const MacIdleAssertion&) = delete;

    bool set(bool enabled) {
        if (!enabled) {
            if (id_ && IOPMAssertionRelease(id_) != kIOReturnSuccess) return false;
            id_ = 0;
            return true;
        }
        if (id_) return true;
        IOPMAssertionID created = 0;
        if (IOPMAssertionCreateWithName(type_, kIOPMAssertionLevelOn,
                                        CFSTR("PresSense detected presence"), &created) != kIOReturnSuccess) {
            return false;
        }
        id_ = created;
        return id_ != 0;
    }

private:
    CFStringRef type_;
    IOPMAssertionID id_ = 0;
};

bool local_console() {
    NSDictionary* session = CFBridgingRelease(CGSessionCopyCurrentDictionary());
    return [session[(__bridge NSString*)kCGSessionOnConsoleKey] boolValue] &&
           [session[(__bridge NSString*)kCGSessionLoginDoneKey] boolValue];
}

struct DisplayRequest {
    NSTask* task = nil;
    IOPMAssertionID wake_id = 0;
    bool wake_after_exit = false;
    bool failed = false;

    ~DisplayRequest() { if (wake_id) (void)IOPMAssertionRelease(wake_id); }

    bool wake() {
        return IOPMAssertionDeclareUserActivity(CFSTR("PresSense display wake"),
            kIOPMUserActiveLocal, &wake_id) == kIOReturnSuccess;
    }
};

class NativePresenceActions final : public ActionBackend, public DisplayPower {
public:
    bool set(IdleRequest kind, bool enabled) override {
        return (kind == IdleRequest::display ? display_ : system_).set(enabled);
    }

    bool supports_lock() const override { return CGPreflightPostEventAccess(); }

    bool lock_session() override {
        auto* front = NSWorkspace.sharedWorkspace.frontmostApplication;
        if (!local_console() || !front || [front.bundleIdentifier isEqualToString:@"com.apple.loginwindow"] ||
            !supports_lock()) return false;
        const auto down = CGEventCreateKeyboardEvent(nullptr, kVK_ANSI_Q, true);
        const auto up = CGEventCreateKeyboardEvent(nullptr, kVK_ANSI_Q, false);
        if (down && up) {
            constexpr auto flags = kCGEventFlagMaskControl | kCGEventFlagMaskCommand;
            CGEventSetFlags(down, flags);
            CGEventSetFlags(up, flags);
            CGEventPost(kCGHIDEventTap, down);
            CGEventPost(kCGHIDEventTap, up);
        }
        const bool posted = down && up;
        if (down) CFRelease(down);
        if (up) CFRelease(up);
        return posted;
    }

    bool healthy() const override { return !operation_->failed; }

    void invalidate_notification_scope() { alert_scope_.reset(); }

    bool sleep_available() const {
        return local_console() && healthy() && !operation_->task && access("/usr/bin/pmset", X_OK) == 0;
    }

    bool notification_route(AwayAction action, std::span<const std::string> selected) const override {
        if (action != AwayAction::sleep || !sleep_available()) return false;
        if (!alert_scope_) alert_scope_ = covers_console(selected);
        return *alert_scope_;
    }

    bool supports_sleep(std::span<const std::string> selected) const override {
        return sleep_available() && covers_console(selected);
    }

    static bool covers_console(std::span<const std::string> selected) {
        std::array<CGDirectDisplayID, 17> ids{};
        uint32_t count = 0;
        if (CGGetOnlineDisplayList(static_cast<uint32_t>(ids.size()), ids.data(), &count) != kCGErrorSuccess ||
            count >= ids.size()) return false;
        std::vector<std::string> online;
        for (uint32_t index = 0; index < count; ++index) {
            const auto id = ids[index];
            auto* uuid = display_uuid(id);
            if (!uuid || CGDisplayIsInMirrorSet(id)) return false;
            online.emplace_back(uuid.UTF8String);
        }
        return all_outputs_selected(online, selected);
    }

    bool sleep_displays() override {
        @autoreleasepool {
            auto* task = [NSTask new];
            task.executableURL = [NSURL fileURLWithPath:@"/usr/bin/pmset"];
            task.arguments = @[@"displaysleepnow"];
            task.standardInput = NSFileHandle.fileHandleWithNullDevice;
            task.standardOutput = NSFileHandle.fileHandleWithNullDevice;
            task.standardError = NSFileHandle.fileHandleWithNullDevice;
            std::weak_ptr<DisplayRequest> weak = operation_;
            task.terminationHandler = ^(NSTask* ended) {
                dispatch_async(dispatch_get_main_queue(), ^{
                    const auto current = weak.lock();
                    if (!current || current->task != ended) return;
                    const bool canceled = current->wake_after_exit;
                    current->task = nil;
                    current->wake_after_exit = false;
                    if (canceled) {
                        (void)current->wake();
                    } else if (ended.terminationStatus != 0) {
                        current->failed = true;
                    }
                });
            };
            if (![task launchAndReturnError:nullptr]) return false;
            operation_->task = task;
            return true;
        }
    }

    bool wake_displays() override {
        if (operation_->task) {
            operation_->wake_after_exit = true;
            if (operation_->task.running) [operation_->task terminate];
        }
        return operation_->wake();
    }

private:
    MacIdleAssertion display_{kIOPMAssertionTypePreventUserIdleDisplaySleep};
    MacIdleAssertion system_{kIOPMAssertionTypePreventUserIdleSystemSleep};
    mutable std::optional<bool> alert_scope_;
    std::shared_ptr<DisplayRequest> operation_ = std::make_shared<DisplayRequest>();
};

class MacDisplay : public Display {
public:
    explicit MacDisplay(const char* target, bool report)
        : target_(target ? [NSString stringWithUTF8String:target] : nil), enabled_(target != nullptr), report_(report) {
        if (enabled_ && !target_.length) throw std::runtime_error("expected a display UUID");
    }

    bool shade(Shade shade) override {
        if (shade.opacity == 0) {
            [window_ orderOut:nil];
            last_ = {};
            return true;
        }
        if (!enabled_) {
            if (report_ && last_.opacity == 0) std::cout << "dry-run shading\n";
            last_ = shade;
            return true;
        }
        auto* screen = selected_screen();
        if (window_.visible && window_.screen != screen) [window_ orderOut:nil];
        if (!screen || screen.maximumExtendedDynamicRangeColorComponentValue > 1.0) {
            [window_ orderOut:nil];
            if (report_) std::cerr << "Selected display unavailable, mirrored, or reporting active EDR.\n";
            return false;
        }
        if (!window_) {
            window_ = [[NSWindow alloc] initWithContentRect:screen.frame styleMask:NSWindowStyleMaskBorderless
                                                   backing:NSBackingStoreBuffered defer:NO];
            window_.opaque = NO;
            window_.backgroundColor = NSColor.clearColor;
            window_.hasShadow = NO;
            window_.ignoresMouseEvents = YES;
            window_.level = NSStatusWindowLevel - 1;
            window_.animationBehavior = NSWindowAnimationBehaviorNone;
            window_.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces |
                                         NSWindowCollectionBehaviorFullScreenAuxiliary;
            window_.contentView = [[PresSenseView alloc] initWithFrame:NSZeroRect];
        }
        if (!window_.visible) {
            [window_ setFrame:screen.frame display:NO];
        }
        [(PresSenseView*)window_.contentView applyShade:shade];
        if (!window_.visible) [window_ orderFrontRegardless];
        last_ = shade;
        return true;
    }

private:
    NSScreen* selected_screen() const {
        NSScreen* matched = nil;
        for (NSScreen* screen in NSScreen.screens) {
            auto* uuid = display_uuid(display_id(screen));
            if (!uuid || [uuid caseInsensitiveCompare:target_] != NSOrderedSame) continue;
            if (matched || CGDisplayIsInMirrorSet(display_id(screen))) return nil;
            matched = screen;
        }
        return matched;
    }

    NSString* target_;
    bool enabled_;
    bool report_;
    NSWindow* window_ = nil;
    Shade last_{};
};

std::optional<std::string> callout(io_service_t service) {
    const auto value = IORegistryEntryCreateCFProperty(service, CFSTR(kIOCalloutDeviceKey),
                                                       kCFAllocatorDefault, 0);
    if (!value) return std::nullopt;
    std::array<char, 512> path{};
    const bool valid = CFGetTypeID(value) == CFStringGetTypeID() &&
        CFStringGetCString(static_cast<CFStringRef>(value), path.data(),
                           static_cast<CFIndex>(path.size()), kCFStringEncodingUTF8);
    CFRelease(value);
    if (valid) return std::string(path.data());
    return std::nullopt;
}

bool usb_number(io_service_t service, CFStringRef property, int expected) {
    const auto value = IORegistryEntrySearchCFProperty(service, kIOServicePlane, property,
        kCFAllocatorDefault, kIORegistryIterateParents | kIORegistryIterateRecursively);
    if (!value) return false;
    int number = 0;
    const bool matches = CFGetTypeID(value) == CFNumberGetTypeID() &&
        CFNumberGetValue(static_cast<CFNumberRef>(value), kCFNumberIntType, &number) &&
        number == expected;
    CFRelease(value);
    return matches;
}

struct Device {
    std::string path;
    std::uint64_t registry_id;
};

std::optional<Device> matching_device(const std::string& target, bool report) {
    io_iterator_t iterator = IO_OBJECT_NULL;
    if (IOServiceGetMatchingServices(kIOMainPortDefault, IOServiceMatching(kIOSerialBSDServiceValue),
                                     &iterator) != KERN_SUCCESS) return std::nullopt;
    std::optional<Device> matched;
    while (const auto service = IOIteratorNext(iterator)) {
        const auto path = callout(service);
        const bool expected = path && (target == "auto" ?
            path->starts_with("/dev/cu.usbmodem") &&
            usb_number(service, CFSTR("idVendor"), 0x303a) &&
            usb_number(service, CFSTR("idProduct"), 0x1001) : *path == target);
        std::uint64_t identity = 0;
        if (expected && IORegistryEntryGetRegistryEntryID(service, &identity) == KERN_SUCCESS) {
            if (matched) {
                matched.reset();
                IOObjectRelease(service);
                if (report) std::cerr << "Several matching USB sensors. Specify an exact callout path.\n";
                break;
            }
            matched.emplace(Device{*path, identity});
        }
        IOObjectRelease(service);
    }
    IOObjectRelease(iterator);
    return matched;
}

int acquire_instance_lock() {
    // BSD advisory locks on device nodes are not portable. Use the per-user macOS
    // runtime directory to serialize PresSense instances before the TIOCEXCL open.
    std::array<char, 1024> directory{};
    const auto length = confstr(_CS_DARWIN_USER_TEMP_DIR, directory.data(), directory.size());
    if (length == 0 || length > directory.size()) {
        throw std::runtime_error("could not get the macOS user runtime directory");
    }
    const auto path = std::string(directory.data()) + "/pressense-live.lock";
    const int fd = open_owned_lease(path.c_str());
    if (fd < 0) throw std::runtime_error("could not acquire the PresSense live lock for this macOS user");
    return fd;
}

class MacHost {
public:
    MacHost(const char* port, const char* config, const char* display, const char* group_path,
            Config defaults, pressense::DesktopBridge& bridge)
        : port_(port), profile_(config), display_(display, !bridge.enabled()),
          actions_(defaults.power, power_), agent_(defaults, display_,
                 group_path ? read_display_groups(group_path) : std::vector<DisplayBinding>{},
                 [&](const char* id) { return std::make_unique<MacDisplay>(id, !bridge.enabled()); },
                 NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion, &actions_, &power_, display,
                 &camera_, [&bridge](Millis time, CameraPhase phase, CameraResult result, Millis elapsed) {
                     if (!bridge.enabled()) std::cout << "camera " << name(phase) << ' ' << name(result)
                                                      << ' ' << elapsed << "ms" << std::endl;
                     else bridge.camera(time, phase, result, elapsed);
                 }),
          sensor_(agent_), bridge_(bridge) {
        camera_.on_ready([this] { update(); });
        if (port_ != "auto" && !port_.starts_with("/dev/cu.")) {
            throw std::runtime_error("use auto or an exact /dev/cu.* callout path");
        }
    }

    void desktop_control(char command) {
        if (command == 'P' || command == 'R') {
            if (command == 'P') agent_.display_woke();
            inhibit(manual, command == 'P');
        } else {
            try {
                agent_.controls(now_ms(), bind_wake_route(read_config(profile_.c_str()), port_));
                update();
            } catch (const std::exception&) {}
        }
    }

    ~MacHost() {
        closing_ = true;
        detach();
        for (id token in tokens_) {
            [NSNotificationCenter.defaultCenter removeObserver:token];
            [NSWorkspace.sharedWorkspace.notificationCenter removeObserver:token];
        }
        if (timer_) dispatch_source_cancel(timer_);
        for (const auto& source : quit_signals_) if (source) dispatch_source_cancel(source);
        if (arrivals_) IOObjectRelease(arrivals_);
        if (removals_) IOObjectRelease(removals_);
        if (notifications_) IONotificationPortDestroy(notifications_);
        if (instance_lock_ >= 0) close(instance_lock_);
    }

    void start() {
        instance_lock_ = acquire_instance_lock();
        timer_ = dispatch_source_create(DISPATCH_SOURCE_TYPE_TIMER, 0, 0, dispatch_get_main_queue());
        if (!timer_) throw std::runtime_error("could not create the timer");
        dispatch_source_set_event_handler(timer_, ^{ update(); });
        dispatch_source_set_timer(timer_, DISPATCH_TIME_FOREVER, DISPATCH_TIME_FOREVER, 0);
        dispatch_activate(timer_);
        notifications_ = IONotificationPortCreate(kIOMainPortDefault);
        if (!notifications_) throw std::runtime_error("could not watch for serial devices");
        IONotificationPortSetDispatchQueue(notifications_, dispatch_get_main_queue());
        if (IOServiceAddMatchingNotification(notifications_, kIOFirstMatchNotification,
                IOServiceMatching(kIOSerialBSDServiceValue), arrival, this, &arrivals_) != KERN_SUCCESS ||
            IOServiceAddMatchingNotification(notifications_, kIOTerminatedNotification,
                IOServiceMatching(kIOSerialBSDServiceValue), removal, this, &removals_) != KERN_SUCCESS) {
            throw std::runtime_error("could not subscribe to serial arrivals/removals");
        }
        watch(NSApplicationDidChangeScreenParametersNotification, false, ^{
            power_.invalidate_notification_scope();
            agent_.reset(now_ms(), Reason::display_changed);
            bridge_.event(now_ms(), holds_ ? Link::hold : fd_ < 0 ? Link::lost : Link::resumed);
            flush();
            update();
        });
        watch(NSApplicationWillTerminateNotification, false, ^{
            closing_ = true;
            detach();
        });
        watch(NSWorkspaceWillSleepNotification, true, ^{ inhibit(sleeping, true); });
        watch(NSWorkspaceScreensDidWakeNotification, true, ^{ agent_.display_woke(); update(); });
        watch(NSWorkspaceDidWakeNotification, true, ^{ inhibit(sleeping, false); });
        watch(NSWorkspaceSessionDidResignActiveNotification, true, ^{ inhibit(inactive, true); });
        watch(NSWorkspaceSessionDidBecomeActiveNotification, true, ^{ inhibit(inactive, false); });
        watch(NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification, true, ^{ reload(); });
        if (!bridge_.enabled()) {
            menu();
            const std::array signals{SIGINT, SIGTERM};
            for (std::size_t index = 0; index < signals.size(); ++index) {
                const auto signal = signals[index];
                auto source = dispatch_source_create(DISPATCH_SOURCE_TYPE_SIGNAL, static_cast<uintptr_t>(signal),
                                                     0, dispatch_get_main_queue());
                if (!source) continue;
                std::signal(signal, SIG_IGN);
                quit_signals_[index] = source;
                dispatch_source_set_event_handler(source, ^{ [NSApp terminate:nil]; });
                dispatch_activate(source);
            }
        }
        reload();
        removal(this, removals_);
        arrival(this, arrivals_);
    }

private:
    enum Hold : unsigned { manual = 1, sleeping = 2, inactive = 4 };

    void watch(NSString* event, bool workspace, void (^action)(void)) {
        if (!tokens_) tokens_ = [NSMutableArray array];
        NSNotificationCenter* center = workspace ? NSWorkspace.sharedWorkspace.notificationCenter :
                                                   NSNotificationCenter.defaultCenter;
        id token = [center addObserverForName:event object:nil queue:NSOperationQueue.mainQueue
                                   usingBlock:^(NSNotification* note) { (void)note; action(); }];
        [tokens_ addObject:token];
    }

    void menu() {
        commands_ = [PresSenseCommands new];
        commands_.togglePause = ^{ desktop_control(holds_ & manual ? 'R' : 'P'); };
        commands_.reloadProfile = ^{ reload(); };
        commands_.openProfile = ^{
            auto* url = [NSURL fileURLWithFileSystemRepresentation:profile_.c_str()
                                                       isDirectory:NO relativeToURL:nil];
            [NSWorkspace.sharedWorkspace openURL:url];
        };
        item_ = [NSStatusBar.systemStatusBar statusItemWithLength:NSVariableStatusItemLength];
        item_.button.title = @"PresSense";
        auto* menu = [[NSMenu alloc] initWithTitle:@"PresSense"];
        pause_item_ = [menu addItemWithTitle:@"Pause monitoring" action:@selector(toggle:) keyEquivalent:@""];
        pause_item_.target = commands_;
        [menu addItemWithTitle:@"Reload profile" action:@selector(reload:) keyEquivalent:@""].target = commands_;
        [menu addItemWithTitle:@"Open profile in editor" action:@selector(openConfig:) keyEquivalent:@""].target = commands_;
        [menu addItem:[NSMenuItem separatorItem]];
        [menu addItemWithTitle:@"Quit PresSense" action:@selector(terminate:) keyEquivalent:@"q"].target = NSApp;
        item_.menu = menu;
    }

    void reload() {
        try {
            const auto config = bind_wake_route(read_config(profile_.c_str()), port_);
            agent_.reconfigure(now_ms(), config, NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion);
            flush();
            update();
        } catch (const std::exception& error) {
            agent_.reset(now_ms(), Reason::reloaded);
            update();
            if (!bridge_.enabled()) std::cerr << "Profile reload failed: " << error.what() << '\n';
        }
    }

    void inhibit(Hold hold, bool enabled) {
        if (enabled) holds_ |= hold;
        else holds_ &= ~hold;
        pause_item_.title = holds_ & manual ? @"Resume monitoring" : @"Pause monitoring";
        agent_.pause(now_ms(), holds_ != 0);
        bridge_.event(now_ms(), holds_ ? Link::hold : fd_ < 0 ? Link::lost : Link::resumed);
        flush();
        if (!holds_) reconcile();
        update();
    }

    void flush() {
        sensor_.flush();
        if (fd_ != -1 && tcflush(fd_, TCIFLUSH) != 0) detach();
    }

    void update() {
        agent_.tick(now_ms());
        const auto state = agent_.presence().state();
        if (!bridge_.enabled() && state != previous_) {
            previous_ = state;
            std::cout << name(state) << ' ' << name(agent_.presence().reason()) << std::endl;
        }
        if (!timer_) return;
        const auto deadline = agent_.deadline();
        auto next = DISPATCH_TIME_FOREVER;
        if (deadline) {
            const auto now = now_ms();
            next = dispatch_time(DISPATCH_TIME_NOW, static_cast<int64_t>(*deadline > now ?
                *deadline - now : 0) * NSEC_PER_MSEC);
        }
        dispatch_source_set_timer(timer_, next, DISPATCH_TIME_FOREVER, 0);
    }

    void detach() {
        sensor_.disconnect(now_ms());
        bridge_.event(now_ms(), Link::lost);
        fd_ = -1;
        if (registry_id_) retired_id_ = registry_id_;
        registry_id_ = 0;
        if (serial_) {
            dispatch_source_cancel(serial_);
            serial_ = nullptr;
        }
    }

    void reconcile() {
        if (closing_ || holds_ || fd_ != -1 || canceling_) return;
        const auto device = matching_device(port_, !bridge_.enabled());
        if (!device || device->registry_id == retired_id_) return;
        const auto fd = open_serial(device->path.c_str());
        if (fd < 0) {
            if (!bridge_.enabled()) std::cerr << "Selected USB sensor unavailable or already open.\n";
            return;
        }
        serial_ = dispatch_source_create(DISPATCH_SOURCE_TYPE_READ, static_cast<uintptr_t>(fd), 0,
                                         dispatch_get_main_queue());
        if (!serial_) { close(fd); return; }
        fd_ = fd;
        registry_id_ = device->registry_id;
        const auto generation = sensor_.connect(now_ms(), device->path);
        bridge_.event(now_ms(), Link::attached);
        canceling_ = true;
        dispatch_source_set_cancel_handler(serial_, ^{
            close(fd);
            canceling_ = false;
            if (retry_after_close_) {
                retry_after_close_ = false;
                reconcile();
            }
        });
        dispatch_source_set_event_handler(serial_, ^{
            if (fd_ != fd) return;
            std::array<std::uint8_t, 256> bytes{};
            const auto result = read_serial(fd, bytes);
            if (result.status == ReadStatus::removed) {
                detach();
            } else if (!holds_ && sensor_.begin_batch(generation, now_ms())) {
                for (std::size_t i = 0; i < result.bytes; ++i) {
                    if (const auto sample = sensor_.decode(generation, bytes[i])) {
                        const auto time = now_ms();
                        agent_.observe(time, *sample);
                        bridge_.frame(time, agent_, *sample);
                    }
                }
            }
            update();
        });
        dispatch_activate(serial_);
        if (!bridge_.enabled()) std::cout << "Sensor attached\n";
    }

    static void arrival(void* opaque, io_iterator_t iterator) {
        auto& host = *static_cast<MacHost*>(opaque);
        while (const auto device = IOIteratorNext(iterator)) IOObjectRelease(device);
        if (host.canceling_ && host.fd_ == -1) host.retry_after_close_ = true;
        host.reconcile();
        host.update();
    }

    static void removal(void* opaque, io_iterator_t iterator) {
        auto& host = *static_cast<MacHost*>(opaque);
        while (const auto device = IOIteratorNext(iterator)) {
            std::uint64_t identity = 0;
            if (host.fd_ != -1 && IORegistryEntryGetRegistryEntryID(device, &identity) == KERN_SUCCESS &&
                identity == host.registry_id_) {
                host.detach();
                host.retry_after_close_ = true;
            }
            IOObjectRelease(device);
        }
        host.update();
    }

    std::string port_;
    std::string profile_;
    MacDisplay display_;
    NativePresenceActions power_;
    PresenceActions actions_;
    MacCameraProbe camera_;
    DisplayFleet agent_;
    SensorSession<DisplayFleet> sensor_;
    DesktopBridge& bridge_;
    int instance_lock_ = -1;
    int fd_ = -1;
    std::uint64_t registry_id_ = 0;
    std::uint64_t retired_id_ = 0;
    unsigned holds_ = 0;
    bool closing_ = false;
    bool canceling_ = false;
    bool retry_after_close_ = false;
    State previous_ = State::unknown;
    std::array<dispatch_source_t, 2> quit_signals_{};
    dispatch_source_t timer_ = nullptr;
    dispatch_source_t serial_ = nullptr;
    IONotificationPortRef notifications_ = nullptr;
    io_iterator_t arrivals_ = IO_OBJECT_NULL;
    io_iterator_t removals_ = IO_OBJECT_NULL;
    PresSenseCommands* commands_ = nil;
    NSStatusItem* item_ = nil;
    NSMenuItem* pause_item_ = nil;
    NSMutableArray* tokens_ = nil;
};

} // namespace

int monitors() {
    @autoreleasepool {
        [NSApplication sharedApplication];
        for (NSScreen* screen in NSScreen.screens) {
            auto* uuid = display_uuid(display_id(screen));
            if (uuid) {
                const auto blocked = CGDisplayIsInMirrorSet(display_id(screen)) ||
                    screen.maximumExtendedDynamicRangeColorComponentValue > 1.0;
                std::cout << uuid.UTF8String << "  " << screen.localizedName.UTF8String
                          << (blocked ? "  mirrored or EDR" : "  SDR candidate") << '\n';
            }
        }
    }
    return 0;
}

int live(const char* port, const char* config, const char* display, const char* group_path, pressense::DesktopBridge& bridge) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyAccessory];
        MacHost host(port, config, display, group_path, bind_wake_route(read_config(config), port), bridge);
        host.start();
        bridge.on_control([&host](char command) {
            auto* target = &host;
            dispatch_async(dispatch_get_main_queue(), ^{ target->desktop_control(command); });
        });
        bridge.on_stop([] {
            dispatch_async(dispatch_get_main_queue(), ^{
                [NSApp stop:nil];
                [NSApp postEvent:[NSEvent otherEventWithType:NSEventTypeApplicationDefined
                    location:NSZeroPoint modifierFlags:0 timestamp:0 windowNumber:0 context:nil
                    subtype:0 data1:0 data2:0] atStart:NO];
            });
        });
        [NSApp run];
        bridge.on_control({});
        bridge.on_stop({});
    }
    return 0;
}

int record_serial(const char* port) {
    const std::string target(port);
    if (!target.starts_with("/dev/cu.usbmodem"))
        throw std::runtime_error("Choose an explicit USB modem callout from the radar device list.");
    const RecordingDescriptor lease{acquire_instance_lock()};
    return record_posix([&] {
        const auto device = matching_device(target, false);
        return device ? open_serial(device->path.c_str()) : -1;
    });
}

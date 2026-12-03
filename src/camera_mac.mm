#include "camera_mac.hpp"

#import <AVFoundation/AVFoundation.h>
#import <CoreVideo/CoreVideo.h>
#import <Vision/Vision.h>
#import <CommonCrypto/CommonDigest.h>

#include <array>
#include <iostream>
#include <cstring>
#include <mach-o/dyld.h>
#include <utility>

using pressense::CameraResult;

namespace {

NSArray<AVCaptureDevice*>* video_devices() {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    return [AVCaptureDevice devicesWithMediaType:AVMediaTypeVideo];
#pragma clang diagnostic pop
}

std::string token(AVCaptureDevice* camera) {
    NSData* input = [camera.uniqueID dataUsingEncoding:NSUTF8StringEncoding];
    std::array<unsigned char, CC_SHA256_DIGEST_LENGTH> digest{};
    if (!input || input.length > 4096) return {};
    CC_SHA256(input.bytes, static_cast<CC_LONG>(input.length), digest.data());
    constexpr std::string_view hex = "0123456789abcdef";
    std::string result;
    for (const auto value : digest) {
        result += hex[value >> 4];
        result += hex[value & 15];
    }
    return result;
}

CameraResult camera_error(NSError* error) {
    if (error && [error.domain isEqualToString:AVFoundationErrorDomain]) {
        if (error.code == AVErrorDeviceInUseByAnotherApplication) return CameraResult::busy;
        if (error.code == AVErrorApplicationIsNotAuthorizedToUseDevice) return CameraResult::denied;
    }
    return CameraResult::unavailable;
}

bool usable_light(CVPixelBufferRef frame) {
    if (CVPixelBufferGetPlaneCount(frame) != 2 || CVPixelBufferGetWidth(frame) > 640 ||
        CVPixelBufferGetHeight(frame) > 480) return false;
    if (CVPixelBufferLockBaseAddress(frame, kCVPixelBufferLock_ReadOnly) != kCVReturnSuccess) return false;
    const auto* pixels = static_cast<const unsigned char*>(CVPixelBufferGetBaseAddressOfPlane(frame, 0));
    const auto stride = CVPixelBufferGetBytesPerRowOfPlane(frame, 0);
    const auto width = CVPixelBufferGetWidthOfPlane(frame, 0);
    const auto height = CVPixelBufferGetHeightOfPlane(frame, 0);
    unsigned sum = 0;
    unsigned highlights = 0;
    if (pixels && width >= 16 && height >= 16) {
        for (std::size_t y = 1; y <= 8; ++y) {
            for (std::size_t x = 1; x <= 8; ++x) {
                const auto sample = pixels[(y * height / 9) * stride + x * width / 9];
                sum += sample;
                highlights += sample >= 55;
            }
        }
    }
    CVPixelBufferUnlockBaseAddress(frame, kCVPixelBufferLock_ReadOnly);
    return sum >= 64 * 32 && highlights >= 6;
}
CameraResult vision_person(CVPixelBufferRef frame, double confidence) {
    VNDetectHumanRectanglesRequest* request = [[VNDetectHumanRectanglesRequest alloc] init];
    request.upperBodyOnly = YES;
    VNImageRequestHandler* handler = [[VNImageRequestHandler alloc] initWithCVPixelBuffer:frame options:@{}];
    if (![handler performRequests:@[request] error:nullptr]) return CameraResult::unavailable;
    for (VNHumanObservation* match in request.results) {
        if (match.confidence >= confidence) return CameraResult::person;
    }
    return request.results.count ? CameraResult::uncertain : CameraResult::clear;
}

}

@interface PresSenseBurst : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate> {
@public
    dispatch_semaphore_t ready;
    double confidence;
    CameraResult result;
@private
    unsigned samples;
    unsigned usable;
    bool ambiguous;
    bool finished;
}
- (void)finish:(CameraResult)outcome;
@end

@implementation PresSenseBurst
- (void)finish:(CameraResult)outcome {
    if (finished) return;
    finished = true;
    result = outcome;
    dispatch_semaphore_signal(ready);
}

- (void)captureOutput:(AVCaptureOutput*)output didOutputSampleBuffer:(CMSampleBufferRef)sample
       fromConnection:(AVCaptureConnection*)connection {
    (void)output;
    (void)connection;
    if (finished || ++samples == 1) return;
    @autoreleasepool {
        CVPixelBufferRef frame = CMSampleBufferGetImageBuffer(sample);
        if (frame && usable_light(frame)) {
            ++usable;
            const auto verdict = vision_person(frame, confidence);
            if (verdict == CameraResult::person || verdict == CameraResult::unavailable) {
                [self finish:verdict == CameraResult::person ? verdict : CameraResult::uncertain];
                return;
            }
            ambiguous = ambiguous || verdict == CameraResult::uncertain;
        }
        if (usable >= 2 && !ambiguous) [self finish:CameraResult::clear];
        else if (samples >= 4) [self finish:usable ? CameraResult::uncertain : CameraResult::dark];
    }
}
@end

namespace pressense {
struct MacCameraProbe::State {
    NSTask* child = nil;
    std::optional<CameraResult> result;
    std::function<void()> ready;
    bool canceled = false;
};

MacCameraProbe::MacCameraProbe() : state_(std::make_shared<State>()) {}
MacCameraProbe::~MacCameraProbe() { cancel(); }
void MacCameraProbe::on_ready(std::function<void()> callback) { state_->ready = std::move(callback); }

bool MacCameraProbe::start(std::string_view device, unsigned sensitivity) {
    if (state_->child) return false;
    char path[4096];
    uint32_t length = sizeof(path);
    if (_NSGetExecutablePath(path, &length) != 0) return false;
    NSString* executable = [[NSFileManager defaultManager] stringWithFileSystemRepresentation:path length:strlen(path)];
    NSString* identifier = [[NSString alloc] initWithBytes:device.data() length:device.size()
                                                    encoding:NSUTF8StringEncoding];
    if (!executable || !identifier) return false;
    NSTask* task = [[NSTask alloc] init];
    task.executableURL = [NSURL fileURLWithPath:executable];
    task.arguments = @[@"camera-snapshot", identifier, [NSString stringWithFormat:@"%u", sensitivity]];
    task.standardInput = NSFileHandle.fileHandleWithNullDevice;
    task.standardOutput = NSFileHandle.fileHandleWithNullDevice;
    task.standardError = NSFileHandle.fileHandleWithNullDevice;
    std::weak_ptr<State> weak = state_;
    task.terminationHandler = ^(NSTask* ended) {
        dispatch_async(dispatch_get_main_queue(), ^{
            const auto state = weak.lock();
            if (!state || state->child != ended) return;
            state->child = nil;
            if (state->canceled) return;
            state->result = ended.terminationReason == NSTaskTerminationReasonExit
                ? camera_result_from_exit(ended.terminationStatus) : CameraResult::unavailable;
            if (state->ready) state->ready();
        });
    };
    state_->result.reset();
    state_->canceled = false;
    if (![task launchAndReturnError:nullptr]) return false;
    state_->child = task;
    return true;
}

std::optional<CameraResult> MacCameraProbe::take_result() { return std::exchange(state_->result, std::nullopt); }

void MacCameraProbe::cancel() {
    state_->result.reset();
    state_->canceled = true;
    if (state_->child.running) [state_->child terminate];
}

int camera_list() {
    @autoreleasepool {
        for (AVCaptureDevice* device in video_devices()) {
            const auto id = token(device);
            if (id.empty()) continue;
            std::string label(device.localizedName.UTF8String ? device.localizedName.UTF8String : "Camera");
            for (auto& c : label) if (static_cast<unsigned char>(c) < 32) c = ' ';
            std::cout << id << '\t' << label << '\n';
        }
    }
    return 0;
}

int camera_permission() {
    @autoreleasepool {
        const auto status = [AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo];
        if (status == AVAuthorizationStatusAuthorized) return 0;
        if (status != AVAuthorizationStatusNotDetermined) return 1;
        auto consent = dispatch_semaphore_create(0);
        __block BOOL granted = NO;
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL allowed) {
            granted = allowed;
            dispatch_semaphore_signal(consent);
        }];
        return dispatch_semaphore_wait(consent, dispatch_time(DISPATCH_TIME_NOW, 45 * NSEC_PER_SEC)) == 0 &&
               granted ? 0 : 1;
    }
}

CameraResult camera_test(std::string_view device, unsigned sensitivity) {
    @autoreleasepool {
        MacCameraProbe probe;
        if (!probe.start(device, sensitivity)) return CameraResult::unavailable;
        CameraResult result = CameraResult::timeout;
        probe.on_ready([&] {
            result = probe.take_result().value_or(CameraResult::unavailable);
            CFRunLoopStop(CFRunLoopGetMain());
        });
        const auto loop = CFRunLoopGetMain();
        auto deadline = CFRunLoopTimerCreateWithHandler(kCFAllocatorDefault, CFAbsoluteTimeGetCurrent() + 1.8,
                                                        0, 0, 0, ^(CFRunLoopTimerRef timer) {
            (void)timer;
            CFRunLoopStop(loop);
        });
        if (!deadline) return CameraResult::unavailable;
        CFRunLoopAddTimer(loop, deadline, kCFRunLoopDefaultMode);
        CFRunLoopRun();
        CFRunLoopTimerInvalidate(deadline);
        CFRelease(deadline);
        return result;
    }
}

CameraResult camera_snapshot(std::string_view identifier, unsigned sensitivity) {
    @autoreleasepool {
        if ([AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeVideo] != AVAuthorizationStatusAuthorized)
            return CameraResult::denied;
        AVCaptureDevice* selected = nil;
        for (AVCaptureDevice* device in video_devices()) {
            if (token(device) == identifier) { selected = device; break; }
        }
        if (!selected) return CameraResult::missing;
        if (selected.inUseByAnotherApplication) return CameraResult::busy;
        NSError* error = nil;
        AVCaptureDeviceInput* input = [AVCaptureDeviceInput deviceInputWithDevice:selected error:&error];
        if (!input) return camera_error(error);
        AVCaptureSession* session = [[AVCaptureSession alloc] init];
        if ([session canSetSessionPreset:AVCaptureSessionPreset640x480])
            session.sessionPreset = AVCaptureSessionPreset640x480;
        else if ([session canSetSessionPreset:AVCaptureSessionPresetLow])
            session.sessionPreset = AVCaptureSessionPresetLow;
        else return CameraResult::unavailable;
        if (![session canAddInput:input]) return CameraResult::unavailable;
        [session addInput:input];

        AVCaptureVideoDataOutput* output = [[AVCaptureVideoDataOutput alloc] init];
        output.videoSettings = @{(__bridge NSString*)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarFullRange)};
        output.alwaysDiscardsLateVideoFrames = YES;
        if (![session canAddOutput:output]) return CameraResult::unavailable;
        [session addOutput:output];
        PresSenseBurst* burst = [[PresSenseBurst alloc] init];
        burst->ready = dispatch_semaphore_create(0);
        burst->confidence = 0.85 - sensitivity * 0.0065;
        auto queue = dispatch_queue_create("local.pressense.camera", DISPATCH_QUEUE_SERIAL);
        [output setSampleBufferDelegate:burst queue:queue];
        auto center = NSNotificationCenter.defaultCenter;
        auto observer = [center addObserverForName:AVCaptureSessionRuntimeErrorNotification object:session
                                             queue:nil usingBlock:^(NSNotification* note) {
            auto outcome = camera_error(note.userInfo[AVCaptureSessionErrorKey]);
            dispatch_async(queue, ^{ [burst finish:outcome]; });
        }];
        [session startRunning];
        const bool received = dispatch_semaphore_wait(burst->ready, dispatch_time(DISPATCH_TIME_NOW, 1150 * NSEC_PER_MSEC)) == 0;
        const auto result = received ? burst->result : CameraResult::timeout;
        [center removeObserver:observer];
        [output setSampleBufferDelegate:nil queue:nullptr];
        [session stopRunning];
        return result;
    }
}
}

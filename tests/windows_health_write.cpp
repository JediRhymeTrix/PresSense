// Standalone, no devices. c++ -std=c++20 -Isrc tests/windows_health_write.cpp -o health-test
// On Windows also build the regular pressense target for the SDK declarations.
#include "calibrated_health.hpp"
#include <cstdlib>
#include <iostream>

#define CHECK(expr) do { if (!(expr)) { std::cerr << "line " << __LINE__ << ": " #expr "\n"; std::abort(); } } while (false)

// Win32 doubles. No COM open, purge, line control, blocking wait or read API is available.
#define CALLBACK
using DWORD = std::uint32_t;
using HANDLE = void*;
using PTP_CALLBACK_INSTANCE = void*;
using TP_WAIT_RESULT = DWORD;
struct OVERLAPPED { HANDLE hEvent; };
struct COMMTIMEOUTS {
    DWORD ReadIntervalTimeout, ReadTotalTimeoutMultiplier, ReadTotalTimeoutConstant;
    DWORD WriteTotalTimeoutMultiplier, WriteTotalTimeoutConstant;
};
struct Wait;
using PTP_WAIT = Wait*;
using Callback = void (*)(void*, void*, Wait*, DWORD);
struct Wait { Callback run; void* context; };
constexpr bool TRUE = true, FALSE = false;
constexpr DWORD ERROR_IO_PENDING = 997, WAIT_OBJECT_0 = 0, WAIT_TIMEOUT = 258;

namespace {
int port, event_token;
struct Driver {
    std::uint64_t now = 10, submit_delay{}, completion_delay{}, setup_delay{};
    COMMTIMEOUTS timeouts{7, 11, 13, 0, 0};
    int gets{}, sets{}, fail_get{};
    bool fail_set{}, fail_restore{}, wrong_timeout{}, wrong_read{};
    int mutate_set{}, mutate_restore{};
    bool no_event{}, no_wait{}, immediate{}, ready{}, error{}, cancel_lost{};
    DWORD result = 14, last_error = ERROR_IO_PENDING;
    int writes{}, cancels{}, events{}, waits{};
    const char* bytes{};
    OVERLAPPED* op{};
    Wait* deferred{};
} driver;

std::uint64_t GetTickCount64() { return driver.now; }
bool GetCommTimeouts(HANDLE h, COMMTIMEOUTS* value) {
    CHECK(h == &port);
    if (++driver.gets == driver.fail_get) return false;
    *value = driver.timeouts;
    if (driver.gets == 2 && driver.wrong_timeout) value->WriteTotalTimeoutConstant = 0;
    if (driver.gets == 2 && driver.wrong_read) value->ReadIntervalTimeout = 0;
    return true;
}
bool SetCommTimeouts(HANDLE h, COMMTIMEOUTS* value) {
    CHECK(h == &port && ++driver.sets <= 2);
    CHECK(value->ReadIntervalTimeout == 7 && value->ReadTotalTimeoutMultiplier == 11 &&
          value->ReadTotalTimeoutConstant == 13);
    driver.now += driver.setup_delay;
    driver.timeouts = *value;
    const bool restoring = driver.sets == 2;
    if (restoring) CHECK(!value->WriteTotalTimeoutMultiplier && !value->WriteTotalTimeoutConstant);
    // Model actual driver state changes, not just a bad copy on readback.
    switch (restoring ? driver.mutate_restore : driver.mutate_set) {
    case 1: ++driver.timeouts.ReadIntervalTimeout; break;
    case 2: ++driver.timeouts.ReadTotalTimeoutMultiplier; break;
    case 3: ++driver.timeouts.ReadTotalTimeoutConstant; break;
    case 4: ++driver.timeouts.WriteTotalTimeoutMultiplier; break;
    case 5: ++driver.timeouts.WriteTotalTimeoutConstant; break;
    }
    return restoring ? !driver.fail_restore : !driver.fail_set;
}
HANDLE CreateEventW(void*, bool manual, bool initial, void*) {
    CHECK(manual && !initial);
    if (driver.no_event) return nullptr;
    ++driver.events;
    return &event_token;
}
void CloseHandle(HANDLE h) { CHECK(h == &event_token); --driver.events; }
Wait* CreateThreadpoolWait(Callback callback, void* context, void*) {
    if (driver.no_wait) return nullptr;
    ++driver.waits;
    return new Wait{callback, context};
}
void CloseThreadpoolWait(Wait* wait) { delete wait; --driver.waits; }
void SetThreadpoolWait(Wait* wait, HANDLE event, void*) {
    CHECK(driver.cancels == 1 && event == &event_token && !driver.deferred);
    driver.deferred = wait;
}
bool WriteFile(HANDLE h, const void* data, DWORD size, DWORD* used, OVERLAPPED* op) {
    CHECK(h == &port && size == 14 && !used && op->hEvent == &event_token);
    CHECK(driver.gets == 2 && driver.sets == 1 && driver.timeouts.WriteTotalTimeoutConstant == 100 &&
          driver.timeouts.WriteTotalTimeoutMultiplier == 0);
    driver.now += driver.submit_delay;
    ++driver.writes;
    driver.bytes = static_cast<const char*>(data);
    driver.op = op;
    return driver.immediate;
}
DWORD GetLastError() { return driver.last_error; }
DWORD WaitForSingleObject(HANDLE event, DWORD delay) {
    CHECK(event == &event_token && !delay);
    return driver.ready ? WAIT_OBJECT_0 : WAIT_TIMEOUT;
}
bool GetOverlappedResult(HANDLE h, OVERLAPPED* op, DWORD* count, bool block) {
    CHECK(h == &port && op == driver.op && !block && (driver.ready || driver.immediate));
    driver.now += driver.completion_delay;
    *count = driver.result;
    return !driver.error;
}
bool CancelIoEx(HANDLE h, OVERLAPPED* op) {
    CHECK(h == &port && op && op == driver.op);
    ++driver.cancels;
    return !driver.cancel_lost;
}
} // namespace

#include "windows_health_write.hpp"

using Write = pressense::WindowsHealthWrite;
using Probe = pressense::calibrated::RadarHealthProbe;
static Probe::Request inquiry() {
    Probe proof({"COM7", "COM7", "esp32s3", "0.2.0", 1}, "01abcdef", 10);
    auto packet = proof.take_request(10);
    CHECK(packet && !proof.take_request(11));
    return *packet;
}
static void reset() {
    CHECK(!driver.events && !driver.waits && !driver.deferred);
    driver = {};
}
static void finish_cancel() {
    CHECK(driver.cancels == 1 && driver.deferred && driver.op->hEvent == &event_token);
    CHECK(std::string_view(driver.bytes, 14) == "PSH? 01abcdef\n");
    auto* wait = driver.deferred;
    driver.deferred = nullptr;
    wait->run(nullptr, wait->context, wait, 0);
    reset();
}

int main() {
    {
        Write idle(&port);
        idle.service(0);
        CHECK(!idle.signal() && idle.limit(999, 0) == 999 && !driver.writes);
    }
    CHECK(!driver.gets && !driver.sets);
    for (int i = 0; i < 7; ++i) {
        reset();
        Write write(&port);
        if (i == 0) driver.fail_get = 1;
        if (i == 1) driver.fail_set = true;
        if (i == 2) driver.fail_get = 2;
        if (i == 3) driver.wrong_timeout = true;
        if (i == 4) driver.wrong_read = true;
        if (i == 5) driver.timeouts.WriteTotalTimeoutMultiplier = 1;
        if (i == 6) driver.setup_delay = 151;
        CHECK(!write.begin(inquiry(), 10) && !driver.writes && !write.signal());
        CHECK(write.trusted());
        if (i >= 1 && i <= 4) {
            CHECK(driver.sets == 2 && !driver.timeouts.WriteTotalTimeoutConstant);
            CHECK(driver.gets == (i == 1 ? 2 : 3));
        }
    }
    for (int field = 1; field <= 5; ++field) {
        reset();
        Write write(&port);
        driver.mutate_set = field;
        CHECK(!write.begin(inquiry(), 10) && write.trusted());
        CHECK(driver.sets == 2 && driver.gets == 3 && !driver.writes);
        const auto& original = driver.timeouts;
        CHECK(original.ReadIntervalTimeout == 7 && original.ReadTotalTimeoutMultiplier == 11 &&
              original.ReadTotalTimeoutConstant == 13 && !original.WriteTotalTimeoutMultiplier &&
              !original.WriteTotalTimeoutConstant);
    }
    for (int fault = 0; fault <= 6; ++fault) {
        reset();
        Write write(&port);
        driver.mutate_set = 1;
        driver.fail_restore = fault == 0;
        if (fault == 6) driver.fail_get = 3;
        else driver.mutate_restore = fault;
        CHECK(!write.begin(inquiry(), 10) && !write.trusted());
        CHECK(!write.begin(inquiry(), 11) && !driver.writes && driver.sets == 2);
        write.invalidate();
        CHECK(!write.trusted() && !write.take_failure() && !write.signal());
    }
    for (const auto delay : {249u, 250u, 251u}) {
        reset();
        Write write(&port);
        driver.immediate = true;
        driver.submit_delay = delay;
        CHECK(write.begin(inquiry(), 10) == (delay < 250));
        CHECK(!write.take_failure() && !write.signal() && !driver.cancels);
        CHECK(write.trusted() && driver.writes == 1); // false can follow a full, late write
    }
    for (bool immediate : {false, true}) {
        reset();
        Write write(&port);
        driver.immediate = immediate;
        driver.completion_delay = 250;
        CHECK(write.begin(inquiry(), 10) == !immediate);
        driver.ready = true;
        write.service(10); // stale loop timestamp cannot hide a late full result
        CHECK(write.take_failure() == !immediate && !write.signal());
    }
    reset();
    {
        Write write(&port);
        driver.submit_delay = 250;
        CHECK(!write.begin(inquiry(), 10) && !write.signal() && !write.take_failure());
        finish_cancel();
    }
    for (int i = 0; i < 6; ++i) {
        reset();
        Write write(&port);
        auto packet = inquiry();
        if (i == 0) packet[5] = 'A';
        if (i == 1) packet[13] = '!';
        if (i == 2) driver.no_event = true;
        if (i == 3) driver.no_wait = true;
        if (i == 4) driver.last_error = 5;
        if (i == 5) { driver.immediate = true; driver.result = 13; }
        CHECK(!write.begin(packet, 10) && !write.begin(inquiry(), 11));
        CHECK(!write.signal() && !write.take_failure() && driver.writes == (i >= 4 ? 1 : 0));
    }
    for (int i = 0; i < 5; ++i) {
        reset();
        Write write(&port);
        driver.immediate = i == 0;
        CHECK(write.begin(inquiry(), 10) && !write.begin(inquiry(), 11));
        if (i != 0) {
            CHECK(write.signal() == &event_token && write.limit(300, 10) == 250);
            CHECK(write.limit(1, 11) == 1 && write.limit(999, 259) == 1);
            driver.ready = true;
            driver.error = i == 2;
            if (i == 3) driver.result = 0;
            write.service(i == 4 ? 260 : 259);
        }
        CHECK(write.take_failure() == (i >= 2) && !write.take_failure());
        CHECK(!write.signal() && driver.writes == 1 && driver.cancels == 0);
    }
    for (int i = 0; i < 4; ++i) {
        reset();
        {
            Write write(&port);
            auto bytes = inquiry();
            CHECK(write.begin(bytes, 10));
            bytes.fill('X');
            write.service(259);
            CHECK(write.signal() && !driver.cancels);
            driver.cancel_lost = i == 1;
            if (i < 2) {
                CHECK(write.limit(999, 260) == 0);
                write.service(i == 0 ? 260 : 261);
            } else if (i == 2) write.invalidate(); // pause/purge
            if (i != 3) CHECK(!write.signal() && write.take_failure() && !write.take_failure());
        } // disconnect with pending write, including a lost cancel race
        Write next(&port);
        CHECK(!next.begin(inquiry(), 300) && driver.writes == 1);
        finish_cancel(); // storage must outlive the initiating Serial
    }
    Write fresh(&port);
    driver.immediate = true;
    driver.now = 500;
    CHECK(fresh.begin(inquiry(), 500) && !fresh.take_failure());
    reset();
    std::cout << "Windows inquiry state and lifetime checks passed (fake Win32).\n";
}

#pragma once
#include <charconv>
#include <mutex>

namespace {
using namespace pressense;

struct LabWire {
    std::string mode;
    std::uint64_t changed_at = 0;

    std::string current() {
        const auto value = lab::get("radar", "sit");
        if (value != mode) {
            mode = value;
            changed_at = lab::millis();
            lab::log("radar " + mode);
        }
        const auto elapsed = lab::millis() - changed_at;
        if (value == "auto") {
            constexpr std::array poses{"sit", "lean", "away", "return"};
            return poses[(elapsed / 10000) % poses.size()];
        }
        if (value == "reconnect") return elapsed < 2000 ? "unplugged" : "sit";
        if (value == "interrupted") return elapsed < 600 ? "stale" : "sit";
        return value;
    }

    bool available() {
        const auto pose = current();
        const auto usb = lab::get("usb", "ready");
        return pose != "unplugged" && (usb == "ready" || usb == "changed" || usb == "multiple" || usb == "manual"
            || usb == "wrongchip" || usb == "wrongsize");
    }
    bool replacement() const { return lab::get("usb", "ready") == "changed"; }
};

LabWire wire;

std::string port_path(const char* port) {
    if (std::string_view(port) != "COM42") throw std::runtime_error("Selected USB bridge unavailable");
    return port;
}

class Serial {
    Handle timer_{CreateWaitableTimerW(nullptr, FALSE, nullptr)};
    const bool replacement_ = wire.replacement();
    std::string reply_;
    bool pending_ = false;
    bool asked_ = false;
    bool proved_frame_ = false;
    std::uint64_t next_frame_ = 0;
    std::vector<std::uint8_t> bytes_;
    std::mt19937 noise_{std::random_device{}()};

    unsigned frame_period() const {
        const auto period = lab::get("frame_ms", "100");
        unsigned ms = 100;
        const auto result = std::from_chars(period.data(), period.data() + period.size(), ms);
        return result.ec == std::errc{} && result.ptr == period.data() + period.size()
            ? std::clamp(ms, 25u, 2000u) : 100u;
    }

    void engineering(const std::string& mode) {
        // The bundled continuity fixture supplies framing, range and trailer.
        bytes_ = {0xf4,0xf3,0xf2,0xf1,0x23,0,1,0xaa,3,0x8c,0,0x3f,0x98,0,
            0x2d,0x96,0,8,8,2,4,0x3f,0x0a,7,0x14,4,7,1,0,1,0x2d,0x0e,5,7,7,8,6,3,1,0x55,0,0xf8,0xf7,0xf6,0xf5};
        const bool absent = mode == "away";
        const bool leaning = mode == "lean";
        const bool moving = mode == "return";
        const unsigned gate = leaning ? 1u : moving ? 3u : 2u;
        const auto energy = [&](int base) {
            return static_cast<std::uint8_t>(std::clamp(base + std::uniform_int_distribution<int>(-3,3)(noise_),0,100));
        };
        for (unsigned i = 0; i < 18; ++i) bytes_[19+i] = energy(3);
        if (absent) {
            std::fill(bytes_.begin()+8, bytes_.begin()+17, std::uint8_t{0});
        } else {
            bytes_[19+gate] = energy(moving ? 89 : leaning ? 66 : 54);
            bytes_[28+gate] = energy(moving ? 45 : leaning ? 54 : 72);
            bytes_[11] = bytes_[19+gate];
            bytes_[14] = bytes_[28+gate];
            bytes_[9] = bytes_[12] = bytes_[15] = static_cast<std::uint8_t>(gate * 68);
        }
        if (mode == "invalid") bytes_[21] = 245;
        else proved_frame_ = true;
    }

public:
    explicit Serial(const std::string&) {
        if (!timer_.value) system_error("creating station timer");
        if (!wire.available()) throw std::runtime_error("USB bridge not available");
        lab::log("COM42 connected");
    }

    ~Serial() { lab::log("COM42 closed"); }

    void purge() {
        if (pending_) CancelWaitableTimer(timer_.value);
        pending_ = false;
        next_frame_ = 0;
        reply_.clear();
    }

    bool begin_health_request(std::span<const char,14> packet, Millis) {
        if (asked_ || std::string_view(packet.data(),5) != "PSH? " || packet[13] != '\n') return false;
        asked_ = true;
        const auto firmware = lab::get("firmware","ready");
        const auto mode = wire.current();
        lab::log("COM42 identity inquiry");
        if (firmware == "silent" || firmware == "blank" || firmware == "foreign" || firmware == "missing") return true;
        const auto version = firmware == "old" ? "0.2.0-alpha.12" : firmware == "newer" ? "0.2.0-alpha.14" : "0.2.0-alpha.13";
        const bool waiting = firmware == "waiting" || mode == "absent" || mode == "stale" || mode == "basic" || mode == "invalid";
        const bool c3 = firmware == "wrong-board" || lab::get("usb","ready") == "wrongchip";
        reply_ = "PSH1 " + (firmware == "invalid" ? std::string("xxxxxxxx") : std::string(packet.data()+5,8))
            + (c3 ? " esp32c3 " : " esp32s3 ") + version + (waiting ? " waiting\n" : " ready\n");
        return true;
    }

    bool health_transport_trusted() const { return true; }
    bool take_health_write_failure() const { return false; }
    void service_health_write() const {}
    HANDLE health_signal() const { return nullptr; }
    DWORD health_wait(DWORD other) const { return other; }
    HANDLE signal() const { return timer_.value; }
    bool pending() const { return pending_; }

    std::optional<std::span<const std::uint8_t>> begin() {
        LARGE_INTEGER due{};
        const auto now = lab::millis();
        const auto period = reply_.empty() ? frame_period() : 15u;
        if (next_frame_ == 0 || next_frame_ + period <= now) next_frame_ = now;
        next_frame_ += period;
        due.QuadPart = -10000LL * static_cast<LONGLONG>(next_frame_ - now);
        if (!SetWaitableTimer(timer_.value, &due, 0, nullptr, nullptr, FALSE))
            system_error("scheduling station report");
        pending_ = true;
        return std::nullopt;
    }

    std::span<const std::uint8_t> finish() {
        pending_ = false;
        if (!wire.available() || wire.replacement() != replacement_) throw std::runtime_error("USB bridge disconnected");
        const auto mode = wire.current();
        const auto fw = lab::get("firmware","ready");
        bytes_.clear();
        if (!reply_.empty()) {
            bytes_.assign(reply_.begin(), reply_.end());
            reply_.clear();
        } else if (fw == "waiting" || fw == "blank" || fw == "foreign" || fw == "missing" || fw == "silent" || fw == "invalid") {
            return {};
        } else if (mode == "basic") {
            bytes_ = {0xf4,0xf3,0xf2,0xf1,0x0d,0,2,0xaa,0,0,0,0,0,0,0,0,0,0x55,0,0xf8,0xf7,0xf6,0xf5};
        } else if (mode == "sit" || mode == "lean" || mode == "away" || mode == "return" || mode == "invalid"
                   || (mode == "preview-timeout" && !proved_frame_)) {
            engineering(mode);
        }
        return bytes_;
    }
};
}


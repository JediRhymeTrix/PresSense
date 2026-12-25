#include "calibrated_native.hpp"
#include "calibrated_health.hpp"
#include "calibrated_profile.hpp"
#include "calibrated_dispatch.hpp"
#include "calibrated_controller.hpp"

#include <string>

#include <cstdlib>
#include <iostream>

using namespace pressense::calibrated;
using Dataset = std::array<std::vector<Row>, classes>;

#define CHECK(expression) do { \
    if (!(expression)) { std::cerr << __LINE__ << ": " #expression "\n"; std::exit(1); } \
} while (false)

static Energies features(std::uint8_t a, std::uint8_t b) {
    Energies x{};
    x[1] = a;
    x[12] = b;
    return x;
}

static Dataset examples() {
    Dataset data;
    constexpr std::array<std::uint8_t, classes> motion{30, 12, 2, 82};
    constexpr std::array<std::uint8_t, classes> still{68, 37, 2, 30};
    for (std::size_t pose = 0; pose < classes; ++pose) {
        for (std::size_t i = 0; i < 16; ++i) {
            auto x = features(static_cast<std::uint8_t>(motion[pose] + i % 3),
                              static_cast<std::uint8_t>(still[pose] + i % 3));
            if (i == 15) x[1] = 100; // a single artifact shouldn't widen the robust band
            data[pose].push_back({8000 * pose + 400 * i, pose * 16 + i, 42, x});
        }
    }
    return data;
}

static Fit fitted(const Dataset& data) {
    return fit(Windows{data[0], data[1], data[2], data[3]});
}

static void fit_and_match() {
    auto data = examples();
    auto result = fitted(data);
    CHECK(result.model && result.model->valid());
    const auto& model = *result.model;
    CHECK(model.states[index(Pose::sit)].bands[1].upper < 34);
    CHECK(model.states[index(Pose::sit)].bands[0].weight == 0);
    CHECK(result.pair_separated[index(Pose::sit)][index(Pose::lean)]);
    CHECK(classify(model, features(31, 69), Phase::occupied).pose == Pose::sit);
    CHECK(classify(model, features(13, 38), Phase::occupied).pose == Pose::lean);
    CHECK(classify(model, features(3, 3), Phase::occupied).pose == Pose::away);
    CHECK(!classify(model, features(83, 31), Phase::occupied).pose);
    CHECK(classify(model, features(83, 31), Phase::away).pose == Pose::returning);
    CHECK(!classify(model, features(95, 5), Phase::away).pose);
    CHECK(!classify(model, features(101, 5), Phase::away).pose);
    data[1][0].energies[7] = 101;
    CHECK(fitted(data).error == FitError::invalid_energy);
    data = examples();
    data[2][1].time = data[2][0].time;
    CHECK(fitted(data).model); // distinct sequence at the same millisecond
    data[2][1].sequence = data[2][0].sequence;
    CHECK(fitted(data).error == FitError::frame_order);
    data = examples();
    data[2][1].epoch += 1;
    CHECK(fitted(data).error == FitError::source_epoch);
    data = examples();
    data[2][1].time = 900;
    CHECK(fitted(data).error == FitError::frame_order);
    data = examples();
    data[1].resize(8);
    CHECK(fitted(data).error == FitError::support);
    data = examples();
    for (auto& row : data[0]) row.time /= 4;
    CHECK(fitted(data).error == FitError::support);
    data = examples();
    data[2].back().time += 2'000;
    CHECK(fitted(data).error == FitError::support);
    data = examples();
    for (auto& stage : data) for (auto& row : stage) row.energies = features(1, 1);
    CHECK(fitted(data).error == FitError::no_signal);
}

static void ambiguity_and_tuning() {
    auto d = examples();
    for (std::size_t i = 0; i < d[0].size(); ++i) d[1][i].energies = d[0][i].energies;
    auto answer = fitted(d);
    CHECK(answer.model && !answer.pair_separated[index(Pose::sit)][index(Pose::lean)]);
    auto model = *answer.model;
    auto match = classify(model, features(31, 69), Phase::occupied);
    CHECK(!match.pose && match.overlap);
    CHECK(match.ranked_count == 3 && match.ranked[0].pose == Pose::sit && match.ranked[1].pose == Pose::lean);
    CHECK(match.ranked[0].within_band && match.ranked[1].within_band);
    const auto far = classify(model, features(95, 5), Phase::away);
    CHECK(!far.pose && !far.overlap && far.ranked_count == 4 && !far.ranked[0].within_band);
    model = *fitted(examples()).model;
    model.states[index(Pose::lean)].tolerance = 1;
    CHECK(!classify(model, features(15, 41), Phase::occupied).pose);
    model.states[index(Pose::lean)].tolerance = 8;
    CHECK(classify(model, features(15, 41), Phase::occupied).pose == Pose::lean);
    model.version = schema_version + 1;
    CHECK(!classify(model, features(31, 69), Phase::occupied).pose);
    model.version = schema_version;
    model.states[index(Pose::sit)].bands[1].weight = 100;
    CHECK(!model.valid());
}

static void transition_order_and_freshness() {
    Evaluator model(*fitted(examples()).model, 42, Timing{500, 100, 100, 300});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    const auto lean = features(13, 38);
    const auto incoming = features(83, 31);
    CHECK(model.observe({0, 0, 42, away}).phase == Phase::unobserved);
    CHECK(model.observe({100, 100, 42, away}).transition == Transition::none);
    CHECK(model.observe({200, 200, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({300, 300, 42, sit}).stable == Pose::sit);
    CHECK(model.observe({400, 400, 42, lean}).pending == Pose::lean);
    CHECK(model.observe({500, 500, 42, lean}).stable == Pose::lean);
    CHECK(model.observe({600, 600, 42, away}).remaining_ms == 500);
    CHECK(model.observe({850, 850, 42, away}).remaining_ms == 250);
    CHECK(model.tick(1100).transition == Transition::none);
    CHECK(model.observe({1100, 1100, 42, away}).transition == Transition::enter_away);
    CHECK(model.observe({1150, 1150, 42, incoming}).pending == Pose::returning);
    CHECK(model.observe({1150, 1150, 42, incoming}).transition == Transition::none);
    CHECK(model.observe({1200, 1200, 42, incoming}).remaining_ms == 100);
    CHECK(model.observe({1300, 1300, 42, incoming}).transition == Transition::confirm_return);
    CHECK(model.observe({1350, 1350, 42, incoming}).transition == Transition::none);
    CHECK(model.observe({1450, 1450, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({1550, 1550, 42, sit}).stable == Pose::sit);
    CHECK(model.observe({1600, 1600, 42, away}).pending == Pose::away);
    CHECK(model.observe({1700, 1700, 42, features(96, 5)}).pending == std::nullopt);
    CHECK(model.observe({1800, 1800, 42, away}).remaining_ms == 500);
    CHECK(model.observe({2300, 2300, 42, away}).phase == Phase::unobserved);
    CHECK(model.observe({2400, 2400, 42, away}).transition == Transition::none);
    CHECK(model.tick(3000).phase == Phase::unobserved);
    CHECK(!model.observe({2800, 2800, 42, sit}).pending); // older than the current session clock
    CHECK(model.observe({3000, 3000, 42, sit}).pending == Pose::sit);
}

static void separation_and_zero_delay_require_more_than_one_sample() {
    auto data = examples();
    auto model = *fitted(data).model;
    Evaluator state(model, 42, Timing{0, 0, 0, 100});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    CHECK(state.observe({0, 0, 42, sit}).phase == Phase::unobserved);
    CHECK(state.observe({1, 1, 42, sit}).phase == Phase::occupied);
    CHECK(state.observe({2, 2, 42, away}).transition == Transition::none);
    CHECK(state.tick(3).transition == Transition::none);
    CHECK(state.observe({3, 3, 42, away}).transition == Transition::enter_away);
    CHECK(state.observe({4, 4, 42, sit}).pending == Pose::returning);
    CHECK(state.observe({5, 5, 42, sit}).transition == Transition::confirm_return);
    state.reset(42);
    CHECK(state.observe({6, 6, 42, away}).phase == Phase::unobserved);
}

static void source_epochs_stale_boundary_and_batched_frames() {
    const auto fit_result = fitted(examples());
    const auto sit = features(31, 69);
    const auto away = features(3, 3);
    for (Time extra : {99u, 100u, 101u}) {
        Evaluator by_tick(*fit_result.model, 42, Timing{90, 0, 0, 100});
        CHECK(by_tick.observe({1000, 1, 42, sit}).pending == Pose::sit);
        CHECK(by_tick.observe({1001, 2, 42, sit}).stable == Pose::sit);
        CHECK(by_tick.observe({1002, 3, 42, away}).pending == Pose::away);
        CHECK((by_tick.tick(1002 + extra).phase == Phase::occupied) == (extra < 100));
        CHECK(by_tick.observe({1002 + extra, 4, 42, away}).transition ==
            (extra < 100 ? Transition::enter_away : Transition::none));

        Evaluator by_frame(*fit_result.model, 42, Timing{90, 0, 0, 100});
        CHECK(by_frame.observe({1000, 1, 42, sit}).pending == Pose::sit);
        CHECK(by_frame.observe({1001, 2, 42, sit}).stable == Pose::sit);
        CHECK(by_frame.observe({1002, 3, 42, away}).pending == Pose::away);
        CHECK(by_frame.observe({1002 + extra, 4, 42, away}).transition ==
            (extra < 100 ? Transition::enter_away : Transition::none));
    }
    Evaluator model(*fit_result.model, 42, Timing{0, 0, 0, 100});
    CHECK(model.observe({0, 1, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({0, 2, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({1, 3, 42, sit}).stable == Pose::sit);
    CHECK(model.observe({2, 4, 42, away}).pending == Pose::away);
    CHECK(model.observe({2, 5, 42, away}).transition == Transition::none);
    CHECK(model.observe({3, 5, 42, away}).transition == Transition::none);
    CHECK(model.observe({4, 6, 42, away}).pending == Pose::away);
    CHECK(model.observe({5, 7, 43, away}).phase == Phase::occupied);
    CHECK(!model.observe({6, 8, 43, sit}).pending);
    model.reset(43);
    CHECK(!model.observe({0, 1, 42, sit}).pending); // stale queued row before expected epoch's first frame
    CHECK(model.observe({0, 1, 43, sit}).pending == Pose::sit);
    model.reset(43); // same epoch does not erase duplicate protection
    CHECK(!model.observe({0, 1, 43, sit}).pending);
    CHECK(model.observe({1, 2, 43, sit}).pending == Pose::sit);
}

static void training_windows_and_bounded_return() {
    auto dataset = examples();
    for (auto& row : dataset[index(Pose::lean)]) {
        row.sequence += 80;
        row.time += 48'000;
    }
    CHECK(fitted(dataset).model); // Lean was redone after Return.
    dataset = examples();
    dataset[2][0].sequence = dataset[1].back().sequence;
    CHECK(fitted(dataset).error == FitError::window_overlap);
    dataset = examples();
    for (auto& row : dataset[2]) row.time -= 4'000;
    CHECK(fitted(dataset).error == FitError::window_overlap);

    const auto result = fitted(examples());
    Evaluator model(*result.model, 42, Timing{0, 0, 0, 100, 25});
    const auto away = features(3, 3);
    const auto sit = features(31, 69);
    const auto incoming = features(83, 31);
    CHECK(model.observe({0, 1, 42, sit}).pending == Pose::sit);
    CHECK(model.observe({1, 2, 42, sit}).phase == Phase::occupied);
    CHECK(model.observe({2, 3, 42, away}).pending == Pose::away);
    CHECK(model.observe({3, 4, 42, away}).transition == Transition::enter_away);
    CHECK(model.observe({4, 5, 42, incoming}).pending == Pose::returning);
    CHECK(model.observe({5, 6, 42, incoming}).transition == Transition::confirm_return);
    CHECK(model.tick(29).stable == Pose::returning);
    const auto expired = model.tick(30);
    CHECK(!expired.stable && expired.phase == Phase::occupied && expired.transition == Transition::none);
    CHECK(model.observe({31, 7, 42, incoming}).transition == Transition::none);
}

static std::string native_hex(std::span<const std::uint8_t> bytes) {
    constexpr std::string_view digits = "0123456789abcdef";
    std::string text;
    for (const auto byte : bytes) {
        text += digits[byte >> 4];
        text += digits[byte & 15];
    }
    return text;
}

static void native_profile_and_transport() {
    const auto model = fitted(examples()).model.value();
    const auto bytes = encode(model).value();
    const auto wire = std::span(bytes);
    std::array<std::string, classes + 1> text;
    text[0] = native_hex(wire.first(model_header_bytes));
    NativeModelFields fields{};
    CHECK(parse_native_model(fields).status == NativeModelStatus::absent);
    fields[0] = text[0];
    CHECK(parse_native_model(fields).status == NativeModelStatus::invalid);
    for (std::size_t i = 0; i < classes; ++i) {
        text[i + 1] = native_hex(wire.subspan(model_header_bytes + i * model_pose_bytes, model_pose_bytes));
        fields[i + 1] = text[i + 1];
    }
    const auto candidate = parse_native_model(fields);
    CHECK(candidate.status == NativeModelStatus::decoded && encode(candidate.model.value()) == bytes);
    auto corrupt = fields;
    corrupt[0] = "0200dc00";
    CHECK(parse_native_model(corrupt).status == NativeModelStatus::invalid);
    corrupt[0] = "0100DC00";
    CHECK(parse_native_model(corrupt).status == NativeModelStatus::invalid);
    corrupt = fields;
    corrupt[4] = fields[4]->substr(1);
    CHECK(!parse_native_model(corrupt).model);

    const Timing timing{100, 60, 25, 250, 125};
    CHECK(!NativeRadarEvaluation::for_verified_transport(model, timing, 0));
    auto adapted = NativeRadarEvaluation::for_verified_transport(model, timing, 42).value();
    auto direct = Evaluator(model, 42, timing);
    const auto both = [&](Time time, std::uint64_t sequence, std::uint64_t epoch, Energies energy) {
        pressense::Sample sample;
        std::copy_n(energy.begin(), pressense::gate_count, sample.motion.begin());
        std::copy_n(energy.begin() + pressense::gate_count, pressense::gate_count, sample.still.begin());
        const auto a = adapted.observe({time, sequence, epoch}, sample);
        const auto d = direct.observe({time, sequence, epoch, energy});
        CHECK(a.phase == d.phase && a.transition == d.transition && a.stable == d.stable &&
              a.match.pose == d.match.pose && a.pending == d.pending && a.remaining_ms == d.remaining_ms);
        return a;
    };
    const auto sit = features(31, 69);
    const auto away = features(3, 3);
    CHECK(both(10, 1, 42, sit).pending == Pose::sit);
    CHECK(both(10, 2, 42, sit).transition == Transition::none);
    CHECK(both(35, 3, 42, sit).phase == Phase::occupied);
    CHECK(both(50, 4, 42, away).pending == Pose::away);
    CHECK(!both(130, 4, 42, away).pending); // duplicate cannot sustain hold
    CHECK(!both(135, 5, 41, away).pending); // prior epoch cannot arm hold
    CHECK(both(140, 5, 42, away).pending == Pose::away);
    CHECK(adapted.tick(239).transition == Transition::none);
    direct.tick(239);
    CHECK(both(240, 6, 42, away).transition == Transition::enter_away);
    CHECK(adapted.tick(490).phase == Phase::unobserved); // exactly stale

    adapted.unbind_transport();
    CHECK(!adapted.rebind_verified_transport(42));
    CHECK(adapted.observe({500, 7, 42}, {}).phase == Phase::unobserved);
    CHECK(adapted.rebind_verified_transport(43));
    direct.reset(43);
    CHECK(!both(500, 7, 42, sit).pending);
    CHECK(both(500, 1, 43, sit).pending == Pose::sit);
}

static std::array<std::uint8_t, 43> health_radar() {
    std::array<std::uint8_t, 43> wire{0xf4, 0xf3, 0xf2, 0xf1, 33, 0, 1, 0xaa};
    wire[37] = 0x55;
    wire[39] = 0xf8; wire[40] = 0xf7; wire[41] = 0xf6; wire[42] = 0xf5;
    return wire;
}

static void native_health_and_radar_proof() {
    const HealthRoute route{"COM9", "COM9", "esp32s3", "1.2", 12};
    const auto feed = [](RadarHealthProbe& probe, const auto& bytes, Time now, std::uint64_t epoch = 12) {
        for (const auto b : bytes) probe.observe(epoch, now, static_cast<std::uint8_t>(b));
    };
    const auto valid = health_radar();
    RadarHealthProbe proof(route, "a1b2c3d4", 10);
    const auto command = proof.take_request(10).value();
    CHECK(std::string_view(command.data(), command.size()) == "PSH? a1b2c3d4\n");
    CHECK(!proof.take_request(10));
    feed(proof, valid, 10); // A pre-reply frame does not count.
    feed(proof, std::string_view("PSH1 00000000 esp32s3 1.2 ready\n"), 11);
    feed(proof, std::string_view("PSH1 a1b2c3d4 esp32s3 1.2 ready\n"), 11, 11);
    CHECK(proof.status() == HealthProof::awaiting_reply);
    // Even a complete, matching ASCII line inside an engineering envelope is
    // ignored, regardless of the splits used by the transport.
    const std::string_view reply = "PSH1 a1b2c3d4 esp32s3 1.2 ready\n";
    std::array<std::uint8_t, 45> false_binary{0xf4, 0xf3, 0xf2, 0xf1, 35, 0};
    std::copy(reply.begin(), reply.end(), false_binary.begin() + 6);
    const auto false_bytes = std::span(false_binary);
    feed(proof, false_bytes.first(14), 12);
    feed(proof, false_bytes.subspan(14), 13);
    CHECK(proof.status() == HealthProof::awaiting_reply);
    feed(proof, reply.substr(0, 12), 14);
    feed(proof, reply.substr(12), 15);
    CHECK(proof.status() == HealthProof::awaiting_report);
    auto wrong = valid;
    wrong.back() = 0;
    feed(proof, wrong, 15);
    CHECK(proof.status() == HealthProof::awaiting_report);
    feed(proof, std::span(valid).first(18), 16);
    CHECK(proof.status() == HealthProof::awaiting_report);
    feed(proof, std::span(valid).subspan(18), 16);
    CHECK(proof.status() == HealthProof::attested);

    for (const auto& [line, result] : std::array{
        std::pair{std::string_view("PSH1 a1b2c3d4 esp32c3 1.2 ready\n"), HealthProof::board_mismatch},
        std::pair{std::string_view("PSH1 a1b2c3d4 esp32s3 2.1 ready\n"), HealthProof::firmware_mismatch},
        std::pair{std::string_view("PSH1 a1b2c3d4 esp32s3 1.2 waiting\n"), HealthProof::radar_waiting},
    }) {
        RadarHealthProbe declined(route, "a1b2c3d4", 0);
        CHECK(declined.take_request(0));
        feed(declined, line, 1);
        feed(declined, valid, 2);
        CHECK(declined.status() == result);
    }

    RadarHealthProbe no_query(route, "a1b2c3d4", 0);
    feed(no_query, reply, 10); // Unsolicited proof cannot bind.
    feed(no_query, valid, 10);
    CHECK(no_query.status() == HealthProof::awaiting_reply);
    no_query.tick(RadarHealthProbe::timeout_ms);
    CHECK(!no_query.take_request(RadarHealthProbe::timeout_ms));
    CHECK(no_query.status() == HealthProof::timeout);
    pressense::RadarParser legacy;
    std::size_t reports = 0;
    for (const auto b : valid) if (legacy.push(b)) ++reports;
    CHECK(reports == 1); // The diagnostic is not a prerequisite for legacy telemetry.

    RadarHealthProbe old_firmware(route, "a1b2c3d4", 0);
    CHECK(old_firmware.take_request(0));
    feed(old_firmware, valid, 10);
    old_firmware.tick(RadarHealthProbe::timeout_ms);
    CHECK(old_firmware.status() == HealthProof::timeout);
    RadarHealthProbe late_frame(route, "a1b2c3d4", 0);
    CHECK(late_frame.take_request(0));
    feed(late_frame, reply, 10);
    feed(late_frame, valid, RadarHealthProbe::timeout_ms);
    CHECK(late_frame.status() == HealthProof::timeout);
    RadarHealthProbe auto_route({"auto", "auto", "esp32s3", "1.2", 12}, "a1b2c3d4", 0);
    RadarHealthProbe wrong_port({"COM9", "COM10", "esp32s3", "1.2", 12}, "a1b2c3d4", 0);
    CHECK(!auto_route.take_request(0) && !wrong_port.take_request(0));
    CHECK(auto_route.status() == HealthProof::unsupported_route);
}

static void native_approved_attach_gate() {
    const auto model = fitted(examples()).model.value();
    const auto bytes = encode(model).value();
    const auto wire = std::span(bytes);
    ModelFieldValues fields{};
    ApprovalFields approval{};
    const Timing timing{1000, 80, 250, 900, 1500};
    const auto legacy = read_profile_approval(fields, approval, timing);
    CHECK(legacy.status == ProfileStatus::absent);
    fields[0] = native_hex(wire.first(model_header_bytes));
    for (std::size_t i = 0; i < classes; ++i) {
        fields[i + 1] = native_hex(wire.subspan(model_header_bytes + i * model_pose_bytes, model_pose_bytes));
    }
    CHECK(read_profile_approval(fields, approval, timing).status == ProfileStatus::incomplete);
    approval = {"guided-holdout-v1", "COM9", "esp32s3", "1.2", "1000,80,900"};
    const auto valid = read_profile_approval(fields, approval, timing);
    CHECK(valid.candidate);
    approval[4] = "1000,81,900";
    CHECK(read_profile_approval(fields, approval, timing).status == ProfileStatus::timing_changed);
    approval[1] = "auto";
    CHECK(read_profile_approval(fields, approval, timing).status == ProfileStatus::incomplete);

    unsigned nonce_count = 0;
    unsigned requests = 0;
    const auto nonce = [&] {
        ++nonce_count;
        return std::optional{NativeLearnedAttach::Nonce{'a', '1', 'b', '2', 'c', '3', 'd', '4'}};
    };
    const auto writer = [&](std::span<const char, 14> request) {
        CHECK(std::string_view(request.data(), request.size()) == "PSH? a1b2c3d4\n");
        ++requests;
        return true;
    };
    NativeLearnedAttach attach;
    CHECK(!attach.attach(legacy, "COM9", 1, 0, nonce, writer));
    CHECK(!attach.attach(valid, "auto", 2, 0, nonce, writer));
    CHECK(nonce_count == 0 && requests == 0);
    CHECK(attach.attach(valid, "COM9", 3, 10, nonce, writer));
    CHECK(!attach.attach(valid, "COM9", 3, 10, nonce, writer));
    CHECK(!attach.attach(valid, "COM9", 1, 10, nonce, writer));
    CHECK(nonce_count == 1 && requests == 1 && attach.deadline() == 1510);
    const std::string_view waiting = "PSH1 a1b2c3d4 esp32s3 1.2 waiting\n";
    const auto wire_waiting = std::span(reinterpret_cast<const std::uint8_t*>(waiting.data()), waiting.size());
    attach.observe(2, 12, wire_waiting);
    CHECK(attach.deadline() == 1510);
    attach.observe(3, 12, wire_waiting);
    CHECK(!attach.deadline() && attach.status().find("waiting for radar data") != std::string_view::npos);
    attach.detach();
    CHECK(!attach.attach(valid, "COM9", 3, 13, nonce, writer));
    CHECK(requests == 1);
    CHECK(!attach.attach(valid, "COM9", 4, 13, nonce, [](auto) { return false; }));
    CHECK(!attach.deadline() && attach.status().find("could not be sent") != std::string_view::npos);
    CHECK(attach.attach(valid, "COM9", 5, 100, nonce, writer));
    attach.tick(1600);
    CHECK(!attach.deadline() && attach.status().find("timed out") != std::string_view::npos);
    CHECK(!attach.matches_verified_source(valid, "COM9", 5));
    CHECK(attach.attach(valid, "COM9", 6, 1700, nonce, writer));
    const std::string_view ready = "PSH1 a1b2c3d4 esp32s3 1.2 ready\n";
    const auto ready_wire = std::span(reinterpret_cast<const std::uint8_t*>(ready.data()), ready.size());
    attach.observe(6, 1701, ready_wire);
    CHECK(!attach.matches_verified_source(valid, "COM9", 6)); // no post-reply frame
    const auto live_wire = health_radar();
    attach.observe(6, 1702, live_wire);
    CHECK(attach.matches_verified_source(valid, "COM9", 6));
    auto other = valid;
    ++other.candidate->timing.away_ms;
    CHECK(attach.matches_verified_source(other, "COM9", 6)); // source identity, never approval
    other.candidate->firmware = "1.3";
    CHECK(!attach.matches_verified_source(other, "COM9", 6));
    CHECK(!attach.matches_verified_source(valid, "COM8", 6));
    CHECK(!attach.matches_verified_source(valid, "COM9", 7));
    // Exact adapter called by the Windows native feed path: same completed
    // COM handle retains source identity, but old policy frames stay rejected.
    LearnedController runtime(nullptr);
    using pressense::CameraSettings;
    using pressense::Sample;
    auto bind = [&](auto policy_epoch) {
        return runtime.bind_attested(*valid.candidate, policy_epoch, CameraSettings{}, true);
    };
    const auto active = bind_verified_windows_policy(attach, valid, "COM9", 6, 13, false, bind);
    CHECK(active == 13);
    unsigned dispatches = 0;
    const auto scope = [](auto) { return true; };
    const auto dispatch = [&](auto) { ++dispatches; return true; };
    Sample occupied{};
    occupied.motion[1] = 31;
    occupied.still[3] = 69;
    runtime.frame(*active, 1703, occupied, true, CameraSettings{}, scope, dispatch);
    runtime.frame(*active, 1953, occupied, true, CameraSettings{}, scope, dispatch);
    CHECK(runtime.mode() == LearnedController::Mode::active);
    runtime.invalidate();
    CHECK(!bind_verified_windows_policy(attach, valid, "COM9", 6, 13, false, bind));
    CHECK(!bind_verified_windows_policy(attach, valid, "COM9", 6, 14, true, bind));
    CHECK(!bind_verified_windows_policy(attach, valid, "COM9", 7, 14, false, bind));
    const auto resumed = bind_verified_windows_policy(attach, valid, "COM9", 6, 14, false, bind);
    CHECK(resumed == 14);
    runtime.frame(6, 2000, occupied, true, CameraSettings{}, scope, dispatch);
    runtime.frame(13, 2001, occupied, true, CameraSettings{}, scope, dispatch);
    CHECK(runtime.mode() == LearnedController::Mode::synchronizing);
    runtime.frame(*resumed, 2002, occupied, true, CameraSettings{}, scope, dispatch);
    runtime.frame(*resumed, 2252, occupied, true, CameraSettings{}, scope, dispatch);
    CHECK(runtime.mode() == LearnedController::Mode::active && dispatches == 0);
    runtime.invalidate();
    const auto unlocked = bind_verified_windows_policy(attach, valid, "COM9", 6, 15, false, bind);
    CHECK(unlocked == 15); // normal user unlock, no change to the physical handle
    runtime.frame(*resumed, 2253, occupied, true, CameraSettings{}, scope, dispatch);
    runtime.frame(*unlocked, 2254, occupied, true, CameraSettings{}, scope, dispatch);
    CHECK(runtime.mode() == LearnedController::Mode::synchronizing);
    runtime.frame(*unlocked, 2504, occupied, true, CameraSettings{}, scope, dispatch);
    CHECK(runtime.mode() == LearnedController::Mode::active && dispatches == 0);
    const auto actual_requests = requests;
    for (int pause_resume = 0; pause_resume < 50; ++pause_resume) {
        CHECK(attach.matches_verified_source(valid, "COM9", 6));
    }
    CHECK(requests == actual_requests);
    attach.detach();
    CHECK(!attach.matches_verified_source(valid, "COM9", 6));
}

static Observation pose_result(Phase phase, Pose label, Transition transition = Transition::none) {
    Observation result;
    result.phase = phase;
    result.stable = label;
    result.match.pose = label;
    result.transition = transition;
    return result;
}

static Observation tied(Phase phase, Pose a, Pose b) {
    Observation result;
    result.phase = phase;
    result.match.overlap = true;
    result.match.ranked_count = 2;
    result.match.ranked[0] = {a, 0, true};
    result.match.ranked[1] = {b, 1, true};
    return result;
}

static void learned_dispatch_handoff() {
    const Timing timing{30, 20, 5, 100, 125};
    LearnedHandoff gate(timing);
    const auto sit = pose_result(Phase::occupied, Pose::sit);
    const auto lean = pose_result(Phase::occupied, Pose::lean);
    const auto away = pose_result(Phase::away, Pose::away, Transition::enter_away);
    const auto returning = pose_result(Phase::return_confirmed, Pose::returning, Transition::confirm_return);
    CHECK(!gate.observe({0, 1, 7}, away, true, true, true).request); // no source proof
    CHECK(gate.bind_verified_epoch(7));
    CHECK(!gate.observe({1, 1, 7}, sit, false, true, true).synchronized); // legacy might own dark
    const auto sync = gate.observe({5, 2, 7}, lean, true, true, true);
    CHECK(sync.synchronized && sync.evidence.stable == Pose::lean && !sync.request);
    CHECK(!gate.observe({6, 3, 7}, tied(Phase::occupied, Pose::sit, Pose::lean), true, true, true).request);
    CHECK(!gate.observe({37, 4, 7}, tied(Phase::occupied, Pose::sit, Pose::lean), true, true, true).request);
    const auto leave = gate.observe({38, 5, 7}, away, true, true, true).request;
    CHECK(leave && leave->certainty == LearnedCertainty::settled_radar);
    CHECK(!gate.complete(*leave, LearnedVerdict::contradicts, 39)); // completed camera veto
    CHECK(!gate.observe({40, 6, 7}, away, true, true, true).request); // don't spam same episode
    CHECK(!gate.observe({41, 7, 7}, sit, true, true, true).request);
    const auto fresh_leave = gate.observe({45, 8, 7}, away, true, true, true).request;
    CHECK(fresh_leave && !gate.complete(*leave, LearnedVerdict::confirms, 45)); // stale ticket
    CHECK(gate.complete(*fresh_leave, LearnedVerdict::unavailable_or_inconclusive, 46) == LearnedDirection::away);
    const auto sleep = gate.reserve_dispatch(*fresh_leave, 46);
    CHECK(sleep && gate.acknowledge_dispatch(*sleep, true));
    const auto ambiguous_return = tied(Phase::away, Pose::returning, Pose::away);
    CHECK(!gate.observe({50, 9, 7}, ambiguous_return, false, true, false).request); // camera off
    CHECK(!gate.observe({71, 10, 7}, ambiguous_return, false, true, false).request);
    CHECK(!gate.observe({72, 11, 7}, ambiguous_return, false, true, true).request);
    const auto boundary = gate.observe({92, 12, 7}, ambiguous_return, false, true, true).request;
    CHECK(boundary && boundary->certainty == LearnedCertainty::camera_boundary);
    CHECK(!gate.complete(*boundary, LearnedVerdict::unavailable_or_inconclusive, 93)); // hold Away
    CHECK(!gate.observe({94, 13, 7}, ambiguous_return, false, true, true).request); // do not retry unchanged tie
    const auto confirmed = gate.observe({95, 14, 7}, returning, false, true, true).request; // independently settled, no opposite frame
    CHECK(confirmed && confirmed->certainty == LearnedCertainty::settled_radar);
    CHECK(!gate.observe({95, 14, 7}, returning, false, true, true).request); // duplicate clears
    CHECK(!gate.complete(*confirmed, LearnedVerdict::confirms, 95));
    CHECK(!gate.observe({95, 15, 6}, returning, false, true, true).request); // wrong owner
    gate.freeze();
    CHECK(!gate.bind_verified_epoch(7));
    CHECK(gate.bind_verified_epoch(8));
    CHECK(!gate.observe({96, 1, 8}, returning, false, true, true).request); // reattach while dark never wakes
    CHECK(gate.observe({97, 2, 8}, sit, true, true, true).synchronized);
    const auto stale = gate.observe({197, 3, 8}, away, true, true, true);
    CHECK(stale.frozen && !stale.request);

    LearnedHandoff boundary_gate(timing);
    CHECK(boundary_gate.bind_verified_epoch(1));
    CHECK(boundary_gate.observe({0, 1, 1}, sit, true, true, false).synchronized);
    const auto ambiguity = tied(Phase::occupied, Pose::lean, Pose::away);
    CHECK(!boundary_gate.observe({1, 2, 1}, ambiguity, true, true, false).request);
    const auto boundary_away = boundary_gate.observe({31, 3, 1}, ambiguity, true, true, false).request;
    CHECK(boundary_away && boundary_away->certainty == LearnedCertainty::camera_boundary);
    CHECK(boundary_gate.complete(*boundary_away, LearnedVerdict::confirms, 32) == LearnedDirection::away);
    const auto camera_sleep = boundary_gate.reserve_dispatch(*boundary_away, 32);
    CHECK(camera_sleep && boundary_gate.acknowledge_dispatch(*camera_sleep, true));
    CHECK(!boundary_gate.observe({33, 4, 1}, sit, false, true, false).request);
    const auto restored = boundary_gate.observe({53, 5, 1}, sit, false, true, false).request;
    CHECK(restored && boundary_gate.complete(*restored, LearnedVerdict::confirms, 53) == LearnedDirection::returning);

    LearnedHandoff inconclusive_away(timing);
    CHECK(inconclusive_away.bind_verified_epoch(1));
    CHECK(inconclusive_away.observe({0, 1, 1}, sit, true, true, false).synchronized);
    CHECK(!inconclusive_away.observe({1, 2, 1}, ambiguity, true, true, false).request);
    const auto tie = inconclusive_away.observe({31, 3, 1}, ambiguity, true, true, false).request;
    CHECK(tie && !inconclusive_away.complete(*tie, LearnedVerdict::unavailable_or_inconclusive, 32));
    CHECK(!inconclusive_away.observe({33, 4, 1}, ambiguity, true, true, false).request);
    const auto clear_away_hint = pose_result(Phase::occupied, Pose::away);
    CHECK(!inconclusive_away.observe({34, 5, 1}, clear_away_hint, true, true, false).request);
    CHECK(!inconclusive_away.observe({63, 6, 1}, clear_away_hint, true, true, false).request);
    const auto independently_away = inconclusive_away.observe({64, 7, 1}, clear_away_hint, true, true, false).request;
    CHECK(independently_away && independently_away->certainty == LearnedCertainty::settled_radar);
    CHECK(inconclusive_away.complete(*independently_away, LearnedVerdict::unavailable_or_inconclusive, 64)
          == LearnedDirection::away);

    LearnedHandoff backend(timing, 60);
    CHECK(backend.bind_verified_epoch(5));
    CHECK(backend.observe({0, 1, 5}, sit, true, true, true).synchronized);
    const auto candidate = backend.observe({5, 2, 5}, away, true, true, true).request;
    CHECK(candidate && backend.observe({6, 3, 5}, away, true, true, true).request == candidate);
    CHECK(backend.complete(*candidate, LearnedVerdict::confirms, 7) == LearnedDirection::away);
    CHECK(!backend.complete(*candidate, LearnedVerdict::confirms, 7)); // single camera verdict only
    const auto denied = backend.reserve_dispatch(*candidate, 7);
    CHECK(denied && !backend.reserve_dispatch(*candidate, 7));
    CHECK(backend.acknowledge_dispatch(*denied, false)); // selected backend denied
    CHECK(!backend.reserve_dispatch(*candidate, 8) && !backend.acknowledge_dispatch(*denied, true));
    CHECK(!backend.observe({8, 4, 5}, away, true, true, true).request);
    CHECK(!backend.observe({37, 5, 5}, away, true, true, true).request);
    const auto retry = backend.observe({38, 6, 5}, away, true, true, true).request;
    CHECK(retry && retry != candidate);
    CHECK(backend.complete(*retry, LearnedVerdict::confirms, 39) == LearnedDirection::away);
    const auto accepted = backend.reserve_dispatch(*retry, 39);
    CHECK(accepted && backend.acknowledge_dispatch(*accepted, true));
    const auto wake = backend.observe({50, 7, 5}, returning, false, true, true).request;
    CHECK(wake && backend.observe({109, 8, 5}, returning, false, true, true).request == wake);
    CHECK(!backend.complete(*wake, LearnedVerdict::confirms, 110)); // absolute camera window, still fresh radar
    CHECK(!backend.reserve_dispatch(*wake, 110));
    const auto at_deadline = backend.observe({110, 9, 5}, returning, false, true, true);
    CHECK(!at_deadline.request);
    const auto fallback_wake = backend.observe({111, 10, 5}, returning, false, true, true);
    CHECK(fallback_wake.radar_fallback && fallback_wake.request && fallback_wake.request != wake);
    CHECK(!backend.complete(*wake, LearnedVerdict::confirms, 111));
    CHECK(!backend.complete(*fallback_wake.request, LearnedVerdict::contradicts, 111));
    const auto wake_attempt = backend.reserve_dispatch(*fallback_wake.request, 170);
    CHECK(wake_attempt);
    // A synchronous real backend can accept after the admission deadline. A
    // concurrent stale callback must not reopen or expire this reservation.
    CHECK(!backend.reserve_dispatch(*fallback_wake.request, 171));
    CHECK(!backend.complete(*wake, LearnedVerdict::confirms, 172));
    CHECK(backend.acknowledge_dispatch(*wake_attempt, true));
    CHECK(!backend.acknowledge_dispatch(*wake_attempt, false));
    CHECK(!backend.observe({172, 11, 5}, returning, true, true, true).request);

    const auto second_away = backend.observe({173, 12, 5}, away, true, true, true).request;
    CHECK(second_away);
    CHECK(!backend.complete(*second_away, LearnedVerdict::confirms, 233));
    const auto fallback_away = backend.observe({234, 13, 5}, away, true, true, true);
    CHECK(fallback_away.radar_fallback && fallback_away.request && fallback_away.request != second_away);
    CHECK(!backend.reserve_dispatch(*fallback_away.request, 294)); // expires before admission
    CHECK(!backend.observe({295, 14, 5}, away, true, true, true).request);
    CHECK(!backend.observe({324, 15, 5}, away, true, true, true).request);
    const auto second_retry = backend.observe({325, 16, 5}, away, true, true, true);
    CHECK(second_retry.request && !second_retry.radar_fallback);
    CHECK(backend.complete(*second_retry.request, LearnedVerdict::confirms, 326) == LearnedDirection::away);
    const auto second_attempt = backend.reserve_dispatch(*second_retry.request, 326);
    CHECK(second_attempt);
    auto wrong = *second_attempt;
    ++wrong.ticket.epoch;
    CHECK(!backend.acknowledge_dispatch(wrong, true));
    CHECK(backend.acknowledge_dispatch(*second_attempt, false));
    CHECK(!backend.acknowledge_dispatch(*second_attempt, true));
    CHECK(!backend.observe({330, 17, 5}, away, true, true, true).request);
    const auto third_retry = backend.observe({360, 18, 5}, away, true, true, true).request;
    CHECK(third_retry && backend.complete(*third_retry, LearnedVerdict::confirms, 360) == LearnedDirection::away);
    const auto third_attempt = backend.reserve_dispatch(*third_retry, 360);
    CHECK(third_attempt);
    backend.freeze();
    CHECK(backend.bind_verified_epoch(6));
    CHECK(!backend.acknowledge_dispatch(*third_attempt, true));
}

static void learned_controller_end_to_end() {
    using namespace pressense;
    struct Camera : CameraProbe {
        VerifierCapabilities capabilities() const override {
            return {"fake", VerifierConsent::synthetic, true, true};
        }
        bool start(std::string_view, unsigned) override { ++starts; return true; }
        std::optional<CameraResult> take_result() override { return std::exchange(result, {}); }
        void cancel() override { ++cancels; result.reset(); }
        unsigned starts = 0, cancels = 0;
        std::optional<CameraResult> result;
    } camera;
    LearnedController controller(&camera);
    auto profile = ProfileApproval{*fitted(examples()).model, Timing{30,20,5,100,125}, "COM9", "esp32s3", "test"};
    const CameraSettings enabled{"fake", true, true, true};
    bool scoped = true, backend_accepts = true;
    std::vector<LearnedDirection> sent;
    auto scope = [&](LearnedDirection) { return scoped; };
    auto dispatch = [&](LearnedDirection step) { sent.push_back(step); return backend_accepts; };
    auto send = [&](std::uint64_t epoch, Time now, Energies energy, bool safe) {
        Sample sample{};
        std::copy_n(energy.begin(), gate_count, sample.motion.begin());
        std::copy_n(energy.begin() + gate_count, gate_count, sample.still.begin());
        controller.frame(epoch, now, sample, safe, enabled, scope, dispatch);
    };
    auto tick = [&](Time now) { controller.tick(now, enabled, scope, dispatch); };
    const auto sit = features(31,69), away = features(3,3), returned = features(83,31);
    send(2, 0, sit, true);
    CHECK(!controller.owns_policy() && !camera.starts);
    CHECK(controller.bind_attested(profile, 2, enabled));
    send(2, 1, sit, false); send(2, 6, sit, false);
    CHECK(!controller.owns_policy() && sent.empty());
    send(2, 7, sit, true);
    CHECK(controller.owns_policy() && controller.evidence().stable == Pose::sit);
    send(2, 10, away, false);
    CHECK(controller.evidence().pending == Pose::away && controller.evidence().remaining_ms == 30);
    tick(40);
    CHECK(!camera.starts && sent.empty()); // stale cached measurement cannot qualify
    send(2, 40, away, false); send(2, 41, away, false);
    CHECK(camera.starts == 1 && sent.empty());
    camera.result = CameraResult::clear;
    tick(42);
    CHECK(camera.cancels == 1 && sent == std::vector{LearnedDirection::away});
    send(1, 47, returned, false); // previous port owner
    send(2, 55, returned, false);
    tick(75);
    CHECK(camera.starts == 1 && sent.size() == 1);
    send(2, 75, returned, false);
    CHECK(camera.starts == 2 && sent.size() == 1);
    backend_accepts = false;
    camera.result = CameraResult::uncertain;
    tick(76); // clear radar falls back; chosen backend still denies
    CHECK(sent.size() == 2 && sent.back() == LearnedDirection::returning);
    backend_accepts = true;
    send(2, 77, returned, false); send(2, 96, returned, false);
    CHECK(camera.starts == 2);
    send(2, 97, returned, false);
    CHECK(camera.starts == 3);
    scoped = false;
    camera.result = CameraResult::person;
    tick(98); // topology/ownership revoked before policy call; discard pending worker
    CHECK(controller.mode() == LearnedController::Mode::frozen && sent.size() == 2);
    scoped = true;
    controller.release(false);
    CHECK(!controller.bind_attested(profile, 3, enabled));
    controller.release(true);
    CHECK(!controller.bind_attested(profile, 2, enabled));
    CHECK(controller.bind_attested(profile, 3, enabled));
    send(3, 100, sit, true); send(3, 105, sit, true);
    controller.invalidate();
    CHECK(controller.bind_attested(profile, 4, enabled, true));
    CHECK(controller.mode() == LearnedController::Mode::synchronizing && controller.owns_policy());
    send(3, 110, returned, true);
    CHECK(controller.mode() == LearnedController::Mode::synchronizing && sent.size() == 2);
    send(4, 112, sit, true); send(4, 117, sit, true);
    CHECK(controller.mode() == LearnedController::Mode::active && sent.size() == 2);
}
int main() {
    learned_controller_end_to_end();
    learned_dispatch_handoff();
    native_approved_attach_gate();
    native_health_and_radar_proof();
    native_profile_and_transport();
    fit_and_match();
    ambiguity_and_tuning();
    transition_order_and_freshness();
    separation_and_zero_delay_require_more_than_one_sample();
    source_epochs_stale_boundary_and_batched_frames();
    training_windows_and_bounded_return();
    std::cout << "calibrated presence synthetic fixtures passed\n";
}

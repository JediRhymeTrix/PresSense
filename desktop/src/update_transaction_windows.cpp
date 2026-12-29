#include "update_transaction_windows.hpp"
#include "update_first_host_windows.hpp"
#include "update_launcher_ingress_windows.hpp"
#include <algorithm>
#include <bcrypt.h>
#include <array>
#include <vector>
#include <type_traits>
#include <mutex>

namespace pressense::bootstrap {
namespace {
constexpr auto kNoFollow = FILE_FLAG_OPEN_REPARSE_POINT;
constexpr unsigned kSize = (5 * 32) + 8 + 2;
using Record = std::array<unsigned char, kSize>;
enum class Kind : unsigned char { awaiting = 1, committed = 2, reverted = 3 };
enum class State { clean, awaiting, committed, reverted, invalid };
enum class Seen { missing, exact, invalid };

// Windows file paths are derived only from the already held previous slot.
// No external path argument is accepted by any operation.
std::wstring file(const HeldInstallation& old, std::wstring_view leaf) {
    return old.bound_directory() + L"\\" + std::wstring(leaf);
}
bool plain(HANDLE handle, HANDLE anchor) {
    FILE_ID_INFO file_id{}, anchor_id{};
    FILE_ATTRIBUTE_TAG_INFO attrs{};
    FILE_STANDARD_INFO info{};
    return GetFileInformationByHandleEx(handle, FileIdInfo, &file_id, sizeof(file_id)) &&
        GetFileInformationByHandleEx(anchor, FileIdInfo, &anchor_id, sizeof(anchor_id)) &&
        file_id.VolumeSerialNumber == anchor_id.VolumeSerialNumber &&
        GetFileInformationByHandleEx(handle, FileAttributeTagInfo, &attrs, sizeof(attrs)) &&
        !(attrs.FileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) &&
        GetFileInformationByHandleEx(handle, FileStandardInfo, &info, sizeof(info)) &&
        !info.DeletePending && info.NumberOfLinks == 1;
}
std::wstring guid_path(HANDLE handle) {
    std::wstring value(32768, L'\0');
    const DWORD count = GetFinalPathNameByHandleW(handle, value.data(), static_cast<DWORD>(value.size()),
                                                 FILE_NAME_NORMALIZED | VOLUME_NAME_GUID);
    if (!count || count >= value.size()) return {};
    value.resize(count);
    return value;
}
bool exact_leaf(const HeldInstallation& old, HANDLE handle, std::wstring_view leaf_name) {
    if (!old.directory_unchanged() || !plain(handle, old.held_directory())) return false;
    auto expected = guid_path(old.held_directory());
    const auto observed = guid_path(handle);
    if (expected.empty() || observed.empty()) return false;
    expected.append(L"\\").append(leaf_name);
    return CompareStringOrdinal(expected.c_str(), -1, observed.c_str(), -1, TRUE) == CSTR_EQUAL;
}
bool same_device(const HeldInstallation& old, const HeldInstallation& next) {
    FILE_ID_INFO a{}, b{};
    return GetFileInformationByHandleEx(old.image(Role::desktop), FileIdInfo, &a, sizeof(a)) &&
        GetFileInformationByHandleEx(next.image(Role::desktop), FileIdInfo, &b, sizeof(b)) &&
        a.VolumeSerialNumber == b.VolumeSerialNumber &&
        !std::equal(std::begin(a.FileId.Identifier), std::end(a.FileId.Identifier), std::begin(b.FileId.Identifier));
}
std::wstring_view leaf(Kind kind) {
    if (kind == Kind::awaiting) return L".pressense-activation.awaiting";
    if (kind == Kind::committed) return L".pressense-activation.commit";
    return L".pressense-activation.revert";
}
Record encode(const Plan& plan, Kind kind) {
    Record data{};
    data[0] = 1; // schema
    data[1] = static_cast<unsigned char>(kind);
    unsigned i = 2;
    for (auto group : {&plan.installation, &plan.approved_release, &plan.previous_profile,
                       &plan.previous_slot, &plan.next_slot}) {
        for (unsigned char value : *group) data[i++] = value;
    }
    for (unsigned shift = 0; shift != 64; shift += 8)
        data[i++] = static_cast<unsigned char>(plan.consent_generation >> shift);
    return data;
}
bool nonzero(const Digest& d) {
    return std::any_of(d.begin(), d.end(), [](unsigned char ch) { return ch != 0; });
}
bool valid(const HeldInstallation& old, const HeldInstallation& next, const Plan& plan) {
    return plan.consent_generation && nonzero(plan.installation) && nonzero(plan.approved_release) &&
        nonzero(plan.previous_profile) && nonzero(plan.previous_slot) && nonzero(plan.next_slot) &&
        plan.previous_slot != plan.next_slot && old.unchanged() && next.unchanged() && same_device(old, next);
}
Handle lease(const HeldInstallation& old, bool create = true) {
    constexpr std::wstring_view name = L".pressense-activation-owner.lock";
    if (!old.directory_unchanged()) return {};
    auto path = file(old, name);
    Handle pin(CreateFileW(path.c_str(), GENERIC_READ | GENERIC_WRITE, 0, nullptr,
                           create ? OPEN_ALWAYS : OPEN_EXISTING, kNoFollow, nullptr));
    if (!pin || !exact_leaf(old, pin.value, name)) return {};
    return pin;
}
Seen read_record(const HeldInstallation& old, const Plan& plan, Kind kind) {
    if (!old.directory_unchanged()) return Seen::invalid;
    const auto name = leaf(kind);
    const auto path = file(old, name);
    Handle pin(CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr,
                           OPEN_EXISTING, kNoFollow, nullptr));
    if (!pin) return GetLastError() == ERROR_FILE_NOT_FOUND ? Seen::missing : Seen::invalid;
    if (!exact_leaf(old, pin.value, name)) return Seen::invalid;
    std::array<unsigned char, kSize + 1> contents{};
    DWORD n{};
    if (!ReadFile(pin.value, contents.data(), static_cast<DWORD>(contents.size()), &n, nullptr) ||
        n != kSize) return Seen::invalid;
    const auto expected = encode(plan, kind);
    return old.directory_unchanged() && std::equal(expected.begin(), expected.end(), contents.begin())
        ? Seen::exact : Seen::invalid;
}
bool create_record(const HeldInstallation& old, const Plan& plan, Kind kind) {
    if (!old.directory_unchanged()) return false;
    const auto name = leaf(kind);
    const auto path = file(old, name);
    {
        Handle out(CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW,
                               kNoFollow | FILE_FLAG_WRITE_THROUGH, nullptr));
        if (!out || !exact_leaf(old, out.value, name)) return false;
        const auto bytes = encode(plan, kind);
        DWORD n{};
        if (!WriteFile(out.value, bytes.data(), static_cast<DWORD>(bytes.size()), &n, nullptr) ||
            n != kSize || !FlushFileBuffers(out.value)) return false;
    }
    return read_record(old, plan, kind) == Seen::exact;
}
constexpr std::wstring_view kAdoption = L".pressense-activation.adoption";
constexpr std::size_t kSlotName = 64;
constexpr std::size_t kFixedIdentity = 24;
using Adoption = std::array<unsigned char, kSize + 2 + kSlotName + 10 * kFixedIdentity>;

bool safe_slot_name(std::wstring_view name) {
    constexpr std::wstring_view prefix = L".presense-update-pending-"; // Rust staged-slot prefix
    if (!name.starts_with(prefix) || name.size() > kSlotName) return false;
    name.remove_prefix(prefix.size());
    return !name.empty() && std::all_of(name.begin(), name.end(), [](wchar_t ch) {
            return (ch >= L'a' && ch <= L'z') || (ch >= L'A' && ch <= L'Z') ||
                (ch >= L'0' && ch <= L'9') || ch == L'-' || ch == L'_';
        });
}

bool same_parent(const HeldInstallation& old, const HeldInstallation& next) {
    const auto a = guid_path(old.held_directory());
    const auto b = guid_path(next.held_directory());
    if (a.empty() || b.empty()) return false;
    const auto ae = a.find_last_of(L'\\'), be = b.find_last_of(L'\\');
    return ae != a.npos && be != b.npos && a.substr(0, ae) == b.substr(0, be);
}

std::optional<Adoption> adoption(const HeldInstallation& old, const HeldInstallation& next, const Plan& plan) {
    const auto& path = next.bound_directory();
    const auto end = path.find_last_of(L'\\');
    if (end == path.npos || !same_parent(old, next)) return {};
    const auto name = std::wstring_view(path).substr(end + 1);
    if (!safe_slot_name(name)) return {};
    Adoption row{};
    auto prefix = encode(plan, Kind::awaiting);
    prefix[1] = 4; // separate write-once adoption record
    std::copy(prefix.begin(), prefix.end(), row.begin());
    row[kSize] = static_cast<unsigned char>(name.size());
    for (std::size_t i = 0; i < name.size(); ++i) row[kSize + 2 + i] = static_cast<unsigned char>(name[i]);
    auto write = row.begin() + kSize + 2 + kSlotName;
    auto append = [&write](HANDLE handle) {
        FILE_ID_INFO id{};
        if (!GetFileInformationByHandleEx(handle, FileIdInfo, &id, sizeof(id))) return false;
        for (unsigned shift = 0; shift != 64; shift += 8)
            *write++ = static_cast<unsigned char>(id.VolumeSerialNumber >> shift);
        for (auto value : id.FileId.Identifier) *write++ = value;
        return true;
    };
    for (const auto* slot : {&old, &next}) {
        if (!append(slot->held_directory())) return {};
        for (unsigned i = 0; i < static_cast<unsigned>(Role::count); ++i)
            if (!append(slot->image(static_cast<Role>(i)))) return {};
    }
    return row;
}

Handle open_adoption(const HeldInstallation& old) {
    const auto path = file(old, kAdoption);
    Handle input(CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, kNoFollow, nullptr));
    if (!input || !exact_leaf(old, input.value, kAdoption)) return {};
    return input;
}

std::optional<Adoption> read_adoption(const HeldInstallation& old, const Handle& input) {
    LARGE_INTEGER zero{};
    if (!input || !exact_leaf(old, input.value, kAdoption) ||
        !SetFilePointerEx(input.value, zero, nullptr, FILE_BEGIN)) return {};
    std::array<unsigned char, Adoption{}.size() + 1> bytes{};
    DWORD count{};
    if (!ReadFile(input.value, bytes.data(), static_cast<DWORD>(bytes.size()), &count, nullptr) ||
        count != Adoption{}.size() || !old.directory_unchanged()) return {};
    Adoption result{};
    std::copy_n(bytes.begin(), result.size(), result.begin());
    return result;
}

Handle adopt(const HeldInstallation& old, const HeldInstallation& next, const Plan& plan) {
    const auto expected = adoption(old, next, plan);
    if (!expected) return {};
    const auto path = file(old, kAdoption);
    {
        Handle output(CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW,
            kNoFollow | FILE_FLAG_WRITE_THROUGH, nullptr));
        if (!output || !exact_leaf(old, output.value, kAdoption)) return {};
        DWORD count{};
        if (!WriteFile(output.value, expected->data(), static_cast<DWORD>(expected->size()), &count, nullptr) ||
            count != expected->size() || !FlushFileBuffers(output.value)) return {};
    }
    auto held = open_adoption(old);
    if (!held || read_adoption(old, held) != expected) return {};
    return held;
}

State state(const HeldInstallation& old, const Plan& plan) {
    const auto awaiting = read_record(old, plan, Kind::awaiting);
    const auto committed = read_record(old, plan, Kind::committed);
    const auto reverted = read_record(old, plan, Kind::reverted);
    if (awaiting == Seen::invalid || committed == Seen::invalid || reverted == Seen::invalid) return State::invalid;
    if (awaiting == Seen::missing)
        return (committed == Seen::missing && reverted == Seen::missing) ? State::clean : State::invalid;
    if (committed == Seen::exact && reverted == Seen::exact) return State::invalid;
    if (committed == Seen::exact) return State::committed;
    if (reverted == Seen::exact) return State::reverted;
    return State::awaiting;
}

#ifdef PRESSENSE_PRESEND_INERT_FIXTURE
thread_local void (*leaf_probe)(void*) noexcept = nullptr;
thread_local unsigned marker_attempts = 0;
#endif
constexpr std::wstring_view kTerminalRotation = L".pressense-activation.terminal-rotation";
#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
thread_local void (*rotation_probe)(void*, unsigned) noexcept = nullptr;
#endif
constexpr std::wstring_view kTerminalBinding = L".pressense-activation.terminal-binding";
constexpr std::wstring_view kPresend = L".pressense-activation.presend";
constexpr std::array<unsigned char, 8> kPresendMagic{'P','S','R','E','S','0','0','1'};
using ReservationRow = std::array<unsigned char, 1120>;

std::optional<Digest> catalog(const Inventory& images) noexcept {
    constexpr char domain[] = "PS-MANAGED-CATALOG-v1";
    std::array<unsigned char, sizeof(domain) + sizeof(Inventory)> data{};
    std::copy(std::begin(domain), std::end(domain), data.begin());
    auto out = data.begin()+sizeof(domain);
    for (const auto& hash : images) out = std::copy(hash.begin(), hash.end(), out);
    BCRYPT_ALG_HANDLE sha{};
    if (BCryptOpenAlgorithmProvider(&sha, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0) return {};
    Digest digest{};
    const auto result = BCryptHash(sha, nullptr, 0, data.data(), static_cast<ULONG>(data.size()),
        digest.data(), static_cast<ULONG>(digest.size()));
    BCryptCloseAlgorithmProvider(sha, 0);
    return result < 0 ? std::nullopt : std::optional<Digest>{digest};
}

std::optional<ReservationRow> reservation(
    const HeldInstallation& old, const HeldInstallation& next, const Plan& plan,
    const EnrollmentScope& e, const InstallScope& s
) {
    if (!valid(old, next, plan) || !managed_install_scope_shape(s) || s.flavor != 1 ||
        !e.generation || !nonzero(e.build) || e.install != plan.installation ||
        e.slot != plan.previous_slot || e.profile != plan.previous_profile ||
        s.consent != plan.consent_generation || catalog(next.pinned_inventory()) != s.catalog) return {};
    const auto hold = adoption(old, next, plan);
    if (!hold) return {};
    ReservationRow row{};
    auto out = std::copy(kPresendMagic.begin(), kPresendMagic.end(), row.begin());
    out = std::copy(hold->begin(), hold->end(), out);
    auto append = [&out](const auto& group) {
        out = std::copy(group.begin(), group.end(), out);
    };
    const auto number = [&out](std::uint64_t n) {
        for (unsigned shift = 0; shift != 64; shift += 8)
            *out++ = static_cast<unsigned char>(n >> shift);
    };
    append(e.install); append(e.slot); append(e.build); append(e.profile); number(e.generation);
    append(s.catalog); append(s.artifact); append(s.source); append(s.tag);
    number(s.revision); number(s.consent); number(s.size); number(s.repository_id); number(s.release_id);
    number(s.original_cutoff); number(s.focus_epoch);
    *out++ = s.flavor;
    *out++ = s.channel;
    for (const auto* slot : {&old, &next})
        for (const auto& hash : slot->pinned_inventory()) append(hash);
    return row;
}

bool marker_missing(const HeldInstallation& old, std::wstring_view name) {
    if (!old.directory_unchanged()) return false;
    const auto path = file(old, name);
    Handle pin(CreateFileW(path.c_str(), FILE_READ_ATTRIBUTES, FILE_SHARE_READ, nullptr,
                           OPEN_EXISTING, kNoFollow, nullptr));
    return !pin && GetLastError() == ERROR_FILE_NOT_FOUND;
}

std::optional<ReservationRow> read_reservation(const HeldInstallation& old, HANDLE handle) {
    LARGE_INTEGER zero{};
    if (!exact_leaf(old, handle, kPresend) || !SetFilePointerEx(handle, zero, nullptr, FILE_BEGIN)) return {};
    std::array<unsigned char, ReservationRow{}.size()+1> bytes{};
    DWORD used{};
    if (!ReadFile(handle, bytes.data(), static_cast<DWORD>(bytes.size()), &used, nullptr) ||
        used != ReservationRow{}.size() || !exact_leaf(old, handle, kPresend)) return {};
    ReservationRow result{};
    std::copy_n(bytes.begin(), result.size(), result.begin());
    return result;
}

bool forget_unsent(const HeldInstallation& old, HANDLE held, const ReservationRow& expected) {
    if (read_reservation(old, held) != expected) return false;
    // Mark only the exact exclusive journal handle delete-pending. The caller
    // checks disappearance under the transaction lease after closing it.
    FILE_DISPOSITION_INFO remove{TRUE};
    return SetFileInformationByHandle(held, FileDispositionInfo, &remove, sizeof(remove)) != FALSE;
}

bool forget_born_empty(const HeldInstallation& old, HANDLE held) {
    // Never remove a pre-existing row or a file after any attempted write.
    // The caller owns this exact CREATE_NEW handle with no sharing and holds
    // the existing transaction lock until the name is positively absent.
    LARGE_INTEGER size{};
    FILE_DISPOSITION_INFO remove{TRUE};
    return exact_leaf(old, held, kPresend) && GetFileSizeEx(held, &size) && size.QuadPart == 0 &&
        SetFileInformationByHandle(held, FileDispositionInfo, &remove, sizeof(remove)) != FALSE;
}

bool presend_current(
    const InstallScope& ticket, std::uint64_t cutoff, EnrollmentCurrent current, void* context
) noexcept {
    const auto now = GetTickCount64();
    return current && now < cutoff && cutoff <= ticket.original_cutoff && cutoff - now <= 5000 &&
        current(context) && GetTickCount64() < cutoff;
}

template<class Attempt>
PresendDisposition presend(
    const HeldInstallation& old, const HeldInstallation& next, const Plan& supplied_plan,
    const EnrollmentScope& supplied_enrollment, const InstallScope& supplied_ticket,
    std::uint64_t cutoff, EnrollmentCurrent current, void* context, Attempt send_attempt
) noexcept {
    // A current() implementation may consult mutable state, but cannot
    // mutate the original admitted request represented by these copies.
    const auto p = supplied_plan;
    const auto e = supplied_enrollment;
    const auto s = supplied_ticket;
    bool created = false;
    try {
        if (!presend_current(s, cutoff, current, context)) return PresendDisposition::not_sent;
        const auto expected = reservation(old, next, p, e, s);
        if (!expected || !presend_current(s, cutoff, current, context)) return PresendDisposition::not_sent;
        const auto guard = lease(old);
        if (!guard || !marker_missing(old, kPresend) || !marker_missing(old, kAdoption) || !marker_missing(old, kTerminalBinding) || !marker_missing(old, kTerminalRotation) || state(old, p) != State::clean)
            return PresendDisposition::blocked;
        const auto path = file(old, kPresend);
        if (!valid(old, next, p) || !presend_current(s, cutoff, current, context))
            return PresendDisposition::not_sent;
        Handle pin(CreateFileW(path.c_str(), GENERIC_READ | GENERIC_WRITE | DELETE, 0, nullptr, CREATE_NEW,
            kNoFollow | FILE_FLAG_WRITE_THROUGH, nullptr));
        if (!pin) return PresendDisposition::blocked;
        created = true;
        if (!exact_leaf(old, pin.value, kPresend)) return PresendDisposition::uncertain;
#ifdef PRESSENSE_PRESEND_INERT_FIXTURE
        if (leaf_probe) leaf_probe(context);
#endif
        DWORD done{};
        // CreateFile and exact_leaf use the filesystem and may stall. Sample
        // the frozen capability again at the first possible row write.
        if (!presend_current(s, cutoff, current, context)) {
            if (!forget_born_empty(old, pin.value)) return PresendDisposition::uncertain;
            pin = {};
            return marker_missing(old, kPresend) ? PresendDisposition::not_sent : PresendDisposition::uncertain;
        }
#ifdef PRESSENSE_PRESEND_INERT_FIXTURE
        ++marker_attempts;
#endif
        if (!WriteFile(pin.value, expected->data(), static_cast<DWORD>(expected->size()), &done, nullptr) ||
            done != expected->size() || !FlushFileBuffers(pin.value) || read_reservation(old, pin.value) != expected)
            return PresendDisposition::uncertain;
        const bool attempted = valid(old, next, p) && presend_current(s, cutoff, current, context) &&
            send_attempt(e, s);
        if (attempted) return PresendDisposition::uncertain;
        // No native WriteFile was attempted. Only this exact locked marker
        // may be cleared, even though focus or consent may now be revoked.
        if (!forget_unsent(old, pin.value, *expected)) return PresendDisposition::uncertain;
        pin = {};
        return marker_missing(old, kPresend) ? PresendDisposition::not_sent : PresendDisposition::uncertain;
    } catch (...) { return created ? PresendDisposition::uncertain : PresendDisposition::blocked; }
}

using TerminalRow = std::array<unsigned char, ReservationRow{}.size() + 64>;
constexpr std::array<unsigned char, 8> terminal_magic{'P','S','B','I','N','D','0','1'};

std::optional<TerminalRow> terminal_row(
    const HeldInstallation& old, const HeldInstallation& next, const Plan& p,
    const TerminalScope& s, std::uint64_t deadline
) {
    const auto prior = reservation(old, next, p, s.enrollment, s.install);
    if (!prior || !nonzero(s.request_nonce) || !deadline || deadline > s.install.original_cutoff) return {};
    TerminalRow row{};
    auto out = std::copy(terminal_magic.begin(), terminal_magic.end(), row.begin());
    out = std::copy(prior->begin(), prior->end(), out);
    out = std::copy(s.request_nonce.begin(), s.request_nonce.end(), out);
    const auto number=[&out](std::uint64_t v,unsigned n) {
        for(unsigned i=0;i<n;++i) *out++=static_cast<unsigned char>(v>>(i*8));
    };
    number(deadline,8);
    number(s.previous_requester.pid,4); number(s.previous_requester.session,4); number(s.previous_requester.creation,8);
    return row;
}
Handle hold_row(const HeldInstallation& old, std::wstring_view name) {
    const auto path = file(old, name);
    Handle pin(CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, kNoFollow, nullptr));
    if (!pin || !exact_leaf(old, pin.value, name)) return {};
    return pin;
}
bool exact_terminal_row(const HeldInstallation& old, HANDLE pin, const TerminalRow& expected) {
    LARGE_INTEGER zero{};
    std::array<unsigned char, TerminalRow{}.size()+1> actual{};
    DWORD n{};
    return pin && exact_leaf(old, pin, kTerminalBinding) &&
        SetFilePointerEx(pin, zero, nullptr, FILE_BEGIN) &&
        ReadFile(pin, actual.data(), static_cast<DWORD>(actual.size()), &n, nullptr) &&
        n == expected.size() && std::equal(expected.begin(), expected.end(), actual.begin()) &&
        exact_leaf(old, pin, kTerminalBinding);
}
template<class Current>
Handle bind_terminal(const HeldInstallation& old, const TerminalRow& expected, Current current) {
    if (!current()) return {};
    const auto path = file(old, kTerminalBinding);
    {
        Handle pin(CreateFileW(path.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_NEW,
            kNoFollow | FILE_FLAG_WRITE_THROUGH, nullptr));
        DWORD n{};
        if (!pin || !exact_leaf(old, pin.value, kTerminalBinding) || !current() ||
            !WriteFile(pin.value, expected.data(), static_cast<DWORD>(expected.size()), &n, nullptr) ||
            n != expected.size() || !FlushFileBuffers(pin.value)) return {};
    }
    auto pinned = hold_row(old, kTerminalBinding);
    return exact_terminal_row(old, pinned.value, expected) && current() ? std::move(pinned) : Handle{};
}

template<class Emit>
bool with_terminal(
    const HeldInstallation& old, const HeldInstallation& next, OwnerAuthority& authority,
    const Plan& supplied, const TerminalScope& proposed, TerminalResult choice, std::uint64_t deadline,
    EnrollmentCurrent current, void* context, Emit emit
) noexcept {
    const auto plan = supplied;
    const auto scope = proposed;
    try {
        if (!presend_current(scope.install, deadline, current, context) ||
            (choice != TerminalResult::accepted && choice != TerminalResult::rejected)) return false;
        auto guard = lease(old, false);
        if (!guard || !marker_missing(old, kPresend) || !marker_missing(old, kTerminalRotation)) return false;
        const auto expected = terminal_row(old, next, plan, scope, deadline);
        const auto expected_adoption = adoption(old, next, plan);
        const auto binding = hold_row(old, kTerminalBinding);
        const auto mapping = open_adoption(old);
        const auto awaiting = hold_row(old, leaf(Kind::awaiting));
        const auto outcome = hold_row(old, leaf(choice == TerminalResult::accepted ? Kind::committed : Kind::reverted));
        if (!expected || !expected_adoption || !binding || !mapping || !awaiting || !outcome) return false;
        const auto safe = [&] {
            if (!presend_current(scope.install, deadline, current, context) ||
                !valid(old, next, plan) || !marker_missing(old, kPresend) ||
                !exact_terminal_row(old, binding.value, *expected) ||
                read_adoption(old, mapping) != expected_adoption ||
                state(old, plan) != (choice == TerminalResult::accepted ? State::committed : State::reverted) ||
                !authority.exact_current_scope(plan) || !authority.same_profile_revision(plan) ||
                !authority.old_owner_effects_and_writer_quiesced(plan)) return false;
            const bool decided = choice == TerminalResult::accepted ? authority.corroborate_durable_ready(plan)
                : authority.candidate_retired(plan) && authority.prior_pair_and_profile_safe(plan) &&
                    !authority.corroborate_durable_ready(plan);
            return decided && presend_current(scope.install, deadline, current, context);
        };
        return safe() && emit(scope, safe);
    } catch (...) { return false; }
}

using RotationRow = std::array<unsigned char, TerminalRow{}.size()+25>;
constexpr std::array<unsigned char, 8> rotate_magic{'P','S','R','O','T','0','0','1'};

std::optional<RotationRow> rotation_row(const TerminalRow& binding, TerminalResult decision,
    const ChildIdentity& peer) noexcept {
    if (!peer.pid || !peer.session || !peer.creation ||
        (decision != TerminalResult::accepted && decision != TerminalResult::rejected)) return {};
    RotationRow row{};
    auto out = std::copy(rotate_magic.begin(), rotate_magic.end(), row.begin());
    out = std::copy(binding.begin(), binding.end(), out);
    *out++ = static_cast<unsigned char>(decision);
    const auto number = [&out](std::uint64_t value, unsigned count) {
        for (unsigned i=0; i<count; ++i) *out++ = static_cast<unsigned char>(value >> (8*i));
    };
    number(peer.pid, 4); number(peer.session, 4); number(peer.creation, 8);
    return row;
}

template<class Row>
bool same_row(const HeldInstallation& old, HANDLE handle, std::wstring_view name, const Row& expected) {
    if (!handle || handle == INVALID_HANDLE_VALUE || !exact_leaf(old, handle, name)) return false;
    std::array<unsigned char, std::tuple_size_v<Row>+1> bytes{};
    DWORD n{};
    LARGE_INTEGER zero{};
    return SetFilePointerEx(handle,zero,nullptr,FILE_BEGIN) && ReadFile(handle, bytes.data(), static_cast<DWORD>(bytes.size()), &n, nullptr) &&
        n == expected.size() && std::equal(expected.begin(), expected.end(), bytes.begin()) &&
        exact_leaf(old, handle, name);
}
template<class Row, class Current>
bool drop_exact_row(const HeldInstallation& old, std::wstring_view name, const Row& expected, Current current) {
    const auto path = file(old, name);
    Handle pin(CreateFileW(path.c_str(), GENERIC_READ|DELETE, 0, nullptr, OPEN_EXISTING, kNoFollow, nullptr));
    if (!pin) return GetLastError() == ERROR_FILE_NOT_FOUND && marker_missing(old, name);
    FILE_DISPOSITION_INFO remove{TRUE};
    if (!same_row(old, pin.value, name, expected) || !current() ||
        !SetFileInformationByHandle(pin.value, FileDispositionInfo, &remove, sizeof(remove))) return false;
    pin = {};
    return marker_missing(old, name) && current();
}
template<class Current>
bool write_rotation(const HeldInstallation& old, const RotationRow& expected, Current current) {
    const auto path=file(old,kTerminalRotation);
    if (!current()) return false;
    {
        Handle writer(CreateFileW(path.c_str(),GENERIC_WRITE,0,nullptr,CREATE_NEW,
            kNoFollow|FILE_FLAG_WRITE_THROUGH,nullptr));
        DWORD n{};
        if (!writer || !exact_leaf(old,writer.value,kTerminalRotation) || !current() ||
            !WriteFile(writer.value,expected.data(),static_cast<DWORD>(expected.size()),&n,nullptr) ||
            n!=expected.size() || !FlushFileBuffers(writer.value)) return false;
    }
    auto pin=hold_row(old,kTerminalRotation);
    return same_row(old,pin.value,kTerminalRotation,expected) && current();
}

template<class Proof>
bool rotate_terminal(const HeldInstallation& old, const HeldInstallation& next, OwnerAuthority& owner,
    const Plan& supplied_plan, const TerminalScope& supplied_scope, TerminalResult decision,
    ChildIdentity peer, std::uint64_t original, std::uint64_t cutoff,
    EnrollmentCurrent current, void* context, bool resume, Proof proof) noexcept {
    const auto plan=supplied_plan;
    const auto scope=supplied_scope;
    try {
        const auto live=[&] {
            const auto now=GetTickCount64();
            return current && now<cutoff && cutoff-now<=5000 && current(context) && GetTickCount64()<cutoff;
        };
        if (!live() || peer==scope.previous_requester || !scope.previous_requester.pid ||
            (!resume && cutoff>original)) return false;
        auto guard=lease(old,false);
        if (!guard || !marker_missing(old,kPresend)) return false;
        const auto binding=terminal_row(old,next,plan,scope,original);
        const auto expected=binding?rotation_row(*binding,decision,peer):std::nullopt;
        const auto routing=adoption(old,next,plan);
        const auto trustworthy=[&] {
            if (!live() || !valid(old,next,plan) || !owner.exact_current_scope(plan) ||
                !owner.same_profile_revision(plan) || !owner.old_owner_effects_and_writer_quiesced(plan))
                return false;
            const auto positive=decision==TerminalResult::accepted ? owner.corroborate_durable_ready(plan)
                : owner.candidate_retired(plan) && owner.prior_pair_and_profile_safe(plan) &&
                    !owner.corroborate_durable_ready(plan);
            return positive && proof(scope,decision,peer,original) && live();
        };
        if (!binding || !expected || !routing || !trustworthy()) return false;
        if (!resume) {
            auto tag=hold_row(old,kTerminalBinding);
            auto mapping=open_adoption(old);
            if (!exact_terminal_row(old,tag.value,*binding) || read_adoption(old,mapping)!=routing ||
                !marker_missing(old,kTerminalRotation) ||
                state(old,plan)!=(decision==TerminalResult::accepted?State::committed:State::reverted) ||
                !write_rotation(old,*expected,trustworthy)) return false;
        }
        auto fence=hold_row(old,kTerminalRotation);
        const auto fenced=[&] {
            return same_row(old,fence.value,kTerminalRotation,*expected) && trustworthy();
        };
#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
        if (rotation_probe) rotation_probe(context, 1);
#endif
        if (!fenced()) return false;
        if (decision==TerminalResult::rejected) {
            if (!marker_missing(old,leaf(Kind::committed)) ||
                !drop_exact_row(old,leaf(Kind::reverted),encode(plan,Kind::reverted),fenced)) return false;
#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
            if (rotation_probe) rotation_probe(context, 2);
#endif
            if (!drop_exact_row(old,leaf(Kind::awaiting),encode(plan,Kind::awaiting),fenced) ||
                !drop_exact_row(old,kAdoption,*routing,fenced)) return false;
        } else if (state(old,plan)!=State::committed) return false;
        if (!drop_exact_row(old,kTerminalBinding,*binding,fenced) ||
            state(old,plan)!=(decision==TerminalResult::accepted?State::committed:State::clean))
            return false;
        fence={};
        return drop_exact_row(old,kTerminalRotation,*expected,trustworthy);
    } catch (...) { return false; }
}

}

bool managed_reservation_clear(const HeldInstallation& previous) noexcept {
    try {
        return marker_missing(previous, kPresend) && marker_missing(previous, kTerminalBinding) && marker_missing(previous, kTerminalRotation);
    } catch (...) { return false; }
}

PresendDisposition send_reserved_managed(
    DesktopEnrollment& owner, const HeldInstallation& previous, const HeldInstallation& prepared,
    const Plan& plan, const EnrollmentScope& enrollment, const InstallScope& ticket,
    std::uint64_t cutoff, EnrollmentCurrent current, void* context,
    const BorrowedCandidateHandles* borrowed, const HeldInstallation* launcher_slot
) noexcept {
    // Public entry: the first live-owner check may indirectly mutate the
    // caller's values; the admitted operation must keep the original ones.
    const auto frozen_plan = plan;
    const auto frozen_enrollment = enrollment;
    const auto frozen_ticket = ticket;
#ifndef PRESSENSE_PRESEND_INERT_FIXTURE
    if (!borrowed) return PresendDisposition::not_sent;
#endif
    const auto supplied = borrowed ? std::optional{*borrowed} : std::nullopt;
    if (!owner.binds_reservation(previous, frozen_enrollment, cutoff, current, context, launcher_slot))
        return PresendDisposition::not_sent;
    // Bind same opened objects before the pre-send journal can be written.
    auto pins = supplied ? HeldCandidatePins::borrow_local(prepared, *supplied, cutoff, current, context) :
        HeldCandidatePins::from_pinned(prepared, cutoff, current, context);
    if (!pins) return PresendDisposition::not_sent;
    return presend(previous, prepared, frozen_plan, frozen_enrollment, frozen_ticket, cutoff, current, context,
        [&](const EnrollmentScope& exact, const InstallScope& stage) {
            if (!owner.binds_reservation(previous, exact, cutoff, current, context, launcher_slot)) return false;
            if (!pins->matches(prepared, cutoff, current, context)) return false;
            // One protected outgoing bundle. The sender's original Rust
            // borrow may return immediately after emission; keep these
            // independent, read-only duplicate handles until old process exit.
            static std::mutex pending_lock;
            static std::optional<HeldCandidatePins> outstanding;
            std::unique_lock lock(pending_lock,std::try_to_lock);
            if(!lock.owns_lock()||outstanding)return false;
            auto handles=pins->owner_values();
#ifdef PRESSENSE_ENROLLMENT_INERT_FIXTURE
            if(stage.revision==0xfedf) std::swap(handles[1],handles[2]);
            if(stage.revision==0xfedd) handles[4]=0;
#endif
            outstanding.emplace(std::move(*pins));
            const auto sent=owner.submit_reserved(previous,stage,handles,cutoff,current,context,launcher_slot);
            if(sent==DesktopEnrollment::Send::not_sent)outstanding.reset();
            return sent!=DesktopEnrollment::Send::not_sent;
        });
}

#ifdef PRESSENSE_PRESEND_INERT_FIXTURE
void fixture_presend_leaf_probe(void (*probe)(void*) noexcept) noexcept {
    leaf_probe = probe;
    marker_attempts = 0;
}
unsigned fixture_presend_marker_attempts() noexcept { return marker_attempts; }

PresendDisposition fixture_reserve_managed(
    const HeldInstallation& previous, const HeldInstallation& prepared, const Plan& plan,
    const EnrollmentScope& enrollment, const InstallScope& ticket, std::uint64_t cutoff,
    EnrollmentCurrent current, void* context, bool (*attempt)(void*) noexcept
) noexcept {
    return presend(previous, prepared, plan, enrollment, ticket, cutoff, current, context,
        [&](const EnrollmentScope&, const InstallScope&) noexcept { return attempt && attempt(context); });
}
#endif

static std::optional<HeldInstallation> repin_reserved_locked(
    const HeldInstallation& old, const Inventory& expected, const Plan& plan,
    const EnrollmentScope& enrollment, const InstallScope& ticket
) noexcept {
    try {
        const auto path = file(old, kPresend);
        Handle pin(CreateFileW(path.c_str(), GENERIC_READ, FILE_SHARE_READ, nullptr, OPEN_EXISTING, kNoFollow, nullptr));
        const auto saved = read_reservation(old, pin.value);
        if (!saved) return {};
        constexpr auto slot_size = kPresendMagic.size()+kSize;
        const auto length = (*saved)[slot_size];
        if (!length || length > kSlotName) return {};
        const auto begin = saved->begin()+slot_size+2;
        const std::wstring name(begin, begin+length);
        if (!safe_slot_name(name)) return {};
        const auto& root = old.bound_directory();
        const auto end = root.find_last_of(L'\\');
        if (end == root.npos) return {};
        auto candidate = HeldInstallation::pin(root.substr(0, end+1) + name, expected);
        if (!candidate || reservation(old, *candidate, plan, enrollment, ticket) != saved ||
            read_reservation(old, pin.value) != saved) return {};
        return candidate;
    } catch (...) { return {}; }
}


std::optional<HeldInstallation> repin_reserved(const HeldInstallation& old, const Inventory& expected,
    const Plan& plan, const EnrollmentScope& enrollment, const InstallScope& ticket) noexcept {
    try {
        const auto guard=lease(old,false);
        return guard?repin_reserved_locked(old,expected,plan,enrollment,ticket):std::nullopt;
    } catch (...) { return {}; }
}

std::optional<AcceptedInstall> EnrollmentChannel::receive_held_for_adoption(
    const HeldInstallation& previous,const Inventory& staged,const Plan& supplied,const InstallScope& request,
    std::uint64_t cutoff,EnrollmentCurrent current,void* context
) noexcept {
    const auto plan=supplied;
    const auto ticket=request;
    const auto signed_inventory=staged;
    auto accepted=receive_owner(previous,ticket,cutoff,current,context);
    if(!accepted)return {};
    // Valid receipt EOF can precede the sending thread's lease release.
    // Poll only under the earlier exact native cutoff, never a new lease.
    const auto until=accepted->cutoff();
    try {
    while(presend_current(ticket,until,current,context)){
        // Keep the existing cross-process install lease for both the durable
        // identity read and the remote object duplication.
        auto guard=lease(previous,false);
        auto pinned=guard?repin_reserved_locked(previous,signed_inventory,plan,accepted->enrollment(),ticket):std::nullopt;
        if(pinned) {
            auto linked=HeldCandidatePins::pull(previous,*pinned,accepted->child_.value,accepted->job_.value,
                accepted->requester(),received_handles_,until,current,context);
            if(!linked||!linked->matches(*pinned,until,current,context))return {};
            accepted->candidate_.emplace(std::move(*linked));
            return accepted;
        }
        guard={};
        Sleep(5);
    }
    } catch (...) { return {}; }
    return {};
}

bool AcceptedInstall::candidate_pinned(const HeldInstallation& candidate)const noexcept {
    const auto present=[](void*) noexcept{return true;};
    return current()&&candidate_&&candidate_->matches(candidate,cutoff_,present,nullptr);
}

bool DurableTerminalWriter::emit(
    TerminalPipe& pipe, const HeldInstallation& old, const HeldInstallation& staged,
    const HeldInstallation& recipient, const PROCESS_INFORMATION& peer, HANDLE job, OwnerAuthority& owner,
    const Plan& plan, const TerminalScope& scope, TerminalResult decision, std::uint64_t deadline,
    EnrollmentCurrent current, void* context, const TerminalRetirement* old_job,
    const TerminalRetirement* candidate_job
) noexcept {
    return with_terminal(old, staged, owner, plan, scope, decision, deadline, current, context,
        [&](const TerminalScope& frozen, const auto& safe) {
            using Function = std::remove_cvref_t<decltype(safe)>;
            const Function* check = &safe;
            const auto current_terminal = [](void* p) noexcept {
                try { return (**static_cast<const Function* const*>(p))(); } catch (...) { return false; }
            };
            const auto proof = [](void* p, const TerminalScope&, TerminalResult) noexcept {
                try { return (**static_cast<const Function* const*>(p))(); } catch (...) { return false; }
            };
            return pipe.settle(recipient, peer, job, frozen, decision, deadline, current_terminal, proof,
                &check, old_job, candidate_job);
        });
}

#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
bool fixture_seed_durable_terminal(const HeldInstallation& old, const HeldInstallation& next,
    const Plan& plan, const TerminalScope& scope, TerminalResult result, std::uint64_t deadline)
noexcept {
    try {
        auto guard = lease(old);
        auto row = terminal_row(old, next, plan, scope, deadline);
        const auto live = [&] { return GetTickCount64() < deadline; };
        if (!guard || !row || !live() || !adopt(old, next, plan) ||
            !create_record(old, plan, Kind::awaiting) || !bind_terminal(old, *row, live)) return false;
        if (result == TerminalResult::uncertain) return true; // stranded Awaiting
        return create_record(old, plan, result == TerminalResult::accepted ? Kind::committed : Kind::reverted);
    } catch (...) { return false; }
}
bool fixture_check_durable_terminal(const HeldInstallation& old, const HeldInstallation& next, OwnerAuthority& owner,
    const Plan& plan, const TerminalScope& scope, TerminalResult result, std::uint64_t deadline,
    EnrollmentCurrent current, void* p) noexcept {
    return with_terminal(old, next, owner, plan, scope, result, deadline, current, p,
        [&](const TerminalScope&, const auto& live) { return live(); });
}
#endif


bool DurableTerminalWriter::emit_rotate(
    TerminalPipe& pipe, const HeldInstallation& old, const HeldInstallation& staged,
    const HeldInstallation& recipient, const PROCESS_INFORMATION& peer, HANDLE job, OwnerAuthority& owner,
    const Plan& proposed, const TerminalScope& requested, TerminalResult decision, std::uint64_t deadline,
    EnrollmentCurrent current, void* context
) noexcept {
    const auto plan=proposed;
    const auto scope=requested;
    std::optional<TerminalAck> ack;
    const auto received=with_terminal(old,staged,owner,plan,scope,decision,deadline,current,context,
        [&](const TerminalScope& frozen, const auto& safe) {
            using Function=std::remove_cvref_t<decltype(safe)>;
            const Function* check=&safe;
            const auto allowed=[](void* p) noexcept {
                try {return (**static_cast<const Function* const*>(p))();} catch (...) {return false;}
            };
            const auto proof=[](void* p,const TerminalScope&,TerminalResult) noexcept {
                try {return (**static_cast<const Function* const*>(p))();} catch (...) {return false;}
            };
            auto observed=pipe.settle_ack(recipient,peer,job,frozen,decision,deadline,allowed,proof,&check,nullptr,nullptr);
            if(!observed)return false;
            ack.emplace(std::move(*observed));
            return true;
        });
    if(!received || !ack)return false;
    return rotate_terminal(old,staged,owner,plan,scope,decision,ack->peer(),deadline,deadline,current,context,false,
        [&](const TerminalScope& frozen,TerminalResult result,const ChildIdentity& recipient_id,std::uint64_t until) {
            return ack->scope()==frozen && ack->result()==result && ack->peer()==recipient_id && ack->cutoff()==until;
        });
}

bool resume_terminal_rotation(
    const HeldInstallation& old,const HeldInstallation& next,OwnerAuthority& owner,const Plan& plan,
    const TerminalScope& scope,TerminalResult result,const ChildIdentity& peer,std::uint64_t original,
    std::uint64_t cutoff,EnrollmentCurrent current,TerminalRotationProof proof,void* p
) noexcept {
#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
    if (!proof) return false;
    return rotate_terminal(old,next,owner,plan,scope,result,peer,original,cutoff,current,p,true,
        [&](const TerminalScope& frozen,TerminalResult decision,const ChildIdentity& id,std::uint64_t until) {
            return proof(p,frozen,decision,id,until);
        });
#else
    // Recovery must be wired to the protected original ACK provider. A
    // callback supplied by an ordinary caller cannot release this fence.
    (void)old;(void)next;(void)owner;(void)plan;(void)scope;(void)result;(void)peer;
    (void)original;(void)cutoff;(void)current;(void)proof;(void)p;
    return false;
#endif
}

#ifdef PRESSENSE_TERMINAL_INERT_FIXTURE
void fixture_terminal_rotation_probe(void (*probe)(void*, unsigned) noexcept) noexcept { rotation_probe=probe; }
#endif

static Outcome promote(const HeldInstallation& old, const HeldInstallation& candidate,
                      OwnerAuthority& owner, const Plan& plan, bool record_adoption,
                      AcceptedInstall* received = nullptr) noexcept {
    try {
        if (!valid(old, candidate, plan) || !owner.exact_current_scope(plan)) return Outcome::refused;
        const auto guard = lease(old);
        if (!guard || !marker_missing(old, kTerminalRotation) || state(old, plan) != State::clean ||
            !owner.exact_current_scope(plan) || !owner.old_owner_effects_and_writer_quiesced(plan) ||
            !owner.same_profile_revision(plan)) return Outcome::refused;
        Handle presend_pin;
        std::optional<ReservationRow> expected_presend;
        const auto current = [&] { return owner.exact_current_scope(plan) && owner.same_profile_revision(plan)
            && (!received || received->current()); };
        if (received) {
            if (!record_adoption || !current()) return Outcome::refused;
            expected_presend = reservation(old, candidate, plan, received->enrollment(), received->ticket());
            const auto path = file(old, kPresend);
            presend_pin = Handle(CreateFileW(path.c_str(), GENERIC_READ | DELETE, 0, nullptr,
                OPEN_EXISTING, kNoFollow, nullptr));
            if (!presend_pin || !expected_presend || read_reservation(old, presend_pin.value) != expected_presend)
                return Outcome::fenced;
#ifndef PRESSENSE_ENROLLMENT_INERT_FIXTURE
            if (!received->candidate_pinned(candidate)) return Outcome::refused;
#endif
            if (!current() || !received->consume_retired() || !current()) return Outcome::refused;
#ifndef PRESSENSE_ENROLLMENT_INERT_FIXTURE
            if (!received->candidate_pinned(candidate)) return Outcome::fenced;
#endif
        } else if (!marker_missing(old, kPresend) || !marker_missing(old, kTerminalBinding)) return Outcome::refused;
        Handle adoption_pin;
        if (record_adoption) {
            adoption_pin = adopt(old, candidate, plan);
            if (!adoption_pin || !current()) return Outcome::fenced;
        }
        if (!current() || !create_record(old, plan, Kind::awaiting)) return Outcome::fenced;
        if (received) {
            // The exact stage remains retained. Only after the immutable
            // adoption and Awaiting rows are durable can the consumed wire
            // marker be deleted. Crash/mismatch before then stays fenced.
            const TerminalScope terminal_scope{received->enrollment(), received->ticket(), received->nonce(), received->requester()};
            const auto row = terminal_row(old, candidate, plan, terminal_scope, received->cutoff());
            const auto bound = row ? bind_terminal(old, *row, current) : Handle{};
            if (!bound) return Outcome::fenced;
            if (!current() || read_reservation(old, presend_pin.value) != expected_presend)
                return Outcome::fenced;
            FILE_DISPOSITION_INFO remove{TRUE};
            if (!current() || !SetFileInformationByHandle(presend_pin.value, FileDispositionInfo, &remove, sizeof(remove)))
                return Outcome::fenced;
            presend_pin = {};
            if (!marker_missing(old, kPresend)) return Outcome::fenced;
        }
        if (!valid(old, candidate, plan) || !current() || !owner.start_and_observe_exact_candidate_ready(plan) ||
            !valid(old, candidate, plan) || !current() || !owner.corroborate_durable_ready(plan)
            || !current()) return Outcome::fenced;
        return create_record(old, plan, Kind::committed) ? Outcome::committed : Outcome::fenced;
    } catch (...) { return Outcome::fenced; }
}

Outcome promote_local(const HeldInstallation& old, const HeldInstallation& candidate,
                      OwnerAuthority& owner, const Plan& plan) noexcept {
    return promote(old, candidate, owner, plan, false);
}

// The authenticated launcher supplies the original approved Plan and
// four expected digests from protected enrollment/release metadata, not
// from the routing record. The record only resolves the exact retained
// relative directory and locks recovery to its original kernel identity.
std::optional<HeldInstallation> repin_adopted(const HeldInstallation& old,
    const Inventory& expected, const Plan& plan) noexcept {
    try {
        const auto mapping = open_adoption(old);
        const auto saved = read_adoption(old, mapping);
        if (!saved) return {};
        const auto length = (*saved)[kSize];
        if (!length || length > kSlotName) return {};
        const std::wstring name(saved->begin() + kSize + 2, saved->begin() + kSize + 2 + length);
        if (!safe_slot_name(name)) return {};
        const auto& root = old.bound_directory();
        const auto end = root.find_last_of(L'\\');
        if (end == root.npos) return {};
        auto candidate = HeldInstallation::pin(root.substr(0, end + 1) + name, expected);
        if (!candidate || !valid(old, *candidate, plan) ||
            adoption(old, *candidate, plan) != saved || read_adoption(old, mapping) != saved) return {};
        return candidate;
    } catch (...) { return {}; }
}

Outcome recover_local(const HeldInstallation& old, const HeldInstallation& candidate,
                      OwnerAuthority& owner, const Plan& plan) noexcept {
    try {
        if (!valid(old, candidate, plan) || !owner.exact_current_scope(plan)) return Outcome::fenced;
        const auto guard = lease(old);
        if (!guard || !marker_missing(old, kPresend) || !marker_missing(old, kTerminalRotation) || !owner.exact_current_scope(plan) || !owner.same_profile_revision(plan) ||
            !owner.old_owner_effects_and_writer_quiesced(plan) || !owner.candidate_retired(plan))
            return Outcome::fenced;
        switch (state(old, plan)) {
        case State::awaiting:
            if (owner.corroborate_durable_ready(plan) || !owner.prior_pair_and_profile_safe(plan)) return Outcome::fenced;
            return create_record(old, plan, Kind::reverted) ? Outcome::rolled_back : Outcome::fenced;
        case State::reverted:
            return owner.prior_pair_and_profile_safe(plan) ? Outcome::rolled_back : Outcome::fenced;
        case State::committed:
            return owner.corroborate_durable_ready(plan) ? Outcome::committed : Outcome::fenced;
        default: return Outcome::fenced;
        }
    } catch (...) { return Outcome::fenced; }
}
bool read_held_committed_session_facts(const HeldInstallation& old,const HeldInstallation& candidate,
    const Plan& plan,EnrollmentCurrent still,void* context) noexcept {
    try {
        if(!still||!context||!still(context)||!valid(old,candidate,plan))return false;
        constexpr std::wstring_view name=L".pressense-activation-owner.lock";
        const auto path=file(old,name);
        Handle lock(CreateFileW(path.c_str(),GENERIC_READ,0,nullptr,OPEN_EXISTING,kNoFollow,nullptr));
        if(!lock||!exact_leaf(old,lock.value,name)||!still(context))return false;
        const auto map=open_adoption(old);
        const auto expected=adoption(old,candidate,plan);
        return map&&expected&&read_adoption(old,map)==expected&&marker_missing(old,kPresend)
            &&marker_missing(old,kTerminalRotation)&&state(old,plan)==State::committed
            &&valid(old,candidate,plan)&&still(context);
    }catch(...){return false;}
}

bool corroborate_role6_committed_pair(const HeldInstallation& old,const HeldInstallation& candidate,
    const Plan& plan,EnrollmentCurrent still,void* context) noexcept {
#if defined(PRESSENSE_PRIVATE_CONFIGURED_ROLE6_PRIOR_DESKTOP)
    return read_held_committed_session_facts(old,candidate,plan,still,context);
#else
    (void)old;(void)candidate;(void)plan;(void)still;(void)context;return false;
#endif
}
bool read_held_reverted_journal_facts(const HeldInstallation& old,const HeldInstallation& candidate,
    const Plan& requested,EnrollmentCurrent still,void* context) noexcept {
    try {
        const auto plan=requested;
        if (!still || !context || !valid(old,candidate,plan) || !still(context)) return false;
        constexpr std::wstring_view name=L".pressense-activation-owner.lock";
        const auto path=file(old,name);
        // Never create a lock or write a journal as part of observation.
        Handle lock(CreateFileW(path.c_str(),GENERIC_READ,0,nullptr,OPEN_EXISTING,kNoFollow,nullptr));
        if (!lock || !exact_leaf(old,lock.value,name) || state(old,plan)!=State::reverted ||
            !marker_missing(old,kPresend) || !marker_missing(old,kTerminalRotation)
            || !marker_missing(old,kTerminalBinding) || !still(context)) return false;
        return still(context) && valid(old,candidate,plan) && state(old,plan)==State::reverted && still(context);
    } catch(...) { return false; }
}
bool read_durable_reverted_journal(const HeldInstallation& old,const HeldInstallation& candidate,
    OwnerAuthority& owner,const Plan& requested,EnrollmentCurrent still,void* context) noexcept {
    const auto plan=requested;
    if(!still||!context)return false;
    struct Observation {
        OwnerAuthority& owner;
        const Plan& plan;
        EnrollmentCurrent still;
        void* context;
        static bool corroborate(void* raw) noexcept {
            auto& self=*static_cast<Observation*>(raw);
            auto& o=self.owner;
            const auto& p=self.plan;
            return self.still(self.context)&&o.exact_current_scope(p)&&self.still(self.context)
                &&o.same_profile_revision(p)&&o.old_owner_effects_and_writer_quiesced(p)
                &&o.candidate_retired(p)&&o.prior_pair_and_profile_safe(p)&&self.still(self.context);
        }
    } checked{owner,plan,still,context};
    return read_held_reverted_journal_facts(old,candidate,plan,Observation::corroborate,&checked);
}
Slot lookup_local(const HeldInstallation& old, const HeldInstallation& candidate,
                  OwnerAuthority& owner, const Plan& plan) noexcept {
    try {
        if (!valid(old, candidate, plan) || !owner.exact_current_scope(plan)) return Slot::fenced;
        const auto guard = lease(old);
        if (!guard || !marker_missing(old, kPresend) || !marker_missing(old, kTerminalRotation) || !owner.exact_current_scope(plan) || !owner.same_profile_revision(plan)) return Slot::fenced;
        switch (state(old, plan)) {
        case State::clean:
            if (!marker_missing(old, kTerminalBinding)) return Slot::fenced;
            [[fallthrough]];
        case State::reverted:
            return owner.prior_pair_and_profile_safe(plan) ? Slot::previous : Slot::fenced;
        case State::committed:
            return owner.corroborate_durable_ready(plan) ? Slot::candidate : Slot::fenced;
        default: return Slot::fenced;
        }
    } catch (...) { return Slot::fenced; }
}

Outcome recover_adopted(const HeldInstallation& previous, const Inventory& expected,
    OwnerAuthority& authority, const Plan& plan) noexcept {
    try {
        const auto mapping = open_adoption(previous);
        const auto saved = read_adoption(previous, mapping);
        if (!saved) return Outcome::fenced;
        const auto candidate = repin_adopted(previous, expected, plan);
        if (!candidate || adoption(previous, *candidate, plan) != saved) return Outcome::fenced;
        return recover_local(previous, *candidate, authority, plan);
    } catch (...) { return Outcome::fenced; }
}

std::optional<ManagedEnableGate> ManagedEnableGate::create() noexcept {
    ManagedEnableGate gate;
    gate.event_ = Handle(CreateEventW(nullptr, TRUE, FALSE, nullptr));
    if (!gate.event_) return {};
    HANDLE read_only{};
    if (!DuplicateHandle(GetCurrentProcess(), gate.event_.value, GetCurrentProcess(),
        &read_only, SYNCHRONIZE, TRUE, 0)) return {};
    gate.child_ = Handle(read_only);
    return gate;
}

bool ManagedEnableGate::bind_parked(const HeldInstallation& candidate, const PROCESS_INFORMATION& child,
    HANDLE job, DWORD session) noexcept {
    if (!event_ || !child_ || process_ || consumed_) return false;
    child_ = Handle{};
    BOOL member{};
    const auto identity = candidate.corroborate_parked(child.hProcess, Role::desktop, session);
    if (!identity || child.dwProcessId != identity->pid || GetProcessIdOfThread(child.hThread) != identity->pid
        || !IsProcessInJob(child.hProcess, job, &member) || !member) return false;
    HANDLE query{};
    if (!DuplicateHandle(GetCurrentProcess(), child.hProcess, GetCurrentProcess(), &query,
        SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION, FALSE, 0)) return false;
    process_ = Handle(query);
    return true;
}

bool ManagedEnableGate::bind_v2_admitted_ready(const HeldInstallation& candidate,const PROCESS_INFORMATION& child,
    HANDLE job,DWORD session,const ReadyObservation& ready,const ReadyScope& scope) noexcept {
#if defined(PRESSENSE_PRIVATE_ROLE6_V2_ISSUER_CUSTODY)
    // Reuse the existing narrow job/process bind; it never resumes, signals
    // or writes. This distinct caller already owns a live admitted Ready.
    return ready.same_live_child(child.hProcess,scope)&&bind_parked(candidate,child,job,session)
        &&ready.same_live_child(child.hProcess,scope);
#else
    (void)candidate;(void)child;(void)job;(void)session;(void)ready;(void)scope;return false;
#endif
}

Activation ManagedEnableGate::promote_and_enable(const HeldInstallation& previous,
    const HeldInstallation& candidate, OwnerAuthority& authority, const Plan& plan,
    const std::optional<ReadyObservation>& ready, ReadyCurrent current, void* context) noexcept {
    if (consumed_ || !event_ || !child_ || process_ || ready || !current || !current(context))
        return Activation::refused;
    switch (promote(previous, candidate, authority, plan, true)) {
    case Outcome::refused:
        return Activation::refused;
    case Outcome::committed:
        return ready && enable_committed(previous, candidate, authority, plan, *ready, current, context)
            ? Activation::enabled : Activation::committed_not_enabled;
    default:
        return Activation::fenced;
    }
}

Activation ManagedEnableGate::promote_received(const HeldInstallation& previous,
    const HeldInstallation& candidate, OwnerAuthority& authority, const Plan& plan,
    AcceptedInstall& received, const std::optional<ReadyObservation>& ready,
    ReadyCurrent current, void* context) noexcept {
    if (consumed_ || !event_ || !child_ || process_ || ready || !current
        || !received.current() || !current(context) || !received.current()) return Activation::refused;
    switch (promote(previous, candidate, authority, plan, true, &received)) {
    case Outcome::refused: return Activation::refused;
    case Outcome::committed: {
        struct Check { AcceptedInstall& received; ReadyCurrent callback; void* context; };
        Check check{received, current, context};
        const auto valid = [](void* context) noexcept {
            auto& state = *static_cast<Check*>(context);
            return state.received.current() && state.callback(state.context) && state.received.current();
        };
        return ready && enable_committed(previous, candidate, authority, plan, *ready, valid, &check)
            ? Activation::enabled : Activation::committed_not_enabled;
    }
    default: return Activation::fenced;
    }
}

bool ManagedEnableGate::enable_authenticated_first(const HeldInstallation& active,const FirstInstallSubject& supplied,
    FirstActiveAuthority& original,const ReadyObservation& ready,std::uint64_t cutoff,
    ReadyCurrent current,void* context,bool* effect_attempted) noexcept {
    if(effect_attempted)*effect_attempted=false;
    const auto exact=supplied;
    const auto before=GetTickCount64();
    if(consumed_ || !event_ || !process_ || !current || before>=cutoff || cutoff-before>5000
        || !current(context))return false;
    consumed_=true;
    const auto& scope=exact.enrollment;
    const ReadyScope want{scope.install,scope.slot,scope.build,scope.profile,exact.release.consent};
    if(exact.release.channel!=2 || exact.release.flavor!=1 || !exact.release.consent
        || !managed_install_scope_shape(exact.release) || !active.unchanged()
        || active.pinned_inventory()!=exact.inventory || !ready.same_live_child(process_.value,want)
        || !original.matches_retired_first(exact,active,cutoff)
        || WaitForSingleObject(process_.value,0)!=WAIT_TIMEOUT
        || !current(context) || GetTickCount64()>=cutoff)return false;
    // No prior->active Commit is invented; only the independently retained
    // immutable FIRST baseline permits this distinct signal.
    if(effect_attempted)*effect_attempted=true;
    return SetEvent(event_.value)!=FALSE;
}

bool ManagedEnableGate::enable_committed(const HeldInstallation& previous,
    const HeldInstallation& candidate, OwnerAuthority& authority, const Plan& plan,
    const ReadyObservation& ready, ReadyCurrent current, void* context, bool* effect_attempted) noexcept {
    if (effect_attempted) *effect_attempted = false;
    if (consumed_ || !event_ || !process_ || !current || !current(context)) return false;
    // Consume the one-shot even if a late check fails; require an explicit
    // recovery path instead of a second activation permit.
    consumed_ = true;
    try {
        const auto held = lease(previous);
        const ReadyScope scope{plan.installation, plan.next_slot, plan.approved_release,
            plan.previous_profile, plan.consent_generation};
        const auto mapping = open_adoption(previous);
        const auto expected = adoption(previous, candidate, plan);
        if (!held || !marker_missing(previous, kPresend) || !marker_missing(previous, kTerminalRotation) || !valid(previous, candidate, plan) ||
            state(previous, plan) != State::committed || !expected ||
            read_adoption(previous, mapping) != expected || !authority.exact_current_scope(plan) ||
            !authority.old_owner_effects_and_writer_quiesced(plan) ||
            !authority.same_profile_revision(plan) || !authority.corroborate_durable_ready(plan) ||
            !ready.same_live_child(process_.value, scope) || !current(context)
            || WaitForSingleObject(process_.value, 0) != WAIT_TIMEOUT) return false;
        if (effect_attempted) *effect_attempted = true;
        return SetEvent(event_.value) != FALSE;
    } catch (...) { return false; }
}

}

#include "update_bootstrap_windows.hpp"
#include <aclapi.h>
#include <bcrypt.h>
#include <algorithm>
#include <memory>
#include <utility>

extern "C" bool ps_update_verifier_plain_fixed_ntfs(HANDLE, wchar_t) noexcept;

namespace pressense::bootstrap {
namespace {
constexpr std::wstring_view names[] {L"pressense-launcher.exe", L"pressense-desktop.exe", L"pressensectl.exe", L"pressense.exe"};
constexpr DWORD no_reparse = FILE_FLAG_OPEN_REPARSE_POINT;
constexpr unsigned index(Role role) noexcept { return static_cast<unsigned>(role); }
void close(HANDLE h) noexcept { if (h && h != INVALID_HANDLE_VALUE) CloseHandle(h); }
std::uint64_t ticks(const FILETIME& t) noexcept {
    return (static_cast<std::uint64_t>(t.dwHighDateTime) << 32) | t.dwLowDateTime;
}
std::wstring canonical(HANDLE h, DWORD flags) {
    std::wstring value(32768, L'\0');
    DWORD size = GetFinalPathNameByHandleW(h, value.data(), static_cast<DWORD>(value.size()), flags);
    if (!size || size >= value.size()) return {};
    value.resize(size);
    return value;
}
bool equal_path(const std::wstring& first, const std::wstring& second) noexcept {
    return !first.empty() && !second.empty() && CompareStringOrdinal(first.c_str(), -1, second.c_str(), -1, TRUE) == CSTR_EQUAL;
}
bool plain(HANDLE h, bool directory) noexcept {
    FILE_ATTRIBUTE_TAG_INFO attrs{};
    FILE_STANDARD_INFO info{};
    return GetFileInformationByHandleEx(h, FileAttributeTagInfo, &attrs, sizeof(attrs)) &&
        (attrs.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT) == 0 &&
        GetFileInformationByHandleEx(h, FileStandardInfo, &info, sizeof(info)) &&
        !info.DeletePending && (info.Directory != FALSE) == directory &&
        (directory || info.NumberOfLinks == 1);
}
bool same_id(HANDLE a, HANDLE b) noexcept {
    FILE_ID_INFO x{}, y{};
    return GetFileInformationByHandleEx(a, FileIdInfo, &x, sizeof(x)) &&
        GetFileInformationByHandleEx(b, FileIdInfo, &y, sizeof(y)) &&
        x.VolumeSerialNumber == y.VolumeSerialNumber &&
        std::equal(std::begin(x.FileId.Identifier), std::end(x.FileId.Identifier), std::begin(y.FileId.Identifier));
}
bool safe_parts(const std::wstring& s) noexcept {
    if (s.size() < 4 || s.size() > 32000 || s[0] < L'A' || s[0] > L'Z' || s[1] != L':' || s[2] != L'\\')
        return false;
    const std::wstring_view v(s);
    for (size_t start = 3; start < s.size();) {
        size_t end = s.find(L'\\', start);
        if (end == std::wstring::npos) end = s.size();
        const auto component = v.substr(start, end - start);
        if (component.empty() || component.back() == L' ' || component.back() == L'.' ||
            component.find_first_of(L"/:*?\"<>|") != std::wstring_view::npos ||
            std::any_of(component.begin(), component.end(), [](wchar_t c) { return c < 32; })) return false;
        if (end == s.size()) return true;
        start = end + 1;
    }
    return false;
}
bool private_owner(HANDLE root) {
    Handle token;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &token.value)) return false;
    DWORD size{};
    (void)GetTokenInformation(token.value, TokenUser, nullptr, 0, &size);
    if (!size || size > 65536) return false;
    std::vector<unsigned char> buffer(size);
    if (!GetTokenInformation(token.value, TokenUser, buffer.data(), size, &size)) return false;
    const auto* user = reinterpret_cast<const TOKEN_USER*>(buffer.data());
    PSID owner{};
    PACL acl{};
    PSECURITY_DESCRIPTOR raw{};
    const auto result = GetSecurityInfo(root, SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
                                       &owner, nullptr, &acl, nullptr, &raw);
    const auto local_free = [](void* p) { if (p) (void)LocalFree(p); };
    const std::unique_ptr<void, decltype(local_free)> owned(raw, local_free);
    if (result != ERROR_SUCCESS || !owner || !acl || !EqualSid(owner, user->User.Sid)) return false;
    ACL_SIZE_INFORMATION info{};
    if (!GetAclInformation(acl, &info, sizeof(info), AclSizeInformation)) return false;
    constexpr DWORD write_access = GENERIC_ALL | GENERIC_WRITE | MAXIMUM_ALLOWED | WRITE_DAC | WRITE_OWNER |
        DELETE | FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | FILE_WRITE_ATTRIBUTES | FILE_WRITE_EA | FILE_DELETE_CHILD;
    for (DWORD i = 0; i < info.AceCount; ++i) {
        void* entry{};
        if (!GetAce(acl, i, &entry) || !entry) return false;
        const auto* header = static_cast<const ACE_HEADER*>(entry);
        if (header->AceType == ACCESS_DENIED_ACE_TYPE) continue;
        if (header->AceType != ACCESS_ALLOWED_ACE_TYPE) return false;
        const auto* allow = static_cast<const ACCESS_ALLOWED_ACE*>(entry);
        if ((allow->Mask & write_access) == 0) continue;
        auto* sid = const_cast<DWORD*>(&allow->SidStart);
        if (!IsValidSid(sid) ||
            (!EqualSid(sid, user->User.Sid) && !IsWellKnownSid(sid, WinLocalSystemSid) &&
             !IsWellKnownSid(sid, WinBuiltinAdministratorsSid))) return false;
    }
    return true;
}
std::optional<Digest> read_digest(HANDLE file) {
    struct Algorithm {
        BCRYPT_ALG_HANDLE value{};
        ~Algorithm() { if (value) BCryptCloseAlgorithmProvider(value, 0); }
    } algorithm;
    struct Hasher {
        BCRYPT_HASH_HANDLE value{};
        ~Hasher() { if (value) BCryptDestroyHash(value); }
    } h;
    if (BCryptOpenAlgorithmProvider(&algorithm.value, BCRYPT_SHA256_ALGORITHM, nullptr, 0) < 0 ||
        BCryptCreateHash(algorithm.value, &h.value, nullptr, 0, nullptr, 0, 0) < 0) return {};
    LARGE_INTEGER zero{}, size{};
    if (!GetFileSizeEx(file, &size) || size.QuadPart <= 0 || size.QuadPart > 268435456 ||
        !SetFilePointerEx(file, zero, nullptr, FILE_BEGIN)) return {};
    std::vector<unsigned char> buffer(65536);
    LONGLONG total{};
    for (;;) {
        DWORD got{};
        if (!ReadFile(file, buffer.data(), static_cast<DWORD>(buffer.size()), &got, nullptr)) return {};
        if (!got) break;
        total += got;
        if (total > size.QuadPart || BCryptHashData(h.value, buffer.data(), got, 0) < 0) return {};
    }
    Digest digest{};
    if (total != size.QuadPart || BCryptFinishHash(h.value, digest.data(), static_cast<ULONG>(digest.size()), 0) < 0)
        return {};
    return digest;
}
bool same_logon(HANDLE child) noexcept {
    Handle ours, theirs;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &ours.value) ||
        !OpenProcessToken(child, TOKEN_QUERY, &theirs.value)) return false;
    TOKEN_STATISTICS mine{}, other{};
    TOKEN_ELEVATION mine_elevated{}, other_elevated{};
    DWORD size{};
    return GetTokenInformation(ours.value, TokenStatistics, &mine, sizeof(mine), &size) &&
        GetTokenInformation(theirs.value, TokenStatistics, &other, sizeof(other), &size) &&
        mine.AuthenticationId.HighPart == other.AuthenticationId.HighPart &&
        mine.AuthenticationId.LowPart == other.AuthenticationId.LowPart &&
        GetTokenInformation(ours.value, TokenElevation, &mine_elevated, sizeof(mine_elevated), &size) &&
        GetTokenInformation(theirs.value, TokenElevation, &other_elevated, sizeof(other_elevated), &size) &&
        mine_elevated.TokenIsElevated == other_elevated.TokenIsElevated;
}
std::wstring child_path(const std::wstring& root, unsigned role) { return root + L"\\" + std::wstring(names[role]); }
Handle open_directory(const std::wstring& path) {
    // Read attributes alone is not share-accounted as a directory read.
    // Real enumeration access makes denying FILE_SHARE_DELETE purposeful.
    return Handle(CreateFileW(path.c_str(), FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES | READ_CONTROL,
        FILE_SHARE_READ | FILE_SHARE_WRITE, nullptr, OPEN_EXISTING,
        no_reparse | FILE_FLAG_BACKUP_SEMANTICS, nullptr));
}
Handle open_image(const std::wstring& path) {
    return Handle(CreateFileW(path.c_str(), GENERIC_READ | READ_CONTROL, FILE_SHARE_READ, nullptr, OPEN_EXISTING,
                             no_reparse | FILE_FLAG_SEQUENTIAL_SCAN, nullptr));
}
}
Handle::Handle(Handle&& other) noexcept : value(std::exchange(other.value, INVALID_HANDLE_VALUE)) {}
Handle& Handle::operator=(Handle&& other) noexcept {
    if (this != &other) { close(value); value = std::exchange(other.value, INVALID_HANDLE_VALUE); }
    return *this;
}
Handle::~Handle() { close(value); }

std::optional<HeldInstallation> HeldInstallation::pin(const std::wstring& root, const Inventory& expected) noexcept {
    try {
        if (!safe_parts(root)) return {};
        HeldInstallation held;
        held.root_ = root;
        held.inventory_ = expected;
        for (size_t off = 3;;) {
            const auto separator = root.find(L'\\', off);
            const auto path = root.substr(0, separator);
            auto part = open_directory(path);
            if (!part || !plain(part.value, true) || !ps_update_verifier_plain_fixed_ntfs(part.value, root[0]) ||
                (separator == std::wstring::npos && !private_owner(part.value))) return {};
            held.ancestry_.push_back(std::move(part));
            if (separator == std::wstring::npos) break;
            off = separator + 1;
        }
        for (unsigned i = 0; i < index(Role::count); ++i) {
            auto file = open_image(child_path(root, i));
            if (!file || !plain(file.value, false) || !private_owner(file.value) ||
                !ps_update_verifier_plain_fixed_ntfs(file.value, root[0]) || read_digest(file.value) != expected[i]) return {};
            held.native_[i] = canonical(file.value, FILE_NAME_NORMALIZED | VOLUME_NAME_NT);
            if (held.native_[i].empty()) return {};
            held.images_[i] = std::move(file);
        }
        if (!held.unchanged()) return {};
        FILETIME now{};
        GetSystemTimePreciseAsFileTime(&now);
        held.pinned_after_ = ticks(now);
        return held;
    } catch (...) { return {}; }
}

std::optional<HeldInstallation> HeldInstallation::retain_verified_readonly() const noexcept {
    try {
        if(!pinned_after_||!unchanged())return {};
        HeldInstallation retained;
        retained.root_=root_;
        retained.inventory_=inventory_;
        retained.native_=native_;
        retained.pinned_after_=pinned_after_;
        retained.ancestry_.reserve(ancestry_.size());
        const auto self=GetCurrentProcess();
        const auto copy=[&](const Handle& original,Handle& result) noexcept {
            return original&&DuplicateHandle(self,original.value,self,&result.value,0,FALSE,DUPLICATE_SAME_ACCESS)&&
                same_id(original.value,result.value);
        };
        // The originals were all opened read-only. Duplicating aliased file
        // objects maintains their original write/delete deny sharing without
        // releasing the existing pins, rehashing PEs or minting a newer birth.
        for(const auto& directory:ancestry_){
            Handle hold;
            if(!copy(directory,hold))return {};
            retained.ancestry_.push_back(std::move(hold));
        }
        for(size_t i=0;i<images_.size();++i)if(!copy(images_[i],retained.images_[i]))return {};
        if(!retained.unchanged())return {};
        return retained;
    }catch(...){return {};}
}

bool HeldInstallation::directory_unchanged() const noexcept {
    try {
        if (!safe_parts(root_) || ancestry_.empty()) return false;
        size_t position = 0;
        for (size_t offset = 3;;) {
            const auto separator = root_.find(L'\\', offset);
            if (position >= ancestry_.size()) return false;
            const auto& original = ancestry_[position++];
            auto observed = open_directory(root_.substr(0, separator));
            if (!original || !observed || !plain(original.value, true) || !plain(observed.value, true) ||
                !ps_update_verifier_plain_fixed_ntfs(original.value, root_[0]) ||
                !ps_update_verifier_plain_fixed_ntfs(observed.value, root_[0]) ||
                !same_id(original.value, observed.value) ||
                !equal_path(canonical(original.value, FILE_NAME_NORMALIZED | VOLUME_NAME_GUID),
                            canonical(observed.value, FILE_NAME_NORMALIZED | VOLUME_NAME_GUID))) return false;
            if (separator == std::wstring::npos)
                return position == ancestry_.size() && private_owner(original.value);
            offset = separator + 1;
        }
    } catch (...) { return false; }
}

bool HeldInstallation::unchanged() const noexcept {
    try {
        if (!directory_unchanged()) return false;
        for (unsigned i = 0; i < index(Role::count); ++i) {
            const auto reopened = open_image(child_path(root_, i));
            if (!reopened || !plain(reopened.value, false) || !same_id(reopened.value, images_[i].value) ||
                !equal_path(native_[i], canonical(reopened.value, FILE_NAME_NORMALIZED | VOLUME_NAME_NT))) return false;
        }
        return true;
    } catch (...) { return false; }
}

HANDLE HeldInstallation::image(Role role) const noexcept {
    return index(role) < index(Role::count) ? images_[index(role)].value : INVALID_HANDLE_VALUE;
}

std::optional<Digest> HeldInstallation::digest_held_regular(HANDLE image) noexcept {
    try {
        if(!image || image==INVALID_HANDLE_VALUE || GetFileType(image)!=FILE_TYPE_DISK || !plain(image,false))return {};
        return read_digest(image);
    } catch(...) { return {}; }
}

std::optional<Digest> HeldInstallation::digest_small_profile(HANDLE profile) noexcept {
    try {
        LARGE_INTEGER bytes{};
        if (!GetFileSizeEx(profile, &bytes) || bytes.QuadPart <= 0 || bytes.QuadPart > 64 * 1024)
            return {};
        return read_digest(profile);
    } catch (...) { return {}; }
}

std::optional<ChildIdentity> HeldInstallation::corroborate_parked(HANDLE actual, Role role, DWORD session) const noexcept {
    const auto observed = corroborate_inherited(actual, role, session);
    return observed && observed->creation >= pinned_after_ ? observed : std::nullopt;
}

std::optional<ChildIdentity> HeldInstallation::corroborate_inherited(HANDLE actual, Role role, DWORD session) const noexcept {
    try {
        const auto i = index(role);
        if (i >= index(Role::count) || !actual || actual == INVALID_HANDLE_VALUE ||
            WaitForSingleObject(actual, 0) != WAIT_TIMEOUT || !unchanged()) return {};
        const DWORD pid = GetProcessId(actual);
        DWORD found{}, local{};
        FILETIME create{}, exit{}, kernel{}, user{};
        if (!pid || !session || !ProcessIdToSessionId(GetCurrentProcessId(), &local) || local != session ||
            !ProcessIdToSessionId(pid, &found) || found != session || !same_logon(actual) ||
            !GetProcessTimes(actual, &create, &exit, &kernel, &user)) return {};
        std::wstring mapped(32768, L'\0');
        DWORD size = static_cast<DWORD>(mapped.size());
        if (!QueryFullProcessImageNameW(actual, PROCESS_NAME_NATIVE, mapped.data(), &size) || size >= mapped.size())
            return {};
        mapped.resize(size);
        if (!equal_path(mapped, native_[i]) || WaitForSingleObject(actual, 0) != WAIT_TIMEOUT) return {};
        return ChildIdentity{pid, found, ticks(create)};
    } catch (...) { return {}; }
}
}

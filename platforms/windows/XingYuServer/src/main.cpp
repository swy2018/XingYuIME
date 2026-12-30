#include "candidate_window.h"
#include "floating_bar.h"
#include "pipe_server.h"
#include "xingyu_core.h"
#include <windows.h>
#include <exdisp.h>
#include <oleauto.h>
#include <sddl.h>
#include <shellapi.h>
#include <shldisp.h>
#include <shlobj.h>
#include <algorithm>
#include <atomic>
#include <cctype>
#include <cstring>
#include <deque>
#include <filesystem>
#include <map>
#include <mutex>
#include <string>
#include <thread>
#include <variant>
#include <vector>

namespace {

constexpr UINT WM_XINGYU_UPDATE_UI = WM_APP + 2;
constexpr UINT WM_XINGYU_RELOAD_SETTINGS = WM_APP + 3;
constexpr UINT WM_XINGYU_SHOW_DEMO = WM_APP + 4;
constexpr UINT WM_XINGYU_AI_WAKE = WM_APP + 5;
constexpr UINT WM_XINGYU_UPDATE_BAR = WM_APP + 6;
constexpr UINT WM_XINGYU_ARM_GRACE = WM_APP + 7;
constexpr UINT WM_XINGYU_DISARM_GRACE = WM_APP + 8;
constexpr UINT WM_XINGYU_OPEN_SETTINGS = WM_APP + 9;
constexpr UINT WM_XINGYU_BAR_MAYBE_HIDE = WM_APP + 10;
constexpr UINT WM_XINGYU_SHOW_TRAY_MENU = WM_APP + 11;
constexpr UINT_PTR kDisconnectGraceTimerId = 502;
constexpr UINT_PTR kUiRetryTimerId = 503;
constexpr UINT_PTR kBarInactiveTimerId = 504;
constexpr ULONGLONG kReconnectGraceMs = 1500;
constexpr UINT kBarInactiveHideDelayMs = 300;
const UINT g_wm_drain_commit = RegisterWindowMessageW(L"XingYuIME_DrainPendingCommit_v1");

// Dynamic FFI loader so XingYuServer works cleanly when xingyu_ffi.dll sits beside the exe
struct FfiApi {
    HMODULE mod = nullptr;
    decltype(&xingyu_free_string) free_string = nullptr;
    decltype(&xingyu_open) open = nullptr;
    decltype(&xingyu_close) close = nullptr;
    decltype(&xingyu_attach_rime) attach_rime = nullptr;
    decltype(&xingyu_reload_settings) reload_settings = nullptr;
    decltype(&xingyu_flush_user_freq) flush_user_freq = nullptr;
    decltype(&xingyu_clear_composition) clear_composition = nullptr;
    decltype(&xingyu_set_wake_callback) set_wake_callback = nullptr;
    decltype(&xingyu_get_state_revision) get_state_revision = nullptr;
    decltype(&xingyu_focus_app) focus_app = nullptr;
    decltype(&xingyu_shift_tap) shift_tap = nullptr;
    decltype(&xingyu_toggle_mode) toggle_mode = nullptr;
    decltype(&xingyu_process_key) process_key = nullptr;
    decltype(&xingyu_process_key_ex) process_key_ex = nullptr;
    decltype(&xingyu_select_candidate) select_candidate = nullptr;
    decltype(&xingyu_select_candidate_rev) select_candidate_rev = nullptr;
    decltype(&xingyu_get_snapshot_json) get_snapshot_json = nullptr;
    decltype(&xingyu_trigger_ai) trigger_ai = nullptr;
    decltype(&xingyu_candidate_action) candidate_action = nullptr;
    decltype(&xingyu_get_settings_json) get_settings_json = nullptr;
    decltype(&xingyu_update_settings_json) update_settings_json = nullptr;
    decltype(&xingyu_get_resolved_skin_json) get_resolved_skin_json = nullptr;
    decltype(&xingyu_get_resolved_skin_for_mode_json) get_resolved_skin_for_mode_json = nullptr;
    decltype(&xingyu_sync_now) sync_now = nullptr;

    bool Load(const std::wstring& dll_path) {
        mod = LoadLibraryW(dll_path.c_str());
        if (!mod) return false;
        free_string = reinterpret_cast<decltype(free_string)>(GetProcAddress(mod, "xingyu_free_string"));
        open = reinterpret_cast<decltype(open)>(GetProcAddress(mod, "xingyu_open"));
        close = reinterpret_cast<decltype(close)>(GetProcAddress(mod, "xingyu_close"));
        attach_rime = reinterpret_cast<decltype(attach_rime)>(GetProcAddress(mod, "xingyu_attach_rime"));
        reload_settings = reinterpret_cast<decltype(reload_settings)>(GetProcAddress(mod, "xingyu_reload_settings"));
        flush_user_freq = reinterpret_cast<decltype(flush_user_freq)>(GetProcAddress(mod, "xingyu_flush_user_freq"));
        clear_composition = reinterpret_cast<decltype(clear_composition)>(GetProcAddress(mod, "xingyu_clear_composition"));
        set_wake_callback = reinterpret_cast<decltype(set_wake_callback)>(GetProcAddress(mod, "xingyu_set_wake_callback"));
        get_state_revision = reinterpret_cast<decltype(get_state_revision)>(GetProcAddress(mod, "xingyu_get_state_revision"));
        focus_app = reinterpret_cast<decltype(focus_app)>(GetProcAddress(mod, "xingyu_focus_app"));
        shift_tap = reinterpret_cast<decltype(shift_tap)>(GetProcAddress(mod, "xingyu_shift_tap"));
        toggle_mode = reinterpret_cast<decltype(toggle_mode)>(GetProcAddress(mod, "xingyu_toggle_mode"));
        process_key = reinterpret_cast<decltype(process_key)>(GetProcAddress(mod, "xingyu_process_key"));
        process_key_ex = reinterpret_cast<decltype(process_key_ex)>(GetProcAddress(mod, "xingyu_process_key_ex"));
        select_candidate = reinterpret_cast<decltype(select_candidate)>(GetProcAddress(mod, "xingyu_select_candidate"));
        select_candidate_rev = reinterpret_cast<decltype(select_candidate_rev)>(GetProcAddress(mod, "xingyu_select_candidate_rev"));
        get_snapshot_json = reinterpret_cast<decltype(get_snapshot_json)>(GetProcAddress(mod, "xingyu_get_snapshot_json"));
        trigger_ai = reinterpret_cast<decltype(trigger_ai)>(GetProcAddress(mod, "xingyu_trigger_ai"));
        candidate_action = reinterpret_cast<decltype(candidate_action)>(GetProcAddress(mod, "xingyu_candidate_action"));
        get_settings_json = reinterpret_cast<decltype(get_settings_json)>(GetProcAddress(mod, "xingyu_get_settings_json"));
        update_settings_json = reinterpret_cast<decltype(update_settings_json)>(GetProcAddress(mod, "xingyu_update_settings_json"));
        get_resolved_skin_json = reinterpret_cast<decltype(get_resolved_skin_json)>(GetProcAddress(mod, "xingyu_get_resolved_skin_json"));
        get_resolved_skin_for_mode_json = reinterpret_cast<decltype(get_resolved_skin_for_mode_json)>(GetProcAddress(mod, "xingyu_get_resolved_skin_for_mode_json"));
        sync_now = reinterpret_cast<decltype(sync_now)>(GetProcAddress(mod, "xingyu_sync_now"));
        return free_string && open && close && process_key && candidate_action;
    }
};

bool IsWindowsAppsDarkTheme() {
    DWORD val = 1;
    DWORD sz = sizeof(val);
    if (RegGetValueW(
            HKEY_CURRENT_USER,
            L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize",
            L"AppsUseLightTheme",
            RRF_RT_REG_DWORD,
            nullptr,
            &val,
            &sz) == ERROR_SUCCESS) {
        return val == 0;
    }
    return false;
}

std::wstring GetCurrentUserSidString() {
    HANDLE tok = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return {};
    DWORD needed = 0;
    GetTokenInformation(tok, TokenUser, nullptr, 0, &needed);
    std::vector<uint8_t> buf(needed);
    std::wstring owner_sid;
    if (needed > 0 && GetTokenInformation(tok, TokenUser, buf.data(), needed, &needed)) {
        auto* tu = reinterpret_cast<TOKEN_USER*>(buf.data());
        LPWSTR raw = nullptr;
        if (ConvertSidToStringSidW(tu->User.Sid, &raw) && raw) {
            owner_sid.assign(raw);
            LocalFree(raw);
        }
    }
    CloseHandle(tok);
    return owner_sid;
}

bool IsCurrentProcessElevated() {
    HANDLE tok = nullptr;
    if (!OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &tok)) return false;
    TOKEN_ELEVATION elev{};
    DWORD ret = 0;
    bool ok = (GetTokenInformation(tok, TokenElevation, &elev, sizeof(elev), &ret) != FALSE) &&
        (elev.TokenIsElevated != 0);
    CloseHandle(tok);
    return ok;
}

// WIN04: Mirror TSF install-lock verification at XingYuServer entry so even pre-v1.1 TSF DLLs loaded in
// long-running apps cannot auto-spawn XingYuServer mid-install or mid-rollback. Permits launch only when
// no active lock exists OR when Setup explicitly authorizes elevated launch via `allow_elevated=1`.
bool ShouldYieldToInstallLock(const std::wstring& app_dir) {
    std::wstring lock_path = app_dir + L"\\.xingyu_install.lock";
    HANDLE hf = INVALID_HANDLE_VALUE;
    DWORD open_err = 0;
    for (int attempt = 0; attempt < 5; ++attempt) {
        hf = CreateFileW(lock_path.c_str(), GENERIC_READ,
                         FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                         nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (hf != INVALID_HANDLE_VALUE) {
            break;
        }
        open_err = GetLastError();
        if (open_err == ERROR_FILE_NOT_FOUND || open_err == ERROR_PATH_NOT_FOUND) {
            return false;
        }
        if (open_err == ERROR_SHARING_VIOLATION) {
            Sleep(10);
            continue;
        }
        // A6: Fail closed on persistent sharing/access errors so concurrent installer lock updates never bypass yield!
        return true;
    }
    if (hf == INVALID_HANDLE_VALUE) {
        return true;
    }
    LARGE_INTEGER fsize{};
    bool got_size = (GetFileSizeEx(hf, &fsize) != FALSE);
    char buf[256] = {};
    DWORD rd = 0;
    bool full_read_ok = got_size && fsize.QuadPart > 0 && fsize.QuadPart <= static_cast<LONGLONG>(sizeof(buf) - 1) &&
        (ReadFile(hf, buf, static_cast<DWORD>(fsize.QuadPart), &rd, nullptr) != FALSE) &&
        (rd == static_cast<DWORD>(fsize.QuadPart));
    FILETIME ft_write{};
    bool got_time = (GetFileTime(hf, nullptr, nullptr, &ft_write) != FALSE);
    CloseHandle(hf);

    auto parse_strict_u32 = [](const std::string& s, size_t start, uint32_t& out, size_t& end_pos) -> bool {
        if (start >= s.size()) return false;
        uint64_t val = 0;
        size_t i = start;
        while (i < s.size()) {
            unsigned char ch = static_cast<unsigned char>(s[i]);
            if (ch < '0' || ch > '9') break;
            val = val * 10ULL + static_cast<uint64_t>(ch - '0');
            if (val > 0xFFFFFFFFULL) return false;
            ++i;
        }
        if (i == start) return false;
        out = static_cast<uint32_t>(val);
        end_pos = i;
        return true;
    };
    auto is_field_delim = [](const std::string& s, size_t pos) -> bool {
        return pos == s.size() || s[pos] == ';' || s[pos] == '\r' || s[pos] == '\n';
    };

    std::string payload = (full_read_ok && rd > 0) ? std::string(buf, rd) : std::string();
    bool lock_active = false;
    bool liveness_decided = false;

    if (!payload.empty()) {
        auto ppos = payload.find("pid=");
        if (ppos != std::string::npos && (ppos == 0 || payload[ppos - 1] == ';' || payload[ppos - 1] == '\n')) {
            uint32_t parsed_pid = 0;
            size_t pid_end = 0;
            if (parse_strict_u32(payload, ppos + 4, parsed_pid, pid_end) &&
                parsed_pid > 0 && is_field_delim(payload, pid_end)) {
                HANDLE hp = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, static_cast<DWORD>(parsed_pid));
                if (hp) {
                    DWORD ec = 0;
                    bool got_ec = (GetExitCodeProcess(hp, &ec) != FALSE);
                    if (got_ec && ec != STILL_ACTIVE) {
                        CloseHandle(hp);
                        return false;
                    }
                    bool ct_verified = false;
                    bool ct_match = false;
                    if (got_ec && ec == STILL_ACTIVE) {
                        auto cpos = payload.find("ct=");
                        if (cpos != std::string::npos && (cpos == 0 || payload[cpos - 1] == ';' || payload[cpos - 1] == '\n')) {
                            uint32_t hi = 0, lo = 0;
                            size_t hi_end = 0, lo_end = 0;
                            if (parse_strict_u32(payload, cpos + 3, hi, hi_end) &&
                                hi_end < payload.size() && payload[hi_end] == ':' &&
                                parse_strict_u32(payload, hi_end + 1, lo, lo_end) &&
                                is_field_delim(payload, lo_end)) {
                                FILETIME ct{}, ex{}, kr{}, us{};
                                if (GetProcessTimes(hp, &ct, &ex, &kr, &us)) {
                                    ct_verified = true;
                                    ct_match = (ct.dwHighDateTime == hi && ct.dwLowDateTime == lo);
                                }
                            }
                        }
                    }
                    CloseHandle(hp);
                    if (ct_verified) {
                        lock_active = ct_match;
                        liveness_decided = true;
                    }
                } else if (GetLastError() == ERROR_INVALID_PARAMETER) {
                    return false;
                }
            }
        }
    }

    if (!liveness_decided) {
        if (!got_time) return false;
        FILETIME now_ft{};
        GetSystemTimeAsFileTime(&now_ft);
        ULARGE_INTEGER now_u{}, mod_u{};
        now_u.LowPart = now_ft.dwLowDateTime;
        now_u.HighPart = now_ft.dwHighDateTime;
        mod_u.LowPart = ft_write.dwLowDateTime;
        mod_u.HighPart = ft_write.dwHighDateTime;
        if (mod_u.QuadPart > now_u.QuadPart) return false;
        if ((now_u.QuadPart - mod_u.QuadPart) > 300ULL * 10000000ULL) return false;
        lock_active = true;
    }

    if (!lock_active) return false;

    auto apos = payload.find("allow_elevated=1");
    bool allow_elev = (apos != std::string::npos) &&
        (apos == 0 || payload[apos - 1] == ';' || payload[apos - 1] == '\n') &&
        is_field_delim(payload, apos + 16);
    if (allow_elev && IsCurrentProcessElevated()) {
        return false;
    }
    return true;
}

std::wstring Utf8ToWide(const std::string& s) {
    if (s.empty()) return {};
    int n = MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0);
    if (n <= 0) return {};
    std::wstring out(n, L'\0');
    MultiByteToWideChar(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n);
    return out;
}

std::string WideToUtf8(const std::wstring& s) {
    if (s.empty()) return {};
    int n = WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), nullptr, 0, nullptr, nullptr);
    if (n <= 0) return {};
    std::string out(n, '\0');
    WideCharToMultiByte(CP_UTF8, 0, s.data(), static_cast<int>(s.size()), out.data(), n, nullptr, nullptr);
    return out;
}

std::wstring GetExeDir() {
    wchar_t buf[MAX_PATH]{};
    DWORD len = GetModuleFileNameW(nullptr, buf, MAX_PATH);
    if (len == 0 || len >= MAX_PATH) return L".";
    std::wstring p(buf, len);
    auto pos = p.find_last_of(L"\\/");
    return pos == std::wstring::npos ? L"." : p.substr(0, pos);
}

std::wstring GetLocalDataDirW() {
    PWSTR appdata = nullptr;
    std::wstring dir = L".\\data";
    if (SUCCEEDED(SHGetKnownFolderPath(FOLDERID_LocalAppData, 0, nullptr, &appdata))) {
        dir = std::wstring(appdata) + L"\\XingYuIME";
        CoTaskMemFree(appdata);
    }
    return dir;
}

std::wstring ResolveBundledFile(const std::wstring& exe_dir, const std::vector<std::wstring>& rel_candidates) {
    namespace fs = std::filesystem;
    fs::path base(exe_dir);
    for (const auto& rel : rel_candidates) {
        fs::path direct = base / rel;
        if (fs::is_regular_file(direct)) return direct.wstring();
    }
#ifdef _DEBUG
    fs::path cur = base;
    for (int i = 0; i < 4 && cur.has_parent_path(); ++i) {
        cur = cur.parent_path();
        for (const auto& rel : rel_candidates) {
            fs::path cand = cur / rel;
            if (fs::is_regular_file(cand)) return cand.wstring();
        }
    }
#endif
    return {};
}

bool SendPipeSignalToExistingInstance(xingyu::ipc::MsgType mtype) {
    std::wstring pipe_name = xingyu::ipc::GetSessionPipeName();
    HANDLE pipe = CreateFileW(
        pipe_name.c_str(),
        FILE_GENERIC_READ | FILE_WRITE_DATA | FILE_WRITE_ATTRIBUTES,
        0,
        nullptr,
        OPEN_EXISTING,
        SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS,
        nullptr);
    if (pipe == INVALID_HANDLE_VALUE) return false;
    xingyu::ipc::RequestHeader hdr{};
    hdr.type = static_cast<uint32_t>(mtype);
    DWORD wr = 0, rd = 0;
    xingyu::ipc::ResponseHeader rh{};
    bool ok = WriteFile(pipe, &hdr, sizeof(hdr), &wr, nullptr) && wr == sizeof(hdr) &&
              ReadFile(pipe, &rh, sizeof(rh), &rd, nullptr) && rd == sizeof(rh);
    CloseHandle(pipe);
    return ok;
}

// Self-contained RFC 8259 JSON parser (handles escaped strings, \uXXXX + surrogates, nested objects/arrays, null)
struct JsonValue;
using JsonObject = std::map<std::string, JsonValue>;
using JsonArray = std::vector<JsonValue>;

struct JsonValue {
    std::variant<std::nullptr_t, bool, double, std::string, JsonArray, JsonObject> data = nullptr;

    bool IsNull() const { return std::holds_alternative<std::nullptr_t>(data); }
    bool IsObject() const { return std::holds_alternative<JsonObject>(data); }
    bool IsArray() const { return std::holds_alternative<JsonArray>(data); }

    const JsonValue* Get(const std::string& k) const {
        if (auto* obj = std::get_if<JsonObject>(&data)) {
            auto it = obj->find(k);
            if (it != obj->end()) return &it->second;
        }
        return nullptr;
    }

    std::string AsString(const std::string& def = {}) const {
        if (auto* s = std::get_if<std::string>(&data)) return *s;
        return def;
    }

    bool AsBool(bool def = false) const {
        if (auto* b = std::get_if<bool>(&data)) return *b;
        return def;
    }

    double AsNumber(double def = 0.0) const {
        if (auto* n = std::get_if<double>(&data)) return *n;
        return def;
    }
};

class JsonParser {
public:
    explicit JsonParser(const std::string& src) : s_(src) {}

    bool Parse(JsonValue& out) {
        SkipWs();
        return ParseValue(out, 0);
    }

private:
    const std::string& s_;
    size_t i_ = 0;

    void SkipWs() {
        while (i_ < s_.size() && std::isspace(static_cast<unsigned char>(s_[i_]))) ++i_;
    }

    static void AppendUtf8(std::string& out, uint32_t cp) {
        if (cp <= 0x7F) {
            out.push_back(static_cast<char>(cp));
        } else if (cp <= 0x7FF) {
            out.push_back(static_cast<char>(0xC0 | (cp >> 6)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else if (cp <= 0xFFFF) {
            out.push_back(static_cast<char>(0xE0 | (cp >> 12)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        } else if (cp <= 0x10FFFF) {
            out.push_back(static_cast<char>(0xF0 | (cp >> 18)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 12) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | ((cp >> 6) & 0x3F)));
            out.push_back(static_cast<char>(0x80 | (cp & 0x3F)));
        }
    }

    bool ParseHex4(uint32_t& out) {
        if (i_ + 4 > s_.size()) return false;
        out = 0;
        for (int k = 0; k < 4; ++k) {
            char c = s_[i_++];
            out <<= 4;
            if (c >= '0' && c <= '9') out |= static_cast<uint32_t>(c - '0');
            else if (c >= 'a' && c <= 'f') out |= static_cast<uint32_t>(c - 'a' + 10);
            else if (c >= 'A' && c <= 'F') out |= static_cast<uint32_t>(c - 'A' + 10);
            else return false;
        }
        return true;
    }

    bool ParseString(std::string& out) {
        if (i_ >= s_.size() || s_[i_] != '"') return false;
        ++i_;
        out.clear();
        while (i_ < s_.size()) {
            char c = s_[i_++];
            if (c == '"') return true;
            if (c == '\\') {
                if (i_ >= s_.size()) return false;
                char esc = s_[i_++];
                switch (esc) {
                case '"': out.push_back('"'); break;
                case '\\': out.push_back('\\'); break;
                case '/': out.push_back('/'); break;
                case 'b': out.push_back('\b'); break;
                case 'f': out.push_back('\f'); break;
                case 'n': out.push_back('\n'); break;
                case 'r': out.push_back('\r'); break;
                case 't': out.push_back('\t'); break;
                case 'u': {
                    uint32_t u1 = 0;
                    if (!ParseHex4(u1)) return false;
                    if (u1 >= 0xD800 && u1 <= 0xDBFF && i_ + 2 <= s_.size() && s_[i_] == '\\' && s_[i_ + 1] == 'u') {
                        i_ += 2;
                        uint32_t u2 = 0;
                        if (!ParseHex4(u2)) return false;
                        if (u2 >= 0xDC00 && u2 <= 0xDFFF) {
                            uint32_t cp = 0x10000 + (((u1 - 0xD800) << 10) | (u2 - 0xDC00));
                            AppendUtf8(out, cp);
                            break;
                        }
                    }
                    AppendUtf8(out, u1);
                    break;
                }
                default: out.push_back(esc); break;
                }
            } else {
                out.push_back(c);
            }
        }
        return false;
    }

    bool ParseValue(JsonValue& out, int depth) {
        if (depth > 32) return false;
        SkipWs();
        if (i_ >= s_.size()) return false;
        char c = s_[i_];
        if (c == '"') {
            std::string str;
            if (!ParseString(str)) return false;
            out.data = std::move(str);
            return true;
        }
        if (c == '{') {
            ++i_;
            JsonObject obj;
            SkipWs();
            if (i_ < s_.size() && s_[i_] == '}') {
                ++i_;
                out.data = std::move(obj);
                return true;
            }
            while (i_ < s_.size()) {
                SkipWs();
                std::string k;
                if (!ParseString(k)) return false;
                SkipWs();
                if (i_ >= s_.size() || s_[i_] != ':') return false;
                ++i_;
                JsonValue v;
                if (!ParseValue(v, depth + 1)) return false;
                obj.emplace(std::move(k), std::move(v));
                SkipWs();
                if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                if (i_ < s_.size() && s_[i_] == '}') { ++i_; out.data = std::move(obj); return true; }
                return false;
            }
            return false;
        }
        if (c == '[') {
            ++i_;
            JsonArray arr;
            SkipWs();
            if (i_ < s_.size() && s_[i_] == ']') {
                ++i_;
                out.data = std::move(arr);
                return true;
            }
            while (i_ < s_.size()) {
                JsonValue v;
                if (!ParseValue(v, depth + 1)) return false;
                arr.push_back(std::move(v));
                SkipWs();
                if (i_ < s_.size() && s_[i_] == ',') { ++i_; continue; }
                if (i_ < s_.size() && s_[i_] == ']') { ++i_; out.data = std::move(arr); return true; }
                return false;
            }
            return false;
        }
        if (s_.compare(i_, 4, "true") == 0) { i_ += 4; out.data = true; return true; }
        if (s_.compare(i_, 5, "false") == 0) { i_ += 5; out.data = false; return true; }
        if (s_.compare(i_, 4, "null") == 0) { i_ += 4; out.data = nullptr; return true; }
        if (c == '-' || std::isdigit(static_cast<unsigned char>(c))) {
            size_t start = i_;
            if (s_[i_] == '-') ++i_;
            while (i_ < s_.size() && (std::isdigit(static_cast<unsigned char>(s_[i_])) || s_[i_] == '.' || s_[i_] == 'e' || s_[i_] == 'E' || s_[i_] == '+' || s_[i_] == '-')) {
                ++i_;
            }
            try {
                out.data = std::stod(s_.substr(start, i_ - start));
                return true;
            } catch (...) {
                return false;
            }
        }
        return false;
    }
};

xingyu::ui::RenderState ParseSnapshotObj(const JsonValue* snap) {
    xingyu::ui::RenderState st;
    if (!snap || !snap->IsObject()) return st;

    if (auto* v = snap->Get("schema_id")) st.schema_id = v->AsString();
    if (auto* v = snap->Get("raw_input")) st.raw_input = v->AsString();
    if (auto* v = snap->Get("preedit")) st.preedit = Utf8ToWide(v->AsString());
    if (auto* v = snap->Get("mode_badge")) {
        auto b = v->AsString();
        if (!b.empty()) st.mode_badge = Utf8ToWide(b);
    }
    if (auto* v = snap->Get("is_composing")) st.is_composing = v->AsBool(false);
    if (auto* v = snap->Get("chaifen_active")) st.chaifen_active = v->AsBool(false);
    if (auto* v = snap->Get("highlighted_index")) st.highlighted_index = static_cast<int>(v->AsNumber(0));
    if (auto* v = snap->Get("ai_loading")) st.ai_loading = v->AsBool(false);
    if (auto* v = snap->Get("ai_status")) st.ai_status = Utf8ToWide(v->AsString());

    if (auto* arr_val = snap->Get("candidates"); arr_val && arr_val->IsArray()) {
        const auto& arr = std::get<JsonArray>(arr_val->data);
        for (const auto& item : arr) {
            if (!item.IsObject()) continue;
            std::string txt = item.Get("text") ? item.Get("text")->AsString() : "";
            std::string cmt = item.Get("comment") ? item.Get("comment")->AsString() : "";
            std::string kind = item.Get("kind") ? item.Get("kind")->AsString() : "";
            bool pinned = item.Get("is_pinned") ? item.Get("is_pinned")->AsBool(false) : false;
            st.candidates.push_back({ Utf8ToWide(txt), Utf8ToWide(cmt), txt, kind == "ai_mixed", pinned, kind == "radical" });
        }
    }
    return st;
}

bool ParseHexColor(const std::string& hex, D2D1_COLOR_F& out) {
    if (hex.empty() || hex[0] != '#' || (hex.size() != 7 && hex.size() != 9)) return false;
    auto hex_byte = [&](size_t pos) -> int {
        auto h = [](char c) -> int {
            if (c >= '0' && c <= '9') return c - '0';
            if (c >= 'a' && c <= 'f') return c - 'a' + 10;
            if (c >= 'A' && c <= 'F') return c - 'A' + 10;
            return -1;
        };
        int hi = h(hex[pos]);
        int lo = h(hex[pos + 1]);
        return (hi < 0 || lo < 0) ? -1 : ((hi << 4) | lo);
    };
    int r = hex_byte(1), g = hex_byte(3), b = hex_byte(5);
    int a = (hex.size() == 9) ? hex_byte(7) : 255;
    if (r < 0 || g < 0 || b < 0 || a < 0) return false;
    out = D2D1::ColorF(r / 255.0f, g / 255.0f, b / 255.0f, a / 255.0f);
    return true;
}

xingyu::ui::RenderSettings ParseResolvedSkin(const std::string& json) {
    xingyu::ui::RenderSettings rs;
    JsonValue root;
    if (!JsonParser(json).Parse(root) || !root.IsObject()) return rs;
    const JsonValue* ap = root.Get("appearance");
    if (!ap || !ap->IsObject()) ap = &root;

    auto read_color = [&](const char* key, D2D1_COLOR_F& dst) {
        if (auto* v = ap->Get(key)) {
            ParseHexColor(v->AsString(), dst);
        }
    };

    if (auto* v = ap->Get("font_family")) {
        auto fam = v->AsString();
        if (fam.empty() || fam == "system" || fam == "System" || fam == "SYSTEM") {
            rs.font_family = L"Microsoft YaHei UI";
        } else {
            rs.font_family = Utf8ToWide(fam);
        }
    }
    if (auto* v = ap->Get("font_size")) rs.font_size = static_cast<float>(v->AsNumber(13.5));
    if (auto* v = ap->Get("font_weight")) {
        int wt = static_cast<int>(v->AsNumber(400));
        rs.font_weight = static_cast<DWRITE_FONT_WEIGHT>(std::clamp(wt, 100, 900));
    }
    if (auto* v = ap->Get("font_contrast")) rs.font_contrast = static_cast<float>(v->AsNumber(1.45));
    if (auto* v = ap->Get("label_same_size")) rs.label_same_size = v->AsBool(true);
    if (auto* v = ap->Get("label_spacing")) rs.label_spacing = static_cast<float>(v->AsNumber(2.0));
    if (auto* v = ap->Get("candidate_spacing")) rs.candidate_spacing = static_cast<float>(v->AsNumber(14.0));
    if (auto* v = ap->Get("corner_radius")) rs.corner_radius = static_cast<float>(v->AsNumber(10.0));
    if (auto* v = ap->Get("highlight_radius")) rs.highlight_radius = static_cast<float>(v->AsNumber(7.0));
    if (auto* v = ap->Get("padding_x")) rs.padding_x = static_cast<float>(v->AsNumber(12.0));
    if (auto* v = ap->Get("padding_y")) rs.padding_y = static_cast<float>(v->AsNumber(9.0));
    if (auto* v = ap->Get("border_width")) rs.border_width = static_cast<float>(v->AsNumber(1.0));
    if (auto* v = ap->Get("panel_opacity")) rs.panel_opacity = static_cast<float>(v->AsNumber(0.98));
    if (auto* v = ap->Get("shadow_strength")) rs.shadow_strength = static_cast<float>(v->AsNumber(0.16));
    if (auto* v = ap->Get("gradient_angle")) rs.gradient_angle = static_cast<float>(v->AsNumber(135.0));
    if (auto* v = ap->Get("divider_visible")) rs.divider_visible = v->AsBool(false);
    if (auto* v = ap->Get("orientation")) rs.orientation_vertical = (v->AsString() == "vertical");
    if (auto* v = ap->Get("hover_toolbar_enabled")) rs.hover_toolbar_enabled = v->AsBool(true);
    if (auto* v = ap->Get("hover_delay_ms")) rs.hover_delay_ms = static_cast<UINT>(v->AsNumber(140));
    if (auto* v = ap->Get("show_comment_badges")) rs.show_comment_badges = v->AsBool(false);
    if (auto* v = ap->Get("fill_style")) {
        auto fs = v->AsString();
        if (!fs.empty()) rs.fill_style = fs;
    }
    if (auto* v = ap->Get("highlight_style")) {
        auto hs = v->AsString();
        if (!hs.empty()) rs.highlight_style = hs;
    }
    if (auto* v = ap->Get("skin_id")) {
        auto th = v->AsString();
        if (!th.empty()) rs.theme_name = th;
    }

    read_color("panel_bg", rs.theme.panel_bg);
    read_color("panel_bg2", rs.theme.panel_bg2);
    read_color("panel_border", rs.theme.panel_border);
    read_color("divider_color", rs.theme.divider_color);
    read_color("preedit_text", rs.theme.preedit_text);
    read_color("text_color", rs.theme.text_color);
    read_color("label_color", rs.theme.label_color);
    read_color("comment_color", rs.theme.comment_color);
    read_color("hilite_bg", rs.theme.hilite_bg);
    read_color("hilite_border", rs.theme.hilite_border);
    read_color("hilite_text", rs.theme.hilite_text);
    read_color("hilite_label", rs.theme.hilite_label);
    read_color("accent_color", rs.theme.accent_color);
    read_color("pill_bg", rs.theme.pill_bg);
    read_color("pill_border", rs.theme.pill_border);
    read_color("pill_hover_bg", rs.theme.pill_hover_bg);
    return rs;
}

// P1-08: Exact depth-1 RFC 8259 field extractor (skips strings, escapes, and nested objects/arrays)
std::string ExtractTopLevelJsonFieldRaw(const std::string& json, const char* target_key) {
    size_t n = json.size();
    size_t i = 0;
    auto skip_ws = [&]() {
        while (i < n && std::isspace(static_cast<unsigned char>(json[i]))) ++i;
    };
    auto skip_string = [&]() -> bool {
        if (i >= n || json[i] != '"') return false;
        ++i;
        while (i < n) {
            char c = json[i++];
            if (c == '\\') {
                if (i >= n) return false;
                ++i;
            } else if (c == '"') {
                return true;
            }
        }
        return false;
    };
    auto skip_value = [&](int depth) -> bool {
        if (depth > 32) return false;
        skip_ws();
        if (i >= n) return false;
        char c = json[i];
        if (c == '"') return skip_string();
        if (c == '{' || c == '[') {
            char open_ch = c;
            char close_ch = (c == '{') ? '}' : ']';
            int d = 0;
            while (i < n) {
                char ch = json[i];
                if (ch == '"') {
                    if (!skip_string()) return false;
                    continue;
                }
                ++i;
                if (ch == open_ch) ++d;
                else if (ch == close_ch) {
                    if (--d == 0) return true;
                }
            }
            return false;
        }
        while (i < n && json[i] != ',' && json[i] != '}' && json[i] != ']' &&
               !std::isspace(static_cast<unsigned char>(json[i]))) {
            ++i;
        }
        return true;
    };

    skip_ws();
    if (i >= n || json[i] != '{') return {};
    ++i;
    const size_t key_len = std::strlen(target_key);
    while (i < n) {
        skip_ws();
        if (i >= n || json[i] == '}') return {};
        if (json[i] != '"') return {};
        size_t kstart = i + 1;
        if (!skip_string()) return {};
        size_t kend = i - 1;
        // WIN20: Support escaped JSON keys (e.g. `snap\u0073hot`) while keeping zero-alloc fast path for normal keys
        bool matched = false;
        const char* kptr = json.data() + kstart;
        const size_t raw_klen = kend - kstart;
        if (std::memchr(kptr, '\\', raw_klen) == nullptr) {
            matched = (raw_klen == key_len) && (json.compare(kstart, key_len, target_key) == 0);
        } else {
            JsonValue parsed_key;
            if (JsonParser(json.substr(kstart - 1, raw_klen + 2)).Parse(parsed_key) && std::holds_alternative<std::string>(parsed_key.data)) {
                matched = (parsed_key.AsString() == target_key);
            }
        }
        skip_ws();
        if (i >= n || json[i] != ':') return {};
        ++i;
        skip_ws();
        size_t vstart = i;
        if (matched) {
            if (i >= n || json[i] != '{') return {};
            if (!skip_value(0)) return {};
            return json.substr(vstart, i - vstart);
        }
        if (!skip_value(0)) return {};
        skip_ws();
        if (i < n && json[i] == ',') { ++i; continue; }
        if (i < n && json[i] == '}') return {};
        return {};
    }
    return {};
}

class SharedStatePublisher {
public:
    ~SharedStatePublisher() { Close(); }

    void Open() {
        std::wstring owner_sid = GetCurrentUserSidString();
        if (owner_sid.empty()) return;

        // Owner full access; AppContainer & Low-IL read-only (zero tamper risk from sandboxed apps)
        std::wstring sddl = L"D:(A;;GA;;;" + owner_sid + L")(A;;GR;;;AC)S:(ML;;NW;;;LW)";
        PSECURITY_DESCRIPTOR sd = nullptr;
        if (!ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr)) return;
        SECURITY_ATTRIBUTES sa{ sizeof(sa), sd, FALSE };
        std::wstring name = xingyu::ipc::GetSessionStateShmName();
        mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(xingyu::ipc::SharedImeState), name.c_str());
        std::wstring legacy_name = xingyu::ipc::GetLegacySessionStateShmName();
        legacy_mapping_ = CreateFileMappingW(INVALID_HANDLE_VALUE, &sa, PAGE_READWRITE, 0, sizeof(xingyu::ipc::SharedImeStateV2), legacy_name.c_str());
        LocalFree(sd);
        if (mapping_) {
            view_ = static_cast<xingyu::ipc::SharedImeState*>(MapViewOfFile(mapping_, FILE_MAP_WRITE, 0, 0, sizeof(xingyu::ipc::SharedImeState)));
            if (view_) {
                // Monotonically advance seqlock even when reopening an existing mapping across server restart
                if ((ReadAcquire(&view_->seqlock) & 1) == 0) {
                    InterlockedIncrement(&view_->seqlock); // odd = writing
                }
                MemoryBarrier();
                view_->version = xingyu::ipc::kProtocolVersion;
                view_->state_flags = static_cast<LONG>(xingyu::ipc::kRespFlagShiftSwitch);
                view_->is_composing = 0;
                view_->state_revision = 0;
                view_->owner_session_id = 0;
                view_->owner_pid = 0;
                MemoryBarrier();
                InterlockedIncrement(&view_->seqlock); // next even = stable
            }
        }
        if (legacy_mapping_) {
            legacy_view_ = static_cast<xingyu::ipc::SharedImeStateV2*>(MapViewOfFile(legacy_mapping_, FILE_MAP_WRITE, 0, 0, sizeof(xingyu::ipc::SharedImeStateV2)));
            if (legacy_view_) {
                if ((ReadAcquire(&legacy_view_->seqlock) & 1) == 0) {
                    InterlockedIncrement(&legacy_view_->seqlock); // odd = writing
                }
                MemoryBarrier();
                legacy_view_->version = xingyu::ipc::kProtocolVersion;
                legacy_view_->state_flags = static_cast<LONG>(xingyu::ipc::kRespFlagShiftSwitch);
                legacy_view_->is_composing = 0;
                legacy_view_->state_revision = 0;
                legacy_view_->owner_session_id = 0;
                MemoryBarrier();
                InterlockedIncrement(&legacy_view_->seqlock); // next even = stable
            }
        }
    }

    void BumpUiInteract() {
        if (!view_) return;
        InterlockedIncrement(&view_->ui_interact_seq);
    }

    // Must be called strictly under AppContext::tx_mu (single writer!)
    void Publish(uint32_t state_flags, bool is_composing, uint32_t state_revision, uint32_t owner_session_id, DWORD owner_pid) {
        if (view_) {
            InterlockedIncrement(&view_->seqlock); // odd = writing
            MemoryBarrier();
            view_->state_flags = static_cast<LONG>(state_flags);
            view_->is_composing = is_composing ? 1 : 0;
            view_->state_revision = static_cast<LONG>(state_revision);
            view_->owner_session_id = static_cast<LONG>(owner_session_id);
            view_->owner_pid = static_cast<LONG>(owner_pid);
            MemoryBarrier();
            InterlockedIncrement(&view_->seqlock); // even = stable
        }
        if (legacy_view_) {
            InterlockedIncrement(&legacy_view_->seqlock); // odd = writing
            MemoryBarrier();
            legacy_view_->state_flags = static_cast<LONG>(state_flags);
            legacy_view_->is_composing = is_composing ? 1 : 0;
            legacy_view_->state_revision = static_cast<LONG>(state_revision);
            legacy_view_->owner_session_id = static_cast<LONG>(owner_session_id);
            MemoryBarrier();
            InterlockedIncrement(&legacy_view_->seqlock); // even = stable
        }
    }

    void Close() {
        if (view_) { UnmapViewOfFile(view_); view_ = nullptr; }
        if (mapping_) { CloseHandle(mapping_); mapping_ = nullptr; }
        if (legacy_view_) { UnmapViewOfFile(legacy_view_); legacy_view_ = nullptr; }
        if (legacy_mapping_) { CloseHandle(legacy_mapping_); legacy_mapping_ = nullptr; }
    }

private:
    HANDLE mapping_ = nullptr;
    xingyu::ipc::SharedImeState* view_ = nullptr;
    HANDLE legacy_mapping_ = nullptr;
    xingyu::ipc::SharedImeStateV2* legacy_view_ = nullptr;
};

struct AppContext {
    FfiApi ffi;
    XingYuHandle* core = nullptr;
    // Lock hierarchy: ALWAYS acquire tx_mu BEFORE state_mu!
    std::mutex tx_mu;    // Serializes ownership checks, FFI mutations, and state publication (IPC01B/IPC07)
    mutable std::mutex state_mu; // Short UI paint snapshot lock
    xingyu::ui::CandidateWindow cand_win;
    xingyu::ui::FloatingBarWindow float_bar;
    bool cand_ready = false;
    bool float_bar_ready = false;
    xingyu::ipc::PipeServer pipe;
    SharedStatePublisher shared_state;
    std::atomic<HWND> host_hwnd{ nullptr };
    std::wstring exe_dir;
    xingyu::ui::RenderState pending_state;
    xingyu::ui::FloatingBarStatus pending_bar_status;
    xingyu::ipc::UiPolicy active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
    uint64_t active_owner_conn_id = 0;
    DWORD active_owner_pid = 0;
    DWORD last_focused_pid = 0;
    uint32_t active_owner_session_id = 0;
    uint32_t active_owner_epoch = 0;
    HWND active_owner_notify_hwnd = nullptr;
    // W06: Per-(owner, epoch) AI permission so unverified/password boxes block BOTH Tab AND floating bar AI!
    bool owner_ai_allowed = true;
    // W02 / W03: Brief reconnect grace window strictly bound to original PID, session, epoch & monotonic conn_id
    uint32_t grace_session_id = 0;
    uint32_t grace_epoch = 0;
    DWORD grace_pid = 0;
    uint64_t grace_min_conn_id = 0;
    uint64_t grace_gen = 0;
    uint64_t armed_grace_gen = 0;
    ULONGLONG grace_deadline_tick = 0;
    // W04 / W04B: Request dedup cursor & cached reply per (pid, session_id, epoch, seq)
    DWORD last_req_pid = 0;
    uint32_t last_req_session_id = 0;
    uint32_t last_req_epoch = 0;
    uint32_t last_req_seq = 0;
    xingyu::ipc::DispatchResult last_req_result;
    // W12: Sequenced mouse-click commit queue cleared ONLY after TSF acknowledges receipt
    struct PendingMouseCommit {
        uint64_t seq = 0;
        uint32_t session_id = 0;
        uint32_t epoch = 0;
        std::string utf8;
    };
    std::deque<PendingMouseCommit> pending_mouse_commits;
    // P0-08: Seed mouse commit seq with boot-tick high bits so server restarts never collide with open TSF ack cursors
    uint64_t next_mouse_commit_seq = ((GetTickCount64() & 0xFFFFFFFFULL) << 32) | 1ULL;
    uint32_t last_policy_rev = 0;
    uint32_t last_published_rev = 0;
    std::atomic<uint32_t> last_published_rev_atomic{ 0 };
    uint32_t pending_state_rev = 0;
    uint32_t last_rendered_rev = 0;
    xingyu::ipc::UiPolicy last_rendered_pol = xingyu::ipc::UiPolicy::Unknown;
    bool last_rendered_visible = false;
    int ui_render_retry_count = 0;
    bool ui_render_retry_armed = false;
    RECT pending_rect{ 360, 360, 362, 386 };
    bool has_pending_rect = false;
    bool demo_mode = false;
    bool ime_active_for_bar = false;
    HWND last_suppress_fg_hwnd = nullptr;
    bool cached_fullscreen_fg = false;
    bool cached_fullscreen_valid = false;
    std::vector<std::string> game_whitelist;
    DWORD cached_non_inline_pid = 0;
    bool cached_non_inline_result = false;
    std::atomic<bool> wake_pending{ false };
    std::atomic<bool> open_settings_pending{ false };
    std::atomic<bool> tray_menu_pending{ false };
    bool in_tray_menu = false;
    HWND tray_menu_hwnd = nullptr;
    POINT pending_tray_pt{};
    std::mutex tray_pt_mu;
    std::atomic<bool> shutting_down{ false };
    std::atomic<bool> rime_init_done{ true };
    std::atomic<bool> rime_active{ false };
    std::atomic<bool> smart_punct_after_number{ true };
    std::atomic<bool> page_mouse_wheel{ true };
    ULONGLONG last_studio_launch_tick = 0;

    static std::string ToLowerAscii(std::string s) {
        for (char& c : s) {
            if (c >= 'A' && c <= 'Z') c = static_cast<char>(c - 'A' + 'a');
        }
        return s;
    }

    static std::vector<std::string> ParseGameWhitelist(const std::string& json) {
        std::vector<std::string> out;
        JsonValue root;
        if (!JsonParser(json).Parse(root) || !root.IsObject()) return out;
        const JsonValue* ac = root.Get("app_compat");
        if (!ac || !ac->IsObject()) return out;
        const JsonValue* arr = ac->Get("non_inline_apps");
        if (!arr) return out;
        if (const auto* items = std::get_if<JsonArray>(&arr->data)) {
            for (const auto& item : *items) {
                std::string name = ToLowerAscii(item.AsString());
                if (!name.empty()) out.push_back(std::move(name));
            }
        }
        return out;
    }

    static std::string GetPidProcessBasenameLower(DWORD pid) {
        if (pid == 0) return {};
        HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!proc) return {};
        wchar_t path[1024]{};
        DWORD len = static_cast<DWORD>(std::size(path));
        std::string out;
        if (QueryFullProcessImageNameW(proc, 0, path, &len) && len > 0) {
            std::wstring full(path, len);
            auto pos = full.find_last_of(L"\\/");
            std::wstring base = (pos == std::wstring::npos) ? full : full.substr(pos + 1);
            out = ToLowerAscii(WideToUtf8(base));
        }
        CloseHandle(proc);
        return out;
    }

    static std::string GetWindowProcessBasenameLower(HWND hwnd) {
        DWORD pid = 0;
        GetWindowThreadProcessId(hwnd, &pid);
        return GetPidProcessBasenameLower(pid);
    }

    // SEC02: Verify exact canonical Windows system image path, Terminal Services session, AND
    // TokenStatistics AuthenticationId (matching either our token OR its UAC split TokenLinkedToken
    // so elevated XingYuServer accepts same-logon Medium-IL explorer/ctfmon/TextInputHost while
    // rejecting any foreign logon session).
    static bool IsTrustedWindowsShellHost(DWORD pid) {
        if (pid == 0) return false;
        DWORD my_sid = 0, peer_sid = 0;
        if (!ProcessIdToSessionId(GetCurrentProcessId(), &my_sid) ||
            !ProcessIdToSessionId(pid, &peer_sid) || my_sid != peer_sid) {
            return false;
        }
        HANDLE proc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, pid);
        if (!proc) return false;
        HANDLE my_tok = nullptr;
        HANDLE peer_tok = nullptr;
        bool auth_match = false;
        if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &my_tok) &&
            OpenProcessToken(proc, TOKEN_QUERY, &peer_tok)) {
            TOKEN_STATISTICS my_stats{};
            TOKEN_STATISTICS peer_stats{};
            DWORD len1 = 0, len2 = 0;
            if (GetTokenInformation(my_tok, TokenStatistics, &my_stats, sizeof(my_stats), &len1) &&
                GetTokenInformation(peer_tok, TokenStatistics, &peer_stats, sizeof(peer_stats), &len2)) {
                auto same_luid = [](const LUID& a, const LUID& b) {
                    return a.LowPart == b.LowPart && a.HighPart == b.HighPart;
                };
                if (same_luid(my_stats.AuthenticationId, peer_stats.AuthenticationId)) {
                    auth_match = true;
                } else {
                    TOKEN_LINKED_TOKEN linked{};
                    DWORD len_l = 0;
                    if (GetTokenInformation(my_tok, TokenLinkedToken, &linked, sizeof(linked), &len_l) && linked.LinkedToken) {
                        TOKEN_STATISTICS linked_stats{};
                        DWORD len_ls = 0;
                        if (GetTokenInformation(linked.LinkedToken, TokenStatistics, &linked_stats, sizeof(linked_stats), &len_ls)) {
                            auth_match = same_luid(linked_stats.AuthenticationId, peer_stats.AuthenticationId);
                        }
                        CloseHandle(linked.LinkedToken);
                    }
                }
            }
        }
        if (peer_tok) CloseHandle(peer_tok);
        if (my_tok) CloseHandle(my_tok);
        if (!auth_match) {
            CloseHandle(proc);
            return false;
        }

        wchar_t path[1024]{};
        DWORD len = static_cast<DWORD>(std::size(path));
        bool ok = (QueryFullProcessImageNameW(proc, 0, path, &len) != FALSE) && len > 0;
        CloseHandle(proc);
        if (!ok) return false;

        wchar_t win_dir[MAX_PATH]{};
        wchar_t sys_dir[MAX_PATH]{};
        UINT wlen = GetSystemWindowsDirectoryW(win_dir, MAX_PATH);
        UINT slen = GetSystemDirectoryW(sys_dir, MAX_PATH);
        if (wlen == 0 || slen == 0) return false;

        std::wstring img(path, len);
        std::wstring win(win_dir, wlen);
        std::wstring sys(sys_dir, slen);
        const std::wstring trusted[] = {
            win + L"\\explorer.exe",
            sys + L"\\ctfmon.exe",
            win + L"\\SystemApps\\MicrosoftWindows.Client.CBS_cw5n1h2txyewy\\TextInputHost.exe",
            win + L"\\SystemApps\\ShellExperienceHost_cw5n1h2txyewy\\ShellExperienceHost.exe",
        };
        for (const auto& t : trusted) {
            if (_wcsicmp(img.c_str(), t.c_str()) == 0) return true;
        }
        return false;
    }

    static bool IsPidInForegroundTree(DWORD client_pid) {
        if (client_pid == 0) return false;
        HWND fg = GetForegroundWindow();
        DWORD fg_pid = 0;
        if (fg) {
            GetWindowThreadProcessId(fg, &fg_pid);
        }
        wchar_t fg_cls[64]{};
        bool is_app_frame = (fg && GetClassNameW(fg, fg_cls, 64) > 0 && wcscmp(fg_cls, L"ApplicationFrameWindow") == 0);
        GUITHREADINFO gti{ sizeof(gti) };
        bool has_gti = (GetGUIThreadInfo(0, &gti) != FALSE);
        DWORD focus_pid = 0;
        if (has_gti && gti.hwndFocus) {
            GetWindowThreadProcessId(gti.hwndFocus, &focus_pid);
            if (focus_pid == client_pid) {
                return true;
            }
            // W01D: When foreground GUI thread holds an explicit hwndFocus PID, strictly require
            // matching that PID! Only allow UWP ApplicationFrameWindow -> CoreWindow fallback when
            // ApplicationFrameWindow itself owns gti.hwndFocus.
            if (focus_pid != 0 && !(is_app_frame && gti.hwndFocus == fg)) {
                return false;
            }
        }
        if (has_gti && gti.hwndActive && !(has_gti && gti.hwndFocus && focus_pid != 0)) {
            DWORD active_pid = 0;
            if (GetWindowThreadProcessId(gti.hwndActive, &active_pid) && active_pid == client_pid) {
                return true;
            }
        }
        if (!fg) return false;
        if (fg_pid != 0 && fg_pid == client_pid && !(has_gti && gti.hwndFocus && focus_pid != 0 && focus_pid != client_pid)) {
            return true;
        }
        // W01 / W01D: Only fall back to child-window check when hwndFocus was unavailable (or UWP ApplicationFrameWindow
        // itself held hwndFocus), and verify cgti.hwndFocus is strictly inside the child window (NOT root owner)!
        struct ChildMatch { DWORD target_pid; bool is_app_frame; bool found; } ctx{ client_pid, is_app_frame, false };
        EnumChildWindows(fg, [](HWND child, LPARAM lp) -> BOOL {
            auto* m = reinterpret_cast<ChildMatch*>(lp);
            if (!IsWindowVisible(child) || !IsWindowEnabled(child)) return TRUE;
            DWORD cpid = 0;
            DWORD ctid = GetWindowThreadProcessId(child, &cpid);
            if (cpid != m->target_pid || ctid == 0) return TRUE;
            if (m->is_app_frame) {
                wchar_t ccls[64]{};
                if (GetClassNameW(child, ccls, 64) == 0 || wcscmp(ccls, L"Windows.UI.Core.CoreWindow") != 0) {
                    return TRUE;
                }
            }
            GUITHREADINFO cgti{ sizeof(cgti) };
            if (GetGUIThreadInfo(ctid, &cgti) && cgti.hwndFocus != nullptr) {
                if (cgti.hwndFocus == child || IsChild(child, cgti.hwndFocus)) {
                    m->found = true;
                    return FALSE;
                }
            }
            return TRUE;
        }, reinterpret_cast<LPARAM>(&ctx));
        return ctx.found;
    }

    // Detects exclusive fullscreen DX/Vulkan games, borderless fullscreen games/videos, and whitelisted games
    // Note: Do NOT check QUNS_BUSY (fires in normal non-game desktop apps and falsely hides floating bar!)
    bool IsFullscreenOrGameForeground() const {
        QUERY_USER_NOTIFICATION_STATE quns = QUNS_ACCEPTS_NOTIFICATIONS;
        if (SUCCEEDED(SHQueryUserNotificationState(&quns))) {
            if (quns == QUNS_RUNNING_D3D_FULL_SCREEN || quns == QUNS_PRESENTATION_MODE) {
                return true;
            }
        }
        HWND fg = GetForegroundWindow();
        HWND h_host = host_hwnd.load(std::memory_order_acquire);
        if (!fg || fg == h_host || fg == cand_win.hwnd() || fg == float_bar.hwnd() || IsIconic(fg)) {
            return false;
        }
        wchar_t cls[64]{};
        if (GetClassNameW(fg, cls, 64) > 0) {
            if (wcscmp(cls, L"Progman") == 0 ||
                wcscmp(cls, L"WorkerW") == 0 ||
                wcscmp(cls, L"Shell_TrayWnd") == 0 ||
                wcscmp(cls, L"Shell_SecondaryTrayWnd") == 0 ||
                wcscmp(cls, L"NotifyIconOverflowWindow") == 0) {
                return false;
            }
        }

        // Check whitelisted game executables (covers windowed, borderless, and exclusive games)
        std::string proc_lower = GetWindowProcessBasenameLower(fg);
        if (!proc_lower.empty()) {
            std::lock_guard<std::mutex> lk(state_mu);
            for (const auto& g : game_whitelist) {
                if (g == proc_lower) return true;
            }
        }

        // Generic borderless fullscreen detection: covers entire monitor (including taskbar area)
        RECT wrc{};
        HMONITOR mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
        MONITORINFO mi{ sizeof(mi) };
        if (mon && GetMonitorInfoW(mon, &mi) && GetWindowRect(fg, &wrc)) {
            bool covers_monitor =
                wrc.left <= mi.rcMonitor.left + 2 &&
                wrc.top <= mi.rcMonitor.top + 2 &&
                wrc.right >= mi.rcMonitor.right - 2 &&
                wrc.bottom >= mi.rcMonitor.bottom - 2;
            if (covers_monitor) {
                LONG_PTR style = GetWindowLongPtrW(fg, GWL_STYLE);
                bool has_caption = (style & WS_CAPTION) == WS_CAPTION;
                // Borderless games use WS_POPUP (no caption) or non-zoomed full-monitor rect;
                // normal maximized desktop apps with titlebars stay inside rcWork (or are zoomed with caption).
                if (!has_caption || !IsZoomed(fg)) {
                    return true;
                }
            }
        }
        return false;
    }

    bool ShouldSuppressFloatingBar(xingyu::ipc::UiPolicy pol, bool is_demo, bool ime_active, bool force_recheck = false) {
        if (is_demo) return false;
        if (!ime_active) return true;
        if (pol == xingyu::ipc::UiPolicy::HostDraw) return true;
        HWND fg = GetForegroundWindow();
        if (force_recheck || !cached_fullscreen_valid || fg != last_suppress_fg_hwnd) {
            last_suppress_fg_hwnd = fg;
            cached_fullscreen_fg = IsFullscreenOrGameForeground();
            cached_fullscreen_valid = true;
        }
        return cached_fullscreen_fg;
    }

    void RefreshFloatingBarSuppressionOnUiThread(bool force_recheck) {
        if (!float_bar_ready) return;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
        bool ime_active = false;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            pol = active_ui_policy;
            is_demo = demo_mode;
            ime_active = ime_active_for_bar;
        }
        float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, is_demo, ime_active, force_recheck));
    }

    // WIN01: Thread-safe non_inline_apps matcher (respects tx_mu -> state_mu lock hierarchy; caches per PID!)
    bool IsPidInNonInlineApps(DWORD pid) {
        if (pid == 0) return false;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            if (game_whitelist.empty()) return false;
            if (cached_non_inline_pid == pid) return cached_non_inline_result;
        }
        std::string proc_lower = GetPidProcessBasenameLower(pid);
        std::lock_guard<std::mutex> lk(state_mu);
        bool matched = false;
        if (!proc_lower.empty()) {
            for (const auto& g : game_whitelist) {
                if (g == proc_lower) {
                    matched = true;
                    break;
                }
            }
        }
        cached_non_inline_pid = pid;
        cached_non_inline_result = matched;
        return matched;
    }

    uint32_t ComputeStateFlags(
        const JsonValue* snap, bool shift_switch, const std::string& cn_en_switch = {}, bool no_inline_preedit = false) const {
        uint32_t flags = xingyu::ipc::kRespFlagCapKeyWithCaret;
        if (no_inline_preedit) {
            flags |= xingyu::ipc::kRespFlagNoInlinePreedit;
        }
        if (smart_punct_after_number.load(std::memory_order_acquire)) {
            flags |= xingyu::ipc::kRespFlagSmartPunctNum;
        }
        if (!rime_active.load(std::memory_order_acquire)) {
            flags |= xingyu::ipc::kRespFlagMixedUpperStart;
        }
        if (!cn_en_switch.empty()) {
            if (cn_en_switch == "shift") {
                flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftLeft | xingyu::ipc::kRespFlagShiftRight;
            } else if (cn_en_switch == "lshift") {
                flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftLeft;
            } else if (cn_en_switch == "rshift") {
                flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftRight;
            } else if (cn_en_switch == "ctrl") {
                flags |= xingyu::ipc::kRespFlagCtrlSwitch;
            }
        } else if (shift_switch) {
            flags |= xingyu::ipc::kRespFlagShiftSwitch | xingyu::ipc::kRespFlagShiftLeft | xingyu::ipc::kRespFlagShiftRight;
        }
        if (!snap || !snap->IsObject()) return flags;
        if (auto* v = snap->Get("is_ascii_mode"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAsciiMode;
        if (auto* v = snap->Get("ai_loading"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAiLoading;
        if (auto* v = snap->Get("is_traditional"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagModeTw;
        if (auto* v = snap->Get("is_ja_mode"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagModeJa;
        if (auto* v = snap->Get("is_ascii_punct"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagAsciiPunct;
        if (auto* v = snap->Get("is_full_shape"); v && v->AsBool(false)) flags |= xingyu::ipc::kRespFlagFullShape;
        return flags;
    }

    static xingyu::ui::FloatingBarStatus ParseBarStatus(const JsonValue* snap) {
        xingyu::ui::FloatingBarStatus st{};
        if (!snap || !snap->IsObject()) return st;
        if (auto* v = snap->Get("is_ascii_mode")) st.is_ascii = v->AsBool(false);
        if (auto* v = snap->Get("is_traditional")) st.is_traditional = v->AsBool(false);
        if (auto* v = snap->Get("is_ja_mode")) st.is_ja = v->AsBool(false);
        if (auto* v = snap->Get("is_ascii_punct")) st.is_ascii_punct = v->AsBool(false);
        if (auto* v = snap->Get("is_full_shape")) st.is_full_shape = v->AsBool(false);
        if (auto* v = snap->Get("ai_loading")) st.ai_loading = v->AsBool(false);
        return st;
    }

    static xingyu::ui::FloatingBarConfig ParseFloatingBarConfig(const std::string& json) {
        xingyu::ui::FloatingBarConfig cfg{};
        JsonValue root;
        if (!JsonParser(json).Parse(root) || !root.IsObject()) return cfg;
        const JsonValue* ap = root.Get("appearance");
        if (!ap || !ap->IsObject()) return cfg;
        const JsonValue* fb = ap->Get("floating_bar");
        if (!fb || !fb->IsObject()) return cfg;
        if (auto* v = fb->Get("show_floating_bar")) cfg.show_floating_bar = v->AsBool(false);
        if (auto* v = fb->Get("auto_hide_edge")) cfg.auto_hide_edge = v->AsBool(false);
        if (auto* v = fb->Get("show_cn_en_btn")) cfg.show_cn_en_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_trad_ja_btn")) cfg.show_trad_ja_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_punct_btn")) cfg.show_punct_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_shape_btn")) cfg.show_shape_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_ai_badge_btn")) cfg.show_ai_badge_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_symbol_btn")) cfg.show_symbol_btn = v->AsBool(true);
        if (auto* v = fb->Get("show_settings_btn")) cfg.show_settings_btn = v->AsBool(true);
        return cfg;
    }

    // Must be called strictly on the UI thread!
    void ApplyRenderSettingsOnUiThread() {
        if (!core || (!ffi.get_resolved_skin_for_mode_json && !ffi.get_resolved_skin_json)) return;
        xingyu::ui::RenderSettings rs;
        bool has_rs = false;
        char* js = ffi.get_resolved_skin_for_mode_json
            ? ffi.get_resolved_skin_for_mode_json(core, IsWindowsAppsDarkTheme() ? 1 : 0)
            : ffi.get_resolved_skin_json(core);
        if (js) {
            rs = ParseResolvedSkin(std::string(js));
            ffi.free_string(js);
            has_rs = true;
        }
        if (ffi.get_settings_json) {
            if (char* sjs = ffi.get_settings_json(core)) {
                std::string settings_str(sjs);
                ffi.free_string(sjs);
                // W25: Pass real ai.enabled state to candidate window so zero-candidate hint matches actual Tab capability
                JsonValue sroot;
                if (JsonParser(settings_str).Parse(sroot) && sroot.IsObject()) {
                    if (const JsonValue* ai = sroot.Get("ai"); ai && ai->IsObject()) {
                        if (auto* en = ai->Get("enabled")) rs.ai_enabled = en->AsBool(false);
                    }
                    if (const JsonValue* inp = sroot.Get("input"); inp && inp->IsObject()) {
                        if (auto* sp = inp->Get("smart_punct_after_number")) {
                            smart_punct_after_number.store(sp->AsBool(true), std::memory_order_release);
                        }
                    }
                    if (const JsonValue* hk = sroot.Get("hotkeys"); hk && hk->IsObject()) {
                        if (auto* mw = hk->Get("page_mouse_wheel")) {
                            page_mouse_wheel.store(mw->AsBool(true), std::memory_order_release);
                        }
                    }
                }
                auto fb_cfg = ParseFloatingBarConfig(settings_str);
                auto next_wl = ParseGameWhitelist(settings_str);
                {
                    std::lock_guard<std::mutex> lk(state_mu);
                    game_whitelist = std::move(next_wl);
                    cached_non_inline_pid = 0;
                    cached_non_inline_result = false;
                }
                cached_fullscreen_valid = false;
                if (float_bar_ready) {
                    // BAR01: Compute active-IME suppression BEFORE ApplyStyle so enabled floating bar never flashes at startup!
                    RefreshFloatingBarSuppressionOnUiThread(true);
                    float_bar.ApplyStyle(fb_cfg, rs.theme, rs.panel_opacity);
                }
            }
        }
        if (has_rs) {
            cand_win.SetSettings(rs);
        }
    }

    void ScheduleUiRenderRetryLockedOnUiThread() {
        last_rendered_rev = 0;
        last_rendered_visible = false;
        HWND h = host_hwnd.load(std::memory_order_acquire);
        if (!h || ui_render_retry_armed || ui_render_retry_count >= 3) return;
        ++ui_render_retry_count;
        ui_render_retry_armed = (SetTimer(h, kUiRetryTimerId, 120, nullptr) != 0);
    }

    void ClearUiRenderRetryOnUiThread() {
        ui_render_retry_count = 0;
        HWND h = host_hwnd.load(std::memory_order_acquire);
        if (ui_render_retry_armed && h) {
            KillTimer(h, kUiRetryTimerId);
        }
        ui_render_retry_armed = false;
    }

    void ShutdownCoreSafely() {
        XingYuHandle* to_close = nullptr;
        {
            std::lock_guard<std::mutex> tx(tx_mu);
            to_close = core;
            core = nullptr;
            if (to_close && ffi.set_wake_callback) {
                ffi.set_wake_callback(to_close, nullptr, nullptr);
            }
        }
        pipe.Stop();
        if (to_close && ffi.close) {
            ffi.close(to_close);
        }
    }

    void RefreshFromCoreOnUiThread() {
        if (!core || !ffi.get_snapshot_json) return;
        xingyu::ui::RenderState snap;
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
        bool ime_active = false;
        bool applied = false;
        {
            std::lock_guard<std::mutex> tx(tx_mu);
            if (char* js = ffi.get_snapshot_json(core)) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    const JsonValue* snap_val = root.Get("snapshot");
                    if (!snap_val || !snap_val->IsObject()) snap_val = &root;
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool shift_sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    bar = ParseBarStatus(snap_val);
                    uint32_t flags = ComputeStateFlags(snap_val, shift_sw, cn_en, IsPidInNonInlineApps(active_owner_pid));
                    // IPC07: Monotonic revision guard prevents out-of-order overwrites
                    if (rev == 0 || rev >= last_published_rev) {
                        if (rev > 0) {
                            last_published_rev = rev;
                            last_published_rev_atomic.store(rev, std::memory_order_release);
                        }
                        shared_state.Publish(flags, snap.is_composing, rev, active_owner_session_id, active_owner_pid);
                        std::lock_guard<std::mutex> lk(state_mu);
                        is_demo = demo_mode;
                        pending_bar_status = bar;
                        pol = active_ui_policy;
                        ime_active = ime_active_for_bar;
                        // BAR01: While interactive Demo mode is active, keep the demo candidate snapshot
                        // visible (never overwrite with idle core snapshot while leaving demo_mode=true!).
                        if (!is_demo) {
                            pending_state = snap;
                            pending_state_rev = rev;
                        }
                        applied = true;
                    }
                }
                ffi.free_string(js);
            }
        }
        if (!applied) return;
        if (is_demo) {
            if (float_bar_ready) {
                float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, true, ime_active));
                float_bar.UpdateStatus(bar);
            }
            return;
        }
        // W14: Render candidate window FIRST (lowest latency to screen), then update floating bar
        if (!is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
            (pol == xingyu::ipc::UiPolicy::Unknown && snap.is_composing))) {
            cand_win.Hide();
            last_rendered_visible = false;
            last_rendered_rev = snap.revision;
            last_rendered_pol = pol;
            ClearUiRenderRetryOnUiThread();
        } else {
            bool want_vis = snap.is_composing && (!snap.candidates.empty() || !snap.preedit.empty());
            cand_win.UpdateState(snap);
            bool actual_vis = cand_win.IsVisible();
            if (actual_vis == want_vis) {
                last_rendered_visible = actual_vis;
                last_rendered_rev = snap.revision;
                last_rendered_pol = pol;
                ClearUiRenderRetryOnUiThread();
            } else if (want_vis) {
                ScheduleUiRenderRetryLockedOnUiThread();
            } else {
                last_rendered_rev = 0;
                last_rendered_visible = false;
            }
        }
        if (float_bar_ready) {
            float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, is_demo, ime_active));
            float_bar.UpdateStatus(bar);
        }
    }

    // Official Microsoft COM de-elevation via desktop explorer's IShellDispatch2::ShellExecute,
    // with CreateProcessWithTokenW (desktop shell token) and direct ShellExecuteW fallbacks.
    // Avoids the broken `explorer.exe "<path with spaces>"` CLI quirk on Windows 11!
    static bool LaunchExecutableDeElevated(const std::wstring& exe_path) {
        std::wstring work_dir = std::filesystem::path(exe_path).parent_path().wstring();
        // Method A: Desktop Explorer COM IShellDispatch2::ShellExecute (always launches at Medium-IL)
        {
            IShellWindows* psw = nullptr;
            if (SUCCEEDED(CoCreateInstance(CLSID_ShellWindows, nullptr, CLSCTX_LOCAL_SERVER, IID_PPV_ARGS(&psw))) && psw) {
                VARIANT vEmpty{};
                VariantInit(&vEmpty);
                VARIANT vLoc{};
                vLoc.vt = VT_I4;
                vLoc.lVal = CSIDL_DESKTOP;
                long lhwnd = 0;
                IDispatch* pdisp = nullptr;
                HRESULT hr = psw->FindWindowSW(&vLoc, &vEmpty, SWC_DESKTOP, &lhwnd, SWFO_NEEDDISPATCH, &pdisp);
                if (SUCCEEDED(hr) && pdisp) {
                    IServiceProvider* psp = nullptr;
                    if (SUCCEEDED(pdisp->QueryInterface(IID_PPV_ARGS(&psp))) && psp) {
                        IShellBrowser* psb = nullptr;
                        if (SUCCEEDED(psp->QueryService(SID_STopLevelBrowser, IID_PPV_ARGS(&psb))) && psb) {
                            IShellView* psv = nullptr;
                            if (SUCCEEDED(psb->QueryActiveShellView(&psv)) && psv) {
                                IDispatch* pdispBg = nullptr;
                                if (SUCCEEDED(psv->GetItemObject(SVGIO_BACKGROUND, IID_PPV_ARGS(&pdispBg))) && pdispBg) {
                                    IShellFolderViewDual* psfv = nullptr;
                                    if (SUCCEEDED(pdispBg->QueryInterface(IID_PPV_ARGS(&psfv))) && psfv) {
                                        IDispatch* pdispApp = nullptr;
                                        if (SUCCEEDED(psfv->get_Application(&pdispApp)) && pdispApp) {
                                            IShellDispatch2* psd = nullptr;
                                            if (SUCCEEDED(pdispApp->QueryInterface(IID_PPV_ARGS(&psd))) && psd) {
                                                BSTR bFile = SysAllocString(exe_path.c_str());
                                                VARIANT vArgs{}, vDir{}, vVerb{}, vShow{};
                                                VariantInit(&vArgs);
                                                vDir.vt = VT_BSTR;
                                                vDir.bstrVal = SysAllocString(work_dir.c_str());
                                                vVerb.vt = VT_BSTR;
                                                vVerb.bstrVal = SysAllocString(L"open");
                                                vShow.vt = VT_I4;
                                                vShow.lVal = SW_SHOWNORMAL;
                                                HRESULT hr_exec = psd->ShellExecute(bFile, vArgs, vDir, vVerb, vShow);
                                                if (bFile) SysFreeString(bFile);
                                                VariantClear(&vDir);
                                                VariantClear(&vVerb);
                                                psd->Release();
                                                pdispApp->Release();
                                                psfv->Release();
                                                pdispBg->Release();
                                                psv->Release();
                                                psb->Release();
                                                psp->Release();
                                                pdisp->Release();
                                                psw->Release();
                                                if (SUCCEEDED(hr_exec)) return true;
                                                goto try_token_fallback;
                                            }
                                            pdispApp->Release();
                                        }
                                        psfv->Release();
                                    }
                                    pdispBg->Release();
                                }
                                psv->Release();
                            }
                            psb->Release();
                        }
                        psp->Release();
                    }
                    pdisp->Release();
                }
                psw->Release();
            }
        }
    try_token_fallback:
        // Method B: Duplicate desktop shell's Medium-IL token via CreateProcessWithTokenW
        if (HWND shell_w = GetShellWindow()) {
            DWORD shell_pid = 0;
            GetWindowThreadProcessId(shell_w, &shell_pid);
            if (shell_pid != 0) {
                if (HANDLE hproc = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, shell_pid)) {
                    HANDLE htok = nullptr;
                    if (OpenProcessToken(hproc, TOKEN_DUPLICATE, &htok)) {
                        HANDLE hprim = nullptr;
                        if (DuplicateTokenEx(
                                htok,
                                TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID,
                                nullptr, SecurityImpersonation, TokenPrimary, &hprim)) {
                            STARTUPINFOW si{ sizeof(si) };
                            PROCESS_INFORMATION pi{};
                            std::wstring cmdline = L"\"" + exe_path + L"\"";
                            BOOL ok = CreateProcessWithTokenW(
                                hprim, 0, exe_path.c_str(), cmdline.data(),
                                0, nullptr, work_dir.c_str(), &si, &pi);
                            if (ok) {
                                CloseHandle(pi.hThread);
                                CloseHandle(pi.hProcess);
                                CloseHandle(hprim);
                                CloseHandle(htok);
                                CloseHandle(hproc);
                                return true;
                            }
                            CloseHandle(hprim);
                        }
                        CloseHandle(htok);
                    }
                    CloseHandle(hproc);
                }
            }
        }
        // Method C: Direct ShellExecuteW ONLY when token query succeeds AND confirms NOT elevated (R07: fail-closed
        // so elevated XingYuServer can never spawn xingyu-studio.exe at High IL if COM/token queries fail!).
        HANDLE cur_tok = nullptr;
        bool confirmed_not_elevated = false;
        if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &cur_tok)) {
            TOKEN_ELEVATION elev{};
            DWORD elen = 0;
            if (GetTokenInformation(cur_tok, TokenElevation, &elev, sizeof(elev), &elen) &&
                elev.TokenIsElevated == 0) {
                confirmed_not_elevated = true;
            }
            CloseHandle(cur_tok);
        }
        if (!confirmed_not_elevated) {
            return false;
        }
        HINSTANCE res = ShellExecuteW(nullptr, L"open", exe_path.c_str(), nullptr, work_dir.c_str(), SW_SHOWNORMAL);
        return reinterpret_cast<INT_PTR>(res) > 32;
    }

    void OpenStudioSettings() {
        open_settings_pending.store(false);
        // Bring existing Studio window to front instead of spawning duplicates
        if (HWND existing = FindWindowW(nullptr, L"星语输入法 · XingYu Studio")) {
            if (IsIconic(existing)) ShowWindow(existing, SW_RESTORE);
            else ShowWindow(existing, SW_SHOW);
            AllowSetForegroundWindow(ASFW_ANY);
            SetForegroundWindow(existing);
            BringWindowToTop(existing);
            return;
        }
        // SEC02: Coalesce & rate-limit cold launches so burst clicks/IPC cannot spawn duplicate Studio instances
        ULONGLONG now = GetTickCount64();
        if (last_studio_launch_tick != 0 && (now - last_studio_launch_tick) < 1500) {
            return;
        }
        std::wstring studio = ResolveBundledFile(exe_dir, {
            L"xingyu-studio.exe",
            L"apps\\xingyu-studio\\src-tauri\\target\\release\\xingyu-studio.exe",
            L"apps\\xingyu-studio\\src-tauri\\target\\debug\\xingyu-studio.exe",
        });
        if (!studio.empty()) {
            last_studio_launch_tick = now;
            LaunchExecutableDeElevated(studio);
        }
    }

    HWND EnsureTrayMenuOwnerHwnd() {
        if (tray_menu_hwnd && IsWindow(tray_menu_hwnd)) return tray_menu_hwnd;
        // F08: Dedicated non-WS_EX_NOACTIVATE hidden tool window so SetForegroundWindow succeeds
        // and TrackPopupMenuEx always dismisses reliably on outside clicks!
        tray_menu_hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW, L"STATIC", L"", WS_POPUP,
            -32000, -32000, 1, 1, nullptr, nullptr, GetModuleHandleW(nullptr), nullptr);
        return tray_menu_hwnd;
    }

    void ShowTrayContextMenuOnUiThread(POINT pt) {
        tray_menu_pending.store(false);
        if (in_tray_menu) {
            EndMenu();
            return;
        }
        HWND h = EnsureTrayMenuOwnerHwnd();
        if (!h) h = host_hwnd.load(std::memory_order_acquire);
        if (!h) return;
        if (pt.x == 0 && pt.y == 0) {
            GetCursorPos(&pt);
        }
        xingyu::ui::FloatingBarStatus bar{};
        std::wstring mode_badge;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            bar = pending_bar_status;
            mode_badge = pending_state.mode_badge;
        }
        HMENU menu = CreatePopupMenu();
        if (!menu) return;
        AppendMenuW(menu, MF_STRING | (!bar.is_ascii ? MF_CHECKED : 0), 101,
            bar.is_ascii ? L"切换为中文输入 (Shift)" : L"中文输入 (Shift 切英文)");
        AppendMenuW(menu, MF_STRING | (!bar.is_ascii_punct ? MF_CHECKED : 0), 102, L"中文标点");
        AppendMenuW(menu, MF_STRING | (bar.is_full_shape ? MF_CHECKED : 0), 103, L"全角字符");
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(menu, MF_STRING | (bar.is_traditional ? MF_CHECKED : 0), 104, L"台湾繁体 (Ctrl+Shift+F)");
        AppendMenuW(menu, MF_STRING | (bar.is_ja ? MF_CHECKED : 0), 105, L"完整日语 (Ctrl+Shift+J)");
        AppendMenuW(menu, MF_STRING | (mode_badge == L"名" ? MF_CHECKED : 0), 106, L"人名模式 (Ctrl+Shift+R)");
        AppendMenuW(menu, MF_STRING | (mode_badge == L"拆" ? MF_CHECKED : 0), 107, L"拆字与五笔画反查 (Shift+U)");
        AppendMenuW(menu, MF_STRING, 108, L"变音欧洲字母 (Ctrl+Shift+')");
        AppendMenuW(menu, MF_SEPARATOR, 0, nullptr);
        AppendMenuW(menu, MF_STRING, 100, L"打开星语设置中心 (XingYu Studio)…");

        HWND prev_fg = GetForegroundWindow();
        in_tray_menu = true;
        AllowSetForegroundWindow(ASFW_ANY);
        SetForegroundWindow(h);
        UINT cmd = TrackPopupMenuEx(
            menu,
            TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x, pt.y, h, nullptr);
        PostMessageW(h, WM_NULL, 0, 0);
        DestroyMenu(menu);
        in_tray_menu = false;

        // X06: Check cancellation BEFORE restoring foreground so clicking another window isn't overridden!
        if (cmd == 0) return;
        if (cmd != 100 && prev_fg && IsWindow(prev_fg) && prev_fg != h && prev_fg != host_hwnd.load(std::memory_order_acquire)) {
            AllowSetForegroundWindow(ASFW_ANY);
            SetForegroundWindow(prev_fg);
        }
        shared_state.BumpUiInteract();
        if (cmd == 100) {
            OpenStudioSettings();
            return;
        }
        unsigned int mode_cmd = 0;
        switch (cmd) {
        case 101: mode_cmd = 0; break;
        case 102: mode_cmd = 3; break;
        case 103: mode_cmd = 5; break;
        case 104: mode_cmd = 1; break;
        case 105: mode_cmd = 2; break;
        case 106: mode_cmd = 6; break;
        case 107: mode_cmd = 7; break;
        case 108: mode_cmd = 4; break;
        default: return;
        }
        if (core && ffi.toggle_mode) {
            {
                std::lock_guard<std::mutex> tx(tx_mu);
                if (shutting_down.load(std::memory_order_acquire)) return;
                if (mode_cmd == 4 || mode_cmd == 6 || mode_cmd == 7) {
                    std::lock_guard<std::mutex> lk(state_mu);
                    if (active_ui_policy == xingyu::ipc::UiPolicy::Unknown) {
                        active_ui_policy = xingyu::ipc::UiPolicy::ServerDraw;
                    }
                }
                if (char* js = ffi.toggle_mode(core, mode_cmd)) {
                    ffi.free_string(js);
                }
            }
            RefreshFromCoreOnUiThread();
        }
    }

    void ShowInteractiveDemo() {
        xingyu::ui::RenderState st;
        st.schema_id = "wanxiang_pro";
        st.raw_input = "woshi";
        st.preedit = L"wo'shi";
        st.mode_badge = L"中";
        st.is_composing = true;
        st.highlighted_index = 0;
        st.candidates = {
            { L"我是", L"", "我是", false, false },
            { L"卧室", L"", "卧室", false, false },
            { L"我市", L"", "我市", false, false },
            { L"卧式", L"", "卧式", false, false },
            { L"我事", L"", "我事", false, false },
            { L"星语✨", L"", "星语✨", false, false },
        };
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool ime_active = false;
        xingyu::ui::FloatingBarStatus bar;
        {
            std::lock_guard<std::mutex> lk(state_mu);
            demo_mode = true;
            pending_state = st;
            pol = active_ui_policy;
            ime_active = ime_active_for_bar;
            bar = pending_bar_status;
        }
        cand_win.MoveNearCaret({ 360, 320, 362, 344 });
        cand_win.UpdateState(st);
        // BAR01-A: Immediately recompute floating bar suppression when entering Demo mode!
        if (float_bar_ready) {
            float_bar.SetSuppressed(ShouldSuppressFloatingBar(pol, true, ime_active));
            float_bar.UpdateStatus(bar);
        }
    }
};

LRESULT CALLBACK HostWndProc(HWND hwnd, UINT msg, WPARAM wp, LPARAM lp) {
    auto* app = reinterpret_cast<AppContext*>(GetWindowLongPtrW(hwnd, GWLP_USERDATA));
    if (msg == WM_NCCREATE) {
        auto* cs = reinterpret_cast<CREATESTRUCTW*>(lp);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, reinterpret_cast<LONG_PTR>(cs->lpCreateParams));
        return TRUE;
    }
    if (!app) return DefWindowProcW(hwnd, msg, wp, lp);

    switch (msg) {
    case WM_XINGYU_UPDATE_UI: {
        xingyu::ui::RenderState st;
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        RECT rc{};
        bool move = false;
        bool is_demo = false;
        bool ime_active = false;
        {
            std::lock_guard<std::mutex> lk(app->state_mu);
            st = app->pending_state;
            bar = app->pending_bar_status;
            pol = app->active_ui_policy;
            rc = app->pending_rect;
            move = app->has_pending_rect;
            is_demo = app->demo_mode;
            ime_active = app->ime_active_for_bar;
            // W14: Only consume has_pending_rect when we are actually going to show/position the candidate window!
            bool will_hide = !is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
                (pol == xingyu::ipc::UiPolicy::Unknown && st.is_composing));
            if (!will_hide && move) {
                app->has_pending_rect = false;
            }
        }
        if (ime_active) {
            KillTimer(hwnd, kBarInactiveTimerId);
        }
        // P0-02 / W14: Render candidate window FIRST (lowest latency to pixels), then diff-update floating bar!
        if (!is_demo && (pol == xingyu::ipc::UiPolicy::HostDraw ||
            (pol == xingyu::ipc::UiPolicy::Unknown && st.is_composing))) {
            app->cand_win.Hide();
            app->last_rendered_visible = false;
            app->last_rendered_rev = st.revision;
            app->last_rendered_pol = pol;
            app->ClearUiRenderRetryOnUiThread();
        } else {
            bool want_vis = st.is_composing && (!st.candidates.empty() || !st.preedit.empty());
            // UI02: Verify actual live window visibility matches cached visibility before coalescing!
            bool coalesced = !is_demo && !move && st.revision > 0 &&
                st.revision == app->last_rendered_rev &&
                pol == app->last_rendered_pol &&
                want_vis == app->last_rendered_visible &&
                app->cand_win.IsVisible() == app->last_rendered_visible;
            if (!coalesced) {
                if (move) app->cand_win.MoveNearCaret(rc);
                app->cand_win.UpdateState(st);
                bool actual_vis = app->cand_win.IsVisible();
                if (actual_vis == want_vis) {
                    app->last_rendered_rev = st.revision;
                    app->last_rendered_pol = pol;
                    app->last_rendered_visible = actual_vis;
                    app->ClearUiRenderRetryOnUiThread();
                } else if (want_vis) {
                    // UI02: Render/swapchain failure hid window — invalidate cache and schedule bounded recovery retry!
                    app->ScheduleUiRenderRetryLockedOnUiThread();
                } else {
                    app->last_rendered_rev = 0;
                    app->last_rendered_visible = false;
                }
            }
        }
        if (app->float_bar_ready) {
            app->float_bar.SetSuppressed(app->ShouldSuppressFloatingBar(pol, is_demo, ime_active));
            app->float_bar.UpdateStatus(bar);
        }
        return 0;
    }
    case WM_XINGYU_AI_WAKE:
        app->wake_pending.store(false);
        app->RefreshFromCoreOnUiThread();
        return 0;
    case WM_XINGYU_UPDATE_BAR: {
        xingyu::ui::FloatingBarStatus bar;
        xingyu::ipc::UiPolicy pol = xingyu::ipc::UiPolicy::Unknown;
        bool is_demo = false;
        bool ime_active = false;
        {
            std::lock_guard<std::mutex> lk(app->state_mu);
            bar = app->pending_bar_status;
            pol = app->active_ui_policy;
            is_demo = app->demo_mode;
            ime_active = app->ime_active_for_bar;
        }
        if (ime_active) {
            KillTimer(hwnd, kBarInactiveTimerId);
        }
        if (app->float_bar_ready) {
            app->float_bar.SetSuppressed(app->ShouldSuppressFloatingBar(pol, is_demo, ime_active));
            app->float_bar.UpdateStatus(bar);
        }
        return 0;
    }
    case WM_XINGYU_BAR_MAYBE_HIDE:
        SetTimer(hwnd, kBarInactiveTimerId, kBarInactiveHideDelayMs, nullptr);
        return 0;
    case WM_XINGYU_ARM_GRACE: {
        // W02: Only UI thread manages Win32 timers, bound strictly to monotonic disconnect generation!
        uint64_t req_gen = static_cast<uint64_t>(wp);
        bool should_arm = false;
        UINT delay_ms = static_cast<UINT>(kReconnectGraceMs);
        {
            std::lock_guard<std::mutex> tx(app->tx_mu);
            if (app->shutting_down.load(std::memory_order_acquire)) return 0;
            if (app->active_owner_conn_id == 0 && app->grace_session_id != 0 && app->grace_gen == req_gen) {
                ULONGLONG now = GetTickCount64();
                delay_ms = (now >= app->grace_deadline_tick)
                    ? 1u
                    : static_cast<UINT>(std::min<ULONGLONG>(kReconnectGraceMs, app->grace_deadline_tick - now));
                app->armed_grace_gen = req_gen;
                should_arm = true;
            }
        }
        if (should_arm) {
            if (SetTimer(hwnd, kDisconnectGraceTimerId, delay_ms, nullptr) == 0) {
                // If SetTimer fails, trigger immediate check via WM_TIMER fallback
                PostMessageW(hwnd, WM_TIMER, kDisconnectGraceTimerId, 0);
            }
        }
        return 0;
    }
    case WM_XINGYU_DISARM_GRACE:
        KillTimer(hwnd, kDisconnectGraceTimerId);
        return 0;
    case WM_TIMER:
        if (wp == kBarInactiveTimerId) {
            KillTimer(hwnd, kBarInactiveTimerId);
            bool still_inactive = false;
            {
                std::lock_guard<std::mutex> tx(app->tx_mu);
                if (app->shutting_down.load(std::memory_order_acquire)) return 0;
                still_inactive = (app->active_owner_conn_id == 0 && app->grace_session_id == 0);
                if (still_inactive) {
                    std::lock_guard<std::mutex> lk(app->state_mu);
                    app->ime_active_for_bar = false;
                }
            }
            if (still_inactive) {
                app->RefreshFloatingBarSuppressionOnUiThread(true);
            }
            return 0;
        }
        if (wp == kUiRetryTimerId) {
            KillTimer(hwnd, kUiRetryTimerId);
            app->ui_render_retry_armed = false;
            PostMessageW(hwnd, WM_XINGYU_UPDATE_UI, 0, 0);
            return 0;
        }
        if (wp == kDisconnectGraceTimerId) {
            KillTimer(hwnd, kDisconnectGraceTimerId);
            bool need_refresh = false;
            {
                std::lock_guard<std::mutex> tx(app->tx_mu);
                if (app->shutting_down.load(std::memory_order_acquire)) return 0;
                // W02 / W03: Verify exact disconnect generation & deadline before expiring; clear ALL owner identity!
                if (app->active_owner_conn_id == 0 &&
                    app->grace_session_id != 0 &&
                    app->grace_gen == app->armed_grace_gen) {
                    ULONGLONG now = GetTickCount64();
                    if (now < app->grace_deadline_tick) {
                        UINT rem = static_cast<UINT>(app->grace_deadline_tick - now);
                        SetTimer(hwnd, kDisconnectGraceTimerId, std::max<UINT>(1u, rem), nullptr);
                        return 0;
                    }
                    app->grace_session_id = 0;
                    app->grace_epoch = 0;
                    app->grace_pid = 0;
                    app->grace_min_conn_id = 0;
                    app->grace_deadline_tick = 0;
                    app->active_owner_pid = 0;
                    app->active_owner_session_id = 0;
                    app->active_owner_epoch = 0;
                    app->active_owner_notify_hwnd = nullptr;
                    app->owner_ai_allowed = true;
                    app->pending_mouse_commits.clear();
                    app->last_req_pid = 0;
                    app->last_req_session_id = 0;
                    app->last_req_epoch = 0;
                    app->last_req_seq = 0;
                    app->last_req_result = {};
                    if (app->core && app->ffi.clear_composition) {
                        app->ffi.clear_composition(app->core);
                    }
                    {
                        std::lock_guard<std::mutex> lk(app->state_mu);
                        app->active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                        app->last_policy_rev = 0;
                        app->ime_active_for_bar = false;
                    }
                    need_refresh = true;
                }
            }
            if (need_refresh) {
                app->RefreshFromCoreOnUiThread();
            }
            return 0;
        }
        break;
    case WM_XINGYU_RELOAD_SETTINGS:
        app->last_rendered_rev = 0;
        app->ApplyRenderSettingsOnUiThread();
        app->RefreshFromCoreOnUiThread();
        return 0;
    case WM_XINGYU_SHOW_DEMO:
        app->last_rendered_rev = 0;
        app->ShowInteractiveDemo();
        return 0;
    case WM_XINGYU_OPEN_SETTINGS:
        // SEC03: Execute IPC-triggered OpenSettings ONLY when an authorized pending flag is armed!
        if (app->open_settings_pending.exchange(false)) {
            app->OpenStudioSettings();
        }
        return 0;
    case WM_XINGYU_SHOW_TRAY_MENU:
        if (app->tray_menu_pending.exchange(false)) {
            POINT pt{};
            {
                std::lock_guard<std::mutex> lk(app->tray_pt_mu);
                pt = app->pending_tray_pt;
            }
            app->ShowTrayContextMenuOnUiThread(pt);
        }
        return 0;
    case WM_DISPLAYCHANGE:
        app->RefreshFloatingBarSuppressionOnUiThread(true);
        return 0;
    case WM_SETTINGCHANGE:
        if (lp != 0 && _wcsicmp(reinterpret_cast<const wchar_t*>(lp), L"ImmersiveColorSet") == 0) {
            app->last_rendered_rev = 0;
            app->ApplyRenderSettingsOnUiThread();
        }
        return 0;
    case WM_QUERYENDSESSION:
        return TRUE;
    case WM_ENDSESSION:
        if (wp != 0) {
            app->shutting_down.store(true, std::memory_order_release);
            app->ShutdownCoreSafely();
            PostQuitMessage(0);
        }
        return 0;
    case WM_DESTROY:
        KillTimer(hwnd, kDisconnectGraceTimerId);
        KillTimer(hwnd, kUiRetryTimerId);
        KillTimer(hwnd, kBarInactiveTimerId);
        if (app->tray_menu_hwnd) {
            DestroyWindow(app->tray_menu_hwnd);
            app->tray_menu_hwnd = nullptr;
        }
        app->host_hwnd.store(nullptr, std::memory_order_release);
        PostQuitMessage(0);
        return 0;
    }
    return DefWindowProcW(hwnd, msg, wp, lp);
}

AppContext* g_win_event_app = nullptr;

VOID CALLBACK OnForegroundOrMoveWinEvent(
    HWINEVENTHOOK, DWORD event, HWND hwnd, LONG idObject, LONG idChild, DWORD, DWORD) {
    if (!g_win_event_app) return;
    // WIN16: For EVENT_OBJECT_LOCATIONCHANGE, filter strictly to the current foreground top-level window
    // so programmatic fullscreen toggles (F11 / games / video players) update FloatingBar with zero churn!
    if (event == EVENT_OBJECT_LOCATIONCHANGE) {
        if (idObject != OBJID_WINDOW || idChild != CHILDID_SELF || !hwnd) return;
        if (hwnd != GetForegroundWindow()) return;
    }
    g_win_event_app->RefreshFloatingBarSuppressionOnUiThread(true);
}

void OnCoreWake(void* userdata, uint64_t) {
    auto* app = static_cast<AppContext*>(userdata);
    if (!app) return;
    HWND h = app->host_hwnd.load(std::memory_order_acquire);
    if (!h) return;
    if (!app->wake_pending.exchange(true)) {
        if (!PostMessageW(h, WM_XINGYU_AI_WAKE, 0, 0)) {
            app->wake_pending.store(false);
        }
    }
}

} // namespace

int WINAPI wWinMain(HINSTANCE hinst, HINSTANCE, PWSTR cmdline, int) {
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);

    // Sogou/MS-Pinyin grade scheduling: keep IME engine responsive under heavy CPU load
    // and opt out of Windows 11 EcoQoS background throttling (since IME windows are WS_EX_NOACTIVATE).
    if (!SetPriorityClass(GetCurrentProcess(), HIGH_PRIORITY_CLASS)) {
        SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);
    }
    {
        PROCESS_POWER_THROTTLING_STATE pts{};
        pts.Version = PROCESS_POWER_THROTTLING_CURRENT_VERSION;
        pts.ControlMask = PROCESS_POWER_THROTTLING_EXECUTION_SPEED | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION;
        pts.StateMask = 0;
        SetProcessInformation(GetCurrentProcess(), ProcessPowerThrottling, &pts, sizeof(pts));
    }

    // WIN04: Yield immediately (<1ms) if Setup holds .xingyu_install.lock and has not authorized elevated launch,
    // blocking premature respawns from older in-memory TSF DLLs before touching mutex, FFI, Rime, or pipe.
    if (ShouldYieldToInstallLock(GetExeDir())) {
        return 0;
    }

    // P0-03: Enforce single instance across Medium-IL and elevated instances using owner-SID + Low-IL DACL
    // AND fail closed when ERROR_ACCESS_DENIED indicates an elevated instance already holds the mutex!
    HANDLE single_mutex = nullptr;
    {
        std::wstring owner_sid = GetCurrentUserSidString();
        PSECURITY_DESCRIPTOR sd = nullptr;
        SECURITY_ATTRIBUTES sa{};
        SECURITY_ATTRIBUTES* psa = nullptr;
        if (!owner_sid.empty()) {
            std::wstring sddl = L"D:(A;;GA;;;" + owner_sid + L")S:(ML;;NW;;;LW)";
            if (ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.c_str(), SDDL_REVISION_1, &sd, nullptr)) {
                sa = { sizeof(sa), sd, FALSE };
                psa = &sa;
            }
        }
        single_mutex = CreateMutexW(psa, FALSE, L"Local\\XingYuIME_Server_v1");
        DWORD err = GetLastError();
        if (sd) LocalFree(sd);
        if ((single_mutex && err == ERROR_ALREADY_EXISTS) ||
            (!single_mutex && err == ERROR_ACCESS_DENIED)) {
            if (cmdline && wcsstr(cmdline, L"--demo") != nullptr) {
                SendPipeSignalToExistingInstance(xingyu::ipc::MsgType::ShowDemo);
            }
            if (single_mutex) CloseHandle(single_mutex);
            return 0;
        }
    }

    CoInitializeEx(nullptr, COINIT_APARTMENTTHREADED);
    int exit_code = 0;
    {
    AppContext app;
    app.exe_dir = GetExeDir();
    std::wstring ffi_path = ResolveBundledFile(app.exe_dir, {
        L"xingyu_ffi.dll",
        L"target\\release\\xingyu_ffi.dll",
    });
    bool ffi_ok = !ffi_path.empty() && app.ffi.Load(ffi_path);
    std::wstring local_data = GetLocalDataDirW();
    if (ffi_ok && app.ffi.open) {
        std::string data_dir = WideToUtf8(local_data);
        app.core = app.ffi.open(data_dir.c_str());
    }
    // Fail-closed: NEVER stay alive holding the single-instance mutex or named pipe without a live Rust core!
    // Prevents an upgrade-race spawn (while xingyu_ffi.dll is temporarily moved aside) from wedging the IME.
    if (!ffi_ok || !app.core) {
        if (app.ffi.mod) {
            FreeLibrary(app.ffi.mod);
            app.ffi.mod = nullptr;
        }
        exit_code = 2;
    } else {
    // WIN04: Resolve optional bundled BSD-3-Clause librime.dll path up front, but mount it on a background thread
    // AFTER Named Pipe startup so Ping / GracefulShutdown / built-in Rust IME are live in <0.4s even on heavy Rime upgrades!
    std::string rime_dll_utf8;
    std::string rime_shared_utf8;
    std::string rime_user_utf8;
    if (app.core && app.ffi.attach_rime) {
        std::wstring rime_dll = ResolveBundledFile(app.exe_dir, {
            L"runtime\\rime.dll",
            L"rime.dll",
        });
        if (rime_dll.empty()) {
            std::wstring local_rime = local_data + L"\\runtime\\rime.dll";
            if (std::filesystem::is_regular_file(local_rime)) {
                rime_dll = local_rime;
            }
        }
        if (!rime_dll.empty()) {
            std::filesystem::path rime_dir = std::filesystem::path(rime_dll).parent_path();
            std::wstring shared_dir = (rime_dir / L"data").wstring();
            std::wstring user_dir = local_data + L"\\rime_user";
            rime_dll_utf8 = WideToUtf8(rime_dll);
            rime_shared_utf8 = WideToUtf8(shared_dir);
            rime_user_utf8 = WideToUtf8(user_dir);
        }
    }

    // Hidden top-level host window (receives WM_DISPLAYCHANGE / WM_SETTINGCHANGE / WM_ENDSESSION cleanly, zero tray/taskbar UI)
    WNDCLASSEXW hwc{ sizeof(hwc) };
    hwc.lpfnWndProc = HostWndProc;
    hwc.hInstance = hinst;
    hwc.lpszClassName = L"XingYuServerHostV1";
    RegisterClassExW(&hwc);
    HWND host_w = CreateWindowExW(
        WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
        L"XingYuServerHostV1", L"XingYuServer",
        WS_POPUP,
        0, 0, 0, 0,
        nullptr, nullptr, hinst, &app);
    app.host_hwnd.store(host_w, std::memory_order_release);

    app.shared_state.Open();
    // W09 + R2-13: Distinguish HWND creation from transient D3D/DComp device readiness so recovery timer stays active!
    app.cand_ready = app.cand_win.Create(hinst);
    if (!app.cand_ready) {
        app.cand_win.Hide();
    }
    app.float_bar.Create(hinst);
    app.float_bar_ready = (app.float_bar.hwnd() != nullptr);
    app.ApplyRenderSettingsOnUiThread();
    app.RefreshFromCoreOnUiThread();

    // P1-06 + WIN16: Event-driven foreground, move/size-end & foreground location-change hooks replace 250ms polling
    g_win_event_app = &app;
    HWINEVENTHOOK fg_hook = SetWinEventHook(
        EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, nullptr,
        OnForegroundOrMoveWinEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    HWINEVENTHOOK move_hook = SetWinEventHook(
        EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, nullptr,
        OnForegroundOrMoveWinEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
    HWINEVENTHOOK loc_hook = SetWinEventHook(
        EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE, nullptr,
        OnForegroundOrMoveWinEvent, 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);

    if (app.core && app.ffi.set_wake_callback) {
        app.ffi.set_wake_callback(app.core, &OnCoreWake, &app);
    }

    // Wire Floating Status Bar interactive actions directly into xingyu-core (serialized under tx_mu)
    app.float_bar.on_action = [&](const std::string& action) {
        app.shared_state.BumpUiInteract();
        if (action == "settings") {
            app.OpenStudioSettings();
            return;
        }
        if (action == "hide_bar") {
            // BAR02: Use serialized cross-process read-modify-write via Rust core ("set_floating_bar")
            // so right-click Hide NEVER overwrites concurrent Studio edits or custom phrases!
            bool saved = false;
            if (app.core && app.ffi.candidate_action) {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) return;
                if (char* js = app.ffi.candidate_action(app.core, "set_floating_bar", "", "false", "", 0, "")) {
                    JsonValue root;
                    if (JsonParser(js).Parse(root) && root.IsObject()) {
                        if (auto* okv = root.Get("ok")) saved = okv->AsBool(false);
                    }
                    app.ffi.free_string(js);
                }
            }
            if (saved) {
                app.RefreshFromCoreOnUiThread();
            }
            app.ApplyRenderSettingsOnUiThread();
            return;
        }
        if (!app.core) return;
        if (action == "ai") {
            bool triggered = false;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) return;
                // W06: Enforce the EXACT same per-(owner, epoch) AI permission as Tab so unverified/password boxes cannot leak via FloatingBar!
                if (app.active_owner_conn_id != 0 && app.owner_ai_allowed && app.ffi.trigger_ai) {
                    if (char* js = app.ffi.trigger_ai(app.core, "")) {
                        app.ffi.free_string(js);
                        triggered = true;
                    }
                    // UI01: Ensure ServerDraw when floating bar initiates composition while idle
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    if (app.active_ui_policy == xingyu::ipc::UiPolicy::Unknown) {
                        app.active_ui_policy = xingyu::ipc::UiPolicy::ServerDraw;
                    }
                }
            }
            if (triggered) {
                app.RefreshFromCoreOnUiThread();
            }
            return;
        }
        if (!app.ffi.toggle_mode) return;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            unsigned int cmd = 0;
            if (action == "toggle_cn_en") cmd = 0;
            else if (action == "cycle_lang") {
                bool is_trad = false, is_ja = false;
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    is_trad = app.pending_bar_status.is_traditional;
                    is_ja = app.pending_bar_status.is_ja;
                }
                if (!is_trad && !is_ja) cmd = 1;
                else if (is_trad && !is_ja) cmd = 2;
                else {
                    if (char* js = app.ffi.toggle_mode(app.core, 2)) app.ffi.free_string(js);
                    if (app.ffi.get_snapshot_json) {
                        if (char* sjs = app.ffi.get_snapshot_json(app.core)) {
                            JsonValue root;
                            if (JsonParser(sjs).Parse(root) && root.IsObject()) {
                                auto bar = AppContext::ParseBarStatus(root.Get("snapshot"));
                                if (bar.is_traditional) {
                                    if (char* js2 = app.ffi.toggle_mode(app.core, 1)) app.ffi.free_string(js2);
                                }
                            }
                            app.ffi.free_string(sjs);
                        }
                    }
                    goto done_float_action;
                }
            } else if (action == "toggle_punct") cmd = 3;
            else if (action == "toggle_shape") cmd = 5;
            else if (action == "accent") {
                cmd = 4;
                // UI01: Promote Unknown -> ServerDraw so idle floating-bar accent picker renders immediately!
                std::lock_guard<std::mutex> lk(app.state_mu);
                if (app.active_ui_policy == xingyu::ipc::UiPolicy::Unknown) {
                    app.active_ui_policy = xingyu::ipc::UiPolicy::ServerDraw;
                }
            } else {
                return;
            }
            if (char* js = app.ffi.toggle_mode(app.core, cmd)) {
                app.ffi.free_string(js);
            }
        }
    done_float_action:
        app.RefreshFromCoreOnUiThread();
    };

    app.cand_win.on_open_settings = [&]() {
        app.shared_state.BumpUiInteract();
        app.OpenStudioSettings();
    };

    app.cand_win.on_scroll_page = [&](int dir) {
        if (!app.page_mouse_wheel.load(std::memory_order_acquire)) return;
        app.shared_state.BumpUiInteract();
        {
            std::lock_guard<std::mutex> lk(app.state_mu);
            if (app.demo_mode) return;
        }
        if (!app.core || !app.ffi.process_key) return;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0) return;
            int kc = (dir > 0) ? 0xFF56 : 0xFF55; // X11 Page_Down / Page_Up
            if (char* js = app.ffi.process_key(app.core, kc, 0)) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = app.ComputeStateFlags(snap_val, sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id, app.active_owner_pid);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                    }
                }
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
        }
    };

    app.cand_win.on_render_failed = [&]() {
        // UI02: Invalidate coalescing cache and trigger bounded deduplicated recovery retry
        app.ScheduleUiRenderRetryLockedOnUiThread();
    };

    // Wire hover micro-toolbar clicks straight into xingyu-core CRDT store!
    app.cand_win.on_hover_action = [&](const xingyu::ui::HoverActionEvent& ev) {
        app.shared_state.BumpUiInteract();
        bool is_demo = false;
        {
            std::lock_guard<std::mutex> lk(app.state_mu);
            is_demo = app.demo_mode;
        }
        if (is_demo) {
            if (ev.action == "reset") {
                app.ShowInteractiveDemo();
                return;
            }
            xingyu::ui::RenderState updated;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                auto& cands = app.pending_state.candidates;
                if (ev.candidate_index < 0 || ev.candidate_index >= static_cast<int>(cands.size())) return;
                if (ev.action == "pin") {
                    auto item = cands[ev.candidate_index];
                    item.is_pinned = true;
                    cands.erase(cands.begin() + ev.candidate_index);
                    cands.insert(cands.begin(), std::move(item));
                } else if (ev.action == "delete") {
                    cands.erase(cands.begin() + ev.candidate_index);
                } else if (ev.action == "up" && ev.candidate_index > 0) {
                    std::swap(cands[ev.candidate_index], cands[ev.candidate_index - 1]);
                } else if (ev.action == "down" && ev.candidate_index + 1 < static_cast<int>(cands.size())) {
                    std::swap(cands[ev.candidate_index], cands[ev.candidate_index + 1]);
                }
                updated = app.pending_state;
            }
            app.cand_win.UpdateState(updated);
            return;
        }
        if (!app.core || !app.ffi.candidate_action) return;
        if (ev.word_utf8.empty()) return;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            // W12: Block hover-toolbar preference mutation during disconnect grace period (no active owner connection)
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0) return;
            // RUST01: Use exact rendered candidate identity captured from CandidateWindow frame
            if (char* js = app.ffi.candidate_action(
                    app.core, ev.action.c_str(), ev.schema_id.c_str(), ev.raw_input.c_str(),
                    ev.word_utf8.c_str(), ev.candidate_index + 1, ev.neighbor_utf8.c_str())) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = app.ComputeStateFlags(snap_val, sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id, app.active_owner_pid);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                    }
                }
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
        }
    };

    app.cand_win.on_select_candidate = [&](int idx, uint32_t rendered_rev) {
        app.shared_state.BumpUiInteract();
        bool is_demo = false;
        {
            std::lock_guard<std::mutex> lk(app.state_mu);
            is_demo = app.demo_mode;
        }
        if (is_demo) {
            // BAR01: Clear demo_mode on exit and immediately recompute floating bar visibility!
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.demo_mode = false;
            }
            app.cand_win.Hide();
            app.last_rendered_rev = 0;
            app.last_rendered_visible = false;
            app.RefreshFloatingBarSuppressionOnUiThread(true);
            return;
        }
        if (!app.core || (!app.ffi.select_candidate_rev && !app.ffi.select_candidate)) return;
        std::string commit;
        HWND notify_hwnd = nullptr;
        uint32_t owner_sid = 0;
        uint32_t owner_epoch = 0;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (app.shutting_down.load(std::memory_order_acquire)) return;
            // W12: Disable mouse clicks when disconnected or missing verified owner TSF notify window (zero unsafe SendInput fallback!)
            if (app.active_owner_conn_id == 0 || app.active_owner_session_id == 0 ||
                app.active_owner_pid == 0 || !app.active_owner_notify_hwnd || !IsWindow(app.active_owner_notify_hwnd)) {
                app.cand_win.Hide();
                app.last_rendered_rev = 0;
                app.last_rendered_visible = false;
                return;
            }
            if (!AppContext::IsPidInForegroundTree(app.active_owner_pid)) {
                app.cand_win.Hide();
                app.last_rendered_rev = 0;
                app.last_rendered_visible = false;
                return;
            }
            owner_sid = app.active_owner_session_id;
            owner_epoch = app.active_owner_epoch;
            notify_hwnd = app.active_owner_notify_hwnd;
            // R2-12: Backpressure before calling FFI select_candidate so unacknowledged mouse commits are NEVER evicted!
            if (app.pending_mouse_commits.size() >= 16) {
                PostMessageW(notify_hwnd, g_wm_drain_commit, owner_sid, owner_epoch);
                return;
            }
            char* js = app.ffi.select_candidate_rev
                ? app.ffi.select_candidate_rev(app.core, idx, rendered_rev)
                : app.ffi.select_candidate(app.core, idx);
            if (js) {
                JsonValue root;
                if (JsonParser(js).Parse(root) && root.IsObject()) {
                    if (auto* cv = root.Get("commit"); cv && !cv->IsNull()) {
                        commit = cv->AsString();
                    }
                    const JsonValue* snap_val = root.Get("snapshot");
                    uint32_t rev = root.Get("revision") ? static_cast<uint32_t>(root.Get("revision")->AsNumber(0)) : 0;
                    bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                    std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                    auto snap = ParseSnapshotObj(snap_val);
                    snap.revision = rev;
                    auto bar = AppContext::ParseBarStatus(snap_val);
                    uint32_t flags = app.ComputeStateFlags(snap_val, sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                    if (!commit.empty()) {
                        app.pending_mouse_commits.push_back({
                            app.next_mouse_commit_seq++,
                            owner_sid,
                            owner_epoch,
                            commit
                        });
                        flags |= xingyu::ipc::kRespFlagPendingCommit;
                    }
                    if (rev >= app.last_published_rev) {
                        if (rev > 0) app.last_published_rev = rev;
                        app.shared_state.Publish(flags, snap.is_composing, rev, app.active_owner_session_id, app.active_owner_pid);
                        std::lock_guard<std::mutex> lk(app.state_mu);
                        app.pending_state = std::move(snap);
                        app.pending_state_rev = rev;
                        app.pending_bar_status = bar;
                        if (!app.pending_state.is_composing && app.active_ui_policy == xingyu::ipc::UiPolicy::HostDraw) {
                            app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                        }
                    }
                }
                app.ffi.free_string(js);
            }
        }
        if (!commit.empty() && notify_hwnd && IsWindow(notify_hwnd)) {
            PostMessageW(notify_hwnd, g_wm_drain_commit, owner_sid, owner_epoch);
        }
        if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
            PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
        }
    };

    // ALL helpers below MUST be called while holding app.tx_mu (IPC01/IPC01B/IPC05/IPC06/IPC07)!
    auto is_valid_grace_reconnect_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr, bool allow_higher_epoch = false) -> bool {
        bool epoch_ok = allow_higher_epoch
            ? (hdr.context_epoch >= app.grace_epoch)
            : (hdr.context_epoch == app.grace_epoch);
        return app.active_owner_conn_id == 0 &&
            app.grace_session_id != 0 &&
            app.grace_session_id == hdr.session_id &&
            epoch_ok &&
            app.grace_pid != 0 &&
            app.grace_pid == client_pid &&
            conn_id > app.grace_min_conn_id &&
            GetTickCount64() <= app.grace_deadline_tick;
    };

    auto clear_grace_locked = [&]() {
        app.grace_session_id = 0;
        app.grace_epoch = 0;
        app.grace_pid = 0;
        app.grace_min_conn_id = 0;
        app.grace_deadline_tick = 0;
        ++app.grace_gen;
        if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
            PostMessageW(h, WM_XINGYU_DISARM_GRACE, 0, 0);
        }
    };

    auto clear_last_req_locked = [&]() {
        app.last_req_pid = 0;
        app.last_req_session_id = 0;
        app.last_req_epoch = 0;
        app.last_req_seq = 0;
        app.last_req_result = {};
    };

    auto is_verified_foreground_locked = [&](DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        if (client_pid == 0) return false;
        // W01 / Upgrade compat: Always require kernel-verified foreground PID/tree!
        // Enforce client-side foreground-thread bit strictly when client advertises kReqFlagFgAware;
        // legacy in-memory pre-upgrade XingYuTSF.dlls omit kReqFlagFgAware and rely on kernel PID verification.
        if ((hdr.flags & xingyu::ipc::kReqFlagFgAware) != 0 &&
            (hdr.flags & xingyu::ipc::kReqFlagForegroundThread) == 0) {
            return false;
        }
        return AppContext::IsPidInForegroundTree(client_pid);
    };

    // IPC05 / W03 / W04C: Bind ownership strictly to (pid, session_id, exact context_epoch) and conn_id >= active_owner_conn_id
    // (atomically migrating active_owner_conn_id when a fresh retry pipe arrives before old disconnect callback fires!);
    // only FocusOut/CancelComposition allow higher epoch (including across grace reconnect)!
    auto is_owner_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr, bool allow_higher_epoch = false) -> bool {
        if (conn_id == 0 || hdr.session_id == 0) return false;
        bool epoch_ok = allow_higher_epoch
            ? (hdr.context_epoch >= app.active_owner_epoch)
            : (hdr.context_epoch == app.active_owner_epoch);
        if (app.active_owner_conn_id != 0 &&
            conn_id >= app.active_owner_conn_id &&
            app.active_owner_pid == client_pid &&
            app.active_owner_session_id == hdr.session_id &&
            epoch_ok) {
            app.active_owner_conn_id = conn_id;
            return true;
        }
        if (is_valid_grace_reconnect_locked(conn_id, client_pid, hdr, allow_higher_epoch)) {
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            clear_grace_locked();
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
            }
            return true;
        }
        return false;
    };

    auto can_mutate_locked = [&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr) -> bool {
        if (conn_id == 0 || hdr.session_id == 0) return false;
        // W03 / W04D: Reject stale replaced conn_id or older epoch ONLY for the SAME (pid, session_id)!
        bool same_active_identity = (app.active_owner_pid == client_pid && app.active_owner_session_id == hdr.session_id);
        bool same_grace_identity = (app.grace_pid == client_pid && app.grace_session_id == hdr.session_id);
        if ((same_active_identity &&
             (hdr.context_epoch < app.active_owner_epoch ||
              (app.active_owner_conn_id != 0 && conn_id < app.active_owner_conn_id))) ||
            (app.active_owner_conn_id == 0 && same_grace_identity &&
             (hdr.context_epoch < app.grace_epoch || conn_id <= app.grace_min_conn_id))) {
            return false;
        }
        if (app.active_owner_conn_id == 0) {
            if (is_valid_grace_reconnect_locked(conn_id, client_pid, hdr)) {
                app.active_owner_conn_id = conn_id;
                app.active_owner_pid = client_pid;
                app.active_owner_session_id = hdr.session_id;
                app.active_owner_epoch = hdr.context_epoch;
                clear_grace_locked();
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.ime_active_for_bar = true;
                }
                return true;
            }
            // W01: Require verified foreground for any non-grace ownership claim (blocks background process hijack!)
            if (!is_verified_foreground_locked(client_pid, hdr)) {
                return false;
            }
            if (app.grace_session_id != 0 && app.core && app.ffi.clear_composition) {
                app.ffi.clear_composition(app.core);
            }
            clear_grace_locked();
            clear_last_req_locked();
            app.pending_mouse_commits.clear();
            app.active_owner_notify_hwnd = nullptr;
            app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
            }
            if (client_pid != app.last_focused_pid) {
                std::string proc_name = AppContext::GetPidProcessBasenameLower(client_pid);
                if (app.core && app.ffi.focus_app && !proc_name.empty()) {
                    if (char* fjs = app.ffi.focus_app(app.core, proc_name.c_str())) {
                        app.ffi.free_string(fjs);
                    }
                }
                app.last_focused_pid = client_pid;
            }
            return true;
        }
        if (app.active_owner_session_id == hdr.session_id &&
            app.active_owner_pid == client_pid &&
            hdr.context_epoch >= app.active_owner_epoch &&
            conn_id >= app.active_owner_conn_id) {
            bool epoch_advanced = (hdr.context_epoch > app.active_owner_epoch);
            if (epoch_advanced) {
                if (app.core && app.ffi.clear_composition) {
                    app.ffi.clear_composition(app.core);
                }
                clear_last_req_locked();
                app.pending_mouse_commits.clear();
                app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            }
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_epoch = hdr.context_epoch;
            return true;
        }
        // W01: Kernel-verified foreground PID + foreground thread auto-takeover!
        if (is_verified_foreground_locked(client_pid, hdr)) {
            bool switching_session = (app.active_owner_pid != client_pid || app.active_owner_session_id != hdr.session_id);
            bool switching_app = (app.active_owner_pid != 0 && app.active_owner_pid != client_pid);
            if (switching_session && app.core && app.ffi.clear_composition) {
                app.ffi.clear_composition(app.core);
            }
            clear_last_req_locked();
            app.pending_mouse_commits.clear();
            app.active_owner_notify_hwnd = nullptr;
            app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
                if (switching_session) {
                    app.last_policy_rev = 0;
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                }
            }
            if (switching_app || client_pid != app.last_focused_pid) {
                std::string proc_name = AppContext::GetPidProcessBasenameLower(client_pid);
                if (app.core && app.ffi.focus_app && !proc_name.empty()) {
                    if (char* fjs = app.ffi.focus_app(app.core, proc_name.c_str())) {
                        app.ffi.free_string(fjs);
                    }
                }
                app.last_focused_pid = client_pid;
            }
            return true;
        }
        return false;
    };

    auto fill_authentic_flags_locked = [&](xingyu::ipc::DispatchResult& out) {
        if (!app.core || !app.ffi.get_snapshot_json) return;
        if (char* js = app.ffi.get_snapshot_json(app.core)) {
            JsonValue root;
            if (JsonParser(js).Parse(root) && root.IsObject()) {
                bool sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
                std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
                out.state_flags = app.ComputeStateFlags(root.Get("snapshot"), sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
                if (auto* rv = root.Get("revision")) out.state_revision = static_cast<uint32_t>(rv->AsNumber(0));
            }
            app.ffi.free_string(js);
        }
    };

    auto publish_from_ffi_locked = [&](const xingyu::ipc::RequestHeader& hdr, const char* js, xingyu::ipc::DispatchResult& out, bool force_snapshot, bool update_policy, bool force_publish) {
        if (!js) return;
        std::string raw(js);
        JsonValue root;
        if (!JsonParser(raw).Parse(root) || !root.IsObject()) return;
        if (auto* hv = root.Get("handled")) out.handled = hv->AsBool(false);
        if (auto* cv = root.Get("commit"); cv && !cv->IsNull()) out.commit_utf8 = cv->AsString();
        if (auto* rv = root.Get("revision")) out.state_revision = static_cast<uint32_t>(rv->AsNumber(0));
        bool shift_sw = root.Get("shift_switch") ? root.Get("shift_switch")->AsBool(true) : true;
        std::string cn_en = root.Get("cn_en_switch") ? root.Get("cn_en_switch")->AsString() : std::string();
        const JsonValue* snap_val = root.Get("snapshot");
        auto snap = ParseSnapshotObj(snap_val);
        snap.revision = out.state_revision;
        auto bar = AppContext::ParseBarStatus(snap_val);
        out.is_composing = snap.is_composing;
        out.state_flags = app.ComputeStateFlags(snap_val, shift_sw, cn_en, app.IsPidInNonInlineApps(app.active_owner_pid));
        if (snap_val && snap_val->IsObject()) {
            if (auto* pv = snap_val->Get("preedit")) out.preedit_utf8 = pv->AsString();
        }
        auto pol = static_cast<xingyu::ipc::UiPolicy>(hdr.ui_policy);
        bool want_snap = force_snapshot ||
            (hdr.flags & xingyu::ipc::kReqFlagWantSnapshot) != 0 ||
            (out.is_composing && (pol == xingyu::ipc::UiPolicy::Unknown || pol == xingyu::ipc::UiPolicy::HostDraw));
        if (want_snap) {
            out.snapshot_json = ExtractTopLevelJsonFieldRaw(raw, "snapshot");
        }
        // IPC07: Monotonic publication under tx_mu guarantees zero out-of-order overwrites!
        if (force_publish || out.state_revision == 0 || out.state_revision >= app.last_published_rev) {
            if (out.state_revision > 0) {
                app.last_published_rev = out.state_revision;
                app.last_published_rev_atomic.store(out.state_revision, std::memory_order_release);
            }
            app.shared_state.Publish(out.state_flags, out.is_composing, out.state_revision, app.active_owner_session_id, app.active_owner_pid);
            std::lock_guard<std::mutex> lk(app.state_mu);
            app.demo_mode = false;
            if (!out.is_composing) {
                // P0-05: Reset HostDraw -> Unknown so idle floating bar restores, but keep ServerDraw sticky across words!
                if (app.active_ui_policy == xingyu::ipc::UiPolicy::HostDraw) {
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                }
            } else if (update_policy) {
                app.active_ui_policy = pol;
            }
            app.pending_state = std::move(snap);
            app.pending_state_rev = out.state_revision;
            app.pending_bar_status = bar;
        }
    };

    // P0-03: Start Named Pipe IPC v2 server and fail closed if another instance already owns the pipe!
    bool pipe_ok = app.pipe.Start([&](uint64_t conn_id, DWORD client_pid, const xingyu::ipc::RequestHeader& hdr, const std::vector<uint8_t>& payload) -> xingyu::ipc::DispatchResult {
        xingyu::ipc::DispatchResult out{};
        auto type = static_cast<xingyu::ipc::MsgType>(hdr.type);
        // Admin/Studio control messages permitted with session_id == 0
        if (type == xingyu::ipc::MsgType::Ping) {
            // WIN04: Completely lock-free Ping guarantees <1ms installer/health responsiveness even during Rime warmup!
            out.handled = true;
            out.state_flags |= xingyu::ipc::kRespFlagCapGracefulFlush | xingyu::ipc::kRespFlagCapKeyWithCaret;
            out.state_revision = app.last_published_rev_atomic.load(std::memory_order_acquire);
            return out;
        }
        if (type == xingyu::ipc::MsgType::ShowDemo) {
            if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                PostMessageW(h, WM_XINGYU_SHOW_DEMO, 0, 0);
            }
            out.handled = true;
            return out;
        }
        if (type == xingyu::ipc::MsgType::FlushUserFreq || type == xingyu::ipc::MsgType::GracefulShutdown) {
            // APP01-B / WIN02-E: Hold tx_mu across shutdown freeze, synchronous flush, and WM_CLOSE delivery!
            // Once GracefulShutdown succeeds, shutting_down stays permanently true (idempotent on duplicate calls,
            // never re-running flush or clearing shutting_down so NO new writes can sneak in before process exit!).
            bool ok = false;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) {
                    out.handled = (type == xingyu::ipc::MsgType::GracefulShutdown);
                    return out;
                }
                if (type == xingyu::ipc::MsgType::GracefulShutdown) {
                    app.shutting_down.store(true, std::memory_order_release);
                }
                if (app.core && app.ffi.flush_user_freq) {
                    ok = (app.ffi.flush_user_freq(app.core) != 0);
                }
                if (type == xingyu::ipc::MsgType::GracefulShutdown) {
                    if (ok) {
                        HWND h = app.host_hwnd.load(std::memory_order_acquire);
                        if (!h || PostMessageW(h, WM_CLOSE, 0, 0) == FALSE) {
                            ok = false;
                            app.shutting_down.store(false, std::memory_order_release);
                        }
                    } else {
                        app.shutting_down.store(false, std::memory_order_release);
                    }
                }
            }
            out.handled = ok;
            return out;
        }

        if (type == xingyu::ipc::MsgType::ReloadSettings) {
            bool ok = false;
            {
                std::lock_guard<std::mutex> tx(app.tx_mu);
                if (app.shutting_down.load(std::memory_order_acquire)) {
                    out.handled = false;
                    return out;
                }
                if (app.core && app.ffi.reload_settings) {
                    ok = (app.ffi.reload_settings(app.core) != 0);
                }
            }
            if (ok) {
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_RELOAD_SETTINGS, 0, 0);
                    PostMessageW(h, WM_XINGYU_AI_WAKE, 0, 0);
                }
            }
            out.handled = ok;
            return out;
        }

        std::lock_guard<std::mutex> tx(app.tx_mu);
        if (app.shutting_down.load(std::memory_order_acquire)) {
            out.handled = false;
            return out;
        }

        if (type == xingyu::ipc::MsgType::ShowTrayMenu) {
            bool authorized = is_owner_locked(conn_id, client_pid, hdr) ||
                (client_pid != 0 && app.active_owner_pid != 0 && client_pid == app.active_owner_pid) ||
                is_verified_foreground_locked(client_pid, hdr) ||
                AppContext::IsTrustedWindowsShellHost(client_pid);
            if (!authorized) {
                out.handled = false;
                return out;
            }
            POINT pt{ 0, 0 };
            if (payload.size() == sizeof(xingyu::ipc::PointPayload)) {
                xingyu::ipc::PointPayload pp{};
                std::memcpy(&pp, payload.data(), sizeof(pp));
                pt.x = pp.x;
                pt.y = pp.y;
            }
            {
                std::lock_guard<std::mutex> lk(app.tray_pt_mu);
                app.pending_tray_pt = pt;
            }
            if (!app.tray_menu_pending.exchange(true)) {
                HWND h = app.host_hwnd.load(std::memory_order_acquire);
                if (!h || !PostMessageW(h, WM_XINGYU_SHOW_TRAY_MENU, 0, 0)) {
                    app.tray_menu_pending.store(false);
                    out.handled = false;
                    return out;
                }
            }
            out.handled = true;
            return out;
        }

        if (type == xingyu::ipc::MsgType::OpenSettings) {
            // SEC02: Require active IME owner, verified foreground PID, or canonical Windows system LangBar host
            // and coalesce burst requests to prevent unauthorized background launches or process DoS.
            bool authorized = is_owner_locked(conn_id, client_pid, hdr) ||
                (client_pid != 0 && app.active_owner_pid != 0 && client_pid == app.active_owner_pid) ||
                is_verified_foreground_locked(client_pid, hdr) ||
                AppContext::IsTrustedWindowsShellHost(client_pid);
            if (!authorized) {
                out.handled = false;
                return out;
            }
            if (!app.open_settings_pending.exchange(true)) {
                // IPC01: Roll back pending flag & return handled=false if PostMessageW fails!
                HWND h = app.host_hwnd.load(std::memory_order_acquire);
                if (!h || !PostMessageW(h, WM_XINGYU_OPEN_SETTINGS, 0, 0)) {
                    app.open_settings_pending.store(false);
                    out.handled = false;
                    return out;
                }
            }
            out.handled = true;
            return out;
        }

        if (type == xingyu::ipc::MsgType::UpdateCaretRect && payload.size() == sizeof(xingyu::ipc::RectPayload)) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) { out.handled = false; return out; }
            xingyu::ipc::RectPayload rp{};
            std::memcpy(&rp, payload.data(), sizeof(rp));
            if (rp.left != 0 || rp.top != 0 || rp.right != 0 || rp.bottom != 0) {
                bool should_redraw = false;
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    bool changed = (std::abs(app.pending_rect.left - rp.left) >= 2 ||
                        std::abs(app.pending_rect.top - rp.top) >= 2 ||
                        std::abs(app.pending_rect.bottom - rp.bottom) >= 2);
                    app.pending_rect = { rp.left, rp.top, rp.right, rp.bottom };
                    app.has_pending_rect = true;
                    // Never trigger a pre-KeyDown empty repaint; only move live composing window when caret actually moved!
                    should_redraw = app.pending_state.is_composing && changed;
                }
                if (should_redraw) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                    }
                }
            }
            out.handled = true;
            return out;
        }
        if (type == xingyu::ipc::MsgType::RegisterNotifyHwnd && payload.size() == sizeof(uint64_t)) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) { out.handled = false; return out; }
            uint64_t raw_h = 0;
            std::memcpy(&raw_h, payload.data(), sizeof(raw_h));
            HWND nh = reinterpret_cast<HWND>(static_cast<uintptr_t>(raw_h));
            DWORD hpid = 0;
            if (nh && IsWindow(nh) && GetWindowThreadProcessId(nh, &hpid) && (client_pid == 0 || hpid == client_pid)) {
                app.active_owner_notify_hwnd = nh;
                out.handled = true;
            } else {
                out.handled = false;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::DrainPendingCommit) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            // W12: Pop only entries explicitly acknowledged by client; return next unacked commit without dropping!
            uint64_t ack_seq = 0;
            if (payload.size() == sizeof(xingyu::ipc::DrainCommitPayload)) {
                xingyu::ipc::DrainCommitPayload dp{};
                std::memcpy(&dp, payload.data(), sizeof(dp));
                ack_seq = dp.ack_commit_seq;
            }
            while (!app.pending_mouse_commits.empty()) {
                const auto& f = app.pending_mouse_commits.front();
                if (f.session_id != hdr.session_id || f.epoch != hdr.context_epoch || f.seq <= ack_seq) {
                    app.pending_mouse_commits.pop_front();
                } else {
                    break;
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                const auto& next = app.pending_mouse_commits.front();
                uint64_t next_seq = next.seq;
                std::string next_text = next.utf8;
                if (app.core && app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, true);
                        app.ffi.free_string(js);
                    }
                }
                out.commit_utf8 = std::move(next_text);
                out.snapshot_json = "{\"commit_seq\":" + std::to_string(next_seq) + "}";
                out.handled = true;
            } else {
                fill_authentic_flags_locked(out);
                out.handled = false;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::FocusIn) {
            if (hdr.session_id == 0) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            // W03 / W04D: Reject stale FocusIn ONLY for the SAME (pid, session_id) with older epoch or older replaced conn_id
            bool same_active_identity = (app.active_owner_pid == client_pid && app.active_owner_session_id == hdr.session_id);
            bool same_grace_identity = (app.grace_pid == client_pid && app.grace_session_id == hdr.session_id);
            if ((same_active_identity &&
                 (hdr.context_epoch < app.active_owner_epoch ||
                  (app.active_owner_conn_id != 0 && conn_id < app.active_owner_conn_id))) ||
                (app.active_owner_conn_id == 0 && same_grace_identity &&
                 (hdr.context_epoch < app.grace_epoch || conn_id <= app.grace_min_conn_id))) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            bool active_same_refresh = (app.active_owner_conn_id != 0 &&
                app.active_owner_pid == client_pid &&
                app.active_owner_session_id == hdr.session_id &&
                hdr.context_epoch == app.active_owner_epoch);
            bool grace_reconnect = is_valid_grace_reconnect_locked(conn_id, client_pid, hdr);
            bool is_reconnect = active_same_refresh || grace_reconnect;

            // W01: Block ANY non-foreground background window from stealing ownership or clobbering
            // global ascii_mode via FocusIn (both while composing AND when idle!).
            if (!is_reconnect && !is_verified_foreground_locked(client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            // FG01: While an active composition or unacked mouse commit exists in the SAME PID,
            // reject legacy FocusIn (lacking kReqFlagForegroundThread proof) from a different session
            // so a background STA thread cannot wipe the focused thread's composition; real KeyDown still takes over!
            if (!is_reconnect && (hdr.flags & xingyu::ipc::kReqFlagForegroundThread) == 0) {
                bool owner_busy = !app.pending_mouse_commits.empty();
                if (!owner_busy) {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    owner_busy = app.pending_state.is_composing;
                }
                bool same_pid_other_active = (app.active_owner_conn_id != 0 &&
                    app.active_owner_pid == client_pid &&
                    app.active_owner_session_id != hdr.session_id);
                bool same_pid_other_grace = (app.active_owner_conn_id == 0 &&
                    app.grace_session_id != 0 &&
                    GetTickCount64() <= app.grace_deadline_tick &&
                    app.grace_pid == client_pid &&
                    app.grace_session_id != hdr.session_id);
                if (owner_busy && (same_pid_other_active || same_pid_other_grace)) {
                    fill_authentic_flags_locked(out);
                    out.handled = false;
                    return out;
                }
            }
            clear_grace_locked();
            if (!is_reconnect) {
                if (app.core && app.ffi.clear_composition) {
                    app.ffi.clear_composition(app.core);
                }
                clear_last_req_locked();
                app.pending_mouse_commits.clear();
                app.active_owner_notify_hwnd = nullptr;
                app.owner_ai_allowed = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) == 0;
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.last_policy_rev = 0;
                app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
            } else if ((hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) != 0) {
                app.owner_ai_allowed = false;
            }
            app.active_owner_conn_id = conn_id;
            app.active_owner_pid = client_pid;
            app.active_owner_session_id = hdr.session_id;
            app.active_owner_epoch = hdr.context_epoch;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                app.ime_active_for_bar = true;
            }
            if (!is_reconnect) {
                app.last_focused_pid = client_pid;
                std::string proc_name(reinterpret_cast<const char*>(payload.data()), payload.size());
                if (app.core && app.ffi.focus_app) {
                    if (char* js = app.ffi.focus_app(app.core, proc_name.c_str())) {
                        publish_from_ffi_locked(hdr, js, out, false, false, true);
                        app.ffi.free_string(js);
                    }
                }
            } else if (app.core && app.ffi.get_snapshot_json) {
                if (char* js = app.ffi.get_snapshot_json(app.core)) {
                    publish_from_ffi_locked(hdr, js, out, false, false, false);
                    app.ffi.free_string(js);
                }
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            out.handled = true;
            if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::FocusOut || type == xingyu::ipc::MsgType::CancelComposition) {
            // IPC01B / W03 / FG02 / FG07: Capture pre-reconnect epoch BEFORE is_owner_locked so grace-period
            // higher-epoch CancelComposition ALWAYS detects epoch advance and resets owner_ai_allowed cleanly!
            uint32_t prev_epoch = (app.active_owner_conn_id != 0) ? app.active_owner_epoch : app.grace_epoch;
            if (is_owner_locked(conn_id, client_pid, hdr, true)) {
                if (app.core && app.ffi.clear_composition) {
                    app.ffi.clear_composition(app.core);
                }
                {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.active_ui_policy = xingyu::ipc::UiPolicy::Unknown;
                    app.last_policy_rev = 0;
                }
                clear_last_req_locked();
                // R3-14: Only discard pending mouse commits on FocusOut or real epoch advance (not same-epoch CancelComposition!)
                if (type == xingyu::ipc::MsgType::FocusOut || hdr.context_epoch > prev_epoch) {
                    app.pending_mouse_commits.clear();
                }
                if (type == xingyu::ipc::MsgType::FocusOut) {
                    // FG02: Clear owner identity BEFORE publish_from_ffi_locked so SHM publishes owner_session_id=0!
                    clear_grace_locked();
                    app.active_owner_conn_id = 0;
                    app.active_owner_pid = 0;
                    app.active_owner_session_id = 0;
                    app.active_owner_epoch = 0;
                    app.active_owner_notify_hwnd = nullptr;
                    app.owner_ai_allowed = true;
                } else {
                    // W03 / FG07: Atomically advance active_owner_epoch and reset AI policy on higher-epoch CancelComposition
                    bool blocked = (hdr.flags & (xingyu::ipc::kReqFlagSensitive | xingyu::ipc::kReqFlagUnverifiedAiBlocked)) != 0;
                    if (hdr.context_epoch > prev_epoch) {
                        app.active_owner_epoch = hdr.context_epoch;
                        app.owner_ai_allowed = !blocked;
                    } else if (blocked) {
                        app.owner_ai_allowed = false;
                    }
                }
                if (app.core && app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, true);
                        app.ffi.free_string(js);
                    }
                }
                if (type == xingyu::ipc::MsgType::CancelComposition) {
                    out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                }
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                    if (type == xingyu::ipc::MsgType::FocusOut) {
                        PostMessageW(h, WM_XINGYU_BAR_MAYBE_HIDE, 0, 0);
                    }
                }
                out.handled = true;
            } else {
                fill_authentic_flags_locked(out);
                out.handled = false;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::SetUiPolicy) {
            if (!is_owner_locked(conn_id, client_pid, hdr)) { out.handled = false; return out; }
            uint32_t target_rev = 0;
            if (payload.size() == sizeof(uint32_t)) {
                std::memcpy(&target_rev, payload.data(), sizeof(target_rev));
            }
            auto pol = static_cast<xingyu::ipc::UiPolicy>(hdr.ui_policy);
            bool accepted = false;
            bool need_redraw = false;
            {
                std::lock_guard<std::mutex> lk(app.state_mu);
                if (target_rev == 0 || target_rev >= app.last_policy_rev) {
                    auto prev = app.active_ui_policy;
                    app.last_policy_rev = target_rev;
                    app.active_ui_policy = pol;
                    accepted = true;
                    // W14: Redraw on ANY policy transition (including Unknown -> ServerDraw!)
                    need_redraw = (prev != pol);
                }
            }
            if (accepted && need_redraw) {
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            out.handled = accepted;
            return out;
        }
        if (type == xingyu::ipc::MsgType::GetSnapshot && app.core && app.ffi.get_snapshot_json) {
            // IPC05: Reject cross-context snapshot snooping from non-owner connections/sessions/epochs
            if (!is_owner_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.is_composing = false;
                out.handled = false;
                return out;
            }
            if (char* js = app.ffi.get_snapshot_json(app.core)) {
                publish_from_ffi_locked(hdr, js, out, true, false, false);
                app.ffi.free_string(js);
                out.handled = true;
            }
            return out;
        }
        if (type == xingyu::ipc::MsgType::SelectCandidate &&
            (payload.size() == sizeof(xingyu::ipc::SelectCandidatePayload) || payload.size() == sizeof(int32_t)) &&
            app.core && (app.ffi.select_candidate_rev || app.ffi.select_candidate)) {
            // W01F: SelectCandidate is ONLY valid for the exact current owner (or valid grace reconnect);
            // never allow a stale host Finalize callback from another thread to hijack ownership and wipe composition!
            if (!is_owner_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            int32_t idx = 0;
            uint32_t exp_rev = 0;
            if (payload.size() == sizeof(xingyu::ipc::SelectCandidatePayload)) {
                xingyu::ipc::SelectCandidatePayload sp{};
                std::memcpy(&sp, payload.data(), sizeof(sp));
                idx = sp.index;
                exp_rev = sp.expected_revision;
            } else {
                std::memcpy(&idx, payload.data(), sizeof(idx));
            }
            char* js = app.ffi.select_candidate_rev
                ? app.ffi.select_candidate_rev(app.core, idx, exp_rev)
                : app.ffi.select_candidate(app.core, idx);
            if (js) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            return out;
        }
        if (type == xingyu::ipc::MsgType::ShiftTap && app.core && app.ffi.shift_tap) {
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            if (char* js = app.ffi.shift_tap(app.core)) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            return out;
        }
        if (type == xingyu::ipc::MsgType::ToggleMode && payload.size() == sizeof(uint32_t) &&
            app.core && app.ffi.toggle_mode) {
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            uint32_t cmd = 0;
            std::memcpy(&cmd, payload.data(), sizeof(cmd));
            if (char* js = app.ffi.toggle_mode(app.core, cmd)) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            return out;
        }
        if ((type == xingyu::ipc::MsgType::KeyDown || type == xingyu::ipc::MsgType::KeyUp) &&
            (payload.size() == sizeof(xingyu::ipc::KeyPayload) || payload.size() == sizeof(xingyu::ipc::KeyWithCaretPayload)) &&
            app.core) {
            // W04B / W04C: Replay cached DispatchResult ONLY for the exact active owner (same pid/session/epoch
            // with conn_id >= active_owner_conn_id) or a valid grace reconnect, atomically migrating
            // active_owner_conn_id to the new pipe before returning so old disconnect callbacks cannot arm grace!
            bool eligible_for_replay =
                (app.active_owner_conn_id != 0 &&
                 app.active_owner_pid == client_pid &&
                 app.active_owner_session_id == hdr.session_id &&
                 app.active_owner_epoch == hdr.context_epoch &&
                 conn_id >= app.active_owner_conn_id) ||
                is_valid_grace_reconnect_locked(conn_id, client_pid, hdr);
            if (eligible_for_replay &&
                hdr.seq != 0 &&
                app.last_req_pid == client_pid &&
                app.last_req_session_id == hdr.session_id &&
                app.last_req_epoch == hdr.context_epoch) {
                if (hdr.seq < app.last_req_seq) {
                    fill_authentic_flags_locked(out);
                    out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                    out.handled = false;
                    return out;
                }
                if (hdr.seq == app.last_req_seq) {
                    app.active_owner_conn_id = conn_id;
                    app.active_owner_pid = client_pid;
                    app.active_owner_session_id = hdr.session_id;
                    app.active_owner_epoch = hdr.context_epoch;
                    clear_grace_locked();
                    return app.last_req_result;
                }
            }
            if (!can_mutate_locked(conn_id, client_pid, hdr)) {
                fill_authentic_flags_locked(out);
                out.handled = false;
                return out;
            }
            app.last_req_pid = client_pid;
            app.last_req_session_id = hdr.session_id;
            app.last_req_epoch = hdr.context_epoch;
            app.last_req_seq = hdr.seq;

            xingyu::ipc::KeyPayload kp{};
            if (payload.size() == sizeof(xingyu::ipc::KeyWithCaretPayload)) {
                xingyu::ipc::KeyWithCaretPayload kcp{};
                std::memcpy(&kcp, payload.data(), sizeof(kcp));
                kp.keycode = kcp.keycode;
                kp.mask = kcp.mask;
                if ((hdr.flags & xingyu::ipc::kReqFlagHasCaretRect) != 0 &&
                    (kcp.left != 0 || kcp.top != 0 || kcp.right != 0 || kcp.bottom != 0)) {
                    std::lock_guard<std::mutex> lk(app.state_mu);
                    app.pending_rect = { kcp.left, kcp.top, kcp.right, kcp.bottom };
                    app.has_pending_rect = true;
                }
            } else {
                std::memcpy(&kp, payload.data(), sizeof(kp));
            }
            int sensitive = (hdr.flags & xingyu::ipc::kReqFlagSensitive) ? 1 : 0;
            if (sensitive || (hdr.flags & xingyu::ipc::kReqFlagUnverifiedAiBlocked) != 0) {
                app.owner_ai_allowed = false;
            }
            // W06: Block Tab AI if context sensitivity was unverified/sensitive at any point during this epoch,
            // returning authentic is_composing/preedit/snapshot (NOT default is_composing=false!) while handled=false!
            if (kp.keycode == 0xFF09 && !app.owner_ai_allowed) {
                if (app.ffi.get_snapshot_json) {
                    if (char* js = app.ffi.get_snapshot_json(app.core)) {
                        publish_from_ffi_locked(hdr, js, out, false, false, false);
                        app.ffi.free_string(js);
                    }
                } else {
                    fill_authentic_flags_locked(out);
                }
                out.handled = false;
                out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
                app.last_req_result = out;
                return out;
            }
            char* js = app.ffi.process_key_ex
                ? app.ffi.process_key_ex(app.core, kp.keycode, kp.mask, sensitive)
                : (app.ffi.process_key ? app.ffi.process_key(app.core, kp.keycode, kp.mask) : nullptr);
            if (js) {
                publish_from_ffi_locked(hdr, js, out, false, true, false);
                app.ffi.free_string(js);
                auto pol = static_cast<xingyu::ipc::UiPolicy>(hdr.ui_policy);
                if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                    if (pol != xingyu::ipc::UiPolicy::HostDraw || !out.is_composing) {
                        PostMessageW(h, WM_XINGYU_UPDATE_UI, 0, 0);
                    } else {
                        PostMessageW(h, WM_XINGYU_UPDATE_BAR, 0, 0);
                    }
                }
            }
            if (!app.pending_mouse_commits.empty()) {
                out.state_flags |= xingyu::ipc::kRespFlagPendingCommit;
            }
            out.state_flags |= xingyu::ipc::kRespFlagIsOwner;
            app.last_req_result = out;
            return out;
        }
        return out;
    }, [&](uint64_t disconnected_conn_id, uint32_t) {
        // W02 / W03: Never call SetTimer from pipe worker thread! Record grace metadata + monotonic gen,
        // then post WM_XINGYU_ARM_GRACE so the UI thread arms the timer cleanly.
        uint64_t armed_gen = 0;
        {
            std::lock_guard<std::mutex> tx(app.tx_mu);
            if (disconnected_conn_id != 0 && app.active_owner_conn_id == disconnected_conn_id) {
                app.grace_session_id = app.active_owner_session_id;
                app.grace_epoch = app.active_owner_epoch;
                app.grace_pid = app.active_owner_pid;
                app.grace_min_conn_id = disconnected_conn_id;
                app.grace_deadline_tick = GetTickCount64() + kReconnectGraceMs;
                armed_gen = ++app.grace_gen;
                app.active_owner_conn_id = 0;
            }
        }
        if (armed_gen != 0) {
            if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                PostMessageW(h, WM_XINGYU_ARM_GRACE, static_cast<WPARAM>(armed_gen), 0);
            }
        }
    });

    std::thread rime_init_thread;
    if (!pipe_ok) {
        exit_code = 1;
    } else {
        // WIN04: Mount librime asynchronously off-lock now that the Named Pipe & builtin Rust IME are already live!
        if (!rime_dll_utf8.empty() && app.core && app.ffi.attach_rime && !app.shutting_down.load(std::memory_order_acquire)) {
            app.rime_init_done.store(false, std::memory_order_release);
            XingYuHandle* core_for_rime = app.core;
            auto attach_fn = app.ffi.attach_rime;
            rime_init_thread = std::thread([&app, core_for_rime, attach_fn,
                dll = std::move(rime_dll_utf8),
                shared = std::move(rime_shared_utf8),
                user = std::move(rime_user_utf8)]() {
                SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
                if (!app.shutting_down.load(std::memory_order_acquire)) {
                    int ok = attach_fn(core_for_rime, dll.c_str(), shared.c_str(), user.c_str());
                    app.rime_active.store(ok != 0, std::memory_order_release);
                }
                app.rime_init_done.store(true, std::memory_order_release);
                if (!app.shutting_down.load(std::memory_order_acquire)) {
                    if (HWND h = app.host_hwnd.load(std::memory_order_acquire)) {
                        PostMessageW(h, WM_XINGYU_RELOAD_SETTINGS, 0, 0);
                    }
                }
            });
        }

        if (cmdline && wcsstr(cmdline, L"--demo") != nullptr) {
            app.ShowInteractiveDemo();
        }

        MSG msg{};
        while (GetMessageW(&msg, nullptr, 0, 0) > 0) {
            // SHIFT05: Immediately record ANY mouse press/drag-start/wheel on FloatingBar or CandidateWindow
            // so cross-process server UI clicks/drags never falsely trigger Shift/Ctrl tap switching!
            switch (msg.message) {
            case WM_LBUTTONDOWN:
            case WM_RBUTTONDOWN:
            case WM_MBUTTONDOWN:
            case WM_XBUTTONDOWN:
            case WM_NCLBUTTONDOWN:
            case WM_NCRBUTTONDOWN:
            case WM_NCMBUTTONDOWN:
            case WM_NCXBUTTONDOWN:
            case WM_MOUSEWHEEL:
            case WM_MOUSEHWHEEL:
                app.shared_state.BumpUiInteract();
                break;
            default:
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    // WIN17 + WIN04: Unified cleanup; if shutting down while background librime deploy is still running,
    // wait briefly, flush & close core safely (off-lock flush takes <1ms), and ExitProcess without stalling 25s!
    if (fg_hook) UnhookWinEvent(fg_hook);
    if (move_hook) UnhookWinEvent(move_hook);
    if (loc_hook) UnhookWinEvent(loc_hook);
    g_win_event_app = nullptr;
    app.shutting_down.store(true, std::memory_order_release);
    app.ShutdownCoreSafely();
    if (HWND h = app.host_hwnd.exchange(nullptr, std::memory_order_acq_rel)) {
        DestroyWindow(h);
    }
    if (rime_init_thread.joinable()) {
        for (int i = 0; i < 40 && !app.rime_init_done.load(std::memory_order_acquire); ++i) {
            Sleep(10);
        }
        if (app.rime_init_done.load(std::memory_order_acquire)) {
            rime_init_thread.join();
        } else {
            // A4: Core has already flushed user_freq & closed cleanly; use TerminateProcess (NOT ExitProcess!)
            // so DllMain(DLL_PROCESS_DETACH)/C++ static destructors never deadlock on abandoned rime.dll locks!
            rime_init_thread.detach();
            if (single_mutex) CloseHandle(single_mutex);
            TerminateProcess(GetCurrentProcess(), static_cast<UINT>(exit_code));
        }
    }
    } // end else (ffi_ok && app.core)
    } // AppContext & all COM D2D/D3D/DComp resources destroyed BEFORE CoUninitialize!
    CoUninitialize();
    if (single_mutex) CloseHandle(single_mutex);
    return exit_code;
}

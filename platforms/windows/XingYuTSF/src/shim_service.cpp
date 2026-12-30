#include "shim_service.h"
#include <olectl.h>
#include <algorithm>
#include <cstring>
#include <memory>
#include <new>
#include <vector>

namespace xingyu::tsf {

struct CoreModuleEntry {
    std::wstring path;
    HMODULE mod = nullptr;
    XingYuCoreApi api{};
    uint32_t shim_users = 0;
    ULONGLONG zero_ref_since_tick = 0; // B1: retired grace timestamp once shim_users==0 && CanUnloadNow()==S_OK
};

namespace {

SRWLOCK g_core_lock = SRWLOCK_INIT;
std::vector<std::unique_ptr<CoreModuleEntry>> g_loaded_cores;
std::atomic<uint32_t> g_retired_core_count{ 0 }; // B6: count of entries with shim_users == 0
std::atomic<uint32_t> g_shim_session_seq{ 1 };

constexpr ULONGLONG kShmOpenRetryMs = 2000;
constexpr ULONGLONG kDiskFallbackPollMs = 3000;
constexpr ULONGLONG kFailedLoadBackoffMs = 1500;
constexpr ULONGLONG kRetiredUnloadGraceMs = 1500; // B1: guarantees cross-thread Release() epilogue finishes before FreeLibrary
constexpr ULONGLONG kReapThrottleMs = 100;

struct CoreCallGuard {
    XingYuShimTextService* svc = nullptr;
    explicit CoreCallGuard(XingYuShimTextService* s) : svc(s) {
        if (svc) {
            svc->AddRef();
            svc->EnterCoreCall();
        }
    }
    ~CoreCallGuard() {
        if (svc) {
            svc->LeaveCoreCall();
            svc->Release();
        }
    }
};

template <typename T>
struct ComRefPin {
    T* ptr = nullptr;
    explicit ComRefPin(T* p) : ptr(p) {
        if (ptr) ptr->AddRef();
    }
    ~ComRefPin() {
        if (ptr) ptr->Release();
    }
};

std::wstring GetShimDirectory() {
    wchar_t path[1024]{};
    DWORD len = GetModuleFileNameW(g_hinst, path, static_cast<DWORD>(std::size(path)));
    if (len == 0 || len >= std::size(path)) return {};
    std::wstring full(path, len);
    auto slash = full.find_last_of(L"\\/");
    if (slash == std::wstring::npos) return {};
    full.resize(slash);
    return full;
}

// Strict single-segment allowlist:
// Accepts ONLY "XingYuTSFCore.dll" or "XingYuTSFCore_<alnum|.|_|->.dll" with zero path separators or "..".
bool IsValidCoreDllFilename(const std::wstring& name) {
    constexpr const wchar_t* kPrefix = L"XingYuTSFCore";
    constexpr size_t kPrefixLen = 13;
    constexpr const wchar_t* kSuffix = L".dll";
    constexpr size_t kSuffixLen = 4;

    if (name.size() < kPrefixLen + kSuffixLen || name.size() > 128) return false;
    if (name.compare(0, kPrefixLen, kPrefix) != 0) return false;
    if (name.compare(name.size() - kSuffixLen, kSuffixLen, kSuffix) != 0) return false;

    const size_t mid_len = name.size() - kPrefixLen - kSuffixLen;
    if (mid_len == 0) {
        return true; // exact "XingYuTSFCore.dll"
    }
    if (mid_len < 2 || name[kPrefixLen] != L'_') {
        return false; // versioned tag must be "_<non-empty>"
    }
    wchar_t prev = 0;
    for (size_t i = kPrefixLen + 1; i < name.size() - kSuffixLen; ++i) {
        wchar_t ch = name[i];
        bool ok = (ch >= L'A' && ch <= L'Z') ||
                  (ch >= L'a' && ch <= L'z') ||
                  (ch >= L'0' && ch <= L'9') ||
                  ch == L'.' || ch == L'_' || ch == L'-';
        if (!ok) return false;
        if (ch == L'.' && prev == L'.') return false;
        prev = ch;
    }
    if (prev == L'.') return false; // avoid "..dll"
    return true;
}

bool ResolveTargetCorePath(const std::wstring& shim_dir, std::wstring& out_full_path) {
    out_full_path.clear();
    if (shim_dir.empty()) return false;

    const std::wstring active_file = shim_dir + L"\\XingYuTSFCore.active";
    HANDLE hf = CreateFileW(
        active_file.c_str(),
        GENERIC_READ,
        FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
        nullptr,
        OPEN_EXISTING,
        FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT,
        nullptr);

    std::wstring filename;
    if (hf == INVALID_HANDLE_VALUE) {
        DWORD err = GetLastError();
        if (err != ERROR_FILE_NOT_FOUND && err != ERROR_PATH_NOT_FOUND) {
            return false; // Fail closed on access/sharing error rather than guessing
        }
        // Portable / local dev mode: no pointer file -> load XingYuTSFCore.dll beside XingYuTSF.dll
        filename = L"XingYuTSFCore.dll";
    } else {
        BY_HANDLE_FILE_INFORMATION fi{};
        bool attr_ok = (GetFileInformationByHandle(hf, &fi) != FALSE) &&
                       ((fi.dwFileAttributes & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) == 0);
        LARGE_INTEGER fsize{};
        bool size_ok = attr_ok && (GetFileSizeEx(hf, &fsize) != FALSE) &&
                       fsize.QuadPart > 0 && fsize.QuadPart <= 256;
        char buf[260]{};
        DWORD rd = 0;
        bool read_ok = size_ok &&
                       (ReadFile(hf, buf, static_cast<DWORD>(fsize.QuadPart), &rd, nullptr) != FALSE) &&
                       (rd == static_cast<DWORD>(fsize.QuadPart));
        CloseHandle(hf);
        if (!read_ok) return false;

        size_t start = 0;
        size_t end = rd;
        if (end >= 3 &&
            static_cast<unsigned char>(buf[0]) == 0xEF &&
            static_cast<unsigned char>(buf[1]) == 0xBB &&
            static_cast<unsigned char>(buf[2]) == 0xBF) {
            start = 3;
        }
        while (start < end && (buf[start] == ' ' || buf[start] == '\t' || buf[start] == '\r' || buf[start] == '\n')) {
            ++start;
        }
        while (end > start && (buf[end - 1] == ' ' || buf[end - 1] == '\t' || buf[end - 1] == '\r' || buf[end - 1] == '\n')) {
            --end;
        }
        if (end <= start) return false;
        filename.reserve(end - start);
        for (size_t i = start; i < end; ++i) {
            unsigned char c = static_cast<unsigned char>(buf[i]);
            if (c < 0x20 || c > 0x7E) return false;
            filename.push_back(static_cast<wchar_t>(c));
        }
        if (!IsValidCoreDllFilename(filename)) {
            return false; // Fail closed on path traversal or invalid filename!
        }
    }

    std::wstring candidate = shim_dir + L"\\" + filename;
    DWORD attrs = GetFileAttributesW(candidate.c_str());
    if (attrs == INVALID_FILE_ATTRIBUTES ||
        (attrs & (FILE_ATTRIBUTE_DIRECTORY | FILE_ATTRIBUTE_REPARSE_POINT)) != 0) {
        return false;
    }
    out_full_path = std::move(candidate);
    return true;
}

void CollectReapableModulesLocked(std::vector<HMODULE>& out_to_free) {
    ULONGLONG now = GetTickCount64();
    uint32_t remaining_retired = 0;
    auto it = g_loaded_cores.begin();
    while (it != g_loaded_cores.end()) {
        auto* entry = it->get();
        if (entry->shim_users == 0) {
            if (entry->api.CanUnloadNow && entry->api.CanUnloadNow() == S_OK) {
                if (entry->zero_ref_since_tick == 0) {
                    entry->zero_ref_since_tick = now;
                    ++remaining_retired;
                    ++it;
                    continue;
                }
                if ((now - entry->zero_ref_since_tick) >= kRetiredUnloadGraceMs) {
                    out_to_free.push_back(entry->mod);
                    it = g_loaded_cores.erase(it);
                    continue;
                }
            } else {
                // Lingering COM ref still alive (or re-appeared) -> reset grace timer!
                entry->zero_ref_since_tick = 0;
            }
            ++remaining_retired;
        } else {
            entry->zero_ref_since_tick = 0;
        }
        ++it;
    }
    g_retired_core_count.store(remaining_retired, std::memory_order_release);
}

void FreeCollectedModules(const std::vector<HMODULE>& mods) {
    for (HMODULE h : mods) {
        if (h) FreeLibrary(h);
        // R2: Decrement Shim g_dll_ref_count ONLY after FreeLibrary(h) returns so DllCanUnloadNow
        // never returns S_OK while another thread's RIP is inside FreeCollectedModules!
        --g_dll_ref_count;
    }
}

CoreModuleEntry* AcquireCoreModule(const std::wstring& full_path) {
    std::vector<HMODULE> to_free;
    AcquireSRWLockExclusive(&g_core_lock);
    CollectReapableModulesLocked(to_free);
    for (auto& e : g_loaded_cores) {
        if (_wcsicmp(e->path.c_str(), full_path.c_str()) == 0) {
            bool was_retired = (e->shim_users == 0);
            ++e->shim_users;
            e->zero_ref_since_tick = 0;
            if (was_retired) {
                uint32_t rc = g_retired_core_count.load(std::memory_order_relaxed);
                if (rc > 0) g_retired_core_count.store(rc - 1, std::memory_order_release);
            }
            CoreModuleEntry* existing = e.get();
            ReleaseSRWLockExclusive(&g_core_lock);
            FreeCollectedModules(to_free);
            return existing;
        }
    }
    ReleaseSRWLockExclusive(&g_core_lock);
    FreeCollectedModules(to_free);

    // Load outside g_core_lock so DllMain/loader lock never inverts lock order with g_core_lock.
    HMODULE mod = LoadLibraryExW(
        full_path.c_str(),
        nullptr,
        LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32);
    if (!mod) return nullptr;

    auto get_api = reinterpret_cast<PfnXingYuCoreGetApi>(GetProcAddress(mod, "XingYuCore_GetApi"));
    XingYuCoreApi api{};
    if (!get_api ||
        FAILED(get_api(kTsfCoreAbiVersion, &api)) ||
        api.abi_version != kTsfCoreAbiVersion ||
        api.struct_size < sizeof(XingYuCoreApi) ||
        !api.CreateHostedService ||
        !api.IsServiceIdle ||
        !api.GetLangBarButton ||
        !api.CanUnloadNow) {
        FreeLibrary(mod);
        return nullptr;
    }

    auto created = std::make_unique<CoreModuleEntry>();
    created->path = full_path;
    created->mod = mod;
    created->api = api;
    created->shim_users = 1;
    created->zero_ref_since_tick = 0;

    HMODULE duplicate_to_free = nullptr;
    CoreModuleEntry* result = nullptr;
    AcquireSRWLockExclusive(&g_core_lock);
    for (auto& e : g_loaded_cores) {
        if (_wcsicmp(e->path.c_str(), full_path.c_str()) == 0) {
            bool was_retired = (e->shim_users == 0);
            ++e->shim_users;
            e->zero_ref_since_tick = 0;
            if (was_retired) {
                uint32_t rc = g_retired_core_count.load(std::memory_order_relaxed);
                if (rc > 0) g_retired_core_count.store(rc - 1, std::memory_order_release);
            }
            result = e.get();
            duplicate_to_free = mod;
            break;
        }
    }
    if (!result) {
        result = created.get();
        ++g_dll_ref_count; // R2: Pin Shim DLL until this CoreModuleEntry is reaped & FreeLibrary finishes
        g_loaded_cores.push_back(std::move(created));
    }
    ReleaseSRWLockExclusive(&g_core_lock);

    if (duplicate_to_free) {
        FreeLibrary(duplicate_to_free);
    }
    return result;
}

void ReleaseCoreModule(CoreModuleEntry* entry) {
    if (!entry) return;
    std::vector<HMODULE> to_free;
    AcquireSRWLockExclusive(&g_core_lock);
    if (entry->shim_users > 0) {
        --entry->shim_users;
    }
    if (entry->shim_users == 0) {
        entry->zero_ref_since_tick = 0;
    }
    CollectReapableModulesLocked(to_free);
    ReleaseSRWLockExclusive(&g_core_lock);
    FreeCollectedModules(to_free);
}

} // namespace

bool ReapRetiredCoreModules() {
    std::vector<HMODULE> to_free;
    bool any_remaining = false;
    AcquireSRWLockExclusive(&g_core_lock);
    CollectReapableModulesLocked(to_free);
    any_remaining = !g_loaded_cores.empty();
    ReleaseSRWLockExclusive(&g_core_lock);
    FreeCollectedModules(to_free);
    return any_remaining;
}

// ---------- XingYuShimLangBarButton::SinkBridge ----------

class XingYuShimLangBarButton::SinkBridge final : public ITfLangBarItemSink {
public:
    explicit SinkBridge(XingYuShimLangBarButton* parent) : parent_(parent) {
        ++g_dll_ref_count;
    }
    ~SinkBridge() = default;

    void Detach() { parent_ = nullptr; }

    STDMETHODIMP QueryInterface(REFIID riid, void** ppvObj) override {
        if (!ppvObj) return E_INVALIDARG;
        *ppvObj = nullptr;
        if (IsEqualIID(riid, IID_IUnknown) || IsEqualIID(riid, IID_ITfLangBarItemSink)) {
            *ppvObj = static_cast<ITfLangBarItemSink*>(this);
            AddRef();
            return S_OK;
        }
        return E_NOINTERFACE;
    }
    STDMETHODIMP_(ULONG) AddRef() override { return ++ref_count_; }
    STDMETHODIMP_(ULONG) Release() override {
        ULONG r = --ref_count_;
        if (r == 0) {
            delete this;
            --g_dll_ref_count; // R3: Decrement after full destruction
        }
        return r;
    }
    STDMETHODIMP OnUpdate(DWORD dwFlags) override {
        // R4: Pin both SinkBridge and parent_ across host_sink_->OnUpdate re-entrancy!
        ComRefPin<SinkBridge> self_pin(this);
        XingYuShimLangBarButton* p = parent_;
        if (p) {
            ComRefPin<XingYuShimLangBarButton> parent_pin(p);
            p->ForwardSinkUpdate(dwFlags);
        }
        return S_OK;
    }

private:
    std::atomic<ULONG> ref_count_{ 1 };
    XingYuShimLangBarButton* parent_ = nullptr;
};

// ---------- XingYuShimLangBarButton ----------

XingYuShimLangBarButton::XingYuShimLangBarButton(XingYuShimTextService* owner)
    : owner_(owner) {
    ++g_dll_ref_count;
}

XingYuShimLangBarButton::~XingYuShimLangBarButton() {
    DetachCoreButton();
    if (host_sink_) {
        host_sink_->Release();
        host_sink_ = nullptr;
    }
}

void XingYuShimLangBarButton::DetachOwner() {
    owner_ = nullptr;
    DetachCoreButton();
}

void XingYuShimLangBarButton::AttachCoreButton(ITfLangBarItemButton* core_btn) {
    DetachCoreButton();
    if (!core_btn) return;
    core_btn_ = core_btn;
    core_btn_->AddRef();

    ITfSource* src = nullptr;
    if (SUCCEEDED(core_btn_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
        bridge_sink_ = new (std::nothrow) SinkBridge(this);
        if (bridge_sink_) {
            DWORD cookie = 0;
            if (SUCCEEDED(src->AdviseSink(IID_ITfLangBarItemSink, bridge_sink_, &cookie))) {
                core_sink_cookie_ = cookie;
            } else {
                bridge_sink_->Detach();
                bridge_sink_->Release();
                bridge_sink_ = nullptr;
            }
        }
        src->Release();
    }
    ForwardSinkUpdate(TF_LBI_ICON | TF_LBI_TEXT | TF_LBI_TOOLTIP);
}

void XingYuShimLangBarButton::DetachCoreButton() {
    if (core_btn_ && core_sink_cookie_ != 0) {
        ITfSource* src = nullptr;
        if (SUCCEEDED(core_btn_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
            src->UnadviseSink(core_sink_cookie_);
            src->Release();
        }
        core_sink_cookie_ = 0;
    }
    if (bridge_sink_) {
        bridge_sink_->Detach();
        bridge_sink_->Release();
        bridge_sink_ = nullptr;
    }
    if (core_btn_) {
        core_btn_->Release();
        core_btn_ = nullptr;
    }
}

void XingYuShimLangBarButton::ForwardSinkUpdate(DWORD dwFlags) {
    if (host_sink_) {
        ITfLangBarItemSink* sink = host_sink_;
        sink->AddRef();
        sink->OnUpdate(dwFlags);
        sink->Release();
    }
}

STDMETHODIMP XingYuShimLangBarButton::QueryInterface(REFIID riid, void** ppvObj) {
    if (!ppvObj) return E_INVALIDARG;
    *ppvObj = nullptr;
    if (IsEqualIID(riid, IID_IUnknown) ||
        IsEqualIID(riid, IID_ITfLangBarItem) ||
        IsEqualIID(riid, IID_ITfLangBarItemButton)) {
        *ppvObj = static_cast<ITfLangBarItemButton*>(this);
    } else if (IsEqualIID(riid, IID_ITfSource)) {
        *ppvObj = static_cast<ITfSource*>(this);
    } else {
        return E_NOINTERFACE;
    }
    AddRef();
    return S_OK;
}

STDMETHODIMP_(ULONG) XingYuShimLangBarButton::AddRef() { return ++ref_count_; }

STDMETHODIMP_(ULONG) XingYuShimLangBarButton::Release() {
    ULONG r = --ref_count_;
    if (r == 0) {
        delete this;
        --g_dll_ref_count; // R3: Decrement after full destruction
    }
    return r;
}

STDMETHODIMP XingYuShimLangBarButton::GetInfo(TF_LANGBARITEMINFO* pInfo) {
    if (!pInfo) return E_INVALIDARG;
    std::memset(pInfo, 0, sizeof(*pInfo));
    pInfo->clsidService = CLSID_XingYuTextService;
    pInfo->guidItem = GUID_LBI_INPUTMODE;
    pInfo->dwStyle = TF_LBI_STYLE_BTN_BUTTON | TF_LBI_STYLE_SHOWNINTRAY;
    pInfo->ulSort = 0;
    wcsncpy_s(pInfo->szDescription, L"星语输入模式", _TRUNCATE);
    return S_OK;
}

STDMETHODIMP XingYuShimLangBarButton::GetStatus(DWORD* pdwStatus) {
    if (!pdwStatus) return E_INVALIDARG;
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->GetStatus(pdwStatus);
        btn->Release();
        return hr;
    }
    *pdwStatus = 0;
    return S_OK;
}

STDMETHODIMP XingYuShimLangBarButton::Show(BOOL fShow) {
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->Show(fShow);
        btn->Release();
        return hr;
    }
    return S_OK;
}

STDMETHODIMP XingYuShimLangBarButton::GetTooltipString(BSTR* pbstrToolTip) {
    if (!pbstrToolTip) return E_INVALIDARG;
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (owner_pin.ptr && !owner_pin.ptr->IsSwappingCore()) {
        owner_pin.ptr->MaybeHotSwapCore();
    }
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->GetTooltipString(pbstrToolTip);
        btn->Release();
        return hr;
    }
    *pbstrToolTip = SysAllocString(L"星语输入法");
    return *pbstrToolTip ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP XingYuShimLangBarButton::OnClick(TfLBIClick click, POINT pt, const RECT* prcArea) {
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (owner_pin.ptr && !owner_pin.ptr->IsSwappingCore()) {
        owner_pin.ptr->MaybeHotSwapCore();
    }
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->OnClick(click, pt, prcArea);
        btn->Release();
        return hr;
    }
    return S_OK;
}

STDMETHODIMP XingYuShimLangBarButton::InitMenu(ITfMenu* pMenu) {
    if (!pMenu) return E_INVALIDARG;
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (owner_pin.ptr && !owner_pin.ptr->IsSwappingCore()) {
        owner_pin.ptr->MaybeHotSwapCore();
    }
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->InitMenu(pMenu);
        btn->Release();
        return hr;
    }
    return S_OK;
}

STDMETHODIMP XingYuShimLangBarButton::OnMenuSelect(UINT wID) {
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (owner_pin.ptr && !owner_pin.ptr->IsSwappingCore() && !core_btn_) {
        owner_pin.ptr->MaybeHotSwapCore();
    }
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->OnMenuSelect(wID);
        btn->Release();
        return hr;
    }
    return S_OK;
}

STDMETHODIMP XingYuShimLangBarButton::GetIcon(HICON* phIcon) {
    if (!phIcon) return E_INVALIDARG;
    *phIcon = nullptr;
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (owner_pin.ptr && !owner_pin.ptr->IsSwappingCore()) {
        owner_pin.ptr->MaybeHotSwapCore();
    }
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->GetIcon(phIcon);
        btn->Release();
        return hr;
    }
    return E_FAIL;
}

STDMETHODIMP XingYuShimLangBarButton::GetText(BSTR* pbstrText) {
    if (!pbstrText) return E_INVALIDARG;
    ComRefPin<XingYuShimLangBarButton> self_pin(this);
    ComRefPin<XingYuShimTextService> owner_pin(owner_);
    if (owner_pin.ptr && !owner_pin.ptr->IsSwappingCore()) {
        owner_pin.ptr->MaybeHotSwapCore();
    }
    if (core_btn_) {
        CoreCallGuard cg(owner_pin.ptr);
        ITfLangBarItemButton* btn = core_btn_;
        btn->AddRef();
        HRESULT hr = btn->GetText(pbstrText);
        btn->Release();
        return hr;
    }
    *pbstrText = SysAllocString(L"中");
    return *pbstrText ? S_OK : E_OUTOFMEMORY;
}

STDMETHODIMP XingYuShimLangBarButton::AdviseSink(REFIID riid, IUnknown* punk, DWORD* pdwCookie) {
    if (!punk || !pdwCookie) return E_INVALIDARG;
    if (!IsEqualIID(riid, IID_ITfLangBarItemSink)) return CONNECT_E_CANNOTCONNECT;
    if (host_sink_) return CONNECT_E_ADVISELIMIT;
    HRESULT hr = punk->QueryInterface(IID_ITfLangBarItemSink, reinterpret_cast<void**>(&host_sink_));
    if (FAILED(hr)) return hr;
    host_sink_cookie_ = 1;
    *pdwCookie = host_sink_cookie_;
    return S_OK;
}

STDMETHODIMP XingYuShimLangBarButton::UnadviseSink(DWORD dwCookie) {
    if (dwCookie != host_sink_cookie_ || !host_sink_) return CONNECT_E_NOCONNECTION;
    host_sink_->Release();
    host_sink_ = nullptr;
    host_sink_cookie_ = 0;
    return S_OK;
}

// ---------- XingYuShimTextService ----------

XingYuShimTextService::XingYuShimTextService() {
    ++g_dll_ref_count;
}

XingYuShimTextService::~XingYuShimTextService() {
    Deactivate();
}

void XingYuShimTextService::EnsureCoreGenShm() {
    if (core_gen_view_) return;
    ULONGLONG now = GetTickCount64();
    if (last_shm_open_attempt_tick_ != 0 && (now - last_shm_open_attempt_tick_) < kShmOpenRetryMs) {
        return;
    }
    last_shm_open_attempt_tick_ = now;
    std::wstring name = xingyu::ipc::GetSessionCoreGenShmName();
    core_gen_shm_ = OpenFileMappingW(FILE_MAP_READ, FALSE, name.c_str());
    if (!core_gen_shm_) return;
    core_gen_view_ = static_cast<const xingyu::ipc::SharedCoreGeneration*>(
        MapViewOfFile(core_gen_shm_, FILE_MAP_READ, 0, 0, sizeof(xingyu::ipc::SharedCoreGeneration)));
    if (!core_gen_view_) {
        CloseHandle(core_gen_shm_);
        core_gen_shm_ = nullptr;
    }
}

void XingYuShimTextService::CloseCoreGenShm() {
    if (core_gen_view_) {
        UnmapViewOfFile(core_gen_view_);
        core_gen_view_ = nullptr;
    }
    if (core_gen_shm_) {
        CloseHandle(core_gen_shm_);
        core_gen_shm_ = nullptr;
    }
    has_seen_shm_ = false;
    last_seen_core_gen_ = 0;
    last_seen_active_hash_ = 0;
    last_shm_open_attempt_tick_ = 0;
}

bool XingYuShimTextService::ReadCoreGenSnapshot(LONG& out_gen, LONG& out_hash) {
    if (!core_gen_view_) EnsureCoreGenShm();
    if (!core_gen_view_ || core_gen_view_->version != xingyu::ipc::kCoreGenShmVersion) {
        return false;
    }
    for (int tries = 0; tries < 4; ++tries) {
        LONG s1 = ReadAcquire(&core_gen_view_->seqlock);
        if ((s1 & 1) != 0) {
            YieldProcessor();
            continue;
        }
        LONG gen = ReadNoFence(&core_gen_view_->core_gen);
        LONG h = ReadNoFence(&core_gen_view_->active_hash);
        MemoryBarrier();
        LONG s2 = ReadAcquire(&core_gen_view_->seqlock);
        if (s1 == s2) {
            out_gen = gen;
            out_hash = h;
            return true;
        }
    }
    return false;
}

bool XingYuShimTextService::IsCoreIdle() const {
    if (!core_unk_ || !core_mod_ || !core_mod_->api.IsServiceIdle) return true;
    return core_mod_->api.IsServiceIdle(core_unk_) != FALSE;
}

void XingYuShimTextService::UnloadActiveCore() {
    if (shim_langbar_) {
        shim_langbar_->DetachCoreButton();
    }
    ITfTextInputProcessorEx* tip = core_tip_;
    ITfKeyEventSink* ks = core_key_sink_;
    ITfThreadMgrEventSink* tms = core_tm_sink_;
    IUnknown* unk = core_unk_;
    CoreModuleEntry* mod = core_mod_;

    core_tip_ = nullptr;
    core_key_sink_ = nullptr;
    core_tm_sink_ = nullptr;
    core_unk_ = nullptr;
    core_mod_ = nullptr;
    loaded_core_path_.clear();

    if (tip) {
        tip->Deactivate();
        tip->Release();
    }
    if (ks) ks->Release();
    if (tms) tms->Release();
    if (unk) unk->Release();
    if (mod) ReleaseCoreModule(mod);
}

bool XingYuShimTextService::LoadAndActivateCore(const std::wstring& target_path) {
    if (!activated_ || !thread_mgr_ || target_path.empty()) return false;

    const uint64_t orig_gen = activate_gen_;
    ITfThreadMgr* local_tm = thread_mgr_;
    local_tm->AddRef();
    const TfClientId local_cid = client_id_;
    const DWORD local_flags = activate_flags_;

    // Phase 1: Load and validate the NEW Core module BEFORE deactivating the existing Core!
    // If loading fails (e.g. broken file or transient install), the currently active Core stays untouched.
    CoreModuleEntry* new_mod = AcquireCoreModule(target_path);
    if (!new_mod) {
        local_tm->Release();
        last_failed_target_path_ = target_path;
        last_failed_target_tick_ = GetTickCount64();
        return false;
    }

    uint32_t seq_hint = g_shim_session_seq.fetch_add(1);
    if (seq_hint == 0) seq_hint = g_shim_session_seq.fetch_add(1);

    IUnknown* new_unk = nullptr;
    if (FAILED(new_mod->api.CreateHostedService(seq_hint, &new_unk)) || !new_unk) {
        ReleaseCoreModule(new_mod);
        local_tm->Release();
        last_failed_target_path_ = target_path;
        last_failed_target_tick_ = GetTickCount64();
        return false;
    }

    ITfTextInputProcessorEx* new_tip = nullptr;
    ITfKeyEventSink* new_ks = nullptr;
    ITfThreadMgrEventSink* new_tms = nullptr;
    bool qi_ok =
        SUCCEEDED(new_unk->QueryInterface(IID_ITfTextInputProcessorEx, reinterpret_cast<void**>(&new_tip))) && new_tip &&
        SUCCEEDED(new_unk->QueryInterface(IID_ITfKeyEventSink, reinterpret_cast<void**>(&new_ks))) && new_ks &&
        SUCCEEDED(new_unk->QueryInterface(IID_ITfThreadMgrEventSink, reinterpret_cast<void**>(&new_tms))) && new_tms;
    if (!qi_ok) {
        if (new_tms) new_tms->Release();
        if (new_ks) new_ks->Release();
        if (new_tip) new_tip->Release();
        new_unk->Release();
        ReleaseCoreModule(new_mod);
        local_tm->Release();
        last_failed_target_path_ = target_path;
        last_failed_target_tick_ = GetTickCount64();
        return false;
    }

    auto cleanup_new_local = [&]() {
        new_tms->Release();
        new_ks->Release();
        new_tip->Release();
        new_unk->Release();
        ReleaseCoreModule(new_mod);
        local_tm->Release();
    };

    // Phase 2: Cleanly deactivate & release old Core (if any) now that new Core is validated in memory.
    UnloadActiveCore();

    // B2: Guard against re-entrant Deactivate()/ActivateEx() triggered by host callbacks during UnloadActiveCore().
    if (!activated_ || activate_gen_ != orig_gen || thread_mgr_ != local_tm) {
        cleanup_new_local();
        return false;
    }

    // Phase 3: Activate new Core while holding ONLY local refs + pinned new_mod (so a re-entrant Deactivate()
    // inside ActivateEx() can NEVER call Deactivate/Release/FreeLibrary on new_tip while ActivateEx() is on stack!).
    HRESULT hr = new_tip->ActivateEx(local_tm, local_cid, local_flags);
    if (FAILED(hr) || !activated_ || activate_gen_ != orig_gen || thread_mgr_ != local_tm) {
        if (SUCCEEDED(hr)) {
            new_tip->Deactivate();
        }
        cleanup_new_local();
        if (FAILED(hr)) {
            last_failed_target_path_ = target_path;
            last_failed_target_tick_ = GetTickCount64();
        }
        return false;
    }

    // Phase 4: Commit activated Core pointers now that lifecycle generation is verified intact.
    core_mod_ = new_mod;
    core_unk_ = new_unk;
    core_tip_ = new_tip;
    core_key_sink_ = new_ks;
    core_tm_sink_ = new_tms;
    loaded_core_path_ = target_path;

    if (shim_langbar_ && core_mod_ && core_mod_->api.GetLangBarButton && core_unk_) {
        ITfLangBarItemButton* core_btn = nullptr;
        if (SUCCEEDED(core_mod_->api.GetLangBarButton(core_unk_, &core_btn)) && core_btn) {
            if (activated_ && activate_gen_ == orig_gen && shim_langbar_) {
                XingYuShimLangBarButton* lb = shim_langbar_;
                lb->AddRef();
                lb->AttachCoreButton(core_btn);
                lb->Release();
            }
            core_btn->Release();
        }
    }
    local_tm->Release();
    last_failed_target_path_.clear();
    last_failed_target_tick_ = 0;
    // R5: Re-verify lifecycle generation after AttachCoreButton (host_sink_->OnUpdate can re-enter Deactivate/ActivateEx!)
    return activated_ && activate_gen_ == orig_gen && core_unk_ != nullptr;
}

void XingYuShimTextService::MaybeHotSwapCore(bool force_disk_check) {
    if (swapping_core_ || !activated_ || !thread_mgr_) return;

    // B6: Opportunistically reap retired Core modules whose grace window or lingering host refs have cleared.
    if (g_retired_core_count.load(std::memory_order_acquire) > 0) {
        ULONGLONG reap_now = GetTickCount64();
        if (last_reap_attempt_tick_ == 0 || (reap_now - last_reap_attempt_tick_) >= kReapThrottleMs) {
            last_reap_attempt_tick_ = reap_now;
            ReapRetiredCoreModules();
        }
    }

    bool should_check_disk = force_disk_check || swap_pending_ || !core_unk_;
    LONG gen = 0;
    LONG active_hash = 0;
    bool got_shm = ReadCoreGenSnapshot(gen, active_hash);
    bool probed_mtime_valid = false;
    bool probed_mtime_present = false;
    FILETIME probed_mtime{};

    if (got_shm) {
        if (!has_seen_shm_ || gen != last_seen_core_gen_ || active_hash != last_seen_active_hash_) {
            should_check_disk = true;
        }
    } else {
        // AppContainer / server-not-started fallback: check pointer file mtime at most once every 3 seconds;
        // B5: Do NOT overwrite last_active_mtime_ until ResolveTargetCorePath & swap actually succeed!
        ULONGLONG now = GetTickCount64();
        if (should_check_disk || last_disk_poll_tick_ == 0 || (now - last_disk_poll_tick_) >= kDiskFallbackPollMs) {
            last_disk_poll_tick_ = now;
            std::wstring shim_dir = GetShimDirectory();
            if (!shim_dir.empty()) {
                WIN32_FILE_ATTRIBUTE_DATA fad{};
                std::wstring active_file = shim_dir + L"\\XingYuTSFCore.active";
                probed_mtime_valid = true;
                if (GetFileAttributesExW(active_file.c_str(), GetFileExInfoStandard, &fad)) {
                    probed_mtime_present = true;
                    probed_mtime = fad.ftLastWriteTime;
                    if (!has_active_mtime_ ||
                        fad.ftLastWriteTime.dwLowDateTime != last_active_mtime_.dwLowDateTime ||
                        fad.ftLastWriteTime.dwHighDateTime != last_active_mtime_.dwHighDateTime) {
                        should_check_disk = true;
                    }
                } else if (has_active_mtime_) {
                    probed_mtime_present = false;
                    should_check_disk = true;
                }
            }
        }
    }

    if (!should_check_disk) return;

    // B4: Never deactivate/swap Core while any Shim/LangBar -> Core call is active on the stack,
    // or while Core has an active composition, eaten TestKeyDown, Shift tap, or async EditSession!
    if (core_call_depth_ > 0 || !IsCoreIdle()) {
        swap_pending_ = true;
        return;
    }

    // B5: Throttle repeated ResolveTargetCorePath failures (e.g. persistently invalid .active) while
    // allowing an immediate fresh check whenever SHM publishes a newer (gen, active_hash)!
    ULONGLONG now = GetTickCount64();
    bool shm_signal_changed_since_fail = got_shm &&
        (!has_failed_shm_ || gen != last_failed_shm_gen_ || active_hash != last_failed_shm_hash_);
    if (!force_disk_check && last_resolve_fail_tick_ != 0 &&
        !shm_signal_changed_since_fail &&
        (now - last_resolve_fail_tick_) < kFailedLoadBackoffMs) {
        return;
    }

    auto commit_observed_cursors = [&]() {
        if (got_shm) {
            last_seen_core_gen_ = gen;
            last_seen_active_hash_ = active_hash;
            has_seen_shm_ = true;
        }
        if (probed_mtime_valid) {
            has_active_mtime_ = probed_mtime_present;
            if (probed_mtime_present) {
                last_active_mtime_ = probed_mtime;
            }
        }
        last_resolve_fail_tick_ = 0;
        has_failed_shm_ = false;
        swap_pending_ = false;
    };

    std::wstring shim_dir = GetShimDirectory();
    std::wstring target_path;
    if (!ResolveTargetCorePath(shim_dir, target_path)) {
        // B5: Keep swap_pending_=true and DO NOT commit SHM/mtime cursors so transient AV/sharing errors retry cleanly!
        last_resolve_fail_tick_ = now;
        if (got_shm) {
            last_failed_shm_gen_ = gen;
            last_failed_shm_hash_ = active_hash;
            has_failed_shm_ = true;
        }
        swap_pending_ = true;
        return;
    }

    if (core_unk_ && _wcsicmp(target_path.c_str(), loaded_core_path_.c_str()) == 0) {
        // Server restarted on the exact same Core DLL — zero reload needed!
        commit_observed_cursors();
        return;
    }

    // Avoid tight retry loops if a newly deployed Core DLL failed to load
    if (!force_disk_check && !last_failed_target_path_.empty() &&
        _wcsicmp(target_path.c_str(), last_failed_target_path_.c_str()) == 0 &&
        (now - last_failed_target_tick_) < kFailedLoadBackoffMs) {
        swap_pending_ = true;
        return;
    }

    AddRef();
    swapping_core_ = true;
    bool ok = LoadAndActivateCore(target_path);
    swapping_core_ = false;
    // R5: Only commit observed cursors when swap completed cleanly without re-entrant lifecycle invalidation!
    if (ok && activated_ && core_unk_ != nullptr) {
        commit_observed_cursors();
    } else if (activated_) {
        swap_pending_ = true;
    }
    Release();
}

STDMETHODIMP XingYuShimTextService::QueryInterface(REFIID riid, void** ppvObj) {
    if (!ppvObj) return E_INVALIDARG;
    *ppvObj = nullptr;
    if (IsEqualIID(riid, IID_IUnknown) ||
        IsEqualIID(riid, IID_ITfTextInputProcessor) ||
        IsEqualIID(riid, IID_ITfTextInputProcessorEx)) {
        *ppvObj = static_cast<ITfTextInputProcessorEx*>(this);
    } else if (IsEqualIID(riid, IID_ITfKeyEventSink)) {
        *ppvObj = static_cast<ITfKeyEventSink*>(this);
    } else if (IsEqualIID(riid, IID_ITfThreadMgrEventSink)) {
        *ppvObj = static_cast<ITfThreadMgrEventSink*>(this);
    } else {
        return E_NOINTERFACE;
    }
    AddRef();
    return S_OK;
}

STDMETHODIMP_(ULONG) XingYuShimTextService::AddRef() { return ++ref_count_; }

STDMETHODIMP_(ULONG) XingYuShimTextService::Release() {
    ULONG r = --ref_count_;
    if (r == 0) {
        delete this;
        --g_dll_ref_count; // R3: Decrement after full destruction
    }
    return r;
}

STDMETHODIMP XingYuShimTextService::Activate(ITfThreadMgr* ptim, TfClientId tid) {
    return ActivateEx(ptim, tid, 0);
}

STDMETHODIMP XingYuShimTextService::ActivateEx(ITfThreadMgr* ptim, TfClientId tid, DWORD dwFlags) {
    if (!ptim) return E_INVALIDARG;
    if (activated_) Deactivate();

    thread_mgr_ = ptim;
    thread_mgr_->AddRef();
    client_id_ = tid;
    activate_flags_ = dwFlags;

    HRESULT hr = S_OK;
    ITfKeystrokeMgr* km = nullptr;
    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfKeystrokeMgr, reinterpret_cast<void**>(&km))) && km) {
        hr = km->AdviseKeyEventSink(client_id_, static_cast<ITfKeyEventSink*>(this), TRUE);
        km->Release();
    } else {
        hr = E_FAIL;
    }
    if (FAILED(hr)) { Deactivate(); return hr; }

    ITfSource* src = nullptr;
    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
        hr = src->AdviseSink(IID_ITfThreadMgrEventSink, static_cast<ITfThreadMgrEventSink*>(this), &thread_mgr_sink_cookie_);
        src->Release();
    } else {
        hr = E_FAIL;
    }
    if (FAILED(hr)) { Deactivate(); return hr; }

    if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfLangBarItemMgr, reinterpret_cast<void**>(&langbar_mgr_))) && langbar_mgr_) {
        shim_langbar_ = new (std::nothrow) XingYuShimLangBarButton(this);
        if (shim_langbar_) {
            langbar_mgr_->AddItem(shim_langbar_);
        }
    }

    activated_ = true;
    ++activate_gen_;
    EnsureCoreGenShm();
    last_resolve_fail_tick_ = 0;
    has_failed_shm_ = false;
    last_reap_attempt_tick_ = 0;
    MaybeHotSwapCore(true);
    return S_OK;
}

STDMETHODIMP XingYuShimTextService::Deactivate() {
    activated_ = false;
    ++activate_gen_;
    swap_pending_ = false;
    UnloadActiveCore();
    CloseCoreGenShm();

    if (shim_langbar_) {
        shim_langbar_->DetachOwner();
    }
    if (langbar_mgr_ && shim_langbar_) {
        langbar_mgr_->RemoveItem(shim_langbar_);
    }
    if (shim_langbar_) {
        shim_langbar_->Release();
        shim_langbar_ = nullptr;
    }
    if (langbar_mgr_) {
        langbar_mgr_->Release();
        langbar_mgr_ = nullptr;
    }

    if (thread_mgr_) {
        ITfKeystrokeMgr* km = nullptr;
        if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfKeystrokeMgr, reinterpret_cast<void**>(&km))) && km) {
            km->UnadviseKeyEventSink(client_id_);
            km->Release();
        }
        if (thread_mgr_sink_cookie_ != TF_INVALID_COOKIE) {
            ITfSource* src = nullptr;
            if (SUCCEEDED(thread_mgr_->QueryInterface(IID_ITfSource, reinterpret_cast<void**>(&src))) && src) {
                src->UnadviseSink(thread_mgr_sink_cookie_);
                src->Release();
            }
            thread_mgr_sink_cookie_ = TF_INVALID_COOKIE;
        }
        thread_mgr_->Release();
        thread_mgr_ = nullptr;
    }
    client_id_ = TF_CLIENTID_NULL;
    activate_flags_ = 0;
    ReapRetiredCoreModules();
    return S_OK;
}

STDMETHODIMP XingYuShimTextService::OnSetFocus(BOOL fForeground) {
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_) return S_OK;
    if (fForeground) {
        MaybeHotSwapCore();
    }
    HRESULT hr = S_OK;
    if (core_key_sink_) {
        CoreCallGuard cg(this);
        ITfKeyEventSink* ks = core_key_sink_;
        ks->AddRef();
        hr = ks->OnSetFocus(fForeground);
        ks->Release();
    }
    // B9: Also check hot-swap after losing foreground (so idle backgrounded apps immediately shed old Core DLLs!)
    if (!fForeground || swap_pending_) {
        MaybeHotSwapCore();
    }
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnTestKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_) return S_OK;
    MaybeHotSwapCore();
    if (!core_key_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfKeyEventSink* ks = core_key_sink_;
    ks->AddRef();
    HRESULT hr = ks->OnTestKeyDown(pic, wParam, lParam, pfEaten);
    ks->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnTestKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_key_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfKeyEventSink* ks = core_key_sink_;
    ks->AddRef();
    HRESULT hr = ks->OnTestKeyUp(pic, wParam, lParam, pfEaten);
    ks->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_key_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfKeyEventSink* ks = core_key_sink_;
    ks->AddRef();
    HRESULT hr = ks->OnKeyDown(pic, wParam, lParam, pfEaten);
    ks->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) {
    if (!pfEaten) return E_INVALIDARG;
    *pfEaten = FALSE;
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_key_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfKeyEventSink* ks = core_key_sink_;
    ks->AddRef();
    HRESULT hr = ks->OnKeyUp(pic, wParam, lParam, pfEaten);
    ks->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnPreservedKey(ITfContext* pic, REFGUID rguid, BOOL* pfEaten) {
    if (pfEaten) *pfEaten = FALSE;
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_key_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfKeyEventSink* ks = core_key_sink_;
    ks->AddRef();
    HRESULT hr = ks->OnPreservedKey(pic, rguid, pfEaten);
    ks->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnInitDocumentMgr(ITfDocumentMgr* pdim) {
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_tm_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfThreadMgrEventSink* tms = core_tm_sink_;
    tms->AddRef();
    HRESULT hr = tms->OnInitDocumentMgr(pdim);
    tms->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnUninitDocumentMgr(ITfDocumentMgr* pdim) {
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_tm_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfThreadMgrEventSink* tms = core_tm_sink_;
    tms->AddRef();
    HRESULT hr = tms->OnUninitDocumentMgr(pdim);
    tms->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnSetFocus(ITfDocumentMgr* pdimFocus, ITfDocumentMgr* pdimPrevFocus) {
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_) return S_OK;
    // B9: Always check at entry when focusing a doc (sets swap_pending_=true if currently busy composing!).
    if (pdimFocus != nullptr) {
        MaybeHotSwapCore();
    }
    HRESULT hr = S_OK;
    if (core_tm_sink_) {
        CoreCallGuard cg(this);
        ITfThreadMgrEventSink* tms = core_tm_sink_;
        tms->AddRef();
        hr = tms->OnSetFocus(pdimFocus, pdimPrevFocus);
        tms->Release();
    }
    // B9: Complete deferred swap after leaving composition, and allow idle focus-loss apps to release old Core DLLs.
    if (swap_pending_ || pdimFocus == nullptr) {
        MaybeHotSwapCore();
    }
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnPushContext(ITfContext* pic) {
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_tm_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfThreadMgrEventSink* tms = core_tm_sink_;
    tms->AddRef();
    HRESULT hr = tms->OnPushContext(pic);
    tms->Release();
    return hr;
}

STDMETHODIMP XingYuShimTextService::OnPopContext(ITfContext* pic) {
    ComRefPin<XingYuShimTextService> self_pin(this);
    if (swapping_core_ || !core_tm_sink_) return S_OK;
    CoreCallGuard cg(this);
    ITfThreadMgrEventSink* tms = core_tm_sink_;
    tms->AddRef();
    HRESULT hr = tms->OnPopContext(pic);
    tms->Release();
    return hr;
}

} // namespace xingyu::tsf

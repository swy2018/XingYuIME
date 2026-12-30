#pragma once
#include <windows.h>
#include <msctf.h>
#include <ctffunc.h>
#include <atomic>
#include <cstdint>
#include <string>
#include "ipc_protocol.h"
#include "tsf_core_abi.h"

namespace xingyu::tsf {

// Brand-new clean-room GUIDs exclusively for XingYu IME (must match Core & registry)
// CLSID: {8B4C2A1E-7F93-4D6B-9E12-5A8C3F1D6B01}
inline constexpr GUID CLSID_XingYuTextService = {
    0x8b4c2a1e, 0x7f93, 0x4d6b, { 0x9e, 0x12, 0x5a, 0x8c, 0x3f, 0x1d, 0x6b, 0x01 }
};
// Language Profile GUID: {8B4C2A1E-7F93-4D6B-9E12-5A8C3F1D6B02}
inline constexpr GUID GUID_XingYuProfile = {
    0x8b4c2a1e, 0x7f93, 0x4d6b, { 0x9e, 0x12, 0x5a, 0x8c, 0x3f, 0x1d, 0x6b, 0x02 }
};

class XingYuShimTextService;
struct CoreModuleEntry;

// Reaps any retired Core DLLs whose g_dll_ref_count has reached 0; returns true if any Core DLL remains loaded.
bool ReapRetiredCoreModules();

class XingYuShimLangBarButton final
    : public ITfLangBarItemButton
    , public ITfSource {
public:
    explicit XingYuShimLangBarButton(XingYuShimTextService* owner);
    ~XingYuShimLangBarButton();

    void DetachOwner();
    void AttachCoreButton(ITfLangBarItemButton* core_btn);
    void DetachCoreButton();
    void ForwardSinkUpdate(DWORD dwFlags);

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppvObj) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfLangBarItem
    STDMETHODIMP GetInfo(TF_LANGBARITEMINFO* pInfo) override;
    STDMETHODIMP GetStatus(DWORD* pdwStatus) override;
    STDMETHODIMP Show(BOOL fShow) override;
    STDMETHODIMP GetTooltipString(BSTR* pbstrToolTip) override;

    // ITfLangBarItemButton
    STDMETHODIMP OnClick(TfLBIClick click, POINT pt, const RECT* prcArea) override;
    STDMETHODIMP InitMenu(ITfMenu* pMenu) override;
    STDMETHODIMP OnMenuSelect(UINT wID) override;
    STDMETHODIMP GetIcon(HICON* phIcon) override;
    STDMETHODIMP GetText(BSTR* pbstrText) override;

    // ITfSource
    STDMETHODIMP AdviseSink(REFIID riid, IUnknown* punk, DWORD* pdwCookie) override;
    STDMETHODIMP UnadviseSink(DWORD dwCookie) override;

private:
    class SinkBridge;

    std::atomic<ULONG> ref_count_{ 1 };
    XingYuShimTextService* owner_ = nullptr;
    ITfLangBarItemSink* host_sink_ = nullptr;
    DWORD host_sink_cookie_ = 0;
    ITfLangBarItemButton* core_btn_ = nullptr;
    SinkBridge* bridge_sink_ = nullptr;
    DWORD core_sink_cookie_ = 0;
};

class XingYuShimTextService final
    : public ITfTextInputProcessorEx
    , public ITfKeyEventSink
    , public ITfThreadMgrEventSink {
public:
    XingYuShimTextService();
    ~XingYuShimTextService();

    // Checks CoreGen SHM (<5ns) or AppContainer fallback mtime and hot-swaps Core when idle.
    void MaybeHotSwapCore(bool force_disk_check = false);
    bool IsSwappingCore() const { return swapping_core_; }
    void EnterCoreCall() { ++core_call_depth_; }
    void LeaveCoreCall() { if (core_call_depth_ > 0) --core_call_depth_; }

    // IUnknown
    STDMETHODIMP QueryInterface(REFIID riid, void** ppvObj) override;
    STDMETHODIMP_(ULONG) AddRef() override;
    STDMETHODIMP_(ULONG) Release() override;

    // ITfTextInputProcessor / Ex
    STDMETHODIMP Activate(ITfThreadMgr* ptim, TfClientId tid) override;
    STDMETHODIMP ActivateEx(ITfThreadMgr* ptim, TfClientId tid, DWORD dwFlags) override;
    STDMETHODIMP Deactivate() override;

    // ITfKeyEventSink
    STDMETHODIMP OnSetFocus(BOOL fForeground) override;
    STDMETHODIMP OnTestKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnTestKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnKeyDown(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnKeyUp(ITfContext* pic, WPARAM wParam, LPARAM lParam, BOOL* pfEaten) override;
    STDMETHODIMP OnPreservedKey(ITfContext* pic, REFGUID rguid, BOOL* pfEaten) override;

    // ITfThreadMgrEventSink
    STDMETHODIMP OnInitDocumentMgr(ITfDocumentMgr* pdim) override;
    STDMETHODIMP OnUninitDocumentMgr(ITfDocumentMgr* pdim) override;
    STDMETHODIMP OnSetFocus(ITfDocumentMgr* pdimFocus, ITfDocumentMgr* pdimPrevFocus) override;
    STDMETHODIMP OnPushContext(ITfContext* pic) override;
    STDMETHODIMP OnPopContext(ITfContext* pic) override;

private:
    void EnsureCoreGenShm();
    void CloseCoreGenShm();
    bool ReadCoreGenSnapshot(LONG& out_gen, LONG& out_hash);
    bool IsCoreIdle() const;
    bool LoadAndActivateCore(const std::wstring& target_path);
    void UnloadActiveCore();

    std::atomic<ULONG> ref_count_{ 1 };
    ITfThreadMgr* thread_mgr_ = nullptr;
    ITfLangBarItemMgr* langbar_mgr_ = nullptr;
    XingYuShimLangBarButton* shim_langbar_ = nullptr;
    TfClientId client_id_ = TF_CLIENTID_NULL;
    DWORD activate_flags_ = 0;
    DWORD thread_mgr_sink_cookie_ = TF_INVALID_COOKIE;
    uint64_t activate_gen_ = 0;
    int core_call_depth_ = 0;
    bool activated_ = false;
    bool swapping_core_ = false;
    bool swap_pending_ = false;

    CoreModuleEntry* core_mod_ = nullptr;
    IUnknown* core_unk_ = nullptr;
    ITfTextInputProcessorEx* core_tip_ = nullptr;
    ITfKeyEventSink* core_key_sink_ = nullptr;
    ITfThreadMgrEventSink* core_tm_sink_ = nullptr;
    std::wstring loaded_core_path_;

    HANDLE core_gen_shm_ = nullptr;
    const xingyu::ipc::SharedCoreGeneration* core_gen_view_ = nullptr;
    LONG last_seen_core_gen_ = 0;
    LONG last_seen_active_hash_ = 0;
    bool has_seen_shm_ = false;
    ULONGLONG last_shm_open_attempt_tick_ = 0;
    ULONGLONG last_disk_poll_tick_ = 0;
    ULONGLONG last_reap_attempt_tick_ = 0;
    ULONGLONG last_resolve_fail_tick_ = 0;
    LONG last_failed_shm_gen_ = 0;
    LONG last_failed_shm_hash_ = 0;
    bool has_failed_shm_ = false;
    ULONGLONG last_failed_target_tick_ = 0;
    std::wstring last_failed_target_path_;
    FILETIME last_active_mtime_{};
    bool has_active_mtime_ = false;
};

extern std::atomic<long> g_dll_ref_count;
extern HINSTANCE g_hinst;

} // namespace xingyu::tsf

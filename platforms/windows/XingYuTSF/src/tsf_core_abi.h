#pragma once
#include <windows.h>
#include <msctf.h>
#include <cstdint>

namespace xingyu::tsf {

inline constexpr uint32_t kTsfCoreAbiVersion = 1;

// Stable C/COM ABI exported by XingYuTSFCore*.dll and driven by the permanent XingYuTSF.dll Shim.
// All objects crossing this boundary are standard COM interfaces so Shim and Core remain binary
// compatible across future MSVC toolsets and upgrades without restarting host applications.
struct XingYuCoreApi {
    uint32_t abi_version;
    uint32_t struct_size;

    // Creates a shim-hosted Core text service (does NOT advise KeyEventSink, ThreadMgrEventSink,
    // or register a LangBarItem with ITfLangBarItemMgr — the permanent Shim owns those registrations).
    // session_seq_override (non-zero) ensures unique session_id across reloads inside the same process.
    HRESULT (STDMETHODCALLTYPE* CreateHostedService)(uint32_t session_seq_override, IUnknown** ppUnk);

    // Returns TRUE iff the Core service has zero active compositions, edit sessions, pending commits,
    // replay keys, UI elements, timers, or armed modifier taps and is safe to Deactivate & hot-swap.
    BOOL (STDMETHODCALLTYPE* IsServiceIdle)(IUnknown* pService);

    // Returns an AddRef'd ITfLangBarItemButton owned by the Core service so Shim's permanent
    // LangBar button can delegate icon/tooltip/click/menu handling and bridge ITfLangBarItemSink.
    HRESULT (STDMETHODCALLTYPE* GetLangBarButton)(IUnknown* pService, ITfLangBarItemButton** ppButton);

    // Returns S_OK iff zero COM/helper references remain inside this Core DLL (safe for FreeLibrary).
    HRESULT (STDMETHODCALLTYPE* CanUnloadNow)();
};

using PfnXingYuCoreGetApi = HRESULT (STDMETHODCALLTYPE*)(uint32_t expected_abi, XingYuCoreApi* out_api);

} // namespace xingyu::tsf

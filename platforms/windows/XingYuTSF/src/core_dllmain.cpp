#include "tsf_service.h"
#include "tsf_core_abi.h"
#include <new>

namespace xingyu::tsf {
std::atomic<long> g_dll_ref_count{ 0 };
HINSTANCE g_hinst = nullptr;
} // namespace xingyu::tsf

namespace {

HRESULT STDMETHODCALLTYPE CoreCreateHostedService(uint32_t session_seq_override, IUnknown** ppUnk) {
    if (!ppUnk) return E_INVALIDARG;
    *ppUnk = nullptr;
    auto* svc = new (std::nothrow) xingyu::tsf::XingYuTextService(true, session_seq_override);
    if (!svc) return E_OUTOFMEMORY;
    *ppUnk = static_cast<ITfTextInputProcessorEx*>(svc);
    return S_OK;
}

BOOL STDMETHODCALLTYPE CoreIsServiceIdle(IUnknown* pService) {
    if (!pService) return TRUE;
    auto* tip = static_cast<ITfTextInputProcessorEx*>(pService);
    auto* svc = static_cast<xingyu::tsf::XingYuTextService*>(tip);
    return svc->IsIdleForHotSwap() ? TRUE : FALSE;
}

HRESULT STDMETHODCALLTYPE CoreGetLangBarButton(IUnknown* pService, ITfLangBarItemButton** ppButton) {
    if (!pService || !ppButton) return E_INVALIDARG;
    *ppButton = nullptr;
    auto* tip = static_cast<ITfTextInputProcessorEx*>(pService);
    auto* svc = static_cast<xingyu::tsf::XingYuTextService*>(tip);
    ITfLangBarItemButton* btn = svc->GetLangBarButtonAddRef();
    if (!btn) return E_FAIL;
    *ppButton = btn;
    return S_OK;
}

HRESULT STDMETHODCALLTYPE CoreCanUnloadNow() {
    return xingyu::tsf::g_dll_ref_count.load(std::memory_order_acquire) == 0 ? S_OK : S_FALSE;
}

} // namespace

BOOL WINAPI DllMain(HINSTANCE hinst, DWORD reason, LPVOID lpReserved) {
    (void)lpReserved;
    if (reason == DLL_PROCESS_ATTACH) {
        xingyu::tsf::g_hinst = hinst;
        DisableThreadLibraryCalls(hinst);
    }
    return TRUE;
}

extern "C" HRESULT STDMETHODCALLTYPE XingYuCore_GetApi(uint32_t expected_abi, xingyu::tsf::XingYuCoreApi* out_api) {
    if (!out_api) return E_INVALIDARG;
    if (expected_abi != xingyu::tsf::kTsfCoreAbiVersion) return E_NOINTERFACE;
    out_api->abi_version = xingyu::tsf::kTsfCoreAbiVersion;
    out_api->struct_size = sizeof(xingyu::tsf::XingYuCoreApi);
    out_api->CreateHostedService = &CoreCreateHostedService;
    out_api->IsServiceIdle = &CoreIsServiceIdle;
    out_api->GetLangBarButton = &CoreGetLangBarButton;
    out_api->CanUnloadNow = &CoreCanUnloadNow;
    return S_OK;
}

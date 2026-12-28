#pragma once
#include "ipc_protocol.h"
#include <windows.h>
#include <atomic>
#include <functional>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <vector>

namespace xingyu::ipc {

struct DispatchResult {
    bool handled = false;
    bool is_composing = false;
    uint32_t state_flags = 0;
    uint32_t state_revision = 0;
    std::string commit_utf8;
    std::string preedit_utf8;
    std::string snapshot_json;
};

using RequestCallback = std::function<DispatchResult(uint64_t conn_id, DWORD client_pid, const RequestHeader&, const std::vector<uint8_t>&)>;
using DisconnectCallback = std::function<void(uint64_t conn_id, uint32_t session_id)>;

class PipeServer {
public:
    PipeServer() = default;
    ~PipeServer();

    bool Start(RequestCallback cb, DisconnectCallback on_disconnect = nullptr);
    void Stop();

private:
    struct ClientEntry {
        uint64_t conn_id = 0;
        DWORD client_pid = 0;
        HANDLE pipe = INVALID_HANDLE_VALUE;
        std::thread thread;
        std::atomic<bool> done{ false };
        bool sent_key_event = false;
        uint32_t last_session_id = 0;
    };

    void RunLoop();
    void HandleClient(ClientEntry* entry);
    void DetachFinishedClientsLocked(std::vector<std::unique_ptr<ClientEntry>>& out_done);

    std::atomic<bool> running_{ false };
    std::atomic<bool> start_ok_{ false };
    std::atomic<uint64_t> next_conn_id_{ 1 };
    HANDLE stop_event_ = nullptr;
    HANDLE start_event_ = nullptr;
    std::thread accept_thread_;
    std::mutex mu_;
    std::vector<std::unique_ptr<ClientEntry>> clients_;
    RequestCallback cb_;
    DisconnectCallback on_disconnect_;
};

} // namespace xingyu::ipc

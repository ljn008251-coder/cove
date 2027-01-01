# Cove 历史侧栏的 Windows 参考实现

这是一个独立的 Rust / Win32 示例，供讨论历史检索、阅读与接手流程时对照。Cove 的 Go 构建无需 Rust。示例通过进程外窗口事件跟踪位置、缩放、主题和额度弹窗，无需 DLL 注入。独立运行时可用合成数据浏览历史，传入配置路径和十进制 Cove 窗口句柄后可观察窗口联动。原版 Cove 可使用手动复制草稿的回退流程。

在 Windows 上从此目录用 PowerShell 7 运行以下命令。

```powershell
@{ history = "$PWD/demo/history"; profile = "$PWD/demo/profile"; files = "$PWD/demo/files" } | ConvertTo-Json | Set-Content -Encoding utf8NoBOM demo/cove.json
cargo test --locked
cargo run --locked --bin cove-id -- hist-demo --meta
cargo run --locked --bin cove-id -- --agent Codex sample-session --json
cargo run --locked --bin cove-sidecar -- demo/cove.json
```

`cove-id` 也接受 `COVE_HISTORY_CONFIG` 指定的配置文件。`history`、`profile` 和 `files` 使用绝对路径，分别对应索引与正文、配置根目录和附件目录。配置目录会保存宽度和本地标识映射，索引目录可保存置顶状态。仅在可信的测试数据副本上操作。要验证路径迁移，可设置 `COVE_HISTORY_OLD_ROOT` 和 `COVE_HISTORY_NEW_ROOT`。导出和复制前请检查消息、文件路径与标识。

`src/panel/search.rs` 包含跨消息检索，`src/markdown.rs` 和 `src/files.rs` 处理正文及关联文件，`src/paired.rs`、`src/watch.rs` 和 `src/quota.rs` 处理窗口联动，`src/continuation.rs` 生成接续草稿。图标来源与许可见 `NOTICE.txt` 和 `src/actions.LICENSE`。

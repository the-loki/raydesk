# Raydesk

自托管远程桌面。服务端管理账号、组织、设备和连接授权。画面和输入通过 WebRTC 传递，可配置 coturn 中继。只在有权操作的桌面上配对和使用。

## 从源码验证

需要 Docker。构建和测试都在 Linux 容器中运行。开发镜像与运行时依赖分开，真实用户桌面不会挂载到测试容器。

```sh
./dev image
./dev tests/linux.sh
./dev cargo build --release --locked
```

`tests/linux.sh` 运行 Rust 测试和真实 Chromium 主控，分别通过直连和强制中继操作 Xvfb 桌面。硬件编码基准使用 `./dev gpu cargo run --release -p raydesk-client --example codec_bench -- nvenc`，CPU 基准使用 `./dev cargo run --release -p raydesk-client --example codec_bench -- cpu`。

## 本机试用

启动 `target/release/raydesk-server`。在浏览器访问 `http://127.0.0.1:9120`，注册账号，点击「添加设备」。在已授权的图形会话中执行以下命令，按提示输入一次性配对码。

```sh
target/release/raydesk-host pair --server http://127.0.0.1:9120 --name Studio
target/release/raydesk-host run
```

默认每次请求都需要被控端明确允许。仅在信任组织所有成员时才运行 `raydesk-host run --unattended`。关闭程序即可停止共享。

[名词表](GLOSSARY.md) · [验证范围](docs/validation.md)

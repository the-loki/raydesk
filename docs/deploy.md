# 自托管 Raydesk

这套配置用于一台具有固定公网 IPv4 的 Linux 服务器。浏览器和桌面主控共用同一个 HTTPS 地址。Caddy 提供 HTTPS 和 WSS，Raydesk 处理账号、授权和信令，coturn 处理网络中继。页面嵌在服务端二进制中，无需另装 Node.js。部署机器应由你信任的管理员维护，因为它掌握组织授权、信令和浏览器页面。

## 准备环境

需要 Docker Engine、Docker Compose 和 OpenSSL 命令行。将专用域名的 A 记录指向公网 IPv4。服务器位于 NAT 后方时，需在上游和云防火墙将下列端口原样转发到它。

| 端口 | 用途 |
| --- | --- |
| TCP 80、443 | Caddy 证书验证、HTTPS 和 WSS |
| UDP 443 | HTTP/3 |
| UDP 和 TCP 3478 | STUN 和 TURN 客户端连接 |
| UDP 49160–49223 | TURN 中继分配，外部与内部端口号必须相同 |

公网证书签发需要正确的 DNS 和入站端口。详细条件见 [Caddy 自动 HTTPS](https://caddyserver.com/docs/automatic-https)。中继公布的地址是外部 IP，映射方式见 [coturn 配置示例](https://raw.githubusercontent.com/coturn/coturn/master/examples/etc/turnserver.conf)。无需公开 9120。防火墙还需允许服务端访问 DNS、证书服务和对端的媒体端口。

## 启动

### 使用服务镜像包

在 Linux amd64 服务器上解压 `raydesk-版本-services-linux-amd64.tar.gz`，进入包含 `images.tar` 的目录，运行下列命令。使用源码部署时跳过这一步。

```sh
docker image load -i images.tar
```

包中包含账号服务与网页主控、Caddy、coturn 三个镜像及配套配置。Compose 使用包内的版本标签，只使用本地镜像。导入过程可以离线进行。默认公网证书申请和更新仍需联网。

### 从源码构建

使用源码时，在仓库根目录执行 `deploy/build.sh`。需要为另一台机器制作镜像包时，先用 `./dev image` 准备开发镜像和 `./dev cargo fetch --locked` 缓存依赖，再执行 `deploy/bundle.sh`。打包器会构建镜像，覆盖本地同版本镜像标签，并将压缩包写到 `dist/`。

### 首次配置和启动

从解压目录或仓库根目录操作。将示例中的域名和地址换成实际值。`deploy/init.sh` 创建独立的注册密钥和 TURN 密钥。已经有 `deploy/.env` 时直接跳过初始化，升级时保留这份文件和数据卷。

```sh
deploy/init.sh desk.example.com 203.0.113.5
cd deploy
docker compose up -d --no-build
docker compose ps
```

访问 `https://你的域名`，将 `deploy/.env` 中的 `RAYDESK_SIGNUP_KEY` 通过可信渠道单独交给获准注册的用户。注册码允许创建账号，加入别人的组织还需该组织所有者另行邀请。请保密配置文件、数据库备份和机器配对文件。具有 Docker 管理权限的用户可查看容器环境变量。切勿将 TURN 密钥发给客户端。

一般保留 `RAYDESK_RELAY_ONLY=0`，优先尝试直连，失败时使用中继。设置为 `1` 后重新执行 `docker compose up -d --no-build` 可强制转发，用于限制端点地址暴露或复查中继。默认配方支持 IPv4、客户端使用 UDP 或 TCP 连接 TURN、UDP 中继分配，未配置 TURN over TLS。只放行 HTTPS 代理的网络仍可能无法连接。客户端与中继之间的 TCP 传输会受丢包重传影响。视频和数据通道由 WebRTC 加密，需信任提供信令和页面的服务端。

## 维护

- 在 `deploy/` 下执行 `docker compose logs --tail 80 server edge turn` 检查状态。容器使用非 root 用户、只读根文件系统和单独的数据卷。证书和数据库分别保存在 `certificates`、`database` 命名卷中。
- 备份时先停止服务以取得一致副本。保留整个数据库目录、证书卷和原始 `.env`。恢复到新环境时保留卷内属主 UID 65532。更新版本可重新构建镜像并执行 `docker compose up -d --no-build`。普通 `docker compose down` 保留卷，附加 `-v` 将清空数据。
- 注册码泄露后更换 `RAYDESK_SIGNUP_KEY` 并重建服务容器。此举不会撤销已有成员资格。组织所有者可移除成员或忘记设备，被控端也可主动解除配对。更换 TURN 密钥时需同时更新服务端和中继。
- 单台服务端使用 SQLite 与进程内在线状态，适合小规模自托管。服务重启会中断现有会话，被控端会尝试重新上线。每台机器一次只接入一个主控。中继分配总数上限为 60，单次连接可能占用多个分配，部署前按实际带宽与并发用量调节。没有部署公网集群或验证公网容量。

## 使用已有反向代理和中继

可以单独运行 `raydesk-server`。未设置公开地址时默认只监听 `127.0.0.1:9120`。对外使用时，通过 TLS 代理转发 HTTP 和 WebSocket，保留原始 Host 和 Origin。代理到应用之间使用受信任的内部网络。

| 环境变量 | 含义 |
| --- | --- |
| `RAYDESK_LISTEN` | 监听的 IP 和端口 |
| `RAYDESK_DB` | SQLite 文件，默认当前目录的 `raydesk.db` |
| `RAYDESK_ORIGIN` | 精确的 `https://主机名[:端口]`，无末尾斜杠，不支持子路径 |
| `RAYDESK_SIGNUP_KEY` | 开通账号所需的注册码，单独运行且留空时开放注册 |
| `RAYDESK_ICE` | 逗号分隔的 STUN 和 TURN URL，示例见 `deploy/compose.yml` |
| `RAYDESK_TURN_SECRET` | 与 coturn 的静态鉴权密钥一致，至少 32 字节。服务端下发一小时有效的临时凭证 |
| `RAYDESK_RELAY_ONLY` | `1` 为只用中继，必须配置 TURN |

使用内网 CA 时，在浏览器和系统中信任管理员核实的根证书。Linux 原生客户端也可通过 `SSL_CERT_FILE` 指定受信 PEM 证书集合。程序不会跳过主机名验证。

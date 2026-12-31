# 自托管 Raydesk

这套配置用于一台具有固定公网 IPv4 的 Linux 服务器。浏览器和桌面主控端共用同一个 HTTPS 地址。Caddy 提供 HTTPS 和 WSS，`raydesk-server` 统一处理账号、组织授权、信令以及单端口内置动态鉴权中继（同时服务原生 `native-v1` 二进制转发与浏览器 WebRTC 的 STUN/TURN）。页面嵌在服务端二进制中，无需另装 Node.js，也无需单独部署外部中继服务。部署机器应由你信任的管理员维护，因为它掌握组织授权、信令和浏览器页面。

## 准备环境

需要 Docker Engine、Docker Compose 和 OpenSSL 命令行。将专用域名的 A 记录指向公网 IPv4。服务器位于 NAT 后方时，需在上游和云防火墙将下列端口原样转发到它。

| 端口 | 用途 |
| --- | --- |
| TCP 80、443 | Caddy 证书验证、HTTPS 和 WSS |
| UDP 443 | HTTP/3 |
| UDP 和 TCP 3478 | 内置 STUN/TURN 与原生 `native-v1` 单端口中继 |

公网证书签发需要正确的 DNS 和入站端口。详细条件见 [Caddy 自动 HTTPS](https://caddyserver.com/docs/automatic-https)。内置中继采用纯内存虚拟中继端口，不向外部发起出站 UDP 连接，因此**无需开放额外的大范围 UDP 端口段**，也无需公开 `9120`。防火墙仅需放行上述入站端口以及 Caddy 申请证书所需的出站 DNS/HTTPS 访问。

## 启动

### 使用服务镜像包

在 Linux amd64 服务器上解压 `raydesk-版本-services-linux-amd64.tar.gz`，进入包含 `images.tar` 的目录，运行下列命令。使用源码部署时跳过这一步。

```sh
docker image load -i images.tar
```

包中包含账号与内置中继服务（`raydesk-server`）和 Caddy 反向代理（`raydesk-edge`）两个镜像及配套配置。Compose 使用包内的版本标签，只使用本地镜像。导入过程可以离线进行。默认公网证书申请和更新仍需联网。

### 从源码构建

使用源码时，在仓库根目录执行 `deploy/build.sh`。需要为另一台机器制作镜像包时，先用 `./dev image` 准备开发镜像和 `./dev cargo fetch --locked` 缓存依赖，再执行 `deploy/bundle.sh`。打包器会构建镜像，覆盖本地同版本镜像标签，并将压缩包写到 `dist/`。

### 首次配置和启动

从解压目录或仓库根目录操作。将示例中的域名和公网 IPv4 换成实际值。`deploy/init.sh` 只生成随机的 `RAYDESK_SERVER_KEY`，写入域名、公网 IPv4 与默认中继策略；中继凭证完全在进程内按会话动态签发与即时吊销，不需要配置任何静态 TURN 密钥。已经有 `deploy/.env` 时直接跳过初始化，升级时保留这份文件和数据卷。

```sh
deploy/init.sh desk.example.com 203.0.113.5
cd deploy
docker compose up -d --no-build
docker compose ps
```

访问 `https://你的域名`，将 `deploy/.env` 中的 `RAYDESK_SERVER_KEY` 通过可信渠道单独交给获准使用的用户。不登录的连接、注册和登录都要提供这个服务器密钥，桌面应用和浏览器填写一次后会保存。加入别人的组织还需该组织所有者另行邀请。请保密配置文件、数据库备份和机器登记文件。具有 Docker 管理权限的用户可查看容器环境变量。

一般保留 `RAYDESK_RELAY_ONLY=0`，优先尝试直连，失败时自动切换内置中继（支持 UDP 优先及自动 TCP 回退）。设置为 `1` 后重新执行 `docker compose up -d --no-build` 可强制全部流量走内置中继，用于限制端点地址暴露或复查中继。默认配方在 `:3478` 上支持 IPv4 UDP 与 TCP，未配置 TURN over TLS；只放行 HTTPS 代理的网络仍可能无法连接。客户端与中继之间的 TCP 传输会受丢包重传影响。原生主控端使用 `native-v1` 端到端加密（X25519 + ChaCha20-Poly1305），浏览器使用 WebRTC 加密，两者仍需信任提供信令和页面的服务端。

## 维护

- 在 `deploy/` 下执行 `docker compose logs --tail 80 server edge` 检查状态。两个容器均使用非 root 用户、只读根文件系统、丢弃全部 Linux Capability（`edge` 仅保留绑定 80/443 所需的 `NET_BIND_SERVICE`）和单独的数据卷。证书和数据库分别保存在 `certificates`、`database` 命名卷中。
- 备份时先停止服务以取得一致副本。保留整个数据库目录、证书卷和原始 `.env`。恢复到新环境时保留卷内属主 UID 65532。更新版本可重新构建镜像并执行 `docker compose up -d --no-build`。普通 `docker compose down` 保留卷，附加 `-v` 将清空数据。
- 服务器密钥泄露后更换 `RAYDESK_SERVER_KEY` 并重建服务容器，用户下次登录或不登录连接时需要填写新密钥。此举不会撤销已有成员资格，也不会中断已登录的会话和已登记的被控机。组织所有者可移除成员或机器，被控机也可主动移出组织；活动会话对应的信令与中继凭证会同步失效。
- 单台服务端使用 SQLite 与进程内在线及中继状态，适合小规模自托管。服务重启会中断现有会话，被控机会尝试重新上线。每台机器一次只接入一个主控端。内置中继默认上限为 256 个活跃分配与 256 条 TCP 中继连接，每个控制会话结束后立即释放。没有部署公网集群或验证公网容量。

## 单独运行与已有反向代理

可以单独运行 `raydesk-server`。默认只监听 `127.0.0.1:9120`，不启用内置中继。

在可信的局域网中可以直接使用 HTTP。将 `RAYDESK_LISTEN` 设为本机的局域网地址，其他电脑打开 `http://局域网地址:9120`：

```sh
RAYDESK_LISTEN=192.0.2.10:9120 RAYDESK_SERVER_KEY=自定密钥 raydesk-server
```

用主机名而不是 IP 地址访问时，还要设置 `RAYDESK_ORIGIN=http://主机名:9120`，以免其他网站借自己的域名访问这台服务器。

HTTP 不加密。同一网络中的人可以读到账号密码、连接密码、服务器密钥和登录会话，也可以篡改网页和信令，端到端加密因此不再可靠。浏览器也不允许 HTTP 页面直接读写剪贴板，或把大于 64 MiB 的下载写入文件。此时用 Ctrl+V 发送、手动复制取回的文本，或改用桌面应用。

经过公网或不可信的网络时，通过 TLS 代理转发 HTTP 和 WebSocket，保留原始 Host 和 Origin，将 `RAYDESK_ORIGIN` 设为 `https://` 地址，并按需开启内置中继端口 `:3478`。代理到应用之间使用受信任的内部网络。

服务端对每个账号名限制每分钟 8 次密码尝试，并且全站同时只校验 4 个密码。不登录的电脑每分钟最多新增 60 台。公网服务应设置服务器密钥，并在代理上按来源地址限制 `/api/login`、`/api/register`、`/api/guest`、`/api/host` 和 `/api/control/` 的频率，避免大量请求让正常用户无法登录。

| 环境变量 | 含义 |
| --- | --- |
| `RAYDESK_LISTEN` | HTTP/WS 监听的 IP 和端口（默认 `127.0.0.1:9120`） |
| `RAYDESK_DB` | SQLite 文件，默认当前目录的 `raydesk.db` |
| `RAYDESK_ORIGIN` | 精确的 `https://主机名[:端口]` 或 `http://主机名[:端口]`，无末尾斜杠，不支持子路径。留空时只接受 `localhost` 和 IP 地址的 HTTP 访问 |
| `RAYDESK_SERVER_KEY` | 使用这台服务器都要提供的密钥，不登录也一样。单独运行且留空时，任何人都能注册，也能用设备号呼叫机器 |
| `RAYDESK_RELAY_LISTEN` | 内置单端口中继监听的 IP 和端口（Compose 默认 `0.0.0.0:3478`，同时绑定 UDP 和 TCP） |
| `RAYDESK_PUBLIC_IP` | 对外公布的公网 IPv4 或内部主机名（不可含协议或端口）；供其他电脑使用且中继监听 `0.0.0.0` 时必填 |
| `RAYDESK_RELAY_ONLY` | `1` 为只用中继，必须配置 `RAYDESK_RELAY_LISTEN` |

使用内网 CA 时，在浏览器和系统中信任管理员核实的根证书。Linux 原生主控端与被控机也可通过 `SSL_CERT_FILE` 指定受信 PEM 证书集合。程序不会跳过主机名验证。

## 从 0.1.3 升级

新版服务器第一次启动时会改写数据库，为每台电脑分配 9 位设备号。旧版服务器不能再打开它，请先停止服务并备份数据库。

升级后，能访问服务器的人不登录也可以用设备号和密码尝试连接。公网服务器请设置 `RAYDESK_SERVER_KEY`。还没有升级的电脑仍然只接受组织成员。

## 从 0.1.0 升级

`RAYDESK_SIGNUP_KEY` 改名为 `RAYDESK_SERVER_KEY`，登录时也要提供。升级前在 `deploy/.env` 中改名，值可以保留。仍使用旧名称时服务不会启动，以免变成任何人都能注册。

请同时升级桌面应用。0.1.0 的桌面应用无法登录设有密钥的服务器，已登记的被控机可以继续上线。

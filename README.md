<p align="center">
  <img src="assets/sonora.svg" width="96" height="96" alt="Sonora">
</p>

<h1 align="center">Sonora</h1>

<p align="center">
  <strong>和朋友一起开黑，自己开一台语音服务器。</strong><br>
  Windows 自托管语音聊天 · Rust + GPUI · 双端便携，免注册
</p>

<p align="center">
  <a href="https://github.com/biu788/Sonora/releases/latest"><img src="https://img.shields.io/github/v/release/biu788/Sonora?label=release&color=526bea" alt="最新版本"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-AGPLv3-108979" alt="AGPL-3.0-only"></a>
</p>

<p align="center"><strong>简体中文</strong> · <a href="README.en.md">English</a></p>

<p align="center">
  <a href="https://github.com/biu788/Sonora/releases/download/v0.8.3/Sonora.0.8.3.zip"><strong>下载客户端</strong></a> ·
  <a href="https://github.com/biu788/Sonora/releases/download/v0.8.3/Sonora.Server.0.8.3.zip"><strong>下载服务端</strong></a> ·
  <a href="docs/guide.md">使用手册</a> ·
  <a href="https://github.com/biu788/Sonora/releases">版本记录</a> ·
  <a href="https://github.com/biu788/Sonora/issues">反馈问题</a>
</p>

<p align="center">
  <img src="docs/images/dark.png" width="46%" alt="深色模式下，两个成员正在周末开黑频道里">
  &nbsp;
  <img src="docs/images/light.png" width="46%" alt="浅色模式下的语音设置和麦克风测试">
</p>

## 第一次通话

Windows x64 便携版分两个包。加入朋友的服务器只需下载客户端。自己开服并参与通话，请把两个包分别解压到可写目录。

1. **开服**　双击 `Sonora Server\Sonora Server.exe`，在系统托盘找到 Sonora。首次启动会生成 `server.json` 和 `identity.json`，默认监听 UDP **2303**，上限 128 人。
2. **创建频道**　开服者在本机运行 `Sonora\Sonora.exe`，地址填 `127.0.0.1`。展开「管理员连接」，输入 `server.json` 里的 `admin_key` 后连接。点击服务器名称，在「信息」里创建第一个频道。
3. **邀请朋友**　朋友在客户端填写服务器地址和昵称，点击「连接」。局域网使用开服电脑的局域网 IP，跨网络连接需要 UDP 端口可达。新服默认没有密码，对外开放前请先设置入服密码。
4. **双击同一个频道**　刚连接时大家都在等候区，只能打字。进入频道后按住 <kbd>V</kbd> 说话，松开停止。双击等候区即可退出语音，仍可继续聊天。

> [!IMPORTANT]
> Sonora 使用 QUIC 和 TLS 1.3 加密客户端到服务器的传输，服务器中转语音和文字，未提供端到端加密。**客户端将本人收发的聊天内容（包括私聊）以明文保存在本机**。

## 通话时能做什么

| 场景 | 操作 |
| --- | --- |
| 不方便一直按键 | 在左下角切换按键说话、语音激活或持续发言。语音设置里可以换设备、试麦、改按键和激活阈值。 |
| 队友声音太小 | 右键该成员，单独调整到 0%–500%。默认 100%，滚轮每格微调 1%。 |
| 想分队聊天 | 建立子频道、拖动排序、设置密码和人数限制。每个频道独立选择 16、64、128 或 192 kbps，默认 64 kbps。 |
| 想找人单聊 | 双击昵称打开私聊。服务器、频道和私聊各有独立标签。 |
| 每晚都来 | 收藏服务器并勾选「启动时自动加入」。自动连接后仍停在等候区，由你决定何时加入语音。 |
| 想换个样子 | 切换深浅色主题，上传并裁剪服务器或个人头像。支持 5 MB 以内的 PNG、JPEG、WebP 和 GIF。 |

## 数据放在哪里

配置、日志和头像都放在对应程序旁边，无需数据库。客户端默认关闭到托盘，彻底退出请使用托盘菜单。

- **客户端**　`logs/YYYY-MM-DD.log` 按天保存本人收发的纯文本聊天记录。`client.json` 保存偏好、书签、身份 ID 和证书指纹。已记住的密码和管理密钥通过 Windows DPAPI 加密，换电脑或 Windows 用户后需要重新输入。身份 ID 仅用于关联头像等数据，不能证明本人身份。
- **服务端**　`server.json` 包含管理密钥及明文密码，`identity.json` 包含证书私钥。日志在 `logs/`，头像在 `avatars/`。分发给朋友时，请使用干净的发布包。

更多细节见[使用手册](docs/guide.md)，包括证书核对、密码重试限制和设备故障恢复。

## 从源码构建

在 Windows x64 上安装 Rust stable（MSVC）、Visual Studio C++ 构建工具、含 `fxc.exe` 的 Windows SDK、CMake 和 Ninja。客户端运行时需要 Direct3D 11。

打开 Visual Studio 的 **x64 Native Tools Command Prompt**，运行以下命令。

```bat
git clone https://github.com/biu788/Sonora.git
cd Sonora
cargo build --release --locked
```

生成的 `client.exe` 和 `server.exe` 位于 `target/release/`。需要制作便携包时，在项目根目录运行 `cargo run --release --locked --example package`。打包工具会生成图标、运行测试、编译并校验内嵌许可声明，再使用 Windows 自带的 `tar.exe` 生成 `Sonora 0.8.3.zip` 和 `Sonora Server 0.8.3.zip`。

准备下一个补丁版本时，先用 `git fetch --tags` 同步标签，再运行 `cargo dist`。它会根据当前系列的最新标签递增版本号，同步更新文档并打包。同一版本打标签前重复运行不会跳号。

## 反馈与贡献

欢迎提交 [Issue](https://github.com/biu788/Sonora/issues) 或 Pull Request。反馈问题时请附上 Windows 版本、Sonora 版本和复现步骤。请先遮挡地址、密钥和聊天内容，避免上传完整配置或原始日志。

界面使用 [GPUI](https://gpui.rs/) 和 [GPUI Component](https://github.com/longbridge/gpui-component)，网络使用 [Quinn](https://github.com/quinn-rs/quinn) 和 [rustls](https://github.com/rustls/rustls)，音频使用 [CPAL](https://github.com/RustAudio/cpal) 和 [Opus](https://opus-codec.org/)。

## 许可证

© 2026 [biu788](https://github.com/biu788)。Sonora 采用 [GNU Affero 通用公共许可证第 3 版](LICENSE)（`AGPL-3.0-only`）。第三方组件遵循各自的许可证。查看[本版本源码](https://github.com/biu788/Sonora/tree/v0.8.3)或[程序内嵌的许可声明](docs/guide.md#查看许可声明)。

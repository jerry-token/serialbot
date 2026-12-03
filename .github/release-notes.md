**Beta.** Please report problems in [Issues](https://github.com/jerry-token/serialbot/issues) with your OS and USB-serial chip (CH340 / CP2102 / FT232 / …).
**Beta 测试版。** 遇到问题请在 [Issues](https://github.com/jerry-token/serialbot/issues) 反馈，并附上操作系统和串口芯片型号。

### New in this release / 本版新增

- **No lost data in long high-speed runs / 高速压测不再丢数据**: serial ports are read at a raised priority (real-time on Linux where allowed), and on Windows the driver gets a receive buffer of about five seconds. The status bar shows the priority.
  串口以更高的优先级读取（Linux 允许时为实时优先级），Windows 上驱动的接收缓冲区加大到约 5 秒的数据量。状态栏会显示当前的优先级。
- **Sending waits out flow control / 发送能等过流控暂停**: a send no longer fails when the port pauses for more than 20 ms (a slow device, CTS low, XOFF); it fails only after 2 s without progress.
  串口暂停超过 20 ms（对端慢、CTS 无效、XOFF）时，发送不再中途失败；只有连续 2 秒发不出去才报错。
- **Log font / 日志字体**: Settings lets you pick any installed font, with a sample line. The default tells 0 from O and 1 from l, and on Linux the log is now really monospaced.
  设置里可以选任意已安装的字体，并显示示例。默认字体能区分 0 和 O、1 和 l；Linux 上的日志现在也确实是等宽字体了。

### Downloads / 下载

Exact file sizes are listed at the end. 各文件的实际大小见文末。

| System | File | Notes |
|---|---|---|
| Windows 10/11 x64 | `SerialBot_*_x64-setup.exe` | Installer, no admin needed. 安装版，无需管理员权限 |
| Windows 10/11 x64 | `serialbot_windows_x64.exe` | Portable, no install. 免安装版，直接运行（需系统自带的 WebView2） |
| macOS 11+ (Apple Silicon & Intel) | `SerialBot_*_universal.dmg` | See note below. 见下方说明 |
| Linux x64 | `SerialBot_*_amd64.AppImage` | `chmod +x` then run. 加执行权限后直接运行 |
| Debian / Ubuntu x64 | `SerialBot_*_amd64.deb` | `sudo apt install ./SerialBot_*.deb` |
| Linux arm64 | `SerialBot_*_aarch64.AppImage` | Raspberry Pi 4/5 (64-bit OS) and other ARM boards. 树莓派 4/5（64 位系统）等 ARM 设备 |
| Debian / Ubuntu arm64 | `SerialBot_*_arm64.deb` | `sudo apt install ./SerialBot_*_arm64.deb` |

**Command line / 命令行版 (`serialbot-cli`)**: a separate download, not included in the app's installers. 单独下载，App 安装包里不含。

| System | File | Notes |
|---|---|---|
| Windows 10/11 x64 | `serialbot-cli-*-windows-x64.zip` | Unzip, put `serialbot-cli.exe` on your PATH. 解压后把 `serialbot-cli.exe` 放进 PATH |
| macOS 11+ (Apple Silicon & Intel) | `serialbot-cli-*-macos-universal.tar.gz` | `tar xzf …`, then `xattr -d com.apple.quarantine serialbot-cli` once. 解压后执行一次去隔离 |
| Linux x64 / arm64 | `serialbot-cli-*-linux-x64.tar.gz` / `…-linux-arm64.tar.gz` | Any distribution. 任意发行版 |
| Debian / Ubuntu x64 / arm64 | `serialbot-cli-*-linux-amd64.deb` / `…-linux-arm64.deb` | `sudo apt install ./serialbot-cli-*.deb`, with shell completions. 含命令补全 |

**macOS:** the app is not notarized yet. If macOS says the app "is damaged" or "cannot be opened", run once:
macOS 版暂未公证，若提示「已损坏」或「无法打开」，在终端执行一次：

```sh
xattr -dr com.apple.quarantine /Applications/SerialBot.app
```

**Windows:** SmartScreen may warn about an unknown publisher: click "More info" → "Run anyway".
Windows 可能提示「未知发布者」，点「更多信息」→「仍要运行」。

**Linux serial permissions / Linux 串口权限:** `sudo usermod -aG dialout $USER`, then log out and in again. 执行后重新登录。

### What SerialBot does / 主要功能

- SerialBot works with serial ports, TCP and UDP, several at once, and offers text / HEX views, plots, a terminal mode, test sequences and XMODEM / YMODEM.
  SerialBot 支持串口、TCP 和 UDP，可以同时打开多个，提供文本 / HEX 显示、波形图、终端模式、测试序列和 XMODEM / YMODEM。
- It decodes and builds frames of Modbus RTU, SLCAN and your own protocols described in TOML.
  它能按 Modbus RTU、SLCAN 和用 TOML 描述的自定义协议解析帧、组帧。
- AI agents use your ports through the built-in MCP server, and every change waits for your approval.
  AI 智能体通过内置的 MCP 服务使用串口，每次改动都要经过你的确认。
- `serialbot-cli` does the same in a terminal, for SSH sessions, scripts and CI.
  命令行版 `serialbot-cli` 在终端里也能做到，适合 SSH、脚本和 CI。

**Beta.** Please report problems in [Issues](https://github.com/jerry-token/serialbot/issues) with your OS and USB-serial chip (CH340 / CP2102 / FT232 / …).
**Beta 测试版。** 遇到问题请在 [Issues](https://github.com/jerry-token/serialbot/issues) 反馈，并附上操作系统和串口芯片型号。

### New in this release / 本版新增

- **Port names / 串口名字** ([#188](https://github.com/jerry-token/serialbot/issues/188)): give a port a name such as `host` with 🏷 next to the port list. The name follows the device when its port number changes after a reboot, a replug, download mode or a different enumeration order: SerialBot knows the device by its USB serial number, or, without a unique one (most CH340 boards), by the USB socket it is plugged in, hubs included. Tabs show the name, a session that loses its device reopens it under its new port number, and AI agents and `serialbot-cli` open the port by name. SerialBot never guesses: when two devices match or another device sits in the socket, the name waits and says why.
  用串口列表旁的 🏷 按钮给串口起名，比如「主机」。开发板重启、重新插拔、进出下载模式，或者电脑换了枚举顺序，串口号变了，名字仍然跟着设备：SerialBot 按 USB 序列号认出设备；没有唯一序列号的（多数 CH340 板子）则按所插的 USB 口来认，HUB 也算在内。标签会显示这个名字；会话丢了设备，会按新的串口号重新打开；AI 和 `serialbot-cli` 都能用名字打开串口。SerialBot 不会乱猜：两个设备都符合，或者原来的 USB 口上换了别的设备时，名字会先空着，并说明原因。
- **A readable status bar / 状态栏不再被截断**: in narrow windows only the port name gives way; the read priority shows as ⚡ RT.
  窗口较窄时，状态栏只会缩短端口名，读取优先级显示为「⚡ 实时」。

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

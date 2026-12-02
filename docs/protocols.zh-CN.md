# 自定义协议

SerialBot 自带 Modbus RTU 和 SLCAN 解析。其他协议（比如你板子上 `AA 55` 开头的帧），用一个小小的 TOML
文件描述出来，SerialBot 就会逐条显示消息和各字段，校验校验和，并标出对不上的字节。

最快的方式是用编辑器：打开帧解析窗口（日志上方的 ▤），点 **编辑协议…**。一边是协议描述，另一边是你粘贴的字节（十六进制）
按它解析出的帧，边改边更新；描述有错时直接显示错误和行号。点 **保存** 写入协议文件夹并选中它。

也可以自己把文件放进**协议文件夹**：在帧解析窗口点 **协议文件…**。第一次会创建这个文件夹，
并放一个 `example.toml`。之后文件就会出现在“协议”列表里；保存修改后，点回帧解析窗口，就会按新的描述重新解析。
在终端里：

```sh
serialbot-cli monitor COM3 --decode thermostat          # 协议文件夹里的 thermostat.toml
serialbot-cli monitor COM3 --decode ./thermostat.toml   # 任意文件
```

Windows 上的协议文件夹是 `文档\SerialBot\protocols`，微软商店版和 `serialbot-cli` 共用这个文件夹
（商店版自己的 AppData 对其他程序不可见）。beta.10 之前的版本把它放在 `%APPDATA%\cc.aiany.serialbot\protocols`，
第一次用到新文件夹时，旧文件夹里的文件会被复制过来。macOS 为 `~/Library/Application Support/cc.aiany.serialbot/protocols`，
Linux 为 `~/.config/cc.aiany.serialbot/protocols`。

## 示例

一帧是 `AA 55`、一个长度字节、一个命令字节、数据，最后是 CRC-16（Modbus，低字节在前）。长度表示它之后的字节数，含 CRC。

```toml
name = "温控板"
endian = "le"                    # 多字节数值的字节序："le"（默认）或 "be"

[frame]
header = "AA 55"
length = { at = 2, size = 1, counts = "rest" }
checksum = { kind = "crc16-modbus" }

[[field]]
name = "len"
type = "u8"

[[field]]
name = "cmd"
type = "u8"
values = { "0x01" = "读温度", "0x81" = "温度回复" }

[[field]]
name = "temp"
type = "i16"
scale = 0.1
unit = "°C"
when = { cmd = 0x81 }
summary = true

[[field]]
name = "data"
type = "bytes"
```

`AA 55 05 81 E7 00 xx xx` 会显示为 **温度回复**，`temp=23.1 °C`，CRC 正确显示 ✓。

## 切帧：`[frame]`

每个键都可以不写。

| 键 | 含义 |
| --- | --- |
| `header` | 每帧开头的十六进制字节（`"AA 55"`）。帧头之前的字节显示为“未识别”。 |
| `size` | 每帧固定字节数，含帧头和校验。 |
| `length` | 长度字段：`at`（它在帧里的字节位置，从 0 起）、`size`（1、2 或 4）、`endian`、`counts`、`add`。 |
| `end` | 每帧结尾的十六进制字节（`"0D 0A"`）。 |
| `checksum` | `kind`，需要时再加 `from`（校验从哪个字节开始，默认 0）和 `endian`。 |
| `gap_ms` | 字节等待帧剩余部分的时间，超过后显示为“不完整”（默认 50）。 |

`length` 表示什么：

| `counts` | 长度字段的值 |
| --- | --- |
| `"rest"`（默认） | 长度字段之后到帧尾的字节数 |
| `"all"` | 整帧字节数 |
| `"body"` | 长度字段之后、校验之前的字节数 |

`add` 用来修正差几个字节的长度（`add = 2` 或 `add = -1`）。

`size`、`length`、`end` 都不写时，一帧到下一个帧头为止，或在线路静默 `gap_ms` 后结束。

校验类型和发送框一致：`crc8`、`crc16-modbus`、`crc16-ccitt`、`crc32`、`xor`、`sum8`、`lrc`。校验位于帧尾（`end` 之前），
字节序和发送框一致（CRC-16 Modbus 低字节在前，CRC-16 CCITT 和 CRC-32 高字节在前），可用 `endian` 改。

## 字段：`[[field]]`

字段紧跟帧头，按顺序排列。每个字段有 `name` 和 `type`。

| 类型 | 字节数 |
| --- | --- |
| `u8` `i8` | 1 |
| `u16` `i16` | 2 |
| `u32` `i32` `f32` | 4 |
| `u64` `i64` `f64` | 8 |
| `bytes` | `len`，或帧的剩余部分 |
| `ascii` | `len`，或帧的剩余部分（按文本显示） |
| `bits` | 不占字节：取前面某个字段的若干位 |

数值类型后加 `le` 或 `be` 可单独指定字节序（`u16be`）。

| 键 | 含义 |
| --- | --- |
| `len` | 用于 `bytes` 和 `ascii`：一个数，或前面某个数值字段的名字。 |
| `count` | 数组：一个数，或前面某个数值字段的名字。 |
| `values` | 给值起名：`{ "0x01" = "读", "2" = "写" }`。第一个有名字的值作为帧名。 |
| `scale`、`add`、`unit` | 显示为 值 × `scale` + `add`，再加单位。 |
| `when` | 只在某些帧里出现：`{ cmd = 0x81 }` 或 `{ cmd = [1, 2] }`。 |
| `of`、`bits` | 用于 `bits`：前面的字段，以及取哪几位（`"3..5"` 或 `"7"`）。 |
| `summary` | `true` 表示放进帧的一行摘要。都没写时，摘要显示前四个字段。 |

## 组帧

帧解析窗口也能组帧：点 **组帧…**，选一个自己的协议或模板，再填写各个字段。SerialBot 按描述把字节拼好：长度、个数字段和校验留空时会自动算出，
`bits` 字段会写进所在的字节；边输入边显示组好的帧和它的解析结果。点 **发送** 把帧发到帧解析窗口所选的串口；点 **复制十六进制** 把字节复制到剪贴板。
某个值放不下时，会指出是哪个字段。

值的写法与帧解析窗口里看到的一致：

| 字段 | 写法 |
|---|---|
| 数值 | 字段有 `scale` / `add` 时，按单位写，如 `23.1`；要写原始值就用 `0x1F` 或 `0b101`。 |
| 有名称的值 | 写名称，如 `Read holding registers`（不分大小写），也可以写数字。 |
| `bytes` | 十六进制：`01 02 FF`。 |
| `ascii` | 原样写文本；其他字节用 `\r`、`\n`、`\t`、`\0`、`\\` 和 `\xNN`。 |
| 数组（`count`） | 各个值之间用空格、逗号或分号隔开。 |

模板是现成的协议描述，可以从它们改起：`example`、`modbus-requests`、`stx-etx-bcc`、`fixed-sum` 和 `length-ccitt`。
在编辑器里，**从模板开始** 会用模板替换当前描述，并填好它的示例字节。

命令行版 `serialbot-cli` 用 `--frame` 组帧，每个值写一个 `--field`：

```sh
serialbot-cli send COM3 --frame template:modbus-requests \
  --field slave=1 --field "function=Read holding registers" \
  --field register=0 --field "count or value=2"          # 发送 01 03 00 00 00 02 C4 0B
serialbot-cli send COM3 --frame thermostat --field "cmd=Read temperature"
```

在 `serialbot-cli open` 和 `tui` 里，用 `/frame` 组帧，可以边发边看回复：只输入 `/frame` 会列出可用的协议，
`/frame thermostat` 列出它的字段，`/frame thermostat "cmd=Read temperature"` 会发送这一帧并显示它的字节。
值里有空格时要加引号。

AI 用 `io.write` 组帧，写法相同：`{"session": "plc", "frame": {"protocol":
"user:thermostat", "values": {"cmd": "Read temperature"}}}`。

## 出错时

文件里的错误会带行号显示，在帧解析窗口和 `serialbot-cli` 里都一样：
`line 14: field "temp": type "i17" is not one of …`。改好、保存，再点回窗口即可。

校验错误的帧仍会解析，标 ✗，并给出正确的校验值。不属于任何帧的字节显示为“未识别”，不会隐藏任何数据。

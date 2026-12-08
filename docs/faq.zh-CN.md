# 常见问题

[English](faq.md)

## 串口开着时给开发板断电，Windows 蓝屏了

WCH 的 CH340/CH341 驱动（`CH341S64.SYS`）有些版本会在程序占着串口、模块突然掉电时让 Windows 崩溃。这是驱动的问题，不是 SerialBot 的问题，换别的串口软件也会出现。可以这样避免：

- 断电前先释放串口：在软件里点 **关闭**，或者让 AI 通过 MCP 调用 `session.release`。上电后再重新打开。
- 到 WCH 官网换一个版本的 CH340 驱动试试，或者换用其他芯片的模块（CP2102 / FT232）。

## 2 Mbit/s 这类高波特率下丢数据

SerialBot 会以较高的优先级读取串口，这样系统的小缓冲区不容易溢出，状态栏会显示实际拿到的优先级。Linux 上使用实时优先级需要授权：在 `/etc/security/limits.conf` 里加一行 `@dialout - rtprio 40`，然后重新登录。

## 数据发不出去

请确认流控是「无」（在 `8N1 ▾` 里）。开着 RTS/CTS 流控而开发板没接 CTS 时，串口会一直等 CTS，什么也发不出去。

## 提示串口被占用

同一个串口同时只能被一个程序打开。请关掉占着它的程序（别的串口软件，或者 `serialbot-cli`），或者用 `serialbot-cli` 的 `app:` 端口共用软件已经打开的串口。

## 这里没有我的问题

欢迎提 [Issue](https://github.com/jerry-token/serialbot/issues)，附上截图、操作系统和串口芯片型号。

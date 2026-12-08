# FAQ

[中文](faq.zh-CN.md)

## Windows crashes (blue screen) when I power off my board while the port is open

Some versions of the WCH CH340/CH341 driver (`CH341S64.SYS`) can crash Windows when the adapter's power goes away while a program holds the port open. This is a driver bug, not a SerialBot one, and it happens with other serial programs too. To avoid it:

- Release the port before you power off the board: press **Close** in the app, or have the AI agent call `session.release` over MCP. Open the port again after power comes back.
- Try another version of the CH340 driver from WCH's site, or use an adapter with a different chip (CP2102 / FT232).

## Data is lost at high baud rates such as 2 Mbit/s

SerialBot reads ports at a raised priority so that the system's small buffers do not overflow, and the status bar shows the priority it got. On Linux, real-time priority needs permission: add the line `@dialout - rtprio 40` to `/etc/security/limits.conf`, then log in again.

## Nothing gets sent

Check that flow control is "None" (under `8N1 ▾`). With RTS/CTS flow control on and CTS not wired, the port waits for CTS and sends nothing.

## The port is busy

Only one program can open a serial port at a time. Close the other program that holds it (another serial tool, or `serialbot-cli`), or use `serialbot-cli`'s `app:` ports to share the port the app already holds.

## My question is not here

Open an [issue](https://github.com/jerry-token/serialbot/issues) with a screenshot, your OS and your USB-serial chip.

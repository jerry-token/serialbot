# FAQ

[中文](faq.zh-CN.md)

## Windows crashes (blue screen) when I power off my board while the port is open

Some versions of the WCH CH340/CH341 driver (`CH341S64.SYS`) can crash Windows when the adapter's power goes away while a program holds the port open. This is a driver bug, not a SerialBot one, and it happens with other serial programs too. To avoid it:

- Release the port before you power off the board: press **Close** in the app, or have the AI agent call `session.release` over MCP. Open the port again after power comes back.
- Try another version of the CH340 driver from WCH's site, or use an adapter with a different chip (CP2102 / FT232).

## The log shows garbled text

The baud rate is probably wrong. Press the gauge button next to the baud box, then **Start** (or run `serialbot-cli baud COM5`, or have an AI agent call `port.detect_baud`). SerialBot listens at the common rates for up to 30 seconds, sends nothing, and lists what it heard; press **Use …** to switch to a rate. A small dot on the button points at it when received data looks garbled; you can turn the dot off in the same panel.

- If the device is quiet, reset it during the search so that it prints its boot log.
- If the search hears data but recognises none, check GND, the signal level (3.3 V / 5 V, or RS-232, whose signal is inverted) and the frame format under `8N1 ▾`. The search changes only the baud rate.
- SerialBot recognises text (UTF-8 or GBK) and Modbus RTU. It cannot tell the rate of other binary protocols, or an unusual rate that is not in its list.
- ESP8266 boards print a few boot lines at 74880 baud and then change to another rate, so those lines look garbled at 115200 although the rate is right.

## Data is lost at high baud rates such as 2 Mbit/s

SerialBot reads ports at a raised priority so that the system's small buffers do not overflow, and the status bar shows the priority it got. On Linux, real-time priority needs permission: add the line `@dialout - rtprio 40` to `/etc/security/limits.conf`, then log in again.

## Nothing gets sent

Check that flow control is "None" (under `8N1 ▾`). With RTS/CTS flow control on and CTS not wired, the port waits for CTS and sends nothing.

## The port is busy

Only one program can open a serial port at a time. Close the other program that holds it (another serial tool, or `serialbot-cli`), or use `serialbot-cli`'s `app:` ports to share the port the app already holds.

## My board's port number keeps changing

Give the port a name with 🏷 next to the port list (or have an AI agent call `port.name`). The name then follows the device, whatever number the system gives it:

- A device with a unique USB serial number (FTDI, CP2102N, CH343/CH9102, the ESP32-S3's own USB port) is known by that number, in any USB socket and behind any hub.
- A device without one (most CH340 boards) is known by the USB socket it is plugged in, including the chain of hubs. The order in which the computer numbers the ports does not matter, and neither does a reboot of the board or of the computer. Keep each board in its socket; if you move a whole hub to another socket, name its boards again.
- Some cheap adapters all report the same serial number. SerialBot notices this when you give the name and falls back to the socket.
- When two devices match one name, or another device sits in the remembered socket, SerialBot gives the name to neither and says why next to 🏷. It never guesses.
- A board that changes its USB identity in download mode (another product id, or a USB drive such as RP2040's BOOTSEL) shows its name as not plugged in meanwhile, and gets it back in normal mode. Give the download-mode port a name of its own if you use it often.

An open session whose device comes back under another port number reopens it there, and its log carries on. The names are kept in `ports.json` next to the app's settings, and `serialbot-cli` reads them too.

## My question is not here

Open an [issue](https://github.com/jerry-token/serialbot/issues) with a screenshot, your OS and your USB-serial chip.

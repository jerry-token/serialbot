// SPDX-License-Identifier: GPL-3.0-only
// Copyright (C) 2026 Jerry. SerialBot: https://github.com/jerry-token/serialbot
//! Operating-system calls that SerialBot's other crates do not offer.
//!
//! Every other crate forbids `unsafe`; this one denies it and allows it
//! for each call below, with the reason it is sound. Keep it that small.

/// Receive queue sizes asked of a Windows serial driver, largest first:
/// about five seconds at 2 Mbit/s, then smaller ones for drivers that
/// refuse a big queue.
pub const RX_QUEUE_SIZES: [u32; 3] = [1 << 20, 256 << 10, 64 << 10];

/// Transmit queue size asked of a Windows serial driver.
pub const TX_QUEUE_SIZE: u32 = 64 << 10;

/// Asks the serial driver behind `port` for bigger queues (`SetupComm`):
/// by default a Windows driver queues only a few kilobytes, about 20 ms at
/// 2 Mbit/s, and drops what arrives while the program is not reading.
/// Tries [`RX_QUEUE_SIZES`] in order and returns the receive size the
/// driver took, or the last error when it took none (the port works on
/// with its default queues). Drivers may round the sizes or treat them as
/// a hint.
#[cfg(windows)]
pub fn grow_serial_queues(port: &impl std::os::windows::io::AsRawHandle) -> std::io::Result<u32> {
    let mut last = std::io::Error::other("no queue size tried");
    for rx in RX_QUEUE_SIZES {
        // SAFETY: the handle is borrowed from `port`, which stays open for
        // the whole call; `SetupComm` takes plain integers and keeps no
        // reference to anything.
        #[allow(unsafe_code)]
        let ok = unsafe {
            windows_sys::Win32::Devices::Communication::SetupComm(
                port.as_raw_handle() as windows_sys::Win32::Foundation::HANDLE,
                rx,
                TX_QUEUE_SIZE,
            )
        };
        if ok != 0 {
            return Ok(rx);
        }
        last = std::io::Error::last_os_error();
    }
    Err(last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queues_shrink_from_seconds_to_the_usual_size() {
        assert!(RX_QUEUE_SIZES.windows(2).all(|w| w[0] > w[1]));
        // At 2 Mbit/s (200 KB/s) the largest queue holds about five seconds.
        assert_eq!(RX_QUEUE_SIZES[0] / 200_000, 5);
        const { assert!(TX_QUEUE_SIZE >= 4096) };
    }

    #[cfg(windows)]
    #[test]
    fn a_handle_that_is_not_a_serial_port_is_refused() {
        let file = std::fs::File::open(std::env::current_exe().unwrap()).unwrap();
        assert!(grow_serial_queues(&file).is_err());
    }
}

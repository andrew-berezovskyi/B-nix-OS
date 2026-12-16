use core::fmt::{self, Write};

use super::{in8, out8};

const COM1: u16 = 0x3f8;
const POLL_LIMIT: usize = 4096;

pub fn init() {
    out8(COM1 + 1, 0); // Mask UART interrupts.
    out8(COM1 + 3, 0x80); // DLAB gives access to the divisor.
    out8(COM1, 1); // 115200 baud.
    out8(COM1 + 1, 0);
    out8(COM1 + 3, 3); // 8 data bits, no parity, one stop bit.
    out8(COM1 + 2, 0xc7);
    out8(COM1 + 4, 3);
}

struct Serial;

impl Serial {
    fn byte(value: u8) -> fmt::Result {
        for _ in 0..POLL_LIMIT {
            if in8(COM1 + 5) & 0x20 != 0 {
                out8(COM1, value);
                return Ok(());
            }
        }
        Err(fmt::Error)
    }
}

impl Write for Serial {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        for byte in text.bytes() {
            if byte == b'\n' {
                Self::byte(b'\r')?;
            }
            Self::byte(byte)?;
        }
        Ok(())
    }
}

pub fn line(args: fmt::Arguments<'_>) {
    // No lock or allocation in the panic/exception path. Only the BSP writes.
    let _ = writeln!(Serial, "{args}");
}

pub(crate) fn write_bytes(bytes: &[u8]) -> usize {
    bytes
        .iter()
        .take_while(|&&byte| Serial::byte(byte).is_ok())
        .count()
}

#[cfg(feature = "vm-test")]
pub(crate) fn input_ready() -> bool {
    in8(COM1 + 5) & 1 != 0
}

#[cfg(feature = "vm-test")]
pub(crate) fn read_available(out: &mut [u8]) -> usize {
    let mut received = 0;
    for byte in out {
        if !input_ready() {
            break;
        }
        *byte = in8(COM1);
        received += 1;
    }
    received
}

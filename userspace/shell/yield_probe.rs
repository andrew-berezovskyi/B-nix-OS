//! Private native child exercising the cooperative yield return.

use bnix_runtime::{WriteError, write_console, yield_cpu};

pub(super) fn run() -> Result<u32, WriteError> {
    write_console(b"native-yield: child entered\n")?;
    if yield_cpu().is_err() {
        return Ok(25);
    }
    write_console(b"native-yield: child returned\n")?;
    Ok(23)
}

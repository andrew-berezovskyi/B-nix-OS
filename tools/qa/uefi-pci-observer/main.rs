#![no_std]
#![no_main]

mod descriptor;

use core::{
    arch::x86_64::__cpuid,
    ffi::c_void,
    fmt::{self, Write},
    mem::{offset_of, size_of},
    panic::PanicInfo,
    ptr::{self, NonNull},
};

const STATUS_ERROR: usize = 1 << (usize::BITS - 1);
const UNSUPPORTED: usize = STATUS_ERROR | 3;
const ABORTED: usize = STATUS_ERROR | 21;
const BY_PROTOCOL: u32 = 2;
const UINT32: u32 = 2;
const SYSTEM_SIGNATURE: u64 = 0x5453_5953_2049_4249;
const SERVICES_SIGNATURE: u64 = 0x5652_4553_544f_4f42;
const HOST: [usize; 4] = [0, 0, 0, 0];
const PORT: [usize; 4] = [0, 0, 6, 0];
const TARGET: [usize; 4] = [0, 1, 0, 0];
const MAX_HANDLES: usize = 128;
type Handle = *mut c_void;

#[repr(C)]
struct Guid {
    first: u32,
    second: u16,
    third: u16,
    tail: [u8; 8],
}

const PCI_IO: Guid = Guid {
    first: 0x4cf5_b200,
    second: 0x68b8,
    third: 0x4ca5,
    tail: [0x9e, 0xec, 0xb2, 0x3e, 0x3f, 0x50, 0x02, 0x9a],
};

#[repr(C)]
struct TableHeader {
    signature: u64,
    revision: u32,
    bytes: u32,
    crc32: u32,
    reserved: u32,
}

#[repr(C)]
struct SystemTable {
    header: TableHeader,
    _firmware_vendor: usize,
    _firmware_revision: u32,
    _before_output: [usize; 3],
    output: *mut Console,
    _before_boot: [usize; 3],
    boot: *const BootServices,
}

#[repr(C)]
struct BootServices {
    header: TableHeader,
    _before_free_pool: [usize; 6],
    free_pool: unsafe extern "efiapi" fn(*mut c_void) -> usize,
    _before_handle_protocol: [usize; 9],
    handle_protocol: unsafe extern "efiapi" fn(Handle, *const Guid, *mut *mut c_void) -> usize,
    _before_locate_handle: [usize; 2],
    locate_handle: unsafe extern "efiapi" fn(
        u32,
        *const Guid,
        *const c_void,
        *mut usize,
        *mut Handle,
    ) -> usize,
}

#[repr(C)]
struct Console {
    _reset: usize,
    output: unsafe extern "efiapi" fn(*mut Self, *const u16) -> usize,
}

#[repr(C)]
struct PciIo {
    _before_read: [usize; 6],
    read: unsafe extern "efiapi" fn(*mut Self, u32, u32, usize, *mut c_void) -> usize,
    _before_location: [usize; 7],
    location: unsafe extern "efiapi" fn(
        *mut Self,
        *mut usize,
        *mut usize,
        *mut usize,
        *mut usize,
    ) -> usize,
    _attributes: usize,
    get_bar: unsafe extern "efiapi" fn(*mut Self, u8, *mut u64, *mut *mut c_void) -> usize,
}

const _: () = {
    assert!(size_of::<usize>() == 8);
    assert!(offset_of!(SystemTable, output) == 64);
    assert!(offset_of!(SystemTable, boot) == 96);
    assert!(offset_of!(BootServices, free_pool) == 72);
    assert!(offset_of!(BootServices, handle_protocol) == 152);
    assert!(offset_of!(BootServices, locate_handle) == 176);
    assert!(offset_of!(Console, output) == 8);
    assert!(offset_of!(PciIo, read) == 48);
    assert!(offset_of!(PciIo, location) == 112);
    assert!(offset_of!(PciIo, get_bar) == 128);
};

#[unsafe(no_mangle)]
extern "efiapi" fn efi_main(_image: Handle, system: *const SystemTable) -> usize {
    // SAFETY: The UEFI application ABI supplies a live system table before
    // ExitBootServices. This app returns without ending boot services.
    let Some(system) = (unsafe { system.as_ref() }) else {
        return ABORTED;
    };
    if system.header.signature != SYSTEM_SIGNATURE
        || (system.header.bytes as usize) < size_of::<SystemTable>()
    {
        return ABORTED;
    }
    let Some(console) = NonNull::new(system.output) else {
        return ABORTED;
    };
    if !is_tcg() {
        let _ = emit(
            console,
            format_args!("BNIX_UEFI_PCI_OBSERVER outcome=skipped reason=unsupported-cpu"),
        );
        return UNSUPPORTED;
    }
    // SAFETY: The validated system table supplies its original boot-service
    // table. The application only calls the boot services defined below.
    let Some(boot) = (unsafe { system.boot.as_ref() }) else {
        return ABORTED;
    };
    if boot.header.signature != SERVICES_SIGNATURE
        || (boot.header.bytes as usize) < size_of::<BootServices>()
    {
        return ABORTED;
    }
    match observe(boot, console) {
        Ok(()) => 0,
        Err(reason) => {
            let _ = emit(
                console,
                format_args!("BNIX_UEFI_PCI_OBSERVER outcome=refused reason={reason}"),
            );
            ABORTED
        }
    }
}

fn is_tcg() -> bool {
    // SAFETY: The observer is compiled for x86-64 where CPUID is available.
    let standard = unsafe { __cpuid(1) };
    if standard.ecx & (1 << 31) == 0 {
        return false;
    }
    // SAFETY: The standard feature leaf advertises a hypervisor.
    let hypervisor = unsafe { __cpuid(0x4000_0000) };
    hypervisor.eax >= 0x4000_0001
        && [hypervisor.ebx, hypervisor.ecx, hypervisor.edx]
            == [*b"TCGT", *b"CGTC", *b"GTCG"].map(u32::from_le_bytes)
}

struct Devices {
    host: NonNull<PciIo>,
    port: NonNull<PciIo>,
    target: Option<NonNull<PciIo>>,
}

fn locate(boot: &BootServices) -> Result<Devices, &'static str> {
    let mut handles = [ptr::null_mut(); MAX_HANDLES];
    let mut size = size_of::<[Handle; MAX_HANDLES]>();
    // SAFETY: The stack array is a writable buffer of the advertised byte
    // capacity. BY_PROTOCOL requires a GUID and no registration key.
    let status = unsafe {
        (boot.locate_handle)(
            BY_PROTOCOL,
            &PCI_IO,
            ptr::null(),
            &mut size,
            handles.as_mut_ptr(),
        )
    };
    if status != 0
        || size > size_of::<[Handle; MAX_HANDLES]>()
        || !size.is_multiple_of(size_of::<Handle>())
    {
        return Err("pci-handle-list");
    }
    let mut host = None;
    let mut port = None;
    let mut target = None;
    for &handle in &handles[..size / size_of::<Handle>()] {
        let mut interface = ptr::null_mut();
        // SAFETY: LocateHandle returned this PCI I/O protocol handle.
        let status = unsafe { (boot.handle_protocol)(handle, &PCI_IO, &mut interface) };
        if status != 0 {
            return Err("pci-handle-protocol");
        }
        let interface = NonNull::new(interface.cast::<PciIo>()).ok_or("pci-null-interface")?;
        let location = pci_location(interface)?;
        if location[0] == TARGET[0] && location[1] == TARGET[1] && location != TARGET {
            return Err("unexpected-downstream-function");
        }
        let destination = match location {
            HOST => &mut host,
            PORT => &mut port,
            TARGET => &mut target,
            _ => continue,
        };
        if destination.replace(interface).is_some() {
            return Err("duplicate-pci-location");
        }
    }
    Ok(Devices {
        host: host.ok_or("q35-host-missing")?,
        port: port.ok_or("root-port-missing")?,
        target,
    })
}

fn pci_location(pci: NonNull<PciIo>) -> Result<[usize; 4], &'static str> {
    let (mut segment, mut bus, mut device, mut function) = (0, 0, 0, 0);
    // SAFETY: The live PCI I/O interface and all four UINTN destinations
    // satisfy the GetLocation protocol.
    let status = unsafe {
        ((*pci.as_ptr()).location)(
            pci.as_ptr(),
            &mut segment,
            &mut bus,
            &mut device,
            &mut function,
        )
    };
    if status != 0 || segment > u16::MAX as usize || bus > 255 || device > 31 || function > 7 {
        return Err("pci-location");
    }
    Ok([segment, bus, device, function])
}

fn config<const N: usize>(pci: NonNull<PciIo>) -> Result<[u32; N], &'static str> {
    let mut words = [0; N];
    // SAFETY: The caller uses standard config header dwords only. The data
    // buffer is aligned and holds N dwords for this configuration read.
    let status =
        unsafe { ((*pci.as_ptr()).read)(pci.as_ptr(), UINT32, 0, N, words.as_mut_ptr().cast()) };
    if status != 0 {
        return Err("pci-config-read");
    }
    Ok(words)
}

fn resource(
    boot: &BootServices,
    pci: NonNull<PciIo>,
    slot: u8,
) -> Result<Option<descriptor::Memory>, &'static str> {
    let mut buffer = ptr::null_mut();
    // SAFETY: The selected live endpoint implements PCI I/O. slot is in
    // 0..6; an output-only allocation pointer is supplied.
    let status =
        unsafe { ((*pci.as_ptr()).get_bar)(pci.as_ptr(), slot, ptr::null_mut(), &mut buffer) };
    if status == UNSUPPORTED {
        return Ok(None);
    }
    if status != 0 {
        return Err("bar-attributes");
    }
    let buffer = NonNull::new(buffer.cast::<u8>()).ok_or("bar-null-resource")?;
    // SAFETY: On EFI_SUCCESS the PCI I/O contract supplies allocated ACPI
    // resource records. Only the QWORD header is inspected before the exact
    // QWORD shape is required, then only the guaranteed following EndTag.
    // The allocation stays live until FreePool below.
    let decoded = unsafe { decode_pool(buffer) };
    // SAFETY: GetBarAttributes allocated this exact pointer from EFI pool.
    let freed = unsafe { (boot.free_pool)(buffer.as_ptr().cast()) };
    if freed != 0 {
        return Err("bar-free-pool");
    }
    decoded.map(Some)
}

unsafe fn decode_pool(buffer: NonNull<u8>) -> Result<descriptor::Memory, &'static str> {
    let raw = buffer.as_ptr();
    // SAFETY: The PCI I/O ABI only returns QWORD or EndTag resource records.
    // The first tag is readable even if it is an empty resource list.
    if unsafe { raw.read() } != 0x8a {
        return Err("bar-descriptor-tag");
    }
    // SAFETY: The QWORD tag has a two-byte descriptor length field.
    let length = unsafe { u16::from_le_bytes([raw.add(1).read(), raw.add(2).read()]) };
    if usize::from(length) + 3 != descriptor::DESCRIPTOR_BYTES {
        return Err("bar-descriptor-size");
    }
    // SAFETY: The firmware contract supplies the QWORD's declared payload
    // and a following resource tag. Read only that tag before its checksum.
    if unsafe { raw.add(descriptor::DESCRIPTOR_BYTES).read() } != 0x79 {
        return Err("bar-descriptor-end-tag");
    }
    // SAFETY: The pool contains one complete verified-shape QWORD and the
    // two-byte ACPI EndTag; no bytes beyond these records are borrowed.
    let bytes = unsafe { core::slice::from_raw_parts(raw, descriptor::RECORD_BYTES) };
    descriptor::memory_record(bytes).map_err(|_| "bar-descriptor-invalid")
}

fn observe(boot: &BootServices, console: NonNull<Console>) -> Result<(), &'static str> {
    let devices = locate(boot)?;
    let host = config::<4>(devices.host)?;
    let port = config::<7>(devices.port)?;
    if host[0] != 0x29c0_8086 || host[2] >> 16 != 0x0600 {
        return Err("unexpected-host");
    }
    if port[0] != 0x000c_1b36
        || port[2] >> 16 != 0x0604
        || (port[3] >> 16) & 0x7f != 1
        || port[6] & 0x00ff_ffff != 0x0001_0100
    {
        return Err("unexpected-root-port");
    }
    let Some(pci) = devices.target else {
        return emit(
            console,
            format_args!("BNIX_UEFI_PCI_OBSERVER outcome=absent bdf=0000:01:00.0 queries=0"),
        );
    };
    let before = config::<13>(pci)?;
    if before[0] != 0x1042_1af4 || before[2] >> 16 != 0x0100 || (before[3] >> 16) & 0xff != 0 {
        return Err("unexpected-target");
    }
    let mut resources = [None; 6];
    for (slot, output) in resources.iter_mut().enumerate() {
        *output = resource(boot, pci, slot as u8)?;
    }
    let after = config::<13>(pci)?;
    if before != after || config::<7>(devices.port)? != port || pci_location(pci)? != TARGET {
        return Err("changed-config");
    }
    let count = check_bars(&before[4..10], resources)?;
    let command = before[1] as u16;
    emit(
        console,
        format_args!(
            "BNIX_UEFI_PCI_ID bdf=0000:01:00.0 vendor=1af4 device=1042 command={command:04x}"
        ),
    )?;
    for (slot, bar) in resources.into_iter().enumerate() {
        if let Some(bar) = bar {
            emit(
                console,
                format_args!(
                    "BNIX_UEFI_PCI_BAR slot={slot} width={} base={:016x} bytes={} max_field={:016x} translation={:016x} prefetch={}",
                    bar.width,
                    bar.base,
                    bar.length,
                    bar.alignment_field,
                    bar.translation,
                    u8::from(bar.prefetchable())
                ),
            )?;
        }
    }
    let reason = if command & 4 != 0 {
        "bus-master-enabled"
    } else if command & 3 != 0 {
        "decode-enabled"
    } else {
        "quiescence-unproven"
    };
    emit(
        console,
        format_args!(
            "BNIX_UEFI_PCI_OBSERVER outcome=observed bdf=0000:01:00.0 bars={count} header_unchanged=1 bind=refused reason={reason}"
        ),
    )
}

fn check_bars(
    words: &[u32],
    resources: [Option<descriptor::Memory>; 6],
) -> Result<usize, &'static str> {
    let mut slot = 0;
    let mut found = 0;
    while slot < words.len() {
        let low = words[slot];
        if low == 0 && resources[slot].is_none() {
            slot += 1;
            continue;
        }
        let bar = resources[slot].ok_or("assigned-bar-descriptor-missing")?;
        if low & 1 != 0 {
            return Err("unexpected-io-bar");
        }
        let (base, width, slots) = match (low >> 1) & 3 {
            0 => (u64::from(low & !15), 32, 1),
            2 if slot + 1 < words.len() && resources[slot + 1].is_none() => (
                u64::from(low & !15) | (u64::from(words[slot + 1]) << 32),
                64,
                2,
            ),
            _ => return Err("unexpected-bar-layout"),
        };
        if base != bar.base
            || width != bar.width
            || bar.translation != 0
            || (low & 8 != 0) != bar.prefetchable()
        {
            return Err("bar-firmware-config-mismatch");
        }
        found += 1;
        slot += slots;
    }
    if found == 0 {
        return Err("no-memory-bar-descriptors");
    }
    Ok(found)
}

struct Line {
    output: [u16; 256],
    used: usize,
}

impl Write for Line {
    fn write_str(&mut self, value: &str) -> fmt::Result {
        for byte in value.bytes() {
            if !(b' '..=b'~').contains(&byte) || self.used >= self.output.len() - 3 {
                return Err(fmt::Error);
            }
            self.output[self.used] = u16::from(byte);
            self.used += 1;
        }
        Ok(())
    }
}

fn emit(console: NonNull<Console>, args: fmt::Arguments<'_>) -> Result<(), &'static str> {
    let mut line = Line {
        output: [0; 256],
        used: 0,
    };
    line.write_fmt(args).map_err(|_| "console-line")?;
    line.output[line.used..line.used + 2].copy_from_slice(&[13, 10]);
    // SAFETY: The live console protocol receives a bounded NUL-terminated
    // CHAR16 buffer that remains valid until OutputString returns.
    let status = unsafe { ((*console.as_ptr()).output)(console.as_ptr(), line.output.as_ptr()) };
    if status != 0 {
        return Err("console-output");
    }
    Ok(())
}

#[panic_handler]
fn panic(_: &PanicInfo<'_>) -> ! {
    loop {
        core::hint::spin_loop();
    }
}

//! Snapshot compact native spawn inputs while the issuing root is active.

use super::{AddressSpace, BAD_ADDRESS, BAD_ARGUMENT, Error};

const MAX_PATH: usize = 128;
const MAX_ARGS: usize = 4;
const MAX_ARG: usize = 128;
const MAX_BYTES: usize = 200;
const DESCRIPTOR_BYTES: usize = 16;

const _: () = {
    assert!(MAX_BYTES <= u8::MAX as usize);
    assert!(MAX_PATH <= MAX_BYTES && MAX_ARG <= MAX_BYTES);
    assert!(MAX_ARGS <= u8::MAX as usize);
};

#[derive(Clone, Copy)]
struct Span {
    offset: u8,
    len: u8,
}

pub(super) struct SpawnInput {
    bytes: [u8; MAX_BYTES],
    path_len: u8,
    extra: [Span; MAX_ARGS],
    count: u8,
}

pub(super) struct Arguments<'input> {
    items: [&'input [u8]; MAX_ARGS + 1],
    count: usize,
}

impl<'input> Arguments<'input> {
    pub(super) fn as_slice(&self) -> &[&'input [u8]] {
        &self.items[..self.count]
    }
}

impl SpawnInput {
    pub(super) fn path(&self) -> &str {
        core::str::from_utf8(&self.bytes[..usize::from(self.path_len)])
            .expect("validated ASCII path")
    }

    pub(super) fn arguments(&self) -> Arguments<'_> {
        let count = usize::from(self.count);
        let mut items: [&[u8]; MAX_ARGS + 1] = [&[]; MAX_ARGS + 1];
        items[0] = self.path().as_bytes();
        for (item, span) in items[1..count + 1].iter_mut().zip(&self.extra[..count]) {
            let offset = usize::from(span.offset);
            *item = &self.bytes[offset..offset + usize::from(span.len)];
        }
        Arguments {
            items,
            count: count + 1,
        }
    }
}

pub(super) fn capture(
    space: &AddressSpace<'_>,
    path_address: u64,
    path_len: u64,
    descriptors_address: u64,
    count: u64,
) -> Result<SpawnInput, i64> {
    if !(1..=MAX_PATH as u64).contains(&path_len) || count > MAX_ARGS as u64 {
        return Err(BAD_ARGUMENT);
    }
    let path_len = path_len as usize;
    let count = count as usize;
    let mut input = SpawnInput {
        bytes: [0; MAX_BYTES],
        path_len: path_len as u8,
        extra: [Span { offset: 0, len: 0 }; MAX_ARGS],
        count: count as u8,
    };
    copy(space, path_address, &mut input.bytes[..path_len])?;
    let path = input.bytes[..path_len]
        .strip_prefix(b"/")
        .ok_or(BAD_ARGUMENT)?;
    if path.split(|&byte| byte == b'/').any(|part| {
        part.is_empty()
            || part == b"."
            || part == b".."
            || !part
                .iter()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
    }) {
        return Err(BAD_ARGUMENT);
    }
    if count == 0 {
        return Ok(input);
    }
    let mut descriptors = [0; MAX_ARGS * DESCRIPTOR_BYTES];
    let descriptors = &mut descriptors[..count * DESCRIPTOR_BYTES];
    copy(space, descriptors_address, descriptors)?;

    let mut offset = path_len;
    for (span, descriptor) in input
        .extra
        .iter_mut()
        .zip(descriptors.chunks_exact(DESCRIPTOR_BYTES))
    {
        let address = u64::from_le_bytes(descriptor[..8].try_into().unwrap());
        let len = u64::from_le_bytes(descriptor[8..].try_into().unwrap());
        if len > MAX_ARG as u64 || len > (MAX_BYTES - offset) as u64 {
            return Err(BAD_ARGUMENT);
        }
        let len = len as usize;
        let data = &mut input.bytes[offset..offset + len];
        copy(space, address, data)?;
        if data.contains(&0) {
            return Err(BAD_ARGUMENT);
        }
        *span = Span {
            offset: offset as u8,
            len: len as u8,
        };
        offset += len;
    }
    Ok(input)
}

fn copy(space: &AddressSpace<'_>, address: u64, dst: &mut [u8]) -> Result<(), i64> {
    space
        .copy_from_user(address, dst)
        .map_err(|error| match error {
            Error::InvalidAddress | Error::NotMapped | Error::AccessDenied => BAD_ADDRESS,
            other => panic!("spawn input copy: {other:?}"),
        })
}

use super::*;

#[derive(Debug, Eq, PartialEq)]
struct Bytes(&'static [u8]);

impl ReadFile for Bytes {
    type Error = ();

    fn length(&mut self) -> Result<u64, Self::Error> {
        Ok(self.0.len() as u64)
    }

    fn read_at(&mut self, offset: u64, output: &mut [u8]) -> Result<usize, Self::Error> {
        let offset = offset as usize;
        output.copy_from_slice(&self.0[offset..offset + output.len()]);
        Ok(output.len())
    }
}

#[test]
fn descriptors_and_cursors_belong_to_one_process_table() {
    let mut first = Descriptors::<Bytes, 2>::new();
    let mut peer = Descriptors::<Bytes, 2>::new();
    let one = first.insert(Bytes(b"alpha")).unwrap();
    let second = first.insert(Bytes(b"alpha")).unwrap();
    let peer_one = peer.insert(Bytes(b"omega")).unwrap();
    assert_eq!(one, peer_one);
    assert_eq!(
        peer.seek(second, Seek::Absolute(0)),
        Err(Error::InvalidDescriptor)
    );
    assert_eq!(first.seek(one, Seek::Absolute(3)), Ok(3));
    let mut output = [0; 3];
    assert_eq!(first.read(one, &mut output), Ok(2));
    assert_eq!(output, *b"ha\0");
    assert_eq!(first.read(second, &mut output), Ok(3));
    assert_eq!(output, *b"alp");
    assert_eq!(peer.read(peer_one, &mut output), Ok(3));
    assert_eq!(output, *b"ome");
}

#[test]
fn a_full_or_empty_table_preserves_handle_ownership() {
    let mut empty = Descriptors::<Bytes, 0>::new();
    assert_eq!(empty.insert(Bytes(b"a")), Err(Bytes(b"a")));
    assert_eq!(empty.open_count(), 0);
    let mut table = Descriptors::<Bytes, 1>::new();
    let key = table.insert(Bytes(b"a")).unwrap();
    assert_eq!(table.insert(Bytes(b"b")), Err(Bytes(b"b")));
    assert_eq!(table.open_count(), 1);
    assert_eq!(table.close(key), Some(Bytes(b"a")));
    assert_eq!(table.close(key), None);
    assert_eq!(table.open_count(), 0);
    assert_eq!(table.close(usize::MAX), None);
    assert_eq!(table.insert(Bytes(b"b")), Ok(key));
    assert_eq!(table.seek(key, Seek::Current(0)), Ok(0));
}

#[test]
fn seek_handles_signed_bounds_and_eof_without_wrapping() {
    let mut table = Descriptors::<Bytes, 1>::new();
    let key = table.insert(Bytes(b"text")).unwrap();
    assert_eq!(table.seek(key, Seek::End(-2)), Ok(2));
    assert_eq!(
        table.seek(key, Seek::Current(i64::MIN)),
        Err(Error::OffsetOutOfRange)
    );
    assert_eq!(table.seek(key, Seek::Current(0)), Ok(2));
    assert_eq!(table.seek(key, Seek::Absolute(u64::MAX)), Ok(u64::MAX));
    assert_eq!(
        table.seek(key, Seek::Current(1)),
        Err(Error::OffsetOutOfRange)
    );
    assert_eq!(table.read(key, &mut [0; 8]), Ok(0));
    assert_eq!(table.seek(key, Seek::Current(0)), Ok(u64::MAX));
}

#[derive(Debug)]
enum Transfer {
    IoFailure,
    Excess,
    Short,
}

impl ReadFile for Transfer {
    type Error = &'static str;

    fn length(&mut self) -> Result<u64, Self::Error> {
        Ok(20)
    }

    fn read_at(&mut self, _: u64, output: &mut [u8]) -> Result<usize, Self::Error> {
        match self {
            Self::IoFailure => Err("I/O failed"),
            Self::Excess => Ok(output.len() + 1),
            Self::Short => {
                output[0] = 7;
                Ok(1)
            }
        }
    }
}

#[test]
fn backend_failures_preserve_offset_and_short_reads_advance_by_actual_bytes() {
    let mut table = Descriptors::<Transfer, 3>::new();
    let io_error = table.insert(Transfer::IoFailure).unwrap();
    let excess = table.insert(Transfer::Excess).unwrap();
    let short = table.insert(Transfer::Short).unwrap();
    assert_eq!(
        table.read(io_error, &mut [0; 2]),
        Err(Error::Filesystem("I/O failed"))
    );
    assert_eq!(table.read(excess, &mut [0; 2]), Err(Error::InvalidTransfer));
    assert_eq!(table.seek(io_error, Seek::Current(0)), Ok(0));
    assert_eq!(table.seek(excess, Seek::Current(0)), Ok(0));
    let mut output = [2; 2];
    assert_eq!(table.read(short, &mut output), Ok(1));
    assert_eq!(output, [7, 2]);
    assert_eq!(table.seek(short, Seek::Current(0)), Ok(1));
}

#[test]
fn owner_backend_serves_independent_nonborrowing_handles_and_refuses_stale_length() {
    struct Backend {
        epoch: u8,
        data_reads: usize,
    }
    impl ReadBackend<u8> for Backend {
        type Error = &'static str;
        fn length(&mut self, handle: &mut u8) -> Result<u64, Self::Error> {
            if *handle != self.epoch {
                return Err("stale snapshot");
            }
            Ok(2)
        }
        fn read_at(
            &mut self,
            _: &mut u8,
            offset: u64,
            output: &mut [u8],
        ) -> Result<usize, Self::Error> {
            self.data_reads += 1;
            output.copy_from_slice(&b"AB"[offset as usize..offset as usize + output.len()]);
            Ok(output.len())
        }
    }

    let mut owner = Backend {
        epoch: 1,
        data_reads: 0,
    };
    let mut first = Descriptors::<u8, 1>::new();
    let mut peer = Descriptors::<u8, 1>::new();
    assert_eq!(first.insert(1), Ok(0));
    assert_eq!(peer.insert(1), Ok(0));
    assert_eq!(first.seek_with(0, Seek::Absolute(1), &mut owner), Ok(1));
    let mut bytes = [0; 2];
    assert_eq!(first.read_with(0, &mut bytes, &mut owner), Ok(1));
    assert_eq!(bytes, *b"B\0");
    assert_eq!(peer.seek_with(0, Seek::Current(0), &mut owner), Ok(0));
    assert_eq!(first.close(0), Some(1));
    assert_eq!(
        first.read_with(0, &mut bytes, &mut owner),
        Err(Error::InvalidDescriptor)
    );
    assert_eq!(peer.read_with(0, &mut bytes, &mut owner), Ok(2));
    assert_eq!(bytes, *b"AB");
    owner.epoch = 2;
    assert_eq!(
        peer.read_with(0, &mut bytes, &mut owner),
        Err(Error::Filesystem("stale snapshot"))
    );
    assert_eq!(
        peer.seek_with(0, Seek::End(0), &mut owner),
        Err(Error::Filesystem("stale snapshot"))
    );
    assert_eq!(peer.seek_with(0, Seek::Current(0), &mut owner), Ok(2));
    assert_eq!(owner.data_reads, 2);
}

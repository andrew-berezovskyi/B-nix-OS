use super::*;

const ABC: [u8; 32] = [
    0xba, 0x78, 0x16, 0xbf, 0x8f, 0x01, 0xcf, 0xea, 0x41, 0x41, 0x40, 0xde, 0x5d, 0xae, 0x22, 0x23,
    0xb0, 0x03, 0x61, 0xa3, 0x96, 0x17, 0x7a, 0x9c, 0xb4, 0x10, 0xff, 0x61, 0xf2, 0x00, 0x15, 0xad,
];
const EMPTY: [u8; 32] = [
    0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
    0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
];
const PACKAGE: &[u8] = b"BNIX-PACKAGE\t1\nid\treader\nversion\t1.0.0\narch\tx86_64\nkind\tapp\nscope\tuser\nmin-os\t1.0.0\ntitle\tReader\ndescription\tReader package\npublisher\tB-nix\ncategory\tutilities\nlicense\tExample\nentry\tbin/reader\nicon\t-\nfile\tbin/reader\texec\t3\tba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad\nfile\tshare/empty\tdata\t0\te3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\n";

fn file(path: &'static str, bytes: &'static [u8]) -> StagedFile<'static> {
    StagedFile { path, bytes }
}

#[test]
fn exposes_exact_checked_bytes_once_with_manifest_metadata() {
    let manifest = Manifest::parse(PACKAGE).unwrap();
    let bytes = [b'a', b'b', b'c'];
    let staged = [
        StagedFile {
            path: "bin/reader",
            bytes: &bytes,
        },
        file("share/empty", b""),
    ];
    let mut digests = 0;
    let checked = verify(&manifest, &staged, |input| {
        assert!(core::ptr::eq(input, staged[digests].bytes));
        digests += 1;
        if input.is_empty() {
            EMPTY
        } else {
            assert_eq!(input, b"abc");
            ABC
        }
    })
    .unwrap();
    assert_eq!(digests, 2);
    assert!(core::ptr::eq(checked.manifest(), &manifest));
    let entry = checked.entry().unwrap();
    assert_eq!(
        (entry.path(), entry.kind()),
        ("bin/reader", FileKind::Executable)
    );
    assert!(core::ptr::eq(entry.bytes(), &bytes[..]));
    let mut files = checked.files();
    assert_eq!(files.next(), Some(entry));
    let data = files.next().unwrap();
    assert_eq!((data.path(), data.kind()), ("share/empty", FileKind::Data));
    assert!(core::ptr::eq(data.bytes(), staged[1].bytes));
    assert!(files.next().is_none());
    assert_eq!(digests, 2);
}

#[test]
fn rejects_short_and_long_payloads_before_any_hashing() {
    let manifest = Manifest::parse(PACKAGE).unwrap();
    for wrong in [b"ab".as_slice(), b"abcd".as_slice()] {
        let staged = [file("bin/reader", wrong), file("share/empty", b"")];
        assert_eq!(
            verify(&manifest, &staged, |_| panic!("unexpected hashing")).err(),
            Some(Error::Length { path: "bin/reader" })
        );
    }
    let staged = [file("bin/reader", b"abc"), file("share/empty", b"x")];
    assert_eq!(
        verify(&manifest, &staged, |_| panic!("unexpected hashing")).err(),
        Some(Error::Length {
            path: "share/empty"
        })
    );
}

#[test]
fn rejects_nonmatching_digest_even_for_exact_length_and_precludes_partial_results() {
    let manifest = Manifest::parse(PACKAGE).unwrap();
    let staged = [file("bin/reader", b"abd"), file("share/empty", b"")];
    assert_eq!(
        verify(&manifest, &staged, |bytes| {
            assert_eq!(bytes, b"abd");
            [0; 32]
        })
        .err(),
        Some(Error::Digest { path: "bin/reader" })
    );
    let staged = [file("bin/reader", b"abc"), file("share/empty", b"")];
    assert_eq!(
        verify(&manifest, &staged, |bytes| if bytes.is_empty() {
            [0; 32]
        } else {
            ABC
        })
        .err(),
        Some(Error::Digest {
            path: "share/empty"
        })
    );
}

#[test]
fn rejects_missing_extra_unsafe_unsorted_and_double_claimed_paths() {
    let manifest = Manifest::parse(PACKAGE).unwrap();
    let exec = file("bin/reader", b"abc");
    let data = file("share/empty", b"");
    let extra = file("share/extra", b"");
    for (staged, expected) in [
        (&[exec][..], Error::Missing { path: data.path }),
        (&[data][..], Error::Missing { path: exec.path }),
        (
            &[exec, data, extra][..],
            Error::Unexpected { path: extra.path },
        ),
        (
            &[file("bin/extra", b""), exec, data][..],
            Error::Unexpected { path: "bin/extra" },
        ),
        (&[data, exec][..], Error::Order { path: exec.path }),
        (&[exec, exec][..], Error::Order { path: exec.path }),
        (
            &[file("../bin/reader", b"abc"), data][..],
            Error::InvalidPath {
                path: "../bin/reader",
            },
        ),
    ] {
        assert_eq!(
            verify(&manifest, staged, |_| panic!("unexpected hashing")).err(),
            Some(expected)
        );
    }
    let too_many = [exec; MAX_FILES + 1];
    assert_eq!(
        verify(&manifest, &too_many, |_| panic!("unexpected hashing")).err(),
        Some(Error::Limit)
    );
}

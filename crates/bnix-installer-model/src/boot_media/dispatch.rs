//! Round-trippable EFI fixture evidence. This format carries no execution ticket.

use core::num::NonZeroU64;

use crate::{
    Components, Fixture,
    capacity::{self, Estimate, Fit},
    execution::VerifiedExecution,
    inventory::FileSpec,
};

use super::{REPORT_BYTES, decode as decode_inventory};

const MAGIC: &[u8; 16] = b"BNIXEFID\x01\0\0\0\0\0\0\0";
const REVIEW_MAGIC: &[u8] = b"B-nix EFI fixture review v1\0";
const WORD_BYTES: usize = 8;
const DIGEST_BYTES: usize = 32;
pub const REVIEW_BYTES: usize = REVIEW_MAGIC.len() + 8 * WORD_BYTES + REPORT_BYTES;
pub const EVIDENCE_BYTES: usize = MAGIC.len() + 10 * WORD_BYTES + DIGEST_BYTES + REPORT_BYTES;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FixtureTimes {
    pub modified: (i64, i64),
    pub changed: (i64, i64),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Size,
    Format,
    Inventory(super::Error),
    Target,
    Times,
    ExecutionMismatch,
    Capacity(capacity::Error),
    Fit,
    Digest,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Review {
    fixture: Fixture,
    reserve: u64,
    times: FixtureTimes,
    inventory: [u8; REPORT_BYTES],
}

impl Review {
    pub fn new(
        fixture: Fixture,
        reserve: u64,
        times: FixtureTimes,
        inventory: &[u8],
    ) -> Result<Self, Error> {
        if !(0..1_000_000_000).contains(&times.modified.1)
            || !(0..1_000_000_000).contains(&times.changed.1)
        {
            return Err(Error::Times);
        }
        let inventory = *<&[u8; REPORT_BYTES]>::try_from(inventory).map_err(|_| Error::Size)?;
        decode_inventory(&inventory).map_err(Error::Inventory)?;
        Ok(Self {
            fixture,
            reserve,
            times,
            inventory,
        })
    }

    /// Encodes the exact review input hashed by the fixture host tool.
    pub fn digest_input(self) -> [u8; REVIEW_BYTES] {
        let mut bytes = [0; REVIEW_BYTES];
        bytes[..REVIEW_MAGIC.len()].copy_from_slice(REVIEW_MAGIC);
        let words = [
            self.fixture.revision(),
            self.fixture.id(),
            self.fixture.capacity_bytes(),
            self.reserve,
        ];
        let mut output =
            bytes[REVIEW_MAGIC.len()..REVIEW_BYTES - REPORT_BYTES].chunks_exact_mut(WORD_BYTES);
        for word in words {
            output
                .next()
                .expect("review word")
                .copy_from_slice(&word.to_le_bytes());
        }
        write_times(output, self.times);
        bytes[REVIEW_BYTES - REPORT_BYTES..].copy_from_slice(&self.inventory);
        bytes
    }

    pub const fn fixture(self) -> Fixture {
        self.fixture
    }

    pub const fn reserve(self) -> u64 {
        self.reserve
    }

    pub const fn inventory(&self) -> &[u8; REPORT_BYTES] {
        &self.inventory
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Evidence {
    review: Review,
    fit: Fit,
    digest: [u8; DIGEST_BYTES],
}

impl Evidence {
    /// Record the verified fixture transition. A fresh observation is needed
    /// to use any related device or archive after this evidence was produced.
    pub fn from_execution(
        execution: &VerifiedExecution<'_>,
        review: Review,
        sha256: impl FnOnce(&[u8]) -> [u8; DIGEST_BYTES],
    ) -> Result<Self, Error> {
        let files = decode_inventory(review.inventory()).map_err(Error::Inventory)?;
        if execution.ticket().fixture() != review.fixture
            || execution.reserve() != review.reserve
            || !execution.files().map(|(file, _)| file).eq(files)
        {
            return Err(Error::ExecutionMismatch);
        }
        validate_fit(review, &files, execution.fit())?;
        Ok(Self {
            review,
            fit: execution.fit(),
            digest: sha256(&review.digest_input()),
        })
    }

    pub const fn review(self) -> Review {
        self.review
    }

    pub const fn fit(self) -> Fit {
        self.fit
    }

    pub const fn digest(self) -> [u8; DIGEST_BYTES] {
        self.digest
    }

    pub fn encode(self) -> [u8; EVIDENCE_BYTES] {
        let mut bytes = [0; EVIDENCE_BYTES];
        bytes[..MAGIC.len()].copy_from_slice(MAGIC);
        let words = [
            self.review.fixture.id(),
            self.review.fixture.revision(),
            self.review.fixture.capacity_bytes(),
            self.review.reserve,
            self.fit.required_bytes,
            self.fit.remaining_bytes,
        ];
        let mut output =
            bytes[MAGIC.len()..MAGIC.len() + 10 * WORD_BYTES].chunks_exact_mut(WORD_BYTES);
        for word in words {
            output
                .next()
                .expect("evidence word")
                .copy_from_slice(&word.to_le_bytes());
        }
        write_times(output, self.review.times);
        let digest_offset = EVIDENCE_BYTES - REPORT_BYTES - DIGEST_BYTES;
        bytes[digest_offset..digest_offset + DIGEST_BYTES].copy_from_slice(&self.digest);
        bytes[EVIDENCE_BYTES - REPORT_BYTES..].copy_from_slice(&self.review.inventory);
        bytes
    }

    /// Verify framing, review integrity and recalculated fixture capacity.
    /// This checks a report's self-consistency. It is not an authentication step.
    pub fn decode(
        bytes: &[u8],
        sha256: impl FnOnce(&[u8]) -> [u8; DIGEST_BYTES],
    ) -> Result<Self, Error> {
        let bytes: &[u8; EVIDENCE_BYTES] = bytes.try_into().map_err(|_| Error::Size)?;
        if &bytes[..MAGIC.len()] != MAGIC {
            return Err(Error::Format);
        }
        let digest_offset = EVIDENCE_BYTES - REPORT_BYTES - DIGEST_BYTES;
        let mut words = bytes[MAGIC.len()..digest_offset]
            .chunks_exact(WORD_BYTES)
            .map(|word| <[u8; WORD_BYTES]>::try_from(word).expect("complete evidence word"));
        let mut unsigned = words.by_ref().map(u64::from_le_bytes);
        let fixture = Fixture::new(
            unsigned.next().expect("fixture ID"),
            unsigned.next().expect("fixture revision"),
            unsigned.next().expect("fixture capacity"),
        )
        .map_err(|_| Error::Target)?;
        let reserve = unsigned.next().expect("fixture reserve");
        let fit = Fit {
            required_bytes: unsigned.next().expect("required bytes"),
            remaining_bytes: unsigned.next().expect("remaining bytes"),
        };
        let mut signed = words.map(i64::from_le_bytes);
        let times = FixtureTimes {
            modified: (
                signed.next().expect("modification time"),
                signed.next().expect("modification nanoseconds"),
            ),
            changed: (
                signed.next().expect("change time"),
                signed.next().expect("change nanoseconds"),
            ),
        };
        let review = Review::new(
            fixture,
            reserve,
            times,
            &bytes[EVIDENCE_BYTES - REPORT_BYTES..],
        )?;
        let files = decode_inventory(review.inventory()).map_err(Error::Inventory)?;
        validate_fit(review, &files, fit)?;
        let digest: [u8; DIGEST_BYTES] = bytes[digest_offset..digest_offset + DIGEST_BYTES]
            .try_into()
            .map_err(|_| Error::Size)?;
        if sha256(&review.digest_input()) != digest {
            return Err(Error::Digest);
        }
        Ok(Self {
            review,
            fit,
            digest,
        })
    }
}

fn write_times<'a>(output: impl Iterator<Item = &'a mut [u8]>, times: FixtureTimes) {
    for (destination, word) in output.zip([
        times.modified.0,
        times.modified.1,
        times.changed.0,
        times.changed.1,
    ]) {
        destination.copy_from_slice(&word.to_le_bytes());
    }
}

fn validate_fit(review: Review, files: &[FileSpec], observed: Fit) -> Result<(), Error> {
    let bytes = files
        .iter()
        .try_fold(0_u64, |total, file| {
            total
                .checked_add(capacity::aligned_bytes(file.bytes)?)
                .ok_or(capacity::Error::Overflow)
        })
        .map_err(Error::Capacity)?;
    let estimate = Estimate {
        base_bytes: NonZeroU64::new(bytes).ok_or(Error::Fit)?,
        extra_desktop_bytes: None,
        reserved_bytes: review.reserve,
    };
    let calculated = estimate
        .check(review.fixture, Components::Base)
        .map_err(Error::Capacity)?;
    if calculated != observed {
        return Err(Error::Fit);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_record_recalculates_geometry_and_fit_before_digest() {
        let mut inventory = [0; REPORT_BYTES];
        inventory[..16].copy_from_slice(b"BNIXEFIV\x01\0\0\0\0\0\0\0");
        for (index, entry) in inventory[16..].chunks_exact_mut(48).enumerate() {
            entry[..8].copy_from_slice(&(index as u64 + 1).to_le_bytes());
            entry[8..16].copy_from_slice(&513_u64.to_le_bytes());
        }
        let fixture = Fixture::new(3, 2, 8192).unwrap();
        let review = Review::new(
            fixture,
            100,
            FixtureTimes {
                modified: (-10, 82),
                changed: (7, 0),
            },
            &inventory,
        )
        .unwrap();
        let evidence = Evidence {
            review,
            fit: Fit {
                required_bytes: 4608,
                remaining_bytes: 3584,
            },
            digest: [1; 32],
        };
        let bytes = evidence.encode();
        let decoded = Evidence::decode(&bytes, |input| {
            assert_eq!(input, review.digest_input());
            [1; 32]
        })
        .unwrap();
        assert_eq!(decoded.encode(), bytes);
        assert_eq!(decoded, evidence);

        assert_eq!(Evidence::decode(&bytes, |_| [2; 32]), Err(Error::Digest));
        let mut invalid = bytes;
        invalid[48..56].copy_from_slice(&4607_u64.to_le_bytes());
        invalid[56..64].copy_from_slice(&3585_u64.to_le_bytes());
        assert_eq!(
            Evidence::decode(&invalid, |_| unreachable!()),
            Err(Error::Fit)
        );
        invalid = bytes;
        invalid[72..80].copy_from_slice(&1_000_000_000_i64.to_le_bytes());
        assert_eq!(
            Evidence::decode(&invalid, |_| unreachable!()),
            Err(Error::Times)
        );
    }
}

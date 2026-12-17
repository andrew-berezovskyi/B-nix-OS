//! Exact manifest binding for an index accepted by a trusted authenticator.

use crate::{
    Manifest, Version,
    catalog_snapshot::{self, Snapshot},
    decimal,
    payload::matches_digest,
    update::{Channel, Coverage},
};

pub(crate) const MAX_INDEX_BYTES: usize = 24 * 1024;
const MAX_RELEASES: usize = 128;

/// These three slices describe the same release sequence. The index binds the
/// original manifest bytes and every exposed parsed manifest and channel.
pub struct Releases<'a> {
    pub manifests: &'a [Manifest<'a>],
    pub original: &'a [&'a [u8]],
    pub channels: &'a [Channel],
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Limit,
    Authentication,
    Header,
    Shape,
    Record { index: usize },
    Identity { index: usize },
    Channel { index: usize },
    Length { index: usize },
    Manifest { index: usize },
    Digest { index: usize },
    Snapshot,
}

/// The authenticator must enforce the expected catalogue domain, trusted key
/// policy, and freshness before accepting the exact immutable index bytes. The
/// SHA-256 provider must be trusted and hash the entire supplied byte slice.
pub fn bind<'a>(
    index: &[u8],
    releases: Releases<'a>,
    authenticate: impl FnOnce(&[u8]) -> bool,
    mut sha256: impl FnMut(&[u8]) -> [u8; 32],
) -> Result<Snapshot<'a>, Error> {
    let Releases {
        manifests,
        original,
        channels,
    } = releases;
    if index.len() > MAX_INDEX_BYTES || manifests.len() > MAX_RELEASES {
        return Err(Error::Limit);
    }
    if manifests.len() != original.len() || manifests.len() != channels.len() {
        return Err(Error::Shape);
    }
    if !authenticate(index) {
        return Err(Error::Authentication);
    }

    let index = core::str::from_utf8(index).map_err(|_| Error::Header)?;
    let mut lines = index.strip_suffix('\n').ok_or(Error::Header)?.split('\n');
    let [magic, version, coverage_channel, coverage] =
        fields(lines.next().ok_or(Error::Header)?).ok_or(Error::Header)?;
    if magic != "BNIX-CATALOG" || version != "1" {
        return Err(Error::Header);
    }
    let coverage_channel = channel(coverage_channel).ok_or(Error::Header)?;
    let coverage = match coverage {
        "complete" => Coverage::Complete,
        "partial" => Coverage::Partial,
        _ => return Err(Error::Header),
    };
    let snapshot = catalog_snapshot::Snapshot::for_index(
        manifests,
        original,
        channels,
        coverage,
        coverage_channel,
    )
    .map_err(|_| Error::Snapshot)?;
    for (index, ((manifest, bytes), &admitted_channel)) in
        manifests.iter().zip(original).zip(channels).enumerate()
    {
        let [kind, id, version, release_channel, length, digest] =
            fields(lines.next().ok_or(Error::Shape)?).ok_or(Error::Record { index })?;
        if kind != "release" {
            return Err(Error::Record { index });
        }
        if id != manifest.id || Version::parse(version) != Some(manifest.version) {
            return Err(Error::Identity { index });
        }
        if channel(release_channel) != Some(admitted_channel) {
            return Err(Error::Channel { index });
        }
        let length = decimal(length).ok_or(Error::Length { index })?;
        if bytes.is_empty()
            || bytes.len() > crate::MAX_BYTES
            || u64::try_from(bytes.len()).ok() != Some(length)
        {
            return Err(Error::Length { index });
        }
        if Manifest::parse(bytes).ok().as_ref() != Some(manifest) {
            return Err(Error::Manifest { index });
        }
        if !matches_digest(&sha256(bytes), digest) {
            return Err(Error::Digest { index });
        }
    }
    if lines.next().is_some() {
        return Err(Error::Shape);
    }
    Ok(snapshot)
}

fn channel(text: &str) -> Option<Channel> {
    match text {
        "stable" => Some(Channel::Stable),
        "beta" => Some(Channel::Beta),
        "development" => Some(Channel::Development),
        _ => None,
    }
}

fn fields<const N: usize>(text: &str) -> Option<[&str; N]> {
    let mut fields = text.split('\t');
    let mut result = [""; N];
    for field in &mut result {
        *field = fields.next()?;
    }
    fields.next().is_none().then_some(result)
}

#[cfg(test)]
mod tests;

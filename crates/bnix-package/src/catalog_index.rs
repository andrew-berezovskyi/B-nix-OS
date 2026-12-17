//! Exact manifest binding for an index accepted by a trusted authenticator.

use core::fmt::{self, Write};

use crate::{
    Manifest, Version,
    catalog_snapshot::{self, Snapshot},
    decimal,
    payload::matches_digest,
    update::{Channel, Coverage},
};

pub const MAX_INDEX_BYTES: usize = 24 * 1024;
const MAX_RELEASES: usize = 128;
const MAGIC: &str = "BNIX-CATALOG";
const VERSION: &str = "1";
const RELEASE: &str = "release";
const COMPLETE: &str = "complete";
const PARTIAL: &str = "partial";

/// These three slices describe the same release sequence. The index binds the
/// original manifest bytes and every exposed parsed manifest and channel.
pub struct Releases<'a> {
    pub manifests: &'a [Manifest<'a>],
    pub original: &'a [&'a [u8]],
    pub channels: &'a [Channel],
}

impl Releases<'_> {
    fn check_shape(&self) -> Result<(), Error> {
        if self.manifests.len() > MAX_RELEASES {
            return Err(Error::Limit);
        }
        if self.manifests.len() != self.original.len()
            || self.manifests.len() != self.channels.len()
        {
            return Err(Error::Shape);
        }
        Ok(())
    }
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
    OutputCapacity { needed: usize },
}

/// Encode unsigned canonical index bytes using the supplied exact manifest
/// data and trusted SHA-256 provider. Failure leaves the buffer unchanged.
pub fn encode(
    releases: Releases<'_>,
    coverage_channel: Channel,
    coverage: Coverage,
    output: &mut [u8],
    mut sha256: impl FnMut(&[u8]) -> [u8; 32],
) -> Result<usize, Error> {
    releases.check_shape()?;
    Snapshot::for_index(
        releases.manifests,
        releases.original,
        releases.channels,
        coverage,
        coverage_channel,
    )
    .map_err(|_| Error::Snapshot)?;
    for (index, (manifest, bytes)) in releases.manifests.iter().zip(releases.original).enumerate() {
        let length = u64::try_from(bytes.len()).map_err(|_| Error::Length { index })?;
        check_original(manifest, bytes, length, index)?;
    }

    let mut digests = [[0; 32]; MAX_RELEASES];
    let mut measure = IndexWriter {
        output: None,
        length: 0,
    };
    write_index(
        &mut measure,
        &releases,
        coverage_channel,
        coverage,
        &digests,
    )
    .map_err(|_| Error::Limit)?;
    let needed = measure.length;
    let output = output
        .get_mut(..needed)
        .ok_or(Error::OutputCapacity { needed })?;
    for (digest, bytes) in digests.iter_mut().zip(releases.original) {
        *digest = sha256(bytes);
    }

    let mut writer = IndexWriter {
        output: Some(output),
        length: 0,
    };
    // All digests have the same encoded width as the measured placeholders.
    write_index(&mut writer, &releases, coverage_channel, coverage, &digests)
        .expect("measured canonical index length");
    Ok(needed)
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
    if index.len() > MAX_INDEX_BYTES {
        return Err(Error::Limit);
    }
    releases.check_shape()?;
    let Releases {
        manifests,
        original,
        channels,
    } = releases;
    if !authenticate(index) {
        return Err(Error::Authentication);
    }

    let (coverage_channel, coverage, mut lines) = records(index)?;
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
        if kind != RELEASE {
            return Err(Error::Record { index });
        }
        if id != manifest.id || Version::parse(version) != Some(manifest.version) {
            return Err(Error::Identity { index });
        }
        if channel(release_channel) != Some(admitted_channel) {
            return Err(Error::Channel { index });
        }
        let length = decimal(length).ok_or(Error::Length { index })?;
        check_original(manifest, bytes, length, index)?;
        if !matches_digest(&sha256(bytes), digest) {
            return Err(Error::Digest { index });
        }
    }
    if lines.next().is_some() {
        return Err(Error::Shape);
    }
    Ok(snapshot)
}

/// Decode the bounded index header's coverage channel. Release validation
/// and authentication are performed by `bind` with the supplied manifests.
pub fn coverage_channel(index: &[u8]) -> Result<Channel, Error> {
    records(index).map(|(channel, _, _)| channel)
}

/// Decode the bounded index header's completeness claim. Interpret it only
/// after verifying the signed index and binding its supplied manifests.
pub fn coverage(index: &[u8]) -> Result<Coverage, Error> {
    records(index).map(|(_, coverage, _)| coverage)
}

fn records(index: &[u8]) -> Result<(Channel, Coverage, core::str::Split<'_, char>), Error> {
    if index.len() > MAX_INDEX_BYTES {
        return Err(Error::Limit);
    }
    let index = core::str::from_utf8(index).map_err(|_| Error::Header)?;
    let mut lines = index.strip_suffix('\n').ok_or(Error::Header)?.split('\n');
    let [magic, version, coverage_channel, coverage] =
        fields(lines.next().ok_or(Error::Header)?).ok_or(Error::Header)?;
    if magic != MAGIC || version != VERSION {
        return Err(Error::Header);
    }
    let coverage_channel = channel(coverage_channel).ok_or(Error::Header)?;
    let coverage = match coverage {
        COMPLETE => Coverage::Complete,
        PARTIAL => Coverage::Partial,
        _ => return Err(Error::Header),
    };
    Ok((coverage_channel, coverage, lines))
}

fn check_original(
    manifest: &Manifest<'_>,
    bytes: &[u8],
    length: u64,
    index: usize,
) -> Result<(), Error> {
    if bytes.is_empty()
        || bytes.len() > crate::MAX_BYTES
        || u64::try_from(bytes.len()).ok() != Some(length)
    {
        return Err(Error::Length { index });
    }
    if Manifest::parse(bytes).ok().as_ref() != Some(manifest) {
        return Err(Error::Manifest { index });
    }
    Ok(())
}

fn write_index(
    output: &mut impl Write,
    releases: &Releases<'_>,
    coverage_channel: Channel,
    coverage: Coverage,
    digests: &[[u8; 32]; MAX_RELEASES],
) -> fmt::Result {
    let coverage = match coverage {
        Coverage::Complete => COMPLETE,
        Coverage::Partial => PARTIAL,
    };
    writeln!(
        output,
        "{MAGIC}\t{VERSION}\t{}\t{coverage}",
        channel_name(coverage_channel)
    )?;
    for (((manifest, bytes), &channel), digest) in releases
        .manifests
        .iter()
        .zip(releases.original)
        .zip(releases.channels)
        .zip(digests)
    {
        let Version(major, minor, patch) = manifest.version;
        write!(
            output,
            "{RELEASE}\t{}\t{major}.{minor}.{patch}\t{}\t{}\t",
            manifest.id,
            channel_name(channel),
            bytes.len()
        )?;
        for byte in digest {
            write!(output, "{byte:02x}")?;
        }
        output.write_char('\n')?;
    }
    Ok(())
}

struct IndexWriter<'a> {
    output: Option<&'a mut [u8]>,
    length: usize,
}

impl Write for IndexWriter<'_> {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self
            .length
            .checked_add(text.len())
            .filter(|&len| len <= MAX_INDEX_BYTES)
            .ok_or(fmt::Error)?;
        if let Some(output) = &mut self.output {
            output
                .get_mut(self.length..end)
                .ok_or(fmt::Error)?
                .copy_from_slice(text.as_bytes());
        }
        self.length = end;
        Ok(())
    }
}

fn channel(text: &str) -> Option<Channel> {
    [Channel::Stable, Channel::Beta, Channel::Development]
        .into_iter()
        .find(|&channel| channel_name(channel) == text)
}

const fn channel_name(channel: Channel) -> &'static str {
    match channel {
        Channel::Stable => "stable",
        Channel::Beta => "beta",
        Channel::Development => "development",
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

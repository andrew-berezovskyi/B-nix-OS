//! Validate FAT32 geometry before deriving any on-volume address.

use bnix_gpt::Geometry;

use crate::{FormatError, le16, le32};

const MIN_FAT32_CLUSTERS: u64 = 65_525;
const FIRST_RESERVED_CLUSTER: u32 = 0x0fff_fff0;

pub(super) struct Layout {
    pub total: u64,
    pub data: u64,
    pub root: u32,
    pub clusters: u32,
    pub sectors_per_cluster: u64,
    pub first_fat: u64,
    pub fat_sectors: u64,
    pub fats_to_check: u8,
}

impl Layout {
    pub fn parse(geometry: Geometry, boot: &[u8]) -> Result<Self, FormatError> {
        let sector_bytes = u64::from(geometry.block_bytes());
        if boot.len() < 512 || boot[510..512] != [0x55, 0xaa] {
            return Err(FormatError::BootSector);
        }
        let sectors_per_cluster = u64::from(boot[13]);
        if u64::from(le16(boot, 11)) != sector_bytes
            || !sectors_per_cluster.is_power_of_two()
            || sectors_per_cluster * sector_bytes > 32_768
            || le16(boot, 17) != 0
            || le16(boot, 19) != 0
            || le16(boot, 22) != 0
        {
            return Err(FormatError::Geometry);
        }
        let flags = le16(boot, 40);
        if le16(boot, 42) != 0 || flags & !0x008f != 0 {
            return Err(FormatError::Unsupported);
        }
        let reserved = u64::from(le16(boot, 14));
        let fats = boot[16];
        let fat_sectors = u64::from(le32(boot, 36));
        let total = u64::from(le32(boot, 32));
        let data = reserved + u64::from(fats) * fat_sectors;
        if reserved == 0
            || !(1..=2).contains(&fats)
            || fat_sectors == 0
            || data >= total
            || total > geometry.block_count()
        {
            return Err(FormatError::Geometry);
        }

        let clusters = (total - data) / sectors_per_cluster;
        if !(MIN_FAT32_CLUSTERS..u64::from(FIRST_RESERVED_CLUSTER) - 1).contains(&clusters)
            || fat_sectors * sector_bytes / 4 < clusters + 2
        {
            return Err(FormatError::Geometry);
        }
        let (active_fat, fats_to_check) = if flags & 0x80 != 0 {
            let active = (flags & 0xf) as u8;
            if active >= fats {
                return Err(FormatError::Geometry);
            }
            (active, 1)
        } else {
            (0, fats)
        };
        let layout = Self {
            total,
            data,
            root: le32(boot, 44),
            clusters: clusters as u32,
            sectors_per_cluster,
            first_fat: reserved + u64::from(active_fat) * fat_sectors,
            fat_sectors,
            fats_to_check,
        };
        if !layout.contains_cluster(layout.root) {
            return Err(FormatError::Cluster);
        }
        Ok(layout)
    }

    pub fn contains_cluster(&self, cluster: u32) -> bool {
        (2..self.clusters + 2).contains(&cluster)
    }

    pub fn first_sector(&self, cluster: u32) -> u64 {
        self.data + u64::from(cluster - 2) * self.sectors_per_cluster
    }
}

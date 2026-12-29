//! Pure host fixtures. No transport, writable endpoint or real disk is used.
//!
//! Reproduce from the workspace root with the pinned offline host toolchain:
//! ```sh
//! d=target/bnix/inventory-shape-host
//! cargo build --locked --offline -p bnix-gpt -p bnix-rootfs -p bnix-memory --lib --target-dir "$d/deps"
//! rustc --edition=2024 --test -D warnings kernel/src/drivers/pci_storage_native/shape.rs \
//!   -L "dependency=$d/deps/debug/deps" --extern "bnix_gpt=$d/deps/debug/libbnix_gpt.rlib" \
//!   --extern "bnix_memory=$d/deps/debug/libbnix_memory.rlib" \
//!   --extern "bnix_rootfs=$d/deps/debug/libbnix_rootfs.rlib" -o "$d/check"
//! "$d/check" --nocapture
//! ```
//!
//! For the typed HeapGuard variant, build the same host libraries with
//! `--features bnix-rootfs/alloc` and add `--cfg 'feature="storage-write-service"'`
//! to both rustc and clippy-driver. The storage feature selects the heap-backed
//! model in this standalone harness only. Run both variants with one build job
//! and keep separate output binaries to retain the default allocation-free gate.

use super::*;
use bnix_gpt::Geometry;
use bnix_rootfs::{Checkpoint, inventory, root_checksum, space::Extent, volume};
use core::num::NonZeroU64;

use super::contract::{OWNER, VOLUME, WIDTH, extent, geometry};
fn checkpoint(root_lba: u64, generation: u64, sector: &[u8]) -> Checkpoint {
    Checkpoint {
        volume: VOLUME,
        generation: NonZeroU64::new(generation).unwrap(),
        root_lba,
        root_checksum: root_checksum(sector),
    }
}
fn root(geometry: Geometry, lba: u64, leaves: &[Extent], index: &[Extent]) -> [u8; WIDTH] {
    let mut sector = [0; WIDTH];
    volume::encode(geometry, lba, OWNER, leaves, index, &mut sector).unwrap();
    sector
}

#[test]
fn all_enrolled_shapes_still_require_one_block_per_kind() {
    let g = Geometry::new(WIDTH as u32, 1984).unwrap();
    for (current, peer) in [(3, 2), (2, 3)] {
        let sector = root(g, current, &[extent(4, 5)], &[extent(8, 9)]);
        let pair = Pair::admit(
            g,
            g,
            VOLUME,
            checkpoint(current, 8, &sector),
            checkpoint(peer, 7, &sector),
        )
        .unwrap();
        assert_eq!(
            pair.inspect(g, &sector, OWNER, 2).unwrap().single_pages(),
            Ok((4, 8))
        );
        assert!(pair.inspect(g, &sector, OWNER, 1).is_err());
        assert!(pair.inspect(g, &sector, OWNER, 0).is_err());
    }
    for (leaves, index) in [
        (&[extent(4, 6)][..], &[extent(8, 9)][..]),
        (&[extent(4, 5)][..], &[extent(8, 10)][..]),
        (&[extent(4, 5), extent(6, 7)][..], &[extent(8, 9)][..]),
        (&[extent(4, 5)][..], &[extent(9, 10), extent(8, 9)][..]),
    ] {
        let sector = root(g, 3, leaves, index);
        let pair = Pair::admit(
            g,
            g,
            VOLUME,
            checkpoint(3, 8, &sector),
            checkpoint(2, 7, &sector),
        )
        .unwrap();
        assert_eq!(
            pair.inspect(g, &sector, OWNER, 4).unwrap().single_pages(),
            Err("native-root-shape")
        );
    }
}

#[test]
fn combined_logical_page_order_is_bounded_but_never_single_page_authority() {
    let g = geometry();
    let initial = [extent(4, 55)];
    let changed = [extent(4, 54), extent(1110, 1111)];
    let original = [extent(55, 90)];
    let patched = [extent(1108, 1109), extent(56, 90)];
    let grown = [extent(1108, 1109), extent(56, 89), extent(1111, 1113)];
    for (generation, current, peer, leaves, index, budget) in [
        (8, 3, 2, &initial[..], &original[..], 86),
        (9, 1109, 3, &initial[..], &patched[..], 86),
        (10, 1114, 1109, &changed[..], &grown[..], 87),
    ] {
        let sector = root(g, current, leaves, index);
        let pair = Pair::admit(
            g,
            g,
            VOLUME,
            checkpoint(current, generation, &sector),
            checkpoint(peer, generation - 1, &sector),
        )
        .unwrap();
        let layout = pair.inspect(g, &sector, OWNER, budget).unwrap();
        assert_eq!((layout.leaves, layout.index), (51, budget - 51));
        assert!(layout.root.directory_extents().eq(leaves.iter().copied()));
        assert!(layout.root.index_extents().eq(index.iter().copied()));
        assert_eq!(layout.single_pages(), Err("native-root-shape"));
        assert!(pair.inspect(g, &sector, OWNER, budget - 1).is_err());
    }
}

#[test]
fn exact_checkpoint_identity_and_both_geometry_observations_are_required() {
    let g = geometry();
    let other = Geometry::new(WIDTH as u32, g.block_count() - 1).unwrap();
    let sector = root(g, 3, &[extent(4, 55)], &[extent(55, 90)]);
    let selected = checkpoint(3, 8, &sector);
    let peer = checkpoint(2, 7, &sector);
    let wrong = Checkpoint {
        volume: [0x55; 16],
        ..selected
    };
    assert!(Pair::admit(g, other, VOLUME, selected, peer).is_err());
    assert!(Pair::admit(g, g, VOLUME, wrong, peer).is_err());
    assert!(Pair::admit(g, g, VOLUME, selected, wrong).is_err());
    assert!(
        Pair::admit(
            g,
            g,
            [0; 16],
            Checkpoint {
                volume: [0; 16],
                ..selected
            },
            Checkpoint {
                volume: [0; 16],
                ..peer
            }
        )
        .is_err()
    );
    for lba in [0, 1, 3, g.block_count(), u64::MAX] {
        assert!(
            Pair::admit(
                g,
                g,
                VOLUME,
                selected,
                Checkpoint {
                    root_lba: lba,
                    ..peer
                }
            )
            .is_err()
        );
    }
    for lba in [0, 1, 2, g.block_count(), u64::MAX] {
        assert!(
            Pair::admit(
                g,
                g,
                VOLUME,
                Checkpoint {
                    root_lba: lba,
                    ..selected
                },
                peer
            )
            .is_err()
        );
    }
    let pair = Pair::admit(g, g, VOLUME, selected, peer).unwrap();
    assert!(pair.inspect(other, &sector, OWNER, 86).is_err());
    assert!(
        pair.inspect(g, &sector, volume::RootDirectory { uid: 0, ..OWNER }, 86)
            .is_err()
    );
    let relocated = root(
        g,
        3,
        &[extent(4, 55)],
        &[extent(1108, 1109), extent(56, 90)],
    );
    assert_eq!(
        pair.inspect(g, &relocated, OWNER, 86).err(),
        Some("native-root-shape")
    );
    assert_eq!(
        pair.inspect(g, &sector[..WIDTH - 1], OWNER, 86).err(),
        Some("native-root-format")
    );
}

#[test]
fn prospective_ranges_exclude_retained_root_and_preserve_half_open_boundaries() {
    let g = geometry();
    let sector = root(
        g,
        1109,
        &[extent(4, 55)],
        &[extent(1108, 1109), extent(56, 90)],
    );
    let selected = checkpoint(1109, 9, &sector);
    for reserved in [4, 29, 54, 1108, 56, 72, 89] {
        let pair = Pair::admit(g, g, VOLUME, selected, checkpoint(reserved, 8, &sector)).unwrap();
        assert!(pair.inspect(g, &sector, OWNER, 86).is_err());
    }
    for unclaimed in [3, 55, 90, 1107, 1110, g.block_count() - 1] {
        let pair = Pair::admit(g, g, VOLUME, selected, checkpoint(unclaimed, 8, &sector)).unwrap();
        assert!(pair.inspect(g, &sector, OWNER, 86).is_ok());
    }
}

#[test]
fn extent_count_and_total_cannot_wrap_or_use_missing_page_kinds() {
    let g = Geometry::new(WIDTH as u32, u64::from(u32::MAX) + 20).unwrap();
    for (leaves, indexes) in [
        (&[][..], &[extent(4, 5)][..]),
        (&[extent(4, 5)][..], &[][..]),
        (
            &[extent(4, 5)][..],
            &[extent(5, u64::from(u32::MAX) + 5)][..],
        ),
        (
            &[extent(4, u64::from(u32::MAX) + 5)][..],
            &[extent(2, 3)][..],
        ),
    ] {
        let sector = root(g, 3, leaves, indexes);
        let pair = Pair::admit(
            g,
            g,
            VOLUME,
            checkpoint(3, 8, &sector),
            checkpoint(2, 7, &sector),
        )
        .unwrap();
        assert!(pair.inspect(g, &sector, OWNER, u32::MAX).is_err());
    }
}

fn fixture_demands() -> [Demand; 3] {
    let g = geometry();
    let directory = [extent(4, 55)];
    let split = [extent(4, 54), extent(1110, 1111)];
    let old = [extent(55, 90)];
    let relocated = [extent(1108, 1109), extent(56, 90)];
    let grown = [extent(1108, 1109), extent(56, 89), extent(1111, 1113)];
    // Exact independently encoded fixture summaries (generations 8, 9, 10).
    // The 32 MiB report owns 65536 blocks but only two, then three claims.
    let states = [
        (8, 3, 2, &directory[..], &old[..], 1015, 1021, 66_641),
        (
            9,
            1109,
            3,
            &directory[..],
            &relocated[..],
            1015,
            1023,
            66_641,
        ),
        (10, 1114, 1109, &split[..], &grown[..], 1016, 1026, 66_643),
    ];
    states.map(
        |(generation, selected, retained, leaves, indexes, files, count, blocks)| {
            let sector = root(g, selected, leaves, indexes);
            let pair = Pair::admit(
                g,
                g,
                VOLUME,
                checkpoint(selected, generation, &sector),
                checkpoint(retained, generation - 1, &sector),
            )
            .unwrap();
            let layout = pair.inspect(g, &sector, OWNER, 87).unwrap();
            let summary = inventory::Summary {
                directories: 1,
                files,
                file_bytes: 32 * 1024 * 1024,
                owned_blocks: blocks,
                extent_count: count,
            };
            let demand = layout.demand(&summary).unwrap();
            assert_eq!(
                demand,
                Demand {
                    nodes: files,
                    jobs: 1,
                    claims: count
                }
            );
            assert!(layout.single_pages().is_err());
            demand
        },
    )
}

#[test]
fn namespace_extent_demand_uses_complete_claim_counts_and_fixed_lookups() {
    use bnix_rootfs::inode_index;
    use core::mem::size_of;

    let mut lookup = filled(1016, None::<inode_index::Entry>).unwrap();
    let mut claims = filled(1026, extent(0, 0)).unwrap();
    let mut peer = filled(1026, extent(0, 0)).unwrap();
    let initial = (lookup.as_ptr(), claims.as_ptr(), peer.as_ptr());
    let capacities = (lookup.capacity(), claims.capacity(), peer.capacity());
    assert_eq!(size_of::<Option<inode_index::Entry>>(), 16);
    assert_eq!(size_of::<Extent>(), 16);
    for (phase, demand) in fixture_demands().into_iter().enumerate() {
        let files = demand.nodes;
        let count = demand.claims;
        demand
            .require_capacity(files, 1, claims.len(), lookup.len())
            .unwrap();
        assert!(demand.require_capacity(files, 1, count - 1, files).is_err());
        assert!(demand.require_capacity(files - 1, 1, count, files).is_err());
        assert!(demand.require_capacity(files, 0, count, files).is_err());
        assert!(demand.require_capacity(files, 1, count, files - 1).is_err());
        assert!(demand.require_capacity(29, 29, 845, 29).is_err());
        assert_eq!(
            demand.require_capacity(1016, 1, 1024, 1016).is_ok(),
            phase < 2
        );
        // These are resource bounds only. Initialize independent typed tables
        // once and reuse only checked prefixes, without growing any vector.
        lookup[..demand.nodes].fill(None);
        claims[..demand.claims].fill(extent(0, 0));
        peer[..demand.claims].fill(extent(0, 0));
        assert_eq!(initial, (lookup.as_ptr(), claims.as_ptr(), peer.as_ptr()));
        assert_eq!(
            capacities,
            (lookup.capacity(), claims.capacity(), peer.capacity())
        );
    }
    assert_eq!(
        filled(usize::MAX, None::<inode_index::Entry>).err(),
        Some("native-inventory-allocation")
    );
}

#[test]
fn legacy_single_page_demand_refuses_inconsistent_totals_without_resizing() {
    let g = geometry();
    let sector = root(g, 3, &[extent(4, 5)], &[extent(8, 9)]);
    let pair = Pair::admit(
        g,
        g,
        VOLUME,
        checkpoint(3, 8, &sector),
        checkpoint(2, 7, &sector),
    )
    .unwrap();
    let layout = pair.inspect(g, &sector, OWNER, 4).unwrap();
    let summary = inventory::Summary {
        directories: 3,
        files: 2,
        file_bytes: 605,
        owned_blocks: 14,
        extent_count: 12,
    };
    let demand = layout.demand(&summary).unwrap();
    assert_eq!(
        demand,
        Demand {
            nodes: 4,
            jobs: 2,
            claims: 12
        }
    );
    demand.require_capacity(29, 29, 845, 29).unwrap();
    assert_eq!(layout.single_pages(), Ok((4, 8)));
    for invalid in [
        inventory::Summary {
            directories: 0,
            ..summary
        },
        inventory::Summary {
            files: usize::MAX,
            ..summary
        },
        inventory::Summary {
            files: 28,
            ..summary
        },
        inventory::Summary {
            extent_count: 7,
            ..summary
        },
        inventory::Summary {
            extent_count: usize::MAX,
            ..summary
        },
        inventory::Summary {
            file_bytes: u64::MAX,
            ..summary
        },
        inventory::Summary {
            owned_blocks: 13,
            ..summary
        },
        inventory::Summary {
            owned_blocks: g.block_count() + 1,
            ..summary
        },
    ] {
        assert_eq!(layout.demand(&invalid), Err("native-inventory-capacity"));
    }
}

#[path = "tests/combined.rs"]
mod combined;

#[path = "tests/reservation.rs"]
mod reservation;

#[path = "tests/snapshot.rs"]
mod snapshot;

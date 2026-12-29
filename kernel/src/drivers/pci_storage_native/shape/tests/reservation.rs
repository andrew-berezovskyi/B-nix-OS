//! Host-only physical allocation replay with the actual kernel buddy policy.
//! The memory arena returns synthetic addresses. Nothing is mapped, no media
//! is admitted and no allocation is sized from untrusted sectors in a guest.

use super::*;
use bnix_memory::heap::Arena;
use bnix_rootfs::inode_index;
use core::alloc::Layout as Allocation;

// Match the existing kernel arena. The two initial 16 KiB blocks model the
// measured live 32 KiB across two allocations before native inventory setup.
// This isolates a reservation model from any live-usage race. Other owners
// could change the placement in a real process, especially after fragmentation.
type Heap = Arena<8192>;
const BASE: usize = 0x400000;
const COUNT: usize = 12;

struct Reservation {
    requests: [Allocation; COUNT],
}

impl Reservation {
    /// Bound all allocations before planning any operation. Each generation
    /// uses the largest typed array independently; arrays are reused between
    /// admission, preflight and prospective validation, never grown in place.
    fn checked(geometry: Geometry, retained: [Demand; 3]) -> Option<Self> {
        let demand = Demand {
            nodes: retained.iter().map(|entry| entry.nodes).max()?,
            jobs: retained.iter().map(|entry| entry.jobs).max()?,
            claims: retained.iter().map(|entry| entry.claims).max()?,
        };
        let blocks = usize::try_from(geometry.block_count()).ok()?;
        let words = blocks.div_ceil(64);
        if demand.nodes == 0 || demand.jobs == 0 || demand.claims == 0 || words == 0 {
            return None;
        }
        let guard = Allocation::array::<u64>(words).ok()?;
        let claims = Allocation::array::<Extent>(demand.claims).ok()?;
        Some(Self {
            // Actual allocation order from 8b117c4. The authority reservation
            // uses its observed buddy footprint. The lookup and backend owner
            // use the exact element stride and linked reserve request. The last
            // allocation is the ordinary scheduler's measured held reservation.
            requests: [
                Allocation::array::<inventory::Node>(demand.nodes).ok()?,
                Allocation::array::<inventory::DirectoryJob>(demand.jobs).ok()?,
                claims,
                claims,
                Allocation::from_size_align(2048, 8).ok()?,
                guard,
                guard,
                guard,
                guard,
                Allocation::array::<Option<inode_index::Entry>>(demand.nodes).ok()?,
                Allocation::from_size_align(16_352, 8).ok()?,
                Allocation::from_size_align(10_416, 8).ok()?,
            ],
        })
    }

    /// Replay actual buddy placement, not a free-byte threshold. The sole
    /// success edge is reached only with every block retained simultaneously.
    fn admit(&self, heap: &mut Heap) -> Result<[usize; COUNT], usize> {
        let mut addresses = [0; COUNT];
        for (index, &request) in self.requests.iter().enumerate() {
            let Some(address) = heap.allocate(request) else {
                self.retire(heap, &addresses[..index]);
                return Err(index);
            };
            addresses[index] = address;
        }
        Ok(addresses)
    }

    fn retire(&self, heap: &mut Heap, addresses: &[usize]) {
        for (&address, &request) in addresses.iter().zip(&self.requests).rev() {
            assert!(heap.release(address, request));
        }
    }
}

fn held() -> Heap {
    let mut arena = Heap::new(BASE).unwrap();
    let other = Allocation::from_size_align(16 * 1024, 16).unwrap();
    arena.allocate(other).unwrap();
    arena.allocate(other).unwrap();
    assert_eq!(
        (arena.usage().live_bytes, arena.usage().allocations),
        (32_768, 2)
    );
    arena
}

#[test]
fn physical_reservation_replays_both_capacity_steps_and_retires_exact_owner() {
    let [initial, patched, grown] = fixture_demands();
    assert_eq!(Heap::CAPACITY, 262_144);
    for (states, expected) in [
        ([initial, initial, patched], 198_688),
        ([patched, initial, grown], 231_456),
    ] {
        let plan = Reservation::checked(geometry(), states).unwrap();
        let mut arena = held();
        let addresses = plan.admit(&mut arena).unwrap();
        let usage = arena.usage();
        assert_eq!(
            (usage.live_bytes, usage.peak_bytes, usage.allocations),
            (expected, expected, 14)
        );
        assert_eq!(plan.requests[9].size(), states[2].nodes * 16);
        assert_eq!(plan.requests[2].size(), states[2].claims * 16);
        assert_eq!(plan.requests[2], plan.requests[3]);
        assert_eq!(plan.requests[5].size(), 16 * 1024);
        assert_eq!(plan.requests[0].size(), states[2].nodes * 16);
        println!(
            "compact reservation: entries={} claims={} held={} free={} allocations={}",
            states[2].nodes,
            states[2].claims,
            usage.live_bytes,
            Heap::CAPACITY - usage.live_bytes,
            usage.allocations
        );
        plan.retire(&mut arena, &addresses);
        assert_eq!(
            (arena.usage().live_bytes, arena.usage().allocations),
            (32_768, 2)
        );
        let again = plan.admit(&mut arena).unwrap();
        assert_eq!(again, addresses);
        plan.retire(&mut arena, &again);
    }
}

#[test]
fn physical_reservation_preserves_existing_measured_selected_owners() {
    let demand = Demand {
        nodes: 29,
        jobs: 29,
        claims: 845,
    };
    for (blocks, expected) in [(1984, 103_936), (69_632, 168_448)] {
        let geometry = Geometry::new(WIDTH as u32, blocks).unwrap();
        let plan = Reservation::checked(geometry, [demand; 3]).unwrap();
        let mut arena = held();
        let addresses = plan.admit(&mut arena).unwrap();
        // A compact shallow table has a 512-byte rather than 1024-byte charge.
        assert_eq!(arena.usage().live_bytes, expected - 512);
        plan.retire(&mut arena, &addresses);
        assert_eq!(arena.usage().live_bytes, 32_768);
    }
}

#[test]
fn physical_reservation_checks_layout_failure_and_releases_partial_prefixes() {
    let phases = fixture_demands();
    for invalid in [
        Demand {
            nodes: usize::MAX,
            ..phases[0]
        },
        Demand {
            jobs: usize::MAX,
            ..phases[0]
        },
        Demand {
            claims: usize::MAX,
            ..phases[0]
        },
    ] {
        assert!(Reservation::checked(geometry(), [invalid; 3]).is_none());
    }
    let mut arena = held();
    // One additional bitmap word crosses a buddy boundary in all four banks.
    let wider = Geometry::new(WIDTH as u32, geometry().block_count() + 1).unwrap();
    let denied = Reservation::checked(wider, phases).unwrap();
    assert!(denied.admit(&mut arena).is_err());
    assert_eq!(
        (arena.usage().live_bytes, arena.usage().allocations),
        (32_768, 2)
    );
    // No rejected allocation leaks or silently substitutes a smaller bank.
    let full = Reservation::checked(geometry(), phases).unwrap();
    let admitted = full.admit(&mut arena).unwrap();
    full.retire(&mut arena, &admitted);
}

#[test]
fn physical_reservation_rejects_fragmented_arena_even_with_nominal_free_space() {
    let mut arena = Heap::new(BASE).unwrap();
    let page = Allocation::from_size_align(4096, 4096).unwrap();
    let pages = core::array::from_fn::<_, 64, _>(|_| arena.allocate(page).unwrap());
    for (i, &address) in pages.iter().enumerate() {
        if !i.is_multiple_of(8) {
            assert!(arena.release(address, page));
        }
    }
    let before = arena.usage();
    assert_eq!(before.live_bytes, 32_768);
    let full = Reservation::checked(geometry(), fixture_demands()).unwrap();
    // No order-15 block is available even though total free bytes are ample.
    assert_eq!(full.admit(&mut arena), Err(2));
    assert_eq!(arena.usage(), before);
    for &address in pages.iter().step_by(8) {
        assert!(arena.release(address, page));
    }
    assert_eq!(
        (arena.usage().live_bytes, arena.usage().allocations),
        (0, 0)
    );
    let whole = Allocation::from_size_align(Heap::CAPACITY, 16).unwrap();
    assert_eq!(arena.allocate(whole), Some(BASE));
}

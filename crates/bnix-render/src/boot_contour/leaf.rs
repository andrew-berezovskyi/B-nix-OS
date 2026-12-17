//! Arc-length lookup for the approved 88 by 128 Silver Birch viewBox.

use super::{CONTOUR_UNITS, Contour};

/// Coordinate units per SVG viewBox unit.
pub const LEAF_UNITS: u32 = 1_000_000;
pub const LEAF_WIDTH: u32 = 88 * LEAF_UNITS;
pub const LEAF_HEIGHT: u32 = 128 * LEAF_UNITS;

const NODES: &[[u8; 12]] = include_bytes!("leaf_path.bin").as_chunks::<12>().0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Point {
    /// Offset from the approved viewBox's left edge, in micro-units.
    pub x: u32,
    /// Offset from the approved viewBox's top edge, in micro-units.
    pub y: u32,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Span {
    pub start: Point,
    pub end: Point,
}

#[derive(Clone, Copy)]
struct Node {
    distance: u32,
    point: Point,
}

impl Node {
    fn decode(&[a, b, c, d, e, f, g, h, i, j, k, l]: &[u8; 12]) -> Self {
        Self {
            distance: u32::from_le_bytes([a, b, c, d]),
            point: Point {
                x: u32::from_le_bytes([e, f, g, h]),
                y: u32::from_le_bytes([i, j, k, l]),
            },
        }
    }
}

impl Contour {
    /// Clip the approved leaf's flattened strokes to the current arc windows.
    /// Wrapped intervals stay in travel order without adding a bridge.
    /// Scale these coordinates uniformly with the exact approved SVG or
    /// alpha artwork. The caller owns viewport clipping and stroke painting.
    pub fn leaf_spans(&self) -> impl Iterator<Item = Span> + '_ {
        let total = u64::from(Node::decode(NODES.last().expect("generated leaf path")).distance);
        self.segments().iter().flat_map(move |range| {
            let start = u64::from(range.start) * total;
            let end = u64::from(range.end) * total;
            NODES.windows(2).filter_map(move |nodes| {
                let a = Node::decode(&nodes[0]);
                let b = Node::decode(&nodes[1]);
                let edge_start = u64::from(a.distance) * u64::from(CONTOUR_UNITS);
                let edge_end = u64::from(b.distance) * u64::from(CONTOUR_UNITS);
                let left = edge_start.max(start);
                let right = edge_end.min(end);
                (left < right).then(|| Span {
                    start: interpolate(a.point, b.point, left - edge_start, edge_end - edge_start),
                    end: interpolate(a.point, b.point, right - edge_start, edge_end - edge_start),
                })
            })
        })
    }
}

fn interpolate(start: Point, end: Point, numerator: u64, denominator: u64) -> Point {
    let axis = |a: u32, b: u32| {
        let delta = i128::from(b) - i128::from(a);
        (i128::from(a) + delta * i128::from(numerator) / i128::from(denominator)) as u32
    };
    Point {
        x: axis(start.x, end.x),
        y: axis(start.y, end.y),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::boot_contour::{BootContour, Motion, SWEEP_PERIOD_MS};

    #[test]
    fn generated_nodes_close_the_original_path_and_keep_the_vein_notch() {
        let first = Node::decode(&NODES[0]);
        let last = Node::decode(NODES.last().unwrap());
        assert_eq!(include_bytes!("leaf_path.bin").len() % 12, 0);
        assert!((100..=1024).contains(&NODES.len()));
        assert_eq!(first.distance, 0);
        assert_eq!(
            first.point,
            Point {
                x: 66_096_000,
                y: 4_500_000
            }
        );
        assert_eq!(first.point, last.point);
        assert!((290_000_000..600_000_000).contains(&last.distance));
        for nodes in NODES.windows(2) {
            let a = Node::decode(&nodes[0]);
            let b = Node::decode(&nodes[1]);
            assert!(a.distance < b.distance);
            assert_ne!(a.point, b.point);
            assert!(a.point.x <= LEAF_WIDTH && a.point.y <= LEAF_HEIGHT);
        }
        let exact_anchors = [
            Point {
                x: 1_691_000,
                y: 66_668_000,
            }, // left serration
            Point {
                x: 64_580_000,
                y: 23_640_000,
            }, // vein turn
            Point {
                x: 21_701_000,
                y: 126_230_000,
            }, // stem
            Point {
                x: 83_254_000,
                y: 46_000_000,
            }, // right serration
        ];
        for anchor in exact_anchors {
            assert!(NODES.iter().any(|node| Node::decode(node).point == anchor));
        }
    }

    #[test]
    fn short_intervals_clip_inside_chords_and_adjacent_intervals_share_boundaries() {
        let total = Node::decode(NODES.last().unwrap()).distance;
        let first = Node::decode(&NODES[0]);
        let second = Node::decode(&NODES[1]);
        assert!(u64::from(total) < u64::from(second.distance) * u64::from(CONTOUR_UNITS));
        let first_interval = Contour::prefix(1).leaf_spans().next().unwrap();
        assert_eq!(first_interval.start, first.point);
        assert_ne!(first_interval.end, first.point);
        assert_ne!(first_interval.end, second.point);

        let mut contour = Contour::default();
        contour.push(super::super::Segment { start: 1, end: 25 });
        assert_eq!(
            contour.leaf_spans().next().unwrap().start,
            first_interval.end
        );
        assert!(Contour::default().leaf_spans().next().is_none());
    }

    #[test]
    fn measured_completion_and_wrapped_sweep_follow_the_same_seam() {
        let seam = Node::decode(&NODES[0]).point;
        let mut boot = BootContour::new(0, Motion::Full);
        let frame = boot.sample(SWEEP_PERIOD_MS - 60).unwrap();
        assert_eq!(frame.contour.segments().len(), 2);
        let mut last = None;
        let mut reached_seam = false;
        for span in frame.contour.leaf_spans() {
            if let Some(point) = last {
                assert_eq!(span.start, point);
            }
            reached_seam |= span.end == seam;
            last = Some(span.end);
        }
        assert!(reached_seam);
        boot.measure(1, 1, SWEEP_PERIOD_MS).unwrap();
        let measured = boot.sample(SWEEP_PERIOD_MS).unwrap();
        assert_eq!(measured.contour.leaf_spans().count(), NODES.len() - 1);
        assert_eq!(measured.contour.leaf_spans().last().unwrap().end, seam);
        assert!(!measured.can_reveal());
    }
}

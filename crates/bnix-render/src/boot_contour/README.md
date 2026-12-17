# Approved boot contour data

The source is [the approved Silver Birch master](../../../../branding/logos/birch-leaf.svg). The generator checks its Git LF-normalized SHA-256 before accepting a single closed path in the original 88 by 128 viewBox. It retains the authored path order, seam, serrations, stem and the notch that forms the transparent central vein. The approved fill and existing transparent artwork are used separately by the presenter.

Run these from the repository root.

```bash
python3 crates/bnix-render/src/boot_contour/generate_leaf.py
python3 crates/bnix-render/src/boot_contour/generate_leaf.py --check
```

The generator subdivides the original cubic Bézier segments with integer De Casteljau steps. A chord is accepted when both control points are within 0.020 viewBox units of its finite segment, subject to rounding in micro-units. Path command endpoints are retained. Consecutive nodes store cumulative chord length, x and y as little-endian u32 micro-units. Coordinates use the original viewBox origin and preserve the aspect ratio. The current table contains 376 nodes and occupies 4,512 bytes.

`Contour::leaf_spans` intersects the normalized timeline ranges with these edges and interpolates the clipped endpoints in viewBox-local coordinates. A presenter scales coordinates uniformly with the approved underlying mark and clips stroke pixels to its destination. The API supplies no boot measurements, time source or readiness signal. Actual boot presentation, hardware output and QEMU acceptance are separate.

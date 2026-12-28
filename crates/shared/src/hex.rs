use crate::types::HexCoord;

/// All axial hex coordinates at hex distance <= radius, ordered by ring then angle.
pub fn hexes_in_radius(radius: i32) -> Vec<HexCoord> {
    let mut coords = Vec::new();
    for q in -radius..=radius {
        let r1 = (-radius - q).max(-radius);
        let r2 = (radius - q).min(radius);
        for r in r1..=r2 {
            coords.push(HexCoord::new(q, r));
        }
    }
    coords.sort_by_key(|c| (c.distance(HexCoord::new(0, 0)), angle_key(*c)));
    coords
}

pub fn ring_coords(radius: i32) -> Vec<HexCoord> {
    hexes_in_radius(radius)
        .into_iter()
        .filter(|c| c.distance(HexCoord::new(0, 0)) == radius)
        .collect()
}

fn angle_key(c: HexCoord) -> i64 {
    // atan2(y, x) with pointy-top axial layout, scaled to integer for sorting.
    let x = c.q as f64 + c.r as f64 * 0.5;
    let y = 0.866_025_403_784_438_6 * c.r as f64;
    (y.atan2(x) * 1_000_000.0) as i64
}

/// Pick `count` symmetric positions on the outer ring, spaced as evenly as possible.
pub fn symmetric_start_coords(radius: i32, count: usize) -> Vec<HexCoord> {
    let ring = ring_coords(radius);
    if ring.is_empty() || count == 0 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let idx = (i * ring.len()) / count;
        out.push(ring[idx]);
    }
    out
}

/// Pointy-top hex center in world XZ units.
pub fn hex_to_world(c: HexCoord, size: f32) -> (f32, f32) {
    let x = size * 1.5 * c.q as f32;
    let z = size * 1.732_050_8 * (c.r as f32 + c.q as f32 * 0.5);
    (x, z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radius_3_has_37_hexes() {
        assert_eq!(hexes_in_radius(3).len(), 37);
        assert_eq!(ring_coords(3).len(), 18);
    }

    #[test]
    fn symmetric_starts_are_on_outer_ring() {
        let starts = symmetric_start_coords(3, 4);
        assert_eq!(starts.len(), 4);
        for s in &starts {
            assert_eq!(s.distance(HexCoord::new(0, 0)), 3);
        }
        assert_eq!(starts.iter().collect::<std::collections::HashSet<_>>().len(), 4);
    }
}

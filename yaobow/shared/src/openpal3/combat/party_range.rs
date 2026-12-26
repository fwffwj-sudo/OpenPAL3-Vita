//! 0x50a700 and gbVec3D::Length (gbengine 0x10024fe0).
use anyhow::{Result, bail};

// Exact square of a finite f32. Even the smallest nonzero square is a normal
// f64, whose 53-bit significand covers all 48 bits of the product. Keep the
// biased exponent and shift the significand to x87's 64-bit precision.
fn square(value: f32) -> (u32, u64) {
    if value == 0. {
        return (0, 0);
    }
    let bits = (f64::from(value) * f64::from(value)).to_bits();
    ((bits >> 52) as u32, (bits << 11) | (1 << 63))
}

// Add two nonnegative values, rounding only once, to nearest even. A gap
// larger than 64 puts the entire smaller term below half an ulp.
fn add(a: (u32, u64), b: (u32, u64)) -> (u32, u64) {
    let (high, low) = if a >= b { (a, b) } else { (b, a) };
    let gap = high.0 - low.0;
    if gap > 64 || low.1 == 0 {
        return high;
    }
    let sum = (u128::from(high.1) << gap) + u128::from(low.1);
    let shift = 64 - sum.leading_zeros();
    if shift == 0 {
        return (low.0, sum as u64);
    }
    let head = sum >> shift;
    let tail = sum - (head << shift);
    let half = 1u128 << (shift - 1);
    let carry = tail > half || (tail == half && head & 1 != 0);
    let rounded = head + u128::from(carry);
    if rounded > u128::from(u64::MAX) {
        (low.0 + shift + 1, 1 << 63)
    } else {
        (low.0 + shift, rounded as u64)
    }
}

pub(in crate::openpal3::combat) fn at_rest(position: [f32; 3], rest: [f32; 3]) -> Result<bool> {
    // The three subtractions each pass through an f32 stack slot. The
    // subsequent products, additions and square root stay in x87 registers.
    let delta: [f32; 3] = std::array::from_fn(|i| position[i] - rest[i]);
    if !delta.into_iter().all(f32::is_finite) {
        bail!("Invalid battle actor position");
    }
    let [x, y, z] = delta.map(square);
    // The first representable value above 169 is 169 + 2^-56. Its square
    // root exceeds 13 + 2^-61, the midpoint to the next representable value
    // above 13. The inclusive comparison can therefore omit fsqrt.
    Ok(add(add(x, y), z) <= square(13.))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_radius_includes_exact_boundary_but_keeps_x87_tangent_bits() {
        assert!(at_rest([-3., 12., 0.], [2., 0., 0.]).unwrap());
        assert!(!at_rest([13., 2f32.powi(-28), 0.], [0.; 3]).unwrap());
        assert!(at_rest([13., 2f32.powi(-29), 0.], [0.; 3]).unwrap());
        // Each tiny square is 25/64 ulp at 169. Accumulating them first
        // makes a difference. The native order is (x*x + y*y) + z*z.
        let v = 5. * 2f32.powi(-31);
        assert!(at_rest([13., v, v], [0.; 3]).unwrap());
        assert!(!at_rest([v, v, 13.], [0.; 3]).unwrap());
        assert!(at_rest([f32::from_bits(1); 3], [0.; 3]).unwrap());
        assert!(!at_rest([f32::MAX; 3], [0.; 3]).unwrap());
        assert!(at_rest([f32::NAN; 3], [0.; 3]).is_err());
        assert!(at_rest([f32::MAX; 3], [-f32::MAX; 3]).is_err());
    }
}

//! Conversions between MMD's bone panel angles and quaternions.
//!
//! The panel shows degrees with `R = Ry(-y) * Rx(x) * Rz(-z)`.

type Quaternion = [f32; 4];

pub(crate) fn from_degrees([x, y, z]: [f32; 3]) -> Quaternion {
    let half = |degrees: f32| (degrees.to_radians() / 2.0).sin_cos();
    let ((sx, cx), (sy, cy), (sz, cz)) = (half(x), half(-y), half(-z));
    [
        cy * sx * cz + sy * cx * sz,
        sy * cx * cz - cy * sx * sz,
        cy * cx * sz - sy * sx * cz,
        cy * cx * cz + sy * sx * sz,
    ]
}

pub(crate) fn to_degrees([x, y, z, w]: Quaternion) -> [f32; 3] {
    let sine = (2.0 * (x * w - y * z)).clamp(-1.0, 1.0);
    let (yaw, roll) = if sine.abs() < 0.999_999 {
        (
            (2.0 * (x * z + y * w)).atan2(1.0 - 2.0 * (x * x + y * y)),
            (2.0 * (x * y + z * w)).atan2(1.0 - 2.0 * (x * x + z * z)),
        )
    } else {
        // Looking straight up or down, yaw and roll turn about the same axis.
        ((2.0 * (y * w - x * z)).atan2(1.0 - 2.0 * (y * y + z * z)), 0.0)
    };
    [sine.asin(), -yaw, -roll].map(f32::to_degrees)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn degrees_survive_a_round_trip() {
        for angles in [[10.0, 20.0, 30.0], [-80.0, 170.0, -100.0], [0.0; 3], [89.0, -5.0, 60.0]] {
            let result = to_degrees(from_degrees(angles));
            for (result, angle) in result.iter().zip(angles) {
                assert!((result - angle).abs() < 0.01, "{angles:?} became {result:?}");
            }
        }
    }

    #[test]
    fn gimbal_lock_keeps_the_rotation() {
        let original = from_degrees([90.0, 40.0, 10.0]);
        let result = from_degrees(to_degrees(original));
        let dot: f32 = original.iter().zip(result).map(|(a, b)| a * b).sum();
        assert!(dot.abs() > 0.9999, "{original:?} became {result:?}");
    }
}

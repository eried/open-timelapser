//! Where the sun and the moon stand, from a time and a place. Good to a fraction of a degree,
//! which is plenty for a line of text.

/// Days since noon on 1 January 2000, from milliseconds since 1970 (UTC).
fn days(utc_ms: i64) -> f64 {
    utc_ms as f64 / 86_400_000.0 - 10_957.5
}

fn sin(d: f64) -> f64 {
    d.to_radians().sin()
}
fn cos(d: f64) -> f64 {
    d.to_radians().cos()
}

/// Height above the horizon of a point given by its longitude and latitude along the ecliptic.
fn height(n: f64, long: f64, lat: f64, spot: [f32; 2]) -> f64 {
    let tilt = 23.439 - 0.000_000_4 * n;
    let up = (sin(lat) * cos(tilt) + cos(lat) * sin(tilt) * sin(long)).asin().to_degrees();
    let right = (sin(long) * cos(tilt) - lat.to_radians().tan() * sin(tilt)).atan2(cos(long)).to_degrees();
    let turned = (18.697_374_558 + 24.065_709_824_419_08 * n) * 15.0 + spot[1] as f64 - right;
    let at = spot[0] as f64;
    (sin(at) * sin(up) + cos(at) * cos(up) * cos(turned)).asin().to_degrees()
}

fn sun_long(n: f64) -> f64 {
    let g = 357.528 + 0.985_600_3 * n;
    280.460 + 0.985_647_4 * n + 1.915 * sin(g) + 0.020 * sin(2.0 * g)
}

/// Degrees of the sun above the horizon at `spot` (latitude and longitude, north and east up).
pub fn sun(utc_ms: i64, spot: [f32; 2]) -> f32 {
    let n = days(utc_ms);
    height(n, sun_long(n), 0.0, spot) as f32
}

/// Degrees of the moon above the horizon, and how much of it is lit, 0 to 1.
pub fn moon(utc_ms: i64, spot: [f32; 2]) -> (f32, f32) {
    let n = days(utc_ms);
    let t = n / 36_525.0;
    let long = 218.32 + 481_267.881 * t + 6.29 * sin(135.0 + 477_198.87 * t) - 1.27 * sin(259.3 - 413_335.36 * t) + 0.66 * sin(235.7 + 890_534.22 * t) + 0.21 * sin(269.9 + 954_397.74 * t)
        - 0.19 * sin(357.5 + 35_999.05 * t)
        - 0.11 * sin(186.5 + 966_404.03 * t);
    let lat = 5.13 * sin(93.3 + 483_202.02 * t) + 0.28 * sin(228.2 + 960_400.89 * t) - 0.28 * sin(318.3 + 6_003.15 * t) - 0.17 * sin(217.6 - 407_332.21 * t);
    let h = height(n, long, lat, spot);
    // The moon is near enough that it matters where on Earth one stands.
    let near = 0.9508 + 0.0518 * cos(134.9 + 477_198.85 * t);
    let apart = (cos(lat) * cos(long - sun_long(n))).clamp(-1.0, 1.0);
    ((h - near * cos(h)) as f32, ((1.0 - apart) / 2.0) as f32)
}

/// What the light is like with the sun this high.
pub fn light(sun: f32) -> &'static str {
    match sun {
        s if s > -0.833 => "Day",
        s if s > -6.0 => "Civil twilight",
        s if s > -12.0 => "Nautical twilight",
        s if s > -18.0 => "Astronomical twilight",
        _ => "Night",
    }
}

/// When the sun next comes up or goes down, within a day and a half: the time, and whether it rises.
pub fn next_turn(utc_ms: i64, spot: [f32; 2]) -> Option<(i64, bool)> {
    let up = |t: i64| sun(t, spot) > -0.833;
    let step = 10 * 60_000;
    let now = up(utc_ms);
    let hit = (1..=36 * 6).map(|k| utc_ms + k * step).find(|t| up(*t) != now)?;
    let (mut a, mut b) = (hit - step, hit);
    while b - a > 20_000 {
        let m = (a + b) / 2;
        if up(m) == now { a = m } else { b = m }
    }
    Some((b, !now))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(y: i64, mo: i64, d: i64, h: i64, m: i64) -> i64 {
        (crate::catalog::days_from_civil(y, mo, d) * 1440 + h * 60 + m) * 60_000
    }

    #[test]
    fn the_sun_stands_where_it_should() {
        // Midsummer noon at Greenwich: 90 - 51.48 + 23.44.
        assert!((sun(at(2024, 6, 20, 12, 2), [51.48, 0.0]) - 61.96).abs() < 0.1);
        // On the equator at the equinox it goes through straight up.
        assert!(sun(at(2024, 3, 20, 12, 7), [0.0, 0.0]) > 89.5);
        // The midnight sun and the polar night, both north of the Arctic Circle.
        assert!(sun(at(2024, 6, 20, 23, 0), [70.0, 20.0]) > 2.0);
        assert!(sun(at(2024, 12, 21, 11, 0), [70.0, 20.0]) < -2.0);
        assert_eq!((light(5.0), light(-3.0), light(-20.0)), ("Day", "Civil twilight", "Night"));
    }

    #[test]
    fn sunset_comes_when_the_almanac_says() {
        // Greenwich, 20 March 2024: down at 18:14, up on the 21st at 6:01, within a few minutes.
        let (t, rises) = next_turn(at(2024, 3, 20, 15, 0), [51.48, 0.0]).unwrap();
        assert!(!rises && (t - at(2024, 3, 20, 18, 14)).abs() < 3 * 60_000, "{}", (t - at(2024, 3, 20, 18, 14)) / 60_000);
        let (t, rises) = next_turn(t + 60_000, [51.48, 0.0]).unwrap();
        assert!(rises && (t - at(2024, 3, 21, 6, 1)).abs() < 3 * 60_000);
        // It stays up all night there.
        assert_eq!(next_turn(at(2024, 6, 20, 12, 0), [75.0, 20.0]), None);
    }

    #[test]
    fn the_moon_is_full_when_it_was() {
        // Full on 23 April 2024 at 23:49, new on 8 April 2024 at 18:21 (an eclipse).
        assert!(moon(at(2024, 4, 23, 23, 49), [0.0, 0.0]).1 > 0.99);
        assert!(moon(at(2024, 4, 8, 18, 21), [0.0, 0.0]).1 < 0.005);
        // During that eclipse, at its middle in Mexico, both stood in the same place.
        let spot = [25.3, -104.1];
        let t = at(2024, 4, 8, 18, 17);
        assert!((moon(t, spot).0 - sun(t, spot)).abs() < 0.6, "{} {}", moon(t, spot).0, sun(t, spot));
    }
}

//! Positions written as text in recording metadata.

/// "lat lon", "lat,lon" or "lat, lon" as decimal degrees, in range; anything
/// after the two numbers is ignored. Exactly 0, 0 counts as no position:
/// detectors write it when they have no GPS fix.
pub fn parse_lat_lon(value: &str) -> Option<(f64, f64)> {
    let s = value.trim();
    let parts: Vec<&str> = if s.contains(',') {
        s.split(',').collect()
    } else {
        s.split_whitespace().collect()
    };
    if parts.len() < 2 {
        return None;
    }
    let lat: f64 = parts[0].trim().parse().ok()?;
    let lon: f64 = parts[1].trim().parse().ok()?;
    let no_fix = lat == 0.0 && lon == 0.0;
    ((-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) && !no_fix)
        .then_some((lat, lon))
}

/// True for a GUANO key that holds a "lat lon" position: the standard
/// `Loc Position`, or a vendor's key whose last part ends in "Loc Position",
/// such as the Anabat Scout's `Anabat|Last Known Loc Position` (its last GPS
/// fix). Letter case and spaces round the parts are ignored.
pub fn is_guano_position_key(key: &str) -> bool {
    let last = key.rsplit('|').next().unwrap_or("").trim();
    last.to_ascii_lowercase().ends_with("loc position")
}

/// A position read from a file's GUANO fields, and the key or keys it came
/// from as written in the file.
#[derive(Clone, Debug, PartialEq)]
pub struct GuanoPosition {
    pub lat: f64,
    pub lon: f64,
    /// "Loc Position", "Loc|Lat, Loc|Lon" or the vendor's key, such as
    /// "Anabat|Last Known Loc Position".
    pub key: String,
}

/// The position in a file's GUANO fields. The first that parses wins:
/// 1. the standard `Loc Position`;
/// 2. `Loc|Lat` with `Loc|Lon`;
/// 3. a vendor's position key ([`is_guano_position_key`]), in file order.
pub fn guano_position(fields: &[(String, String)]) -> Option<GuanoPosition> {
    let find = |key: &str| {
        fields
            .iter()
            .find(|(k, _)| k.trim().eq_ignore_ascii_case(key))
    };
    let found = |(lat, lon): (f64, f64), key: &str| GuanoPosition {
        lat,
        lon,
        key: key.to_string(),
    };
    if let Some((k, v)) = find("Loc Position") {
        if let Some(p) = parse_lat_lon(v) {
            return Some(found(p, k));
        }
    }
    if let (Some((klat, lat)), Some((klon, lon))) = (find("Loc|Lat"), find("Loc|Lon")) {
        if let Some(p) = parse_lat_lon(&format!("{} {}", lat.trim(), lon.trim())) {
            return Some(found(p, &format!("{klat}, {klon}")));
        }
    }
    fields
        .iter()
        .filter(|(k, _)| is_guano_position_key(k))
        .find_map(|(k, v)| parse_lat_lon(v).map(|p| found(p, k)))
}

#[cfg(test)]
mod tests {
    use super::{guano_position, is_guano_position_key, parse_lat_lon, GuanoPosition};

    fn fields(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn at(lat: f64, lon: f64, key: &str) -> Option<GuanoPosition> {
        Some(GuanoPosition {
            lat,
            lon,
            key: key.to_string(),
        })
    }

    /// The GUANO block of an Anabat Scout recording (GBIF occurrence
    /// 4046029173), as the recorder wrote it.
    #[test]
    fn anabat_scout_last_known_position() {
        let f = fields(&[
            ("GUANO|Version", "1.0"),
            ("Make", "Titley Scientific"),
            ("Model", "Scout"),
            ("Serial", "549060"),
            ("Timestamp", "2022-09-17T22:59:30.375000+03:00"),
            ("Anabat|Last Known Loc Position", "59.007432 27.243728"),
            ("Anabat|Last Known Loc Elevation", "39.1"),
            ("Firmware Version", "0.4"),
        ]);
        assert_eq!(
            guano_position(&f),
            at(59.007432, 27.243728, "Anabat|Last Known Loc Position")
        );
    }

    #[test]
    fn standard_key_comes_first() {
        let f = fields(&[
            ("Anabat|Last Known Loc Position", "59.0 27.2"),
            ("Loc|Lat", "1.5"),
            ("Loc|Lon", "2.5"),
            ("Loc Position", "-37.8 144.9"),
        ]);
        assert_eq!(guano_position(&f), at(-37.8, 144.9, "Loc Position"));
        // Without it, Loc|Lat and Loc|Lon come before a vendor's key.
        assert_eq!(guano_position(&f[..3]), at(1.5, 2.5, "Loc|Lat, Loc|Lon"));
        assert_eq!(
            guano_position(&f[..1]),
            at(59.0, 27.2, "Anabat|Last Known Loc Position")
        );
    }

    #[test]
    fn no_fix_and_unreadable_values_fall_through() {
        // 0 0 is what a recorder writes with no GPS fix.
        let f = fields(&[
            ("Loc Position", "0 0"),
            ("Loc|Lat", "north"),
            ("Loc|Lon", "2.5"),
            ("Anabat|Last Known Loc Position", "59.007432 27.243728"),
        ]);
        assert_eq!(
            guano_position(&f),
            at(59.007432, 27.243728, "Anabat|Last Known Loc Position")
        );
        assert_eq!(guano_position(&f[..3]), None);
        assert_eq!(guano_position(&[]), None);
    }

    #[test]
    fn position_keys() {
        assert!(is_guano_position_key("Loc Position"));
        assert!(is_guano_position_key("loc position"));
        assert!(is_guano_position_key("Anabat|Last Known Loc Position"));
        assert!(is_guano_position_key("Vendor|Sub| Loc Position "));
        assert!(!is_guano_position_key("Anabat|Last Known Loc Elevation"));
        assert!(!is_guano_position_key("Loc|Lat"));
        assert!(!is_guano_position_key("Loc Position Accuracy"));
        assert!(!is_guano_position_key("Loc Position|Note"));
    }

    #[test]
    fn decimal_pairs() {
        assert_eq!(parse_lat_lon("52.5 13.4"), Some((52.5, 13.4)));
        assert_eq!(parse_lat_lon("-33.9, 151.2"), Some((-33.9, 151.2)));
        assert_eq!(parse_lat_lon("-33.9,151.2,950"), Some((-33.9, 151.2)));
        assert_eq!(parse_lat_lon("95 13"), None);
        assert_eq!(parse_lat_lon("13 181"), None);
        assert_eq!(parse_lat_lon("0 0"), None);
        assert_eq!(parse_lat_lon("0.0, 0.0"), None);
        assert_eq!(parse_lat_lon("0, 13.4"), Some((0.0, 13.4)));
        assert_eq!(parse_lat_lon("north"), None);
        assert_eq!(parse_lat_lon("NaN, 13.4"), None);
    }
}

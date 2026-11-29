//! ISO 3166-1 alpha-2 codes for the country outlines in [`super::countries`],
//! which hold only English names. The Find recordings search filters by these
//! codes (`country=`).
//!
//! The table was made by matching each outline's Natural Earth name against
//! the browser's English names for every two-letter code
//! (`Intl.DisplayNames`), then checking the 30 that did not match by hand.
//! Display names are British English, as `Intl.DisplayNames("en-GB")` gives
//! them, with "and" for "&".
//!
//! Natural Earth draws some territories inside another country's outline
//! (French Guiana in France, Svalbard in Norway, Bonaire in the Netherlands);
//! [`territory`] gives those their own codes from rough boxes.

use super::countries::country_names_at;

/// A country at a position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CountryAt {
    /// ISO 3166-1 alpha-2, or None where ISO has no code (Siachen Glacier).
    pub code: Option<&'static str>,
    /// English name, for showing to the user.
    pub name: &'static str,
}

/// (Natural Earth NAME, ISO alpha-2, English name), one row per outline.
/// Somaliland and Northern Cyprus have the codes ISO gives them (SO, CY);
/// Ashmore and Cartier Islands are AU, as in ISO.
const TABLE: &[(&str, Option<&str>, &str)] = &[
    ("Afghanistan", Some("AF"), "Afghanistan"),
    ("Åland", Some("AX"), "Åland Islands"),
    ("Albania", Some("AL"), "Albania"),
    ("Algeria", Some("DZ"), "Algeria"),
    ("American Samoa", Some("AS"), "American Samoa"),
    ("Andorra", Some("AD"), "Andorra"),
    ("Angola", Some("AO"), "Angola"),
    ("Anguilla", Some("AI"), "Anguilla"),
    ("Antarctica", Some("AQ"), "Antarctica"),
    ("Antigua and Barb.", Some("AG"), "Antigua and Barbuda"),
    ("Argentina", Some("AR"), "Argentina"),
    ("Armenia", Some("AM"), "Armenia"),
    ("Aruba", Some("AW"), "Aruba"),
    (
        "Ashmore and Cartier Is.",
        Some("AU"),
        "Ashmore and Cartier Islands",
    ),
    ("Australia", Some("AU"), "Australia"),
    ("Austria", Some("AT"), "Austria"),
    ("Azerbaijan", Some("AZ"), "Azerbaijan"),
    ("Bahamas", Some("BS"), "Bahamas"),
    ("Bahrain", Some("BH"), "Bahrain"),
    ("Bangladesh", Some("BD"), "Bangladesh"),
    ("Barbados", Some("BB"), "Barbados"),
    ("Belarus", Some("BY"), "Belarus"),
    ("Belgium", Some("BE"), "Belgium"),
    ("Belize", Some("BZ"), "Belize"),
    ("Benin", Some("BJ"), "Benin"),
    ("Bermuda", Some("BM"), "Bermuda"),
    ("Bhutan", Some("BT"), "Bhutan"),
    ("Bolivia", Some("BO"), "Bolivia"),
    ("Bosnia and Herz.", Some("BA"), "Bosnia and Herzegovina"),
    ("Botswana", Some("BW"), "Botswana"),
    (
        "Br. Indian Ocean Ter.",
        Some("IO"),
        "British Indian Ocean Territory",
    ),
    ("Brazil", Some("BR"), "Brazil"),
    ("British Virgin Is.", Some("VG"), "British Virgin Islands"),
    ("Brunei", Some("BN"), "Brunei"),
    ("Bulgaria", Some("BG"), "Bulgaria"),
    ("Burkina Faso", Some("BF"), "Burkina Faso"),
    ("Burundi", Some("BI"), "Burundi"),
    ("Cabo Verde", Some("CV"), "Cape Verde"),
    ("Cambodia", Some("KH"), "Cambodia"),
    ("Cameroon", Some("CM"), "Cameroon"),
    ("Canada", Some("CA"), "Canada"),
    ("Cayman Is.", Some("KY"), "Cayman Islands"),
    (
        "Central African Rep.",
        Some("CF"),
        "Central African Republic",
    ),
    ("Chad", Some("TD"), "Chad"),
    ("Chile", Some("CL"), "Chile"),
    ("China", Some("CN"), "China"),
    ("Colombia", Some("CO"), "Colombia"),
    ("Comoros", Some("KM"), "Comoros"),
    ("Congo", Some("CG"), "Republic of the Congo"),
    ("Cook Is.", Some("CK"), "Cook Islands"),
    ("Costa Rica", Some("CR"), "Costa Rica"),
    ("Côte d'Ivoire", Some("CI"), "Côte d’Ivoire"),
    ("Croatia", Some("HR"), "Croatia"),
    ("Cuba", Some("CU"), "Cuba"),
    ("Curaçao", Some("CW"), "Curaçao"),
    ("Cyprus", Some("CY"), "Cyprus"),
    ("Czechia", Some("CZ"), "Czechia"),
    (
        "Dem. Rep. Congo",
        Some("CD"),
        "Democratic Republic of the Congo",
    ),
    ("Denmark", Some("DK"), "Denmark"),
    ("Djibouti", Some("DJ"), "Djibouti"),
    ("Dominica", Some("DM"), "Dominica"),
    ("Dominican Rep.", Some("DO"), "Dominican Republic"),
    ("Ecuador", Some("EC"), "Ecuador"),
    ("Egypt", Some("EG"), "Egypt"),
    ("El Salvador", Some("SV"), "El Salvador"),
    ("Eq. Guinea", Some("GQ"), "Equatorial Guinea"),
    ("Eritrea", Some("ER"), "Eritrea"),
    ("Estonia", Some("EE"), "Estonia"),
    ("eSwatini", Some("SZ"), "Eswatini"),
    ("Ethiopia", Some("ET"), "Ethiopia"),
    ("Faeroe Is.", Some("FO"), "Faroe Islands"),
    ("Falkland Is.", Some("FK"), "Falkland Islands"),
    ("Fiji", Some("FJ"), "Fiji"),
    ("Finland", Some("FI"), "Finland"),
    ("Fr. Polynesia", Some("PF"), "French Polynesia"),
    (
        "Fr. S. Antarctic Lands",
        Some("TF"),
        "French Southern Territories",
    ),
    ("France", Some("FR"), "France"),
    ("Gabon", Some("GA"), "Gabon"),
    ("Gambia", Some("GM"), "Gambia"),
    ("Georgia", Some("GE"), "Georgia"),
    ("Germany", Some("DE"), "Germany"),
    ("Ghana", Some("GH"), "Ghana"),
    ("Greece", Some("GR"), "Greece"),
    ("Greenland", Some("GL"), "Greenland"),
    ("Grenada", Some("GD"), "Grenada"),
    ("Guam", Some("GU"), "Guam"),
    ("Guatemala", Some("GT"), "Guatemala"),
    ("Guernsey", Some("GG"), "Guernsey"),
    ("Guinea", Some("GN"), "Guinea"),
    ("Guinea-Bissau", Some("GW"), "Guinea-Bissau"),
    ("Guyana", Some("GY"), "Guyana"),
    ("Haiti", Some("HT"), "Haiti"),
    (
        "Heard I. and McDonald Is.",
        Some("HM"),
        "Heard and McDonald Islands",
    ),
    ("Honduras", Some("HN"), "Honduras"),
    ("Hong Kong", Some("HK"), "Hong Kong"),
    ("Hungary", Some("HU"), "Hungary"),
    ("Iceland", Some("IS"), "Iceland"),
    ("India", Some("IN"), "India"),
    ("Indian Ocean Ter.", Some("CX"), "Christmas Island"),
    ("Indonesia", Some("ID"), "Indonesia"),
    ("Iran", Some("IR"), "Iran"),
    ("Iraq", Some("IQ"), "Iraq"),
    ("Ireland", Some("IE"), "Ireland"),
    ("Isle of Man", Some("IM"), "Isle of Man"),
    ("Israel", Some("IL"), "Israel"),
    ("Italy", Some("IT"), "Italy"),
    ("Jamaica", Some("JM"), "Jamaica"),
    ("Japan", Some("JP"), "Japan"),
    ("Jersey", Some("JE"), "Jersey"),
    ("Jordan", Some("JO"), "Jordan"),
    ("Kazakhstan", Some("KZ"), "Kazakhstan"),
    ("Kenya", Some("KE"), "Kenya"),
    ("Kiribati", Some("KI"), "Kiribati"),
    ("Kosovo", Some("XK"), "Kosovo"),
    ("Kuwait", Some("KW"), "Kuwait"),
    ("Kyrgyzstan", Some("KG"), "Kyrgyzstan"),
    ("Laos", Some("LA"), "Laos"),
    ("Latvia", Some("LV"), "Latvia"),
    ("Lebanon", Some("LB"), "Lebanon"),
    ("Lesotho", Some("LS"), "Lesotho"),
    ("Liberia", Some("LR"), "Liberia"),
    ("Libya", Some("LY"), "Libya"),
    ("Liechtenstein", Some("LI"), "Liechtenstein"),
    ("Lithuania", Some("LT"), "Lithuania"),
    ("Luxembourg", Some("LU"), "Luxembourg"),
    ("Macao", Some("MO"), "Macao"),
    ("Madagascar", Some("MG"), "Madagascar"),
    ("Malawi", Some("MW"), "Malawi"),
    ("Malaysia", Some("MY"), "Malaysia"),
    ("Maldives", Some("MV"), "Maldives"),
    ("Mali", Some("ML"), "Mali"),
    ("Malta", Some("MT"), "Malta"),
    ("Marshall Is.", Some("MH"), "Marshall Islands"),
    ("Mauritania", Some("MR"), "Mauritania"),
    ("Mauritius", Some("MU"), "Mauritius"),
    ("Mexico", Some("MX"), "Mexico"),
    ("Micronesia", Some("FM"), "Micronesia"),
    ("Moldova", Some("MD"), "Moldova"),
    ("Monaco", Some("MC"), "Monaco"),
    ("Mongolia", Some("MN"), "Mongolia"),
    ("Montenegro", Some("ME"), "Montenegro"),
    ("Montserrat", Some("MS"), "Montserrat"),
    ("Morocco", Some("MA"), "Morocco"),
    ("Mozambique", Some("MZ"), "Mozambique"),
    ("Myanmar", Some("MM"), "Myanmar"),
    ("N. Cyprus", Some("CY"), "Northern Cyprus"),
    ("N. Mariana Is.", Some("MP"), "Northern Mariana Islands"),
    ("Namibia", Some("NA"), "Namibia"),
    ("Nauru", Some("NR"), "Nauru"),
    ("Nepal", Some("NP"), "Nepal"),
    ("Netherlands", Some("NL"), "Netherlands"),
    ("New Caledonia", Some("NC"), "New Caledonia"),
    ("New Zealand", Some("NZ"), "New Zealand"),
    ("Nicaragua", Some("NI"), "Nicaragua"),
    ("Niger", Some("NE"), "Niger"),
    ("Nigeria", Some("NG"), "Nigeria"),
    ("Niue", Some("NU"), "Niue"),
    ("Norfolk Island", Some("NF"), "Norfolk Island"),
    ("North Korea", Some("KP"), "North Korea"),
    ("North Macedonia", Some("MK"), "North Macedonia"),
    ("Norway", Some("NO"), "Norway"),
    ("Oman", Some("OM"), "Oman"),
    ("Pakistan", Some("PK"), "Pakistan"),
    ("Palau", Some("PW"), "Palau"),
    ("Palestine", Some("PS"), "Palestinian Territories"),
    ("Panama", Some("PA"), "Panama"),
    ("Papua New Guinea", Some("PG"), "Papua New Guinea"),
    ("Paraguay", Some("PY"), "Paraguay"),
    ("Peru", Some("PE"), "Peru"),
    ("Philippines", Some("PH"), "Philippines"),
    ("Pitcairn Is.", Some("PN"), "Pitcairn Islands"),
    ("Poland", Some("PL"), "Poland"),
    ("Portugal", Some("PT"), "Portugal"),
    ("Puerto Rico", Some("PR"), "Puerto Rico"),
    ("Qatar", Some("QA"), "Qatar"),
    ("Romania", Some("RO"), "Romania"),
    ("Russia", Some("RU"), "Russia"),
    ("Rwanda", Some("RW"), "Rwanda"),
    (
        "S. Geo. and the Is.",
        Some("GS"),
        "South Georgia and South Sandwich Islands",
    ),
    ("S. Sudan", Some("SS"), "South Sudan"),
    ("Saint Helena", Some("SH"), "St Helena"),
    ("Saint Lucia", Some("LC"), "St Lucia"),
    ("Samoa", Some("WS"), "Samoa"),
    ("San Marino", Some("SM"), "San Marino"),
    ("São Tomé and Principe", Some("ST"), "São Tomé and Príncipe"),
    ("Saudi Arabia", Some("SA"), "Saudi Arabia"),
    ("Senegal", Some("SN"), "Senegal"),
    ("Serbia", Some("RS"), "Serbia"),
    ("Seychelles", Some("SC"), "Seychelles"),
    ("Siachen Glacier", None, "Siachen Glacier"),
    ("Sierra Leone", Some("SL"), "Sierra Leone"),
    ("Singapore", Some("SG"), "Singapore"),
    ("Sint Maarten", Some("SX"), "Sint Maarten"),
    ("Slovakia", Some("SK"), "Slovakia"),
    ("Slovenia", Some("SI"), "Slovenia"),
    ("Solomon Is.", Some("SB"), "Solomon Islands"),
    ("Somalia", Some("SO"), "Somalia"),
    ("Somaliland", Some("SO"), "Somaliland"),
    ("South Africa", Some("ZA"), "South Africa"),
    ("South Korea", Some("KR"), "South Korea"),
    ("Spain", Some("ES"), "Spain"),
    ("Sri Lanka", Some("LK"), "Sri Lanka"),
    ("St-Barthélemy", Some("BL"), "St Barthélemy"),
    ("St-Martin", Some("MF"), "St Martin"),
    ("St. Kitts and Nevis", Some("KN"), "St Kitts and Nevis"),
    (
        "St. Pierre and Miquelon",
        Some("PM"),
        "St Pierre and Miquelon",
    ),
    (
        "St. Vin. and Gren.",
        Some("VC"),
        "St Vincent and the Grenadines",
    ),
    ("Sudan", Some("SD"), "Sudan"),
    ("Suriname", Some("SR"), "Suriname"),
    ("Sweden", Some("SE"), "Sweden"),
    ("Switzerland", Some("CH"), "Switzerland"),
    ("Syria", Some("SY"), "Syria"),
    ("Taiwan", Some("TW"), "Taiwan"),
    ("Tajikistan", Some("TJ"), "Tajikistan"),
    ("Tanzania", Some("TZ"), "Tanzania"),
    ("Thailand", Some("TH"), "Thailand"),
    ("Timor-Leste", Some("TL"), "Timor-Leste"),
    ("Togo", Some("TG"), "Togo"),
    ("Tonga", Some("TO"), "Tonga"),
    ("Trinidad and Tobago", Some("TT"), "Trinidad and Tobago"),
    ("Tunisia", Some("TN"), "Tunisia"),
    ("Turkey", Some("TR"), "Türkiye"),
    ("Turkmenistan", Some("TM"), "Turkmenistan"),
    (
        "Turks and Caicos Is.",
        Some("TC"),
        "Turks and Caicos Islands",
    ),
    ("Tuvalu", Some("TV"), "Tuvalu"),
    ("U.S. Virgin Is.", Some("VI"), "US Virgin Islands"),
    ("Uganda", Some("UG"), "Uganda"),
    ("Ukraine", Some("UA"), "Ukraine"),
    ("United Arab Emirates", Some("AE"), "United Arab Emirates"),
    ("United Kingdom", Some("GB"), "United Kingdom"),
    ("United States of America", Some("US"), "United States"),
    ("Uruguay", Some("UY"), "Uruguay"),
    ("Uzbekistan", Some("UZ"), "Uzbekistan"),
    ("Vanuatu", Some("VU"), "Vanuatu"),
    ("Vatican", Some("VA"), "Vatican City"),
    ("Venezuela", Some("VE"), "Venezuela"),
    ("Vietnam", Some("VN"), "Vietnam"),
    ("W. Sahara", Some("EH"), "Western Sahara"),
    ("Wallis and Futuna Is.", Some("WF"), "Wallis and Futuna"),
    ("Yemen", Some("YE"), "Yemen"),
    ("Zambia", Some("ZM"), "Zambia"),
    ("Zimbabwe", Some("ZW"), "Zimbabwe"),
];

fn in_box(lat: f64, lon: f64, lat_min: f64, lat_max: f64, lon_min: f64, lon_max: f64) -> bool {
    (lat_min..=lat_max).contains(&lat) && (lon_min..=lon_max).contains(&lon)
}

/// The territory with a code of its own at a position inside another
/// country's outline (`ne_name` is the outline's Natural Earth name).
fn territory(ne_name: &str, lat: f64, lon: f64) -> Option<CountryAt> {
    let hit = |code, name| {
        Some(CountryAt {
            code: Some(code),
            name,
        })
    };
    match ne_name {
        "France" if in_box(lat, lon, 1.9, 6.0, -54.7, -51.4) => hit("GF", "French Guiana"),
        "France" if in_box(lat, lon, 15.8, 16.6, -61.9, -60.9) => hit("GP", "Guadeloupe"),
        "France" if in_box(lat, lon, 14.3, 15.0, -61.3, -60.7) => hit("MQ", "Martinique"),
        "France" if in_box(lat, lon, -21.5, -20.8, 55.1, 56.0) => hit("RE", "Réunion"),
        "France" if in_box(lat, lon, -13.1, -12.5, 44.9, 45.4) => hit("YT", "Mayotte"),
        // Svalbard and Bear Island are north of 74 N; Jan Mayen is the box.
        "Norway" if lat >= 74.0 || in_box(lat, lon, 70.6, 71.3, -9.2, -7.8) => {
            hit("SJ", "Svalbard and Jan Mayen")
        }
        // Bonaire, then Saba and Sint Eustatius.
        "Netherlands"
            if in_box(lat, lon, 11.9, 12.4, -68.5, -68.1)
                || in_box(lat, lon, 17.4, 17.7, -63.3, -62.9) =>
        {
            hit("BQ", "Caribbean Netherlands")
        }
        // One outline holds Christmas Island (105.6 E) and the Cocos Islands (96.8 E).
        "Indian Ocean Ter." if lon < 100.0 => hit("CC", "Cocos (Keeling) Islands"),
        _ => None,
    }
}

/// The territories [`territory`] finds, by code, for [`name_of_code`].
const TERRITORY_NAMES: &[(&str, &str)] = &[
    ("GF", "French Guiana"),
    ("GP", "Guadeloupe"),
    ("MQ", "Martinique"),
    ("RE", "Réunion"),
    ("YT", "Mayotte"),
    ("SJ", "Svalbard and Jan Mayen"),
    ("BQ", "Caribbean Netherlands"),
    ("CC", "Cocos (Keeling) Islands"),
];

/// The English name for an ISO alpha-2 code, as [`country_at`] names the
/// place, so a code shown in a menu and the same country on the map read
/// alike. Where outlines share a code (Australia and the Ashmore and Cartier
/// Islands), the outline named like the country wins. None for a code with
/// no outline.
pub fn name_of_code(code: &str) -> Option<&'static str> {
    if let Some(&(_, name)) = TERRITORY_NAMES.iter().find(|(c, _)| *c == code) {
        return Some(name);
    }
    let mut rows = TABLE.iter().filter(|(_, c, _)| *c == Some(code));
    let first = rows.clone().next()?;
    Some(
        rows.find(|(ne, _, name)| ne == name)
            .unwrap_or(first)
            .2,
    )
}

/// The English name for an outline's Natural Earth name, and its code.
fn row(ne_name: &str) -> Option<CountryAt> {
    TABLE
        .iter()
        .find(|(ne, _, _)| *ne == ne_name)
        .map(|&(_, code, name)| CountryAt { code, name })
}

/// The English name to show for an outline, from its name variants (the
/// first is Natural Earth's NAME).
pub fn outline_name(names: &'static [String]) -> &'static str {
    let first = names.first().map(String::as_str).unwrap_or("");
    match first {
        // The table's row says Christmas Island, which is only part of it.
        "Indian Ocean Ter." => "Australian Indian Ocean Territories",
        _ => row(first).map(|r| r.name).unwrap_or(first),
    }
}

/// The country at `lat`, `lon`, as [`country_names_at`] finds it (the
/// outline that contains the position, or the nearest within about 17 km),
/// with its ISO code. None at sea.
pub fn country_at(lat: f64, lon: f64) -> Option<CountryAt> {
    let names = country_names_at(lat as f32, lon as f32)?;
    let ne = names.first()?.as_str();
    territory(ne, lat, lon)
        .or_else(|| row(ne))
        .or(Some(CountryAt {
            code: None,
            name: outline_name(names),
        }))
}

/// The ISO 3166-1 alpha-2 code and English name of the country at `lat`,
/// `lon`. None at sea, and where ISO has no code for the place.
pub fn country_code_at(lat: f64, lon: f64) -> Option<(&'static str, &'static str)> {
    let c = country_at(lat, lon)?;
    Some((c.code?, c.name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn code(lat: f64, lon: f64) -> Option<&'static str> {
        country_code_at(lat, lon).map(|(c, _)| c)
    }

    #[test]
    fn known_places() {
        assert_eq!(country_code_at(-37.81, 144.96), Some(("AU", "Australia")));
        assert_eq!(
            country_code_at(51.51, -0.13),
            Some(("GB", "United Kingdom"))
        );
        assert_eq!(
            country_code_at(39.74, -104.99),
            Some(("US", "United States"))
        );
        assert_eq!(code(49.61, 6.13), Some("LU"));
        assert_eq!(code(42.55, 1.58), Some("AD"));
        assert_eq!(code(1.35, 103.82), Some("SG"));
        // The middle of the Atlantic.
        assert_eq!(country_code_at(0.0, -30.0), None);
        assert_eq!(country_at(0.0, -30.0), None);
    }

    #[test]
    fn territories_inside_other_outlines() {
        assert_eq!(code(48.86, 2.35), Some("FR"));
        assert_eq!(code(4.93, -52.33), Some("GF"));
        assert_eq!(code(-21.1, 55.5), Some("RE"));
        assert_eq!(code(16.25, -61.55), Some("GP"));
        assert_eq!(code(14.64, -61.02), Some("MQ"));
        assert_eq!(code(-12.78, 45.15), Some("YT"));
        assert_eq!(code(71.0, -8.3), Some("SJ"));
        assert_eq!(code(17.63, -63.24), Some("BQ"));
        assert_eq!(code(78.22, 15.65), Some("SJ"));
        assert_eq!(code(59.91, 10.75), Some("NO"));
        assert_eq!(code(12.15, -68.27), Some("BQ"));
        assert_eq!(code(52.37, 4.9), Some("NL"));
        assert_eq!(code(-10.49, 105.62), Some("CX"));
        assert_eq!(code(-12.18, 96.83), Some("CC"));
    }

    #[test]
    fn names_of_codes() {
        assert_eq!(name_of_code("AU"), Some("Australia"));
        assert_eq!(name_of_code("CY"), Some("Cyprus"));
        assert_eq!(name_of_code("SO"), Some("Somalia"));
        assert_eq!(name_of_code("GB"), Some("United Kingdom"));
        assert_eq!(name_of_code("CV"), Some("Cape Verde"));
        assert_eq!(name_of_code("ZZ"), None);
        // A territory has the name the map gives it.
        for (lat, lon) in [(4.93, -52.33), (-21.1, 55.5), (78.22, 15.65), (-12.18, 96.83)] {
            let (code, name) = country_code_at(lat, lon).unwrap();
            assert_eq!(name_of_code(code), Some(name), "{code}");
        }
    }

    #[test]
    fn place_with_no_iso_code() {
        let c = country_at(35.4, 77.1).expect("Siachen Glacier has an outline");
        assert_eq!((c.code, c.name), (None, "Siachen Glacier"));
        assert_eq!(country_code_at(35.4, 77.1), None);
    }

    /// Every outline has a row, so a new outline file cannot drop codes
    /// without a test failing.
    #[test]
    fn every_outline_has_a_row() {
        let missing: Vec<&str> = super::super::countries::all_country_names()
            .filter_map(|n| n.first().map(String::as_str))
            .filter(|ne| row(ne).is_none())
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }

    #[test]
    fn codes_are_two_capital_letters() {
        for (ne, code, name) in TABLE {
            assert!(!name.is_empty(), "{ne}");
            if let Some(c) = code {
                assert!(
                    c.len() == 2 && c.bytes().all(|b| b.is_ascii_uppercase()),
                    "{ne}: {c}"
                );
            }
        }
    }
}

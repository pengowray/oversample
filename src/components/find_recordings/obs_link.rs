//! Links to an observation on iNaturalist or observation.org, or to a GBIF occurrence,
//! pasted into the search box. The search server finds the recordings of the
//! observation in its index (`/search/observation/{site}/{id}`), one per sound file.

/// The site of an observation link. [`ObsSite::key`] is the `site` of the server's
/// route, which is also the source key of its recordings.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ObsSite {
    Inat,
    ObsOrg,
    Gbif,
}

impl ObsSite {
    pub fn key(self) -> &'static str {
        match self {
            ObsSite::Inat => "inat",
            ObsSite::ObsOrg => "obsorg",
            ObsSite::Gbif => "gbif",
        }
    }

    /// The site's name.
    pub fn name(self) -> &'static str {
        match self {
            ObsSite::Inat => "iNaturalist",
            ObsSite::ObsOrg => "observation.org",
            ObsSite::Gbif => "GBIF",
        }
    }

    /// The site's word for one record: GBIF's are occurrences.
    pub fn record_word(self) -> &'static str {
        match self {
            ObsSite::Gbif => "occurrence",
            _ => "observation",
        }
    }

    /// The site's own name and its word for the record: "iNaturalist observation".
    pub fn record_name(self) -> &'static str {
        match self {
            ObsSite::Inat => "iNaturalist observation",
            ObsSite::ObsOrg => "observation.org observation",
            ObsSite::Gbif => "GBIF occurrence",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ObsLink {
    pub site: ObsSite,
    pub id: u64,
}

impl ObsLink {
    /// "iNaturalist observation 250168981".
    pub fn name(self) -> String {
        format!("{} {}", self.site.record_name(), self.id)
    }

    /// The record's page on its own site.
    pub fn page_url(self) -> String {
        match self.site {
            ObsSite::Inat => format!("https://www.inaturalist.org/observations/{}", self.id),
            ObsSite::ObsOrg => format!("https://observation.org/observation/{}", self.id),
            ObsSite::Gbif => format!("https://www.gbif.org/occurrence/{}", self.id),
        }
    }
}

/// Sites of the iNaturalist Network that are not named "inaturalist": they share
/// iNaturalist's observation numbers.
const INAT_NETWORK: [&str; 2] = ["biodiversity4all.org", "argentinat.org"];

/// observation.org and its country sites, which share its observation numbers.
const OBSORG_HOSTS: [&str; 5] = [
    "observation.org",
    "waarneming.nl",
    "waarnemingen.be",
    "observations.be",
    "observado.org",
];

/// Reads an observation link: `https://www.inaturalist.org/observations/250168981`,
/// `https://observation.org/observation/307297018` (or another country site of
/// observation.org), `https://www.gbif.org/occurrence/4046029173` (or GBIF's API
/// address of it). The scheme may be left out. `None` for anything else.
pub(crate) fn parse(text: &str) -> Option<ObsLink> {
    let t = text.trim();
    let rest = t
        .strip_prefix("https://")
        .or_else(|| t.strip_prefix("http://"))
        .unwrap_or(t);
    let rest = rest.split(['?', '#']).next()?;
    let (host, path) = rest.split_once('/')?;
    let host = host.to_ascii_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let number = |s: &str| -> Option<u64> {
        (!s.is_empty() && s.len() <= 19 && s.chars().all(|c| c.is_ascii_digit()))
            .then(|| s.parse().ok())
            .flatten()
    };
    let in_domain = |d: &str| host == d || host.ends_with(&format!(".{d}"));
    let site = if host.contains("inaturalist")
        || host.starts_with("naturalista.")
        || INAT_NETWORK.iter().any(|d| in_domain(d))
    {
        match parts.as_slice() {
            ["observations", id] => Some((ObsSite::Inat, *id)),
            _ => None,
        }
    } else if OBSORG_HOSTS.iter().any(|d| in_domain(d)) {
        match parts.as_slice() {
            ["observation", id] => Some((ObsSite::ObsOrg, *id)),
            _ => None,
        }
    } else if in_domain("gbif.org") {
        match parts.as_slice() {
            ["occurrence", id] | ["v1", "occurrence", id] => Some((ObsSite::Gbif, *id)),
            // A language prefix: gbif.org/es/occurrence/1.
            [lang, "occurrence", id] if lang.len() <= 5 => Some((ObsSite::Gbif, *id)),
            _ => None,
        }
    } else {
        None
    };
    let (site, id) = site?;
    Some(ObsLink {
        site,
        id: number(id)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(site: ObsSite, id: u64) -> Option<ObsLink> {
        Some(ObsLink { site, id })
    }

    #[test]
    fn observation_links() {
        use ObsSite::*;
        for (text, want) in [
            (
                "https://www.inaturalist.org/observations/250168981",
                link(Inat, 250168981),
            ),
            (
                "inaturalist.org/observations/250168981?tab=x",
                link(Inat, 250168981),
            ),
            (
                "https://inaturalist.ala.org.au/observations/12/",
                link(Inat, 12),
            ),
            ("https://www.naturalista.mx/observations/7", link(Inat, 7)),
            (
                "https://observation.org/observation/307297018",
                link(ObsOrg, 307297018),
            ),
            (
                "https://waarneming.nl/observation/307297018/",
                link(ObsOrg, 307297018),
            ),
            (
                "https://nl.observation.org/observation/5#photos",
                link(ObsOrg, 5),
            ),
            (
                "https://www.gbif.org/occurrence/4046029173",
                link(Gbif, 4046029173),
            ),
            (
                "https://api.gbif.org/v1/occurrence/4046029173",
                link(Gbif, 4046029173),
            ),
            ("https://www.gbif.org/es/occurrence/1", link(Gbif, 1)),
            // Not observation links.
            ("https://www.inaturalist.org/taxa/41638", None),
            ("https://www.inaturalist.org/observations/abc", None),
            ("https://observation.org/species/1", None),
            ("https://example.org/observation/1", None),
            ("https://notgbif.org/occurrence/1", None),
            ("Rana temporaria", None),
            ("250168981", None),
        ] {
            assert_eq!(parse(text), want, "{text}");
        }
    }

    #[test]
    fn names_and_pages() {
        let l = ObsLink {
            site: ObsSite::Gbif,
            id: 4046029173,
        };
        assert_eq!(l.name(), "GBIF occurrence 4046029173");
        assert_eq!(l.page_url(), "https://www.gbif.org/occurrence/4046029173");
    }
}

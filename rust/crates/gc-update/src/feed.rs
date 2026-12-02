//! The release document: GitHub's `GET /repos/{owner}/{repo}/releases/latest`
//! shape, of which only a few fields are read.

use crate::Refusal;
use semver::Version;
use serde::Deserialize;

/// One release as the feed describes it.
#[derive(Debug, Clone, Deserialize)]
pub struct Release {
    /// `v0.2.0` or `0.2.0`.
    pub tag_name: String,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    #[serde(default)]
    pub assets: Vec<Asset>,
}

/// One downloadable file of a release.
#[derive(Debug, Clone, Deserialize)]
pub struct Asset {
    pub name: String,
    /// Declared size in bytes (checked against the cap before downloading,
    /// and the download itself is capped too).
    #[serde(default)]
    pub size: u64,
    pub browser_download_url: String,
}

/// A tag as a version: an optional leading `v`, then semver.
pub fn parse_version(tag: &str) -> Option<Version> {
    let t = tag.trim();
    let t = t.strip_prefix(['v', 'V']).unwrap_or(t);
    Version::parse(t).ok()
}

impl Release {
    /// Parse a feed reply.
    pub fn from_json(bytes: &[u8]) -> Result<Release, Refusal> {
        serde_json::from_slice(bytes)
            .map_err(|e| Refusal::BadRelease(format!("feed is not a release document ({e})")))
    }

    /// The release's version; drafts and pre-releases are refused.
    pub fn version(&self) -> Result<Version, Refusal> {
        if self.draft || self.prerelease {
            return Err(Refusal::BadRelease(
                "draft or pre-release offered as the latest release".into(),
            ));
        }
        let v = parse_version(&self.tag_name).ok_or_else(|| {
            Refusal::BadRelease(format!("tag {:?} is not a version", self.tag_name))
        })?;
        if !v.pre.is_empty() {
            return Err(Refusal::BadRelease(format!("{v} is a pre-release")));
        }
        Ok(v)
    }

    /// The one `.msi` asset and its `<name>.sig` signature asset.
    pub fn msi_and_signature(&self) -> Result<(&Asset, &Asset), Refusal> {
        let mut msis = self
            .assets
            .iter()
            .filter(|a| a.name.to_ascii_lowercase().ends_with(".msi"));
        let msi = msis
            .next()
            .ok_or_else(|| Refusal::BadRelease("no .msi asset".into()))?;
        if msis.next().is_some() {
            return Err(Refusal::BadRelease("more than one .msi asset".into()));
        }
        let sig_name = format!("{}.sig", msi.name);
        let sig = self
            .assets
            .iter()
            .find(|a| a.name == sig_name)
            .ok_or_else(|| Refusal::BadRelease(format!("no signature asset {sig_name}")))?;
        Ok((msi, sig))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(name: &str) -> Asset {
        Asset {
            name: name.into(),
            size: 1,
            browser_download_url: format!("https://github.com/o/r/releases/download/v1/{name}"),
        }
    }

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.2.3"), Some(Version::new(1, 2, 3)));
        assert_eq!(parse_version("0.2.0"), Some(Version::new(0, 2, 0)));
        assert_eq!(parse_version("latest"), None);
        let r = Release {
            tag_name: "v2.0.0-rc.1".into(),
            draft: false,
            prerelease: false,
            assets: vec![],
        };
        assert!(r.version().is_err());
    }

    #[test]
    fn picks_msi_and_sig() {
        let mut r = Release {
            tag_name: "v1.0.0".into(),
            draft: false,
            prerelease: false,
            assets: vec![asset("notes.txt"), asset("App.msi"), asset("App.msi.sig")],
        };
        let (m, s) = r.msi_and_signature().unwrap();
        assert_eq!(
            (m.name.as_str(), s.name.as_str()),
            ("App.msi", "App.msi.sig")
        );
        r.assets.push(asset("Other.MSI"));
        assert!(r.msi_and_signature().is_err(), "ambiguous");
        r.assets
            .retain(|a| !a.name.ends_with(".sig") && a.name != "Other.MSI");
        assert!(r.msi_and_signature().is_err(), "unsigned");
    }

    #[test]
    fn github_shape_parses() {
        let json = br#"{"url":"x","tag_name":"v0.2.0","name":"0.2.0","draft":false,
            "prerelease":false,"assets":[{"name":"a.msi","size":10,"content_type":"application/x-msi",
            "browser_download_url":"https://github.com/o/r/releases/download/v0.2.0/a.msi"}]}"#;
        let r = Release::from_json(json).unwrap();
        assert_eq!(r.version().unwrap(), Version::new(0, 2, 0));
        assert_eq!(r.assets[0].size, 10);
        assert!(Release::from_json(b"<html>").is_err());
    }
}

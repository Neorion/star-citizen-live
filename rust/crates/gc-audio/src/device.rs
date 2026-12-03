//! Device names and the fallback order used when opening one.

/// Device names as the platform reports them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DeviceList {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
    pub default_input: Option<String>,
    pub default_output: Option<String>,
}

/// Names to try, in order, for a wanted device: the wanted one if it is
/// present (exact name first, then ignoring case and surrounding spaces),
/// then the system default, then (when the default is unknown or not in the
/// list) the first listed device. No name twice. An empty or blank wanted
/// name means "the default".
pub fn candidates(
    wanted: Option<&str>,
    available: &[String],
    default: Option<&str>,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let add = |name: &str, out: &mut Vec<String>| {
        if !out.iter().any(|n| n == name) {
            out.push(name.to_string());
        }
    };
    if let Some(w) = wanted.map(str::trim).filter(|w| !w.is_empty()) {
        let found = available
            .iter()
            .find(|n| n.as_str() == w)
            .or_else(|| available.iter().find(|n| n.trim().eq_ignore_ascii_case(w)));
        if let Some(n) = found {
            add(n, &mut out);
        }
    }
    let default_listed = default.is_some_and(|d| available.iter().any(|n| n == d));
    if let Some(d) = default {
        add(d, &mut out);
    }
    if !default_listed {
        if let Some(first) = available.first() {
            add(first, &mut out);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn wanted_device_comes_first_then_default() {
        let av = names(&["Speakers", "Headset Earphone", "Monitor"]);
        assert_eq!(
            candidates(Some("Headset Earphone"), &av, Some("Speakers")),
            names(&["Headset Earphone", "Speakers"])
        );
    }

    #[test]
    fn name_match_ignores_case_and_spaces_when_not_exact() {
        let av = names(&["Speakers", "Headset Earphone"]);
        assert_eq!(
            candidates(Some("  headset earphone "), &av, Some("Speakers")),
            names(&["Headset Earphone", "Speakers"])
        );
    }

    #[test]
    fn a_missing_device_falls_back_to_the_default() {
        let av = names(&["Speakers", "Monitor"]);
        assert_eq!(
            candidates(Some("Unplugged USB Mic"), &av, Some("Monitor")),
            names(&["Monitor"])
        );
        assert_eq!(candidates(None, &av, Some("Monitor")), names(&["Monitor"]));
        assert_eq!(
            candidates(Some(" "), &av, Some("Monitor")),
            names(&["Monitor"])
        );
    }

    #[test]
    fn no_default_uses_the_first_device() {
        let av = names(&["Monitor", "Speakers"]);
        assert_eq!(candidates(None, &av, None), names(&["Monitor"]));
        // A default the list does not hold is still tried (some hosts list
        // the default separately).
        assert_eq!(
            candidates(Some("Gone"), &av, Some("default")),
            names(&["default", "Monitor"])
        );
        assert_eq!(
            candidates(Some("Speakers"), &av, Some("Speakers")),
            names(&["Speakers"])
        );
    }

    #[test]
    fn no_devices_means_nothing_to_try() {
        assert!(candidates(Some("Anything"), &[], None).is_empty());
    }
}

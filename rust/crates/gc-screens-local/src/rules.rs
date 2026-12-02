//! Parser rules (`GET P/rules`) and the highlight they drive in the feed and
//! the raw log viewer. All rules highlight by default; the ids switched off
//! are kept in Prefs `disabledRules` so Home and the feed agree.

use gc_screen::Prefs;
use regex::{Regex, RegexBuilder};
use serde_json::Value;
use std::collections::BTreeSet;

pub const DISABLED_KEY: &str = "disabledRules";

#[derive(Debug, Clone)]
pub struct Rule {
    pub id: String,
    pub kind: String,
    pub tag: Option<String>,
    pub pattern: String,
    pub verified: bool,
    /// `None` when the JS pattern does not compile here (lookaround).
    pub re: Option<Regex>,
}

/// Parse and compile the rules payload (call off the UI thread).
pub fn parse(v: &Value) -> Vec<Rule> {
    gc_screen::data(v)
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    let pattern = r["pattern"].as_str().unwrap_or_default().to_string();
                    let flags = r["flags"].as_str().unwrap_or_default();
                    let re = RegexBuilder::new(&pattern)
                        .case_insensitive(flags.contains('i'))
                        .multi_line(flags.contains('m'))
                        .dot_matches_new_line(flags.contains('s'))
                        .build()
                        .ok();
                    Rule {
                        id: r["id"].as_str().unwrap_or_default().to_string(),
                        kind: r["kind"].as_str().unwrap_or_default().to_string(),
                        tag: r["tag"].as_str().map(str::to_string),
                        pattern,
                        verified: r["verified"].as_bool().unwrap_or(false),
                        re,
                    }
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Ids switched off in Prefs.
pub fn disabled(prefs: &Prefs) -> BTreeSet<String> {
    prefs
        .get(DISABLED_KEY)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

pub fn set_disabled(prefs: &mut Prefs, ids: &BTreeSet<String>) {
    prefs.set(
        DISABLED_KEY,
        Value::Array(ids.iter().cloned().map(Value::from).collect()),
    );
}

/// The compiled regexes of the active rules.
pub fn active(rules: &[Rule], off: &BTreeSet<String>) -> Vec<Regex> {
    rules
        .iter()
        .filter(|r| !off.contains(&r.id))
        .filter_map(|r| r.re.clone())
        .collect()
}

pub fn hits(active: &[Regex], line: &str) -> bool {
    !line.is_empty() && active.iter().any(|re| re.is_match(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn compiles_and_matches() {
        let rules = parse(&json!({"type":"Collection","data":[
            {"id":"rule-0","kind":"player:login","tag":null,"pattern":"Login Success - Handle\\[([^\\]]+)\\]","flags":"","verified":true},
            {"id":"rule-1","kind":"x","tag":"t","pattern":"(?=look)ahead","flags":"i","verified":false}
        ]}));
        assert_eq!(rules.len(), 2);
        assert!(rules[0].re.is_some());
        assert!(rules[1].re.is_none());
        let mut off = BTreeSet::new();
        let act = active(&rules, &off);
        assert!(hits(&act, "User Login Success - Handle[TestPilot]"));
        off.insert("rule-0".into());
        assert!(!hits(
            &active(&rules, &off),
            "User Login Success - Handle[TestPilot]"
        ));
        let mut p = Prefs::default();
        set_disabled(&mut p, &off);
        assert_eq!(disabled(&p), off);
    }
}

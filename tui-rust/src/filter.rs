//! Fuzzy filter per SPEC-tui §7: case-insensitive subsequence, ranked
//! exact > prefix > substring > subsequence, over `name` and `bins[]`.

use crate::model::Package;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Tier {
    Exact = 0,
    Prefix = 1,
    Substring = 2,
    Subsequence = 3,
}

pub fn match_tier(query: &str, candidate: &str) -> Option<Tier> {
    let q = query.to_lowercase();
    let c = candidate.to_lowercase();
    if q.is_empty() {
        return Some(Tier::Prefix);
    }
    if c == q {
        return Some(Tier::Exact);
    }
    if c.starts_with(&q) {
        return Some(Tier::Prefix);
    }
    if c.contains(&q) {
        return Some(Tier::Substring);
    }
    subsequence_score(&q, &c).map(|_| Tier::Subsequence)
}

pub fn rank(query: &str, pkg: &Package) -> Option<Tier> {
    std::iter::once(pkg.name.as_str())
        .chain(pkg.bins.iter().map(String::as_str))
        .filter_map(|c| match_tier(query, c))
        .min()
}

/// Hand-written subsequence scorer: Some(gaps) when every query char appears
/// in order in the candidate; fewer gaps is better. Always compiled so the
/// build works offline; the `nucleo` feature only refines within-tier order.
pub fn subsequence_score(query: &str, candidate: &str) -> Option<u32> {
    let mut gaps = 0u32;
    let mut cand = candidate.chars().flat_map(char::to_lowercase).peekable();
    for qc in query.chars().flat_map(char::to_lowercase) {
        let mut found = false;
        for cc in cand.by_ref() {
            if cc == qc {
                found = true;
                break;
            }
            gaps += 1;
        }
        if !found {
            return None;
        }
    }
    Some(gaps)
}

#[cfg(feature = "nucleo")]
pub fn nucleo_score(query: &str, candidate: &str) -> Option<u32> {
    use nucleo_matcher::pattern::{CaseMatching, Normalization, Pattern};
    use nucleo_matcher::{Config, Matcher, Utf32Str};
    let mut matcher = Matcher::new(Config::DEFAULT);
    let pat = Pattern::parse(query, CaseMatching::Ignore, Normalization::Smart);
    let mut buf = Vec::new();
    pat.score(Utf32Str::new(candidate, &mut buf), &mut matcher)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pkg(name: &str, bins: &[&str]) -> Package {
        serde_json::from_value(serde_json::json!({
            "name": name, "source": "t", "bins": bins,
        })).unwrap()
    }

    #[test]
    fn tier_table() {
        let cases = [
            ("ekphos", "ekphos", Some(Tier::Exact)),
            ("EKPHOS", "ekphos", Some(Tier::Exact)),
            ("ekp", "ekphos", Some(Tier::Prefix)),
            ("pho", "ekphos", Some(Tier::Substring)),
            ("eps", "ekphos", Some(Tier::Subsequence)),
            ("cmn", "claude-monitor", Some(Tier::Subsequence)),
            ("xyz", "ekphos", None),
            ("", "ekphos", Some(Tier::Prefix)),
            ("ekphosx", "ekphos", None),
        ];
        for (q, c, want) in cases {
            assert_eq!(match_tier(q, c), want, "{q} vs {c}");
        }
    }

    #[test]
    fn rank_uses_best_of_name_and_bins() {
        let p = pkg("claude-monitor", &["ccm", "ccmonitor", "claude-code-monitor"]);
        assert_eq!(rank("ccm", &p), Some(Tier::Exact));
        assert_eq!(rank("claude", &p), Some(Tier::Prefix));
        assert_eq!(rank("zzz", &p), None);
        assert_eq!(rank("", &p), Some(Tier::Prefix));
    }

    #[test]
    fn subsequence_score_prefers_fewer_gaps() {
        assert_eq!(subsequence_score("abc", "abc"), Some(0));
        assert!(subsequence_score("abc", "aXbXc") > subsequence_score("abc", "abc"));
        assert_eq!(subsequence_score("abd", "abc"), None);
    }
}
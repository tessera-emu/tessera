//! The update check: at start, ask GitHub for the newest release of the
//! running channel, and if it's newer, say so in Settings › About and on
//! Home. Detection only, as in Zorite: nothing is downloaded or replaced;
//! the user gets the new version where they got this one.
//!
//! Stable builds look at releases; Beta builds at releases and
//! pre-releases. Dev builds aren't releases, so they don't check. One
//! request to api.github.com per start, in the background; offline or any
//! error is the same as no update, logged and never shown. General › Check
//! for updates turns it off.
//!
//! `TESSERA_UPDATE_REPO=owner/name` checks another repository instead, Dev
//! builds included, to try the check before Tessera has releases.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;

const REPO: &str = "tessera-emu/tessera";

/// A newer release.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    /// Without the `v`: "0.2.0", "0.2.0-beta.1".
    pub version: String,
    /// The release's page.
    pub url: String,
}

/// What GitHub says about a release; only the fields used.
#[derive(Debug, Deserialize)]
struct Release {
    #[serde(default)]
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
}

/// A version's place in line, as `packaging/stage.sh version` counts it:
/// major, minor, patch, then the step (beta.N is N, rc.N is 50 + N, the
/// release itself 99). None for anything else ("-alpha.1", "1.2").
pub fn rank(version: &str) -> Option<[u64; 4]> {
    let v = version.strip_prefix('v').unwrap_or(version);
    let (core, pre) = match v.split_once('-') {
        Some((core, pre)) => (core, Some(pre)),
        None => (v, None),
    };
    let nums: Vec<u64> = core.split('.').map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [major, minor, patch] = nums[..] else {
        return None;
    };
    let step = match pre {
        None => 99,
        Some(pre) => {
            let (kind, n) = pre.split_once('.')?;
            let n: u64 = n.parse().ok().filter(|n| (1..50).contains(n))?;
            match kind {
                "beta" => n,
                "rc" => 50 + n,
                _ => return None,
            }
        }
    };
    Some([major, minor, patch, step])
}

/// The newest release newer than `current`, from GitHub's list; pre-releases
/// only when `pre_releases`. By version, not by date: a fix to an older line
/// can be the newest by date.
fn newest(releases: Vec<Release>, current: &str, pre_releases: bool) -> Option<Update> {
    let current = rank(current)?;
    releases
        .into_iter()
        .filter(|r| !r.draft && (pre_releases || !r.prerelease))
        .filter_map(|r| Some((rank(&r.tag_name)?, r)))
        .filter(|(rank, _)| *rank > current)
        .max_by_key(|(rank, _)| *rank)
        .map(|(_, r)| Update {
            version: r.tag_name.trim_start_matches('v').to_string(),
            url: r.html_url,
        })
}

/// The repository to ask and whether pre-releases count, for `channel`;
/// None when this build doesn't check.
fn plan(channel: &str, repo_override: Option<String>) -> Option<(String, bool)> {
    match (channel, repo_override) {
        (_, Some(repo)) => Some((repo, channel != "stable")),
        ("stable", None) => Some((REPO.to_string(), false)),
        ("beta", None) => Some((REPO.to_string(), true)),
        _ => None,
    }
}

/// Ask GitHub. Any failure is logged and treated as no update.
fn check(repo: &str, current: &str, pre_releases: bool) -> Option<Update> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout(Duration::from_secs(20))
        .user_agent(concat!("tessera/", env!("CARGO_PKG_VERSION")))
        .build();
    let url = format!("https://api.github.com/repos/{repo}/releases?per_page=30");
    let body = match agent.get(&url).set("Accept", "application/vnd.github+json").call() {
        Ok(r) => r.into_string(),
        Err(e) => {
            log::info!("update check: {e}");
            return None;
        }
    };
    let body = match body {
        Ok(body) => body,
        Err(e) => {
            log::info!("update check: the answer broke off: {e}");
            return None;
        }
    };
    match serde_json::from_str::<Vec<Release>>(&body) {
        Ok(releases) => newest(releases, current, pre_releases),
        Err(e) => {
            log::info!("update check: GitHub's answer didn't read: {e}");
            None
        }
    }
}

/// A check running in the background.
#[derive(Clone, Default)]
pub struct Check(Arc<Mutex<Option<Option<Update>>>>);

impl Check {
    /// Start the check for `channel`, unless this build doesn't check.
    pub fn start(channel: &str) -> Self {
        let me = Self::default();
        let repo_override = std::env::var("TESSERA_UPDATE_REPO").ok().filter(|r| !r.is_empty());
        let Some((repo, pre_releases)) = plan(channel, repo_override) else {
            return me;
        };
        let slot = me.0.clone();
        std::thread::spawn(move || {
            let found = check(&repo, env!("CARGO_PKG_VERSION"), pre_releases);
            match &found {
                Some(u) => log::info!("update check: {} is out ({})", u.version, u.url),
                None => log::info!("update check: {repo} has nothing newer"),
            }
            *slot.lock().unwrap() = Some(found);
        });
        me
    }

    /// The answer, once, when it has come.
    pub fn finished(&self) -> Option<Option<Update>> {
        self.0.lock().unwrap().take()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, prerelease: bool) -> Release {
        Release {
            tag_name: tag.into(),
            html_url: format!("https://github.com/{REPO}/releases/tag/{tag}"),
            draft: false,
            prerelease,
        }
    }

    #[test]
    fn versions_rank_as_the_build_numbers_do() {
        assert_eq!(rank("0.1.0"), Some([0, 1, 0, 99]));
        assert_eq!(rank("v0.2.0-beta.3"), Some([0, 2, 0, 3]));
        assert_eq!(rank("0.2.0-rc.1"), Some([0, 2, 0, 51]));
        assert!(rank("0.2.0-beta.3") < rank("0.2.0-rc.1"));
        assert!(rank("0.2.0-rc.1") < rank("0.2.0"));
        assert!(rank("0.2.0") < rank("0.10.0"));
        for bad in ["0.2", "0.2.0.1", "0.2.0-alpha.1", "0.2.0-beta", "0.2.0-beta.50", "latest"] {
            assert_eq!(rank(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_newest_newer_release_of_the_channel() {
        let list = || {
            vec![
                release("v0.3.0-beta.1", true),
                release("v0.1.1", false), // newest by date, a fix to the old line
                release("v0.2.0", false),
                release("v0.2.0-rc.1", true),
                release("nightly", true),
            ]
        };
        let stable = newest(list(), "0.1.0", false).unwrap();
        assert_eq!(stable.version, "0.2.0");
        assert!(stable.url.ends_with("/v0.2.0"));
        assert_eq!(newest(list(), "0.2.0", true).unwrap().version, "0.3.0-beta.1");
        assert_eq!(newest(list(), "0.2.0", false), None);
        assert_eq!(newest(list(), "0.3.0-beta.1", true), None);
        let mut drafts = list();
        drafts.iter_mut().for_each(|r| r.draft = true);
        assert_eq!(newest(drafts, "0.1.0", true), None);
    }

    #[test]
    fn dev_builds_check_only_when_pointed_at_a_repository() {
        assert_eq!(plan("stable", None), Some((REPO.into(), false)));
        assert_eq!(plan("beta", None), Some((REPO.into(), true)));
        assert_eq!(plan("dev", None), None);
        assert_eq!(plan("dev", Some("a/b".into())), Some(("a/b".into(), true)));
        assert_eq!(plan("stable", Some("a/b".into())), Some(("a/b".into(), false)));
    }

    #[test]
    fn github_answers_read() {
        let body = r#"[{"tag_name":"v0.2.0","html_url":"https://example.com/r","draft":false,
            "prerelease":false,"assets":[],"body":"notes"}]"#;
        let releases: Vec<Release> = serde_json::from_str(body).unwrap();
        assert_eq!(newest(releases, "0.1.0", false).unwrap().url, "https://example.com/r");
    }
}

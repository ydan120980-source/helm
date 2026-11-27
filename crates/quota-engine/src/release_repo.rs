use serde::Deserialize;
use std::sync::OnceLock;

const DEFAULT_JSON: &str = include_str!("../../../src/m1/release-repo.json");

#[derive(Debug, Clone)]
pub struct ReleaseRepo {
    pub owner: String,
    pub repo: String,
    pub slug: String,
    pub releases_base: String,
    pub releases_tag_base: String,
    pub asset_path: String,
    pub api_releases_prefix: String,
    pub web_releases_prefix: String,
    pub latest_api_url: String,
    pub releases_atom_url: String,
    pub releases_expanded_assets_base: String,
    pub tauri_feed_url: String,
}

#[derive(Deserialize)]
struct RepoJson {
    owner: String,
    repo: String,
}

fn valid_part(value: &str) -> bool {
    (1..=100).contains(&value.len())
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

pub fn from_override(raw: Option<&str>) -> ReleaseRepo {
    let parsed_override = raw.and_then(|value| {
        let mut parts = value.trim().split('/');
        let owner = parts.next()?;
        let repo = parts.next()?;
        if parts.next().is_some() || !valid_part(owner) || !valid_part(repo) {
            return None;
        }
        Some((owner.to_owned(), repo.to_owned()))
    });
    let (owner, repo) = parsed_override.unwrap_or_else(|| {
        let fallback: RepoJson =
            serde_json::from_str(DEFAULT_JSON).expect("embedded release-repo.json must be valid");
        (fallback.owner, fallback.repo)
    });
    let slug = format!("{owner}/{repo}");
    ReleaseRepo {
        owner,
        repo,
        releases_base: format!("https://github.com/{slug}/releases/"),
        releases_tag_base: format!("https://github.com/{slug}/releases/tag/v"),
        asset_path: format!("/{slug}/releases/download/"),
        api_releases_prefix: format!("/repos/{slug}/releases"),
        web_releases_prefix: format!("/{slug}/releases/"),
        latest_api_url: format!("https://api.github.com/repos/{slug}/releases/latest"),
        releases_atom_url: format!("https://github.com/{slug}/releases.atom"),
        releases_expanded_assets_base: format!("https://github.com/{slug}/releases/expanded_assets/"),
        tauri_feed_url: format!("https://github.com/{slug}/releases/latest/download/latest-tauri.json"),
        slug,
    }
}

pub fn current() -> &'static ReleaseRepo {
    static REPO: OnceLock<ReleaseRepo> = OnceLock::new();
    REPO.get_or_init(|| from_override(option_env!("QUOTADOCK_RELEASE_REPO")))
}

impl ReleaseRepo {
    pub fn is_allowed_api_path(&self, path: &str) -> bool {
        path == self.api_releases_prefix
            || path
                .strip_prefix(&self.api_releases_prefix)
                .is_some_and(|rest| rest.starts_with('/'))
    }

    pub fn is_allowed_web_path(&self, path: &str) -> bool {
        path.starts_with(&self.web_releases_prefix)
            || path == format!("/{}/releases.atom", self.slug)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_default_and_fork_override() {
        let def = current();
        assert!(!def.owner.is_empty());
        assert!(!def.repo.is_empty());
        assert!(def.latest_api_url.contains(&def.slug));

        let fork = from_override(Some("acme-org/quotadock-fork"));
        assert_eq!(fork.slug, "acme-org/quotadock-fork");
        assert_eq!(
            fork.latest_api_url,
            "https://api.github.com/repos/acme-org/quotadock-fork/releases/latest"
        );
        assert!(fork.is_allowed_api_path("/repos/acme-org/quotadock-fork/releases/latest"));
        assert!(!fork.is_allowed_api_path("/repos/other/repo/releases/latest"));
        assert!(fork.is_allowed_web_path("/acme-org/quotadock-fork/releases/download/v1/a.exe"));
        assert!(!fork.is_allowed_web_path("/other/repo/releases/download/v1/a.exe"));
    }

    #[test]
    fn rejects_malformed_override_to_default() {
        let bad = from_override(Some("bad/slug/extra"));
        assert_eq!(bad.slug, current().slug);
    }
}

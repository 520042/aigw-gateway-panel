//! Installing a plugin straight from its GitHub repository.
//!
//! 511 of the 686 entries in the tagged catalogue are published nowhere else:
//! npm has none of them and the community `dist` branch has 11. magpie installs
//! them with `bun add git+https://…`; here the same repository is fetched as a
//! codeload tarball, which needs no git binary and produces a plain `.tar.gz`
//! that goes through exactly the archive checks an npm tarball does.
//!
//! Two properties matter:
//!
//!   * **A version is a commit.** A branch moves, so "installed from `main`"
//!     would be a moving target: rollback would restore something else and an
//!     update check would compare against nothing. The commit sha is resolved
//!     first and recorded as the version.
//!   * **Only the repository's own bytes are trusted.** The sha is read from
//!     GitHub's API over the same client that refuses redirects; the tarball is
//!     then fetched by that sha, not by a branch name, so a push between the two
//!     requests cannot swap the artefact.

use crate::packages::PackageError;
use crate::ApiError;
use serde_json::Value;
use std::time::Duration;

/// A parsed `github:owner/repo[#ref]` spec.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GithubSpec {
    pub owner: String,
    pub repo: String,
    /// A branch, tag or commit. `None` means the repository's default branch.
    pub reference: Option<String>,
}

impl GithubSpec {
    /// `github:owner/repo`, `github:owner/repo#ref`, or the bare `owner/repo`
    /// form the catalogue also uses.
    pub fn parse(spec: &str) -> Result<Self, ApiError> {
        let body = spec
            .strip_prefix("github:")
            .or_else(|| spec.strip_prefix("git+https://github.com/"))
            .or_else(|| spec.strip_prefix("https://github.com/"))
            .unwrap_or(spec);
        let body = body.trim_end_matches('/');
        let (path, reference) = match body.split_once('#') {
            Some((path, reference)) => {
                let reference = reference.trim();
                (path, (!reference.is_empty()).then(|| reference.to_owned()))
            }
            None => (body, None),
        };
        let mut parts = path.split('/');
        let owner = parts.next().unwrap_or("").trim();
        let repo = parts.next().unwrap_or("").trim();
        if !valid_part(owner) || !valid_part(repo) || parts.next().is_some() {
            return Err(PackageError::new(400, "PACKAGE_SPEC_INVALID")
                .detail("a repository spec must be github:owner/repo[#ref]")
                .api());
        }
        if let Some(reference) = reference.as_deref() {
            if !valid_reference(reference) {
                return Err(PackageError::new(400, "PACKAGE_SPEC_INVALID")
                    .detail("the ref may only contain letters, digits and . _ - /")
                    .api());
            }
        }
        Ok(Self {
            owner: owner.to_owned(),
            repo: repo.to_owned(),
            reference,
        })
    }

    /// The commit this spec points at, as GitHub reports it.
    fn commit_url(&self, reference: &str) -> String {
        format!(
            "{}/repos/{}/{}/commits/{reference}",
            api_base(),
            self.owner,
            self.repo
        )
    }

    /// The codeload tarball for a resolved commit. Fetching by sha, not by
    /// branch, is what keeps the artefact the same as the one the commit names.
    fn tarball_url(&self, sha: &str) -> String {
        format!(
            "{}/{}/{}/tar.gz/{sha}",
            codeload_base(),
            self.owner,
            self.repo
        )
    }

    pub fn label(&self) -> String {
        format!("github:{}/{}", self.owner, self.repo)
    }
}

/// GitHub's API origin. Overridable so a test can point it at a local server;
/// the value is never taken from a package or a request.
fn api_base() -> String {
    std::env::var("GATEWAY_GITHUB_API")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "https://api.github.com".to_owned())
}

/// codeload's origin, overridable for the same reason.
fn codeload_base() -> String {
    std::env::var("GATEWAY_GITHUB_CODELOAD")
        .ok()
        .map(|value| value.trim().trim_end_matches('/').to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "https://codeload.github.com".to_owned())
}

fn valid_part(part: &str) -> bool {
    !part.is_empty()
        && part.len() <= 100
        && part
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
        && part != "."
        && part != ".."
}

fn valid_reference(reference: &str) -> bool {
    !reference.is_empty()
        && reference.len() <= 200
        && reference
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '/'))
        && !reference.contains("..")
        && !reference.starts_with('/')
        && !reference.ends_with('/')
}

/// The commit sha a spec resolves to, and the bytes of that commit's tarball.
pub struct GithubArtefact {
    pub sha: String,
    pub bytes: Vec<u8>,
}

/// Resolve the spec to a commit, then download that commit's tarball.
///
/// Both requests go to `api.github.com` / `codeload.github.com`. Neither is
/// redirected by GitHub for these paths, and the client refuses redirects
/// anyway, so a repository cannot point the gateway at another host.
pub async fn fetch(
    client: &reqwest::Client,
    spec: &GithubSpec,
    cap: usize,
) -> Result<GithubArtefact, ApiError> {
    let reference = spec.reference.clone().unwrap_or_else(|| "HEAD".to_owned());
    let response = client
        .get(spec.commit_url(&reference))
        .header("accept", "application/vnd.github+json")
        .header("user-agent", "gateway-next")
        .send()
        .await
        .map_err(|_| {
            PackageError::new(502, "PACKAGE_SPEC_UNREACHABLE")
                .detail("github did not answer")
                .api()
        })?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(PackageError::new(404, "PACKAGE_SPEC_NOT_FOUND")
            .detail(format!("no commit for {} at {reference}", spec.label()))
            .api());
    }
    if !response.status().is_success() {
        return Err(PackageError::new(502, "PACKAGE_SPEC_UNREACHABLE")
            .detail(format!("github status {}", response.status()))
            .api());
    }
    let body = response.text().await.map_err(|_| {
        PackageError::new(502, "PACKAGE_SPEC_UNREACHABLE")
            .detail("github's answer could not be read")
            .api()
    })?;
    let commit: Value = serde_json::from_str(&body)
        .map_err(|_| PackageError::new(502, "PACKAGE_SPEC_UNREACHABLE").api())?;
    let sha = commit
        .get("sha")
        .and_then(Value::as_str)
        .filter(|sha| (7..=64).contains(&sha.len()) && sha.chars().all(|c| c.is_ascii_hexdigit()))
        .ok_or_else(|| {
            PackageError::new(502, "PACKAGE_SPEC_UNREACHABLE")
                .detail("github named no commit")
                .api()
        })?
        .to_owned();

    let response = client
        .get(spec.tarball_url(&sha))
        .header("user-agent", "gateway-next")
        .send()
        .await
        .map_err(|error| {
            PackageError::new(502, "PACKAGE_TARBALL_UNREACHABLE")
                .detail(format!("codeload did not answer: {error}"))
                .api()
        })?;
    if !response.status().is_success() {
        return Err(PackageError::new(502, "PACKAGE_TARBALL_UNREACHABLE")
            .detail(format!("codeload status {}", response.status()))
            .api());
    }
    let bytes = crate::packages::read_body_capped_public(response, cap).await?;
    Ok(GithubArtefact { sha, bytes })
}

/// A client for GitHub. Connect is quick; the archive read is not.
///
/// codeload served a 2.9 MB repository in 110 s on the line this was measured
/// on, so a 90-second total turned a slow download into
/// `PACKAGE_DOWNLOAD_FAILED` with no explanation. The budget is generous now,
/// and a failure says which call failed.
pub fn client() -> Result<reqwest::Client, ApiError> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(600))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| PackageError::new(500, "PACKAGE_CLIENT_UNAVAILABLE").api())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spec_names_owner_and_repository() {
        let spec = GithubSpec::parse("github:Euraxluo/magpie-plugin-baohe").unwrap();
        assert_eq!(spec.owner, "Euraxluo");
        assert_eq!(spec.repo, "magpie-plugin-baohe");
        assert_eq!(spec.reference, None);
        assert_eq!(spec.label(), "github:Euraxluo/magpie-plugin-baohe");
    }

    #[test]
    fn a_ref_and_a_bare_path_are_accepted() {
        let spec = GithubSpec::parse("github:owner/repo#v1.2.0").unwrap();
        assert_eq!(spec.reference.as_deref(), Some("v1.2.0"));
        let bare = GithubSpec::parse("owner/repo").unwrap();
        assert_eq!(bare.owner, "owner");
        assert_eq!(bare.reference, None);
        let url = GithubSpec::parse("https://github.com/owner/repo/").unwrap();
        assert_eq!(url.repo, "repo");
    }

    #[test]
    fn a_spec_cannot_escape_the_repository() {
        for bad in [
            "github:",
            "github:owner",
            "github:owner/repo/extra",
            "github:../repo",
            "github:owner/repo#../etc",
            "github:owner/repo#/abs",
        ] {
            assert!(GithubSpec::parse(bad).is_err(), "{bad} should be refused");
        }
    }

    #[test]
    fn urls_are_built_from_the_parsed_parts() {
        let spec = GithubSpec::parse("github:o/r#dev").unwrap();
        assert_eq!(
            spec.commit_url("dev"),
            "https://api.github.com/repos/o/r/commits/dev"
        );
        assert_eq!(
            spec.tarball_url("abc123"),
            "https://codeload.github.com/o/r/tar.gz/abc123"
        );
    }
}

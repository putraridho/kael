//! The skills.sh registry (the `npx skills` ecosystem, github.com/vercel-labs/skills):
//! search it, and fetch one skill's files so it can be installed. The parsers are pure and
//! golden-tested; only [`fetch_search`] and [`fetch_skill_files`] touch the network, on the
//! [`reqwest::Client`] the caller hands them.
//!
//! Endpoints:
//! * `GET https://skills.sh/api/search?q=…` — the public search, `{ skills: [{ id, source,
//!   skillId, name, installs }] }`. `source` is `owner/repo`, `skillId` the folder a skill
//!   installs under.
//! * `GET https://skills.sh/api/skills/all-time/0` — the leaderboard the site itself reads (not
//!   a documented endpoint): its first page, most installed first, in the same row shape.
//! * The skill's files come from GitHub, not skills.sh (its detail endpoint needs a Vercel
//!   token): the repo's git tree finds the `skills/<id>/` folder, then each file is read from
//!   `raw.githubusercontent.com`. This is what `npx skills add` does under the hood.

use std::time::Duration;

use serde::Deserialize;

/// One skill as the search returns it. `source` is `owner/repo`; `skill_id` is the folder the
/// files install under (and the name Kael runs it as).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Skill {
    #[serde(rename = "skillId")]
    pub skill_id: String,
    /// Human-readable name; empty when it is just the id.
    #[serde(default)]
    pub name: String,
    pub source: String,
    #[serde(default)]
    pub installs: u64,
}

/// One file of a skill, relative to the skill's folder, with its contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillFile {
    pub path: String,
    pub contents: String,
}

/// The search envelope: the API wraps its rows in `skills`.
#[derive(Debug, Deserialize)]
struct SearchEnvelope {
    skills: Vec<Skill>,
}

/// A row of the GitHub git-tree response; other fields are ignored.
#[derive(Debug, Deserialize)]
struct TreeEntry {
    path: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    mode: Option<String>,
    #[serde(default)]
    size: Option<u64>,
}

#[derive(Debug, Deserialize)]
struct TreeResponse {
    sha: String,
    #[serde(default)]
    truncated: bool,
    tree: Vec<TreeEntry>,
}

const BASE: &str = "https://skills.sh/api";
const MAX_SKILL_FILES: usize = 100;
const MAX_SKILL_FILE_BYTES: usize = 512 * 1024;
const MAX_SKILL_TOTAL_BYTES: usize = 4 * 1024 * 1024;
const SYMLINK_MODE: &str = "120000";

fn valid_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && !segment.chars().any(|c| matches!(c, '?' | '#' | '\\' | '/') || c.is_whitespace() || c.is_control())
}

fn validate_path(path: &str) -> Result<(), String> {
    if path.is_empty() || !path.split('/').all(valid_segment) {
        return Err(format!("invalid path `{path}`"));
    }
    Ok(())
}

fn parse_source(source: &str) -> Result<(&str, &str), String> {
    let (owner, repo) = source.split_once('/').ok_or_else(|| format!("`{source}` is not a `owner/repo` source"))?;
    if !valid_segment(owner) || !valid_segment(repo) {
        return Err(format!("`{source}` is not a `owner/repo` source"));
    }
    Ok((owner, repo))
}

fn validate_ref(git_ref: &str) -> Result<(), String> {
    if git_ref.is_empty() || !git_ref.split('/').all(valid_segment) {
        return Err(format!("invalid git ref `{git_ref}`"));
    }
    Ok(())
}

/// What [`client`] builds, named so a caller need not depend on the HTTP library.
pub type Client = reqwest::Client;

/// A client for the registry and GitHub: a 15s timeout and an agent that names the caller
/// (GitHub's API requires a User-Agent). Both calls here are unauthenticated.
pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .user_agent("kael")
        .build()
        .expect("a client with a timeout and an agent always builds")
}

/// Parse a `{ "skills": [ … ] }` search response into its skills.
pub fn parse_search(body: &str) -> Result<Vec<Skill>, String> {
    serde_json::from_str::<SearchEnvelope>(body).map(|e| e.skills).map_err(|e| format!("skills.sh answered with something unreadable: {e}"))
}

/// Search the registry for `query` (two or more characters).
pub async fn fetch_search(client: &reqwest::Client, query: &str) -> Result<Vec<Skill>, String> {
    fetch_listing(client.get(format!("{BASE}/search")).query(&[("q", query)])).await
}

/// The most installed skills, for browsing without a search. Gives up sooner than the other calls.
pub async fn fetch_popular(client: &reqwest::Client) -> Result<Vec<Skill>, String> {
    fetch_listing(client.get(format!("{BASE}/skills/all-time/0")).timeout(Duration::from_secs(5))).await
}

/// Whether the leaderboard may be listed: with `JEV_SKILLS_REGISTRY=off` skills.sh is asked
/// only for what the person types.
pub fn browsing_enabled() -> bool {
    std::env::var("JEV_SKILLS_REGISTRY").map_or(true, |v| v != "off")
}

/// Send a request that answers with `{ "skills": [ … ] }`.
async fn fetch_listing(request: reqwest::RequestBuilder) -> Result<Vec<Skill>, String> {
    let resp = request.send().await.map_err(|e| format!("could not reach skills.sh: {e}"))?;
    let status = resp.status();
    if !status.is_success() {
        return Err(format!("skills.sh answered {status}"));
    }
    let body = resp.text().await.map_err(|e| format!("could not read skills.sh's answer: {e}"))?;
    parse_search(&body)
}

/// Parse and validate a GitHub git-tree response, requiring a valid hex SHA to pin raw fetches.
fn parse_tree(body: &str) -> Result<TreeResponse, String> {
    let resp: TreeResponse = serde_json::from_str(body).map_err(|e| format!("GitHub's tree was unreadable: {e}"))?;
    if resp.truncated {
        return Err("GitHub's tree response was truncated".into());
    }
    if resp.sha.is_empty() || !resp.sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("GitHub's tree response had an invalid commit SHA".into());
    }
    validate_ref(&resp.sha)?;
    Ok(resp)
}

/// Parse and validate a GitHub commit response (`{sha}`), requiring a valid hex commit SHA.
fn parse_commit_sha(body: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct CommitResp {
        #[serde(default)]
        sha: String,
    }
    let resp: CommitResp = serde_json::from_str(body).map_err(|e| format!("GitHub's commit was unreadable: {e}"))?;
    if resp.sha.is_empty() || !resp.sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("GitHub's commit response had an invalid commit SHA".into());
    }
    validate_ref(&resp.sha)?;
    Ok(resp.sha)
}

/// Why GitHub's API gave nothing: it answers 403 or 429 once a network has asked its 60 times
/// in an hour without an account.
fn github_said(status: reqwest::StatusCode) -> String {
    match status.as_u16() {
        403 | 429 => "GitHub has had too many questions from your network. Try again within the hour".into(),
        _ => format!("GitHub answered {status}"),
    }
}

/// Resolve `HEAD` to its commit SHA so both the tree query and `raw.githubusercontent.com`
/// fetches pin to an immutable commit (raw fetches 404 on Git tree SHAs).
async fn fetch_head_commit_sha(client: &reqwest::Client, owner: &str, repo: &str) -> Result<String, String> {
    let url = format!("https://api.github.com/repos/{owner}/{repo}/commits/HEAD");
    let resp = client.get(&url).send().await.map_err(|e| format!("could not reach GitHub: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!("{owner}/{repo} is not a public repository"));
    }
    if !resp.status().is_success() {
        return Err(github_said(resp.status()));
    }
    let body = resp.text().await.map_err(|e| format!("could not read GitHub's answer: {e}"))?;
    parse_commit_sha(&body)
}

/// The git tree at `commit_sha` (`{sha, tree}`), or why it could not be read.
async fn fetch_tree(client: &reqwest::Client, owner: &str, repo: &str, commit_sha: &str) -> Result<TreeResponse, String> {
    let url = format!("https://api.github.com/repos/{owner}/{repo}/git/trees/{commit_sha}");
    let resp = client.get(&url).query(&[("recursive", "1")]).send().await.map_err(|e| format!("could not reach GitHub: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!("{owner}/{repo} is not a public repository"));
    }
    if !resp.status().is_success() {
        return Err(github_said(resp.status()));
    }
    let body = resp.text().await.map_err(|e| format!("could not read GitHub's answer: {e}"))?;
    parse_tree(&body)
}

/// The folder a skill lives in, from the tree's blob paths: the shortest path whose `SKILL.md`
/// is that skill's — usually `skills/<id>` (or `<id>` at the repo root).
fn locate_prefix<'a>(paths: &[&'a str], id: &str) -> Option<&'a str> {
    let suffix = format!("/{id}/SKILL.md");
    let exact = format!("{id}/SKILL.md");
    let mut found: Vec<&&'a str> = paths.iter().filter(|p| p.ends_with(&suffix) || **p == exact).collect();
    found.sort_by_key(|p| p.matches('/').count());
    found.first().map(|p| p.trim_end_matches("/SKILL.md"))
}

fn raw_url(owner: &str, repo: &str, sha: &str, path: &str) -> String {
    format!("https://raw.githubusercontent.com/{owner}/{repo}/{sha}/{path}")
}

/// Select the blob entries belonging to `skill_id` and enforce file-count and declared size limits.
fn select_skill_entries<'a>(tree: &'a TreeResponse, repo_label: &str, skill_id: &str) -> Result<Vec<(&'a str, &'a str)>, String> {
    if !valid_segment(skill_id) {
        return Err(format!("invalid skill id `{skill_id}`"));
    }
    let paths: Vec<&str> = tree
        .tree
        .iter()
        .filter(|e| e.kind == "blob" && e.mode.as_deref() != Some(SYMLINK_MODE))
        .map(|e| e.path.as_str())
        .collect();
    let Some(prefix) = locate_prefix(&paths, skill_id) else {
        return Err(format!("{repo_label} has no skill named `{skill_id}`"));
    };
    let mut entries = Vec::new();
    let mut declared_total: u64 = 0;
    for entry in &tree.tree {
        if entry.kind != "blob" || entry.mode.as_deref() == Some(SYMLINK_MODE) {
            continue;
        }
        let Some(rel) = entry.path.strip_prefix(prefix).and_then(|r| r.strip_prefix('/')) else {
            continue;
        };
        validate_path(&entry.path)?;
        validate_path(rel)?;
        if entries.len() >= MAX_SKILL_FILES {
            return Err(format!("`{skill_id}` exceeds the maximum of {MAX_SKILL_FILES} files"));
        }
        if let Some(size) = entry.size {
            if size > MAX_SKILL_FILE_BYTES as u64 {
                return Err(format!("`{rel}` exceeds the {} KiB per-file limit", MAX_SKILL_FILE_BYTES / 1024));
            }
            declared_total = declared_total.saturating_add(size);
            if declared_total > MAX_SKILL_TOTAL_BYTES as u64 {
                return Err(format!("`{skill_id}` exceeds the {} MiB total size limit", MAX_SKILL_TOTAL_BYTES / (1024 * 1024)));
            }
        }
        entries.push((entry.path.as_str(), rel));
    }
    if !entries.iter().any(|(_, rel)| *rel == "SKILL.md") {
        return Err(format!("`{skill_id}` has no SKILL.md"));
    }
    Ok(entries)
}

/// One file's contents from `raw.githubusercontent.com` pinned to `sha`, capped at `max_bytes`.
async fn fetch_raw(client: &reqwest::Client, owner: &str, repo: &str, sha: &str, path: &str, max_bytes: usize) -> Result<(String, usize), String> {
    let url = raw_url(owner, repo, sha, path);
    let mut resp = client.get(&url).send().await.map_err(|e| format!("could not read {path}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub answered {} for {path}", resp.status()));
    }
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(format!("`{path}` exceeds size limit"));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| format!("could not read {path}: {e}"))? {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("`{path}` exceeds size limit"));
        }
        buf.extend_from_slice(&chunk);
    }
    let len = buf.len();
    Ok((String::from_utf8_lossy(&buf).into_owned(), len))
}

/// Every file of `skill` (`source` is `owner/repo`), each relative to the skill's folder, so
/// it can be read, then written to a skills folder. Errors when the repo cannot be read,
/// the skill has no `SKILL.md`, or limits are exceeded.
pub async fn fetch_skill_files(client: &reqwest::Client, skill: &Skill) -> Result<Vec<SkillFile>, String> {
    let (owner, repo) = parse_source(&skill.source)?;
    if !valid_segment(&skill.skill_id) {
        return Err(format!("invalid skill id `{}`", skill.skill_id));
    }
    let commit_sha = fetch_head_commit_sha(client, owner, repo).await?;
    let tree = fetch_tree(client, owner, repo, &commit_sha).await?;
    let repo_label = format!("{owner}/{repo}");
    let entries = select_skill_entries(&tree, &repo_label, &skill.skill_id)?;
    let mut files = Vec::with_capacity(entries.len());
    let mut total_bytes: usize = 0;
    for (full_path, rel) in entries {
        let remaining = MAX_SKILL_TOTAL_BYTES.saturating_sub(total_bytes);
        let max_for_file = MAX_SKILL_FILE_BYTES.min(remaining);
        let (contents, len) = fetch_raw(client, owner, repo, &commit_sha, full_path, max_for_file).await?;
        total_bytes = total_bytes.saturating_add(len);
        files.push(SkillFile { path: rel.to_string(), contents });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEARCH: &str = r#"{"query":"react native","searchType":"semantic","skills":[
        {"id":"vercel-labs/agent-skills/vercel-react-native-skills","source":"vercel-labs/agent-skills","skillId":"vercel-react-native-skills","name":"vercel-react-native-skills","installs":294293},
        {"id":"software-mansion/argent/argent-react-native-optimization","source":"software-mansion/argent","skillId":"argent-react-native-optimization","name":"argent-react-native-optimization","installs":34065},
        {"id":"google-labs-code/stitch-skills/stitchreact-native","source":"google-labs-code/stitch-skills","skillId":"stitchreact-native","name":"stitch::react-native","installs":10973}
    ]}"#;

    #[test]
    fn a_search_parses_into_skills_with_their_id_source_and_installs() {
        let skills = parse_search(SEARCH).unwrap();
        assert_eq!(skills.len(), 3);
        assert_eq!(skills[0].skill_id, "vercel-react-native-skills");
        assert_eq!(skills[0].source, "vercel-labs/agent-skills");
        assert_eq!(skills[0].installs, 294293);
        assert_eq!(skills[2].name, "stitch::react-native", "a display name may differ from the id");
        assert_eq!(skills[2].skill_id, "stitchreact-native");
    }

    #[test]
    fn a_limit_of_github_is_said_in_words() {
        assert!(github_said(reqwest::StatusCode::FORBIDDEN).contains("Try again"));
        assert_eq!(github_said(reqwest::StatusCode::BAD_GATEWAY), "GitHub answered 502 Bad Gateway");
    }

    #[test]
    fn an_unreadable_body_is_an_error() {
        assert!(parse_search("not json").is_err());
        assert!(parse_search("{\"skills\":\"nope\"}").is_err());
    }

    #[test]
    fn the_skill_folder_is_the_shortest_path_to_its_skill_md() {
        let paths = [
            "README.md",
            "skills/web-design/SKILL.md",
            "skills/web-design/references/colors.md",
            "docs/web-design/SKILL.md",
            "other/SKILL.md",
        ];
        assert_eq!(locate_prefix(&paths, "web-design"), Some("skills/web-design"));
        let root = ["react-native/SKILL.md", "react-native/README.md"];
        assert_eq!(locate_prefix(&root, "react-native"), Some("react-native"));
        assert_eq!(locate_prefix(&paths, "missing"), None);
    }

    #[test]
    fn tree_requires_valid_commit_sha_and_pins_raw_urls() {
        assert!(parse_tree(r#"{"sha":"../main","tree":[]}"#).is_err());
        assert!(parse_tree(r#"{"sha":"","tree":[]}"#).is_err());
        let tree = parse_tree(r#"{"sha":"deadbeef1234","tree":[{"path":"skills/s/SKILL.md","type":"blob","size":10}]}"#).unwrap();
        let url = raw_url("owner", "repo", &tree.sha, "skills/s/SKILL.md");
        assert_eq!(url, "https://raw.githubusercontent.com/owner/repo/deadbeef1234/skills/s/SKILL.md");
        assert!(!url.contains("/HEAD/"));
    }

    #[test]
    fn skill_entry_selection_enforces_file_count_per_file_and_total_limits() {
        let too_many: Vec<TreeEntry> = std::iter::once(TreeEntry { path: "skills/s/SKILL.md".into(), kind: "blob".into(), mode: None, size: Some(10) })
            .chain((0..MAX_SKILL_FILES).map(|i| TreeEntry { path: format!("skills/s/f{i}.txt"), kind: "blob".into(), mode: None, size: Some(10) }))
            .collect();
        let tree = TreeResponse { sha: "abc1234".into(), truncated: false, tree: too_many };
        assert!(select_skill_entries(&tree, "o/r", "s").unwrap_err().contains("maximum"));

        let oversized_file = TreeResponse {
            sha: "abc1234".into(),
            truncated: false,
            tree: vec![
                TreeEntry { path: "skills/s/SKILL.md".into(), kind: "blob".into(), mode: None, size: Some(10) },
                TreeEntry { path: "skills/s/big.bin".into(), kind: "blob".into(), mode: None, size: Some((MAX_SKILL_FILE_BYTES + 1) as u64) },
            ],
        };
        assert!(select_skill_entries(&oversized_file, "o/r", "s").unwrap_err().contains("per-file"));

        let chunk = (MAX_SKILL_FILE_BYTES - 1024) as u64;
        let too_large_total = TreeResponse {
            sha: "abc1234".into(),
            truncated: false,
            tree: std::iter::once(TreeEntry { path: "skills/s/SKILL.md".into(), kind: "blob".into(), mode: None, size: Some(10) })
                .chain((0..10).map(|i| TreeEntry { path: format!("skills/s/part{i}.txt"), kind: "blob".into(), mode: None, size: Some(chunk) }))
                .collect(),
        };
        assert!(select_skill_entries(&too_large_total, "o/r", "s").unwrap_err().contains("total size"));
    }

    #[test]
    fn truncated_tree_response_is_rejected() {
        let body = r#"{"sha":"deadbeef1234","truncated":true,"tree":[{"path":"skills/s/SKILL.md","type":"blob","size":10}]}"#;
        assert!(parse_tree(body).unwrap_err().contains("truncated"));
    }

    #[test]
    fn symlink_tree_entries_are_skipped() {
        let tree = parse_tree(
            r#"{"sha":"deadbeef1234","truncated":false,"tree":[
                {"path":"skills/s/SKILL.md","type":"blob","mode":"100644","size":10},
                {"path":"skills/s/secret","type":"blob","mode":"120000","size":20}
            ]}"#,
        )
        .unwrap();
        let entries = select_skill_entries(&tree, "o/r", "s").unwrap();
        assert_eq!(entries, vec![("skills/s/SKILL.md", "SKILL.md")]);

        let symlink_only = parse_tree(
            r#"{"sha":"deadbeef1234","truncated":false,"tree":[
                {"path":"skills/s/SKILL.md","type":"blob","mode":"120000","size":10}
            ]}"#,
        )
        .unwrap();
        assert!(select_skill_entries(&symlink_only, "o/r", "s").is_err());
    }

    #[test]
    fn bad_owner_repo_ref_or_path_segments_are_rejected() {
        for bad in [".", "..", "owner/.", "owner/..", "owner/repo?x=1", "owner/repo#frag", "owner/repo name", "owner/repo\n", "owner/repo/extra"] {
            assert!(parse_source(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_source("vercel-labs/skills").unwrap(), ("vercel-labs", "skills"));

        for bad_ref in ["", ".", "..", "heads/../main", "main?x=1", "main#a", "main branch", "main\x00"] {
            assert!(validate_ref(bad_ref).is_err(), "{bad_ref}");
        }

        for bad_path in [".", "..", "skills/s/..", "skills/s/.", "skills/s/file?q=1", "skills/s/file#frag", "skills/s/a b", "skills/s/a\nb"] {
            let tree = TreeResponse {
                sha: "deadbeef1234".into(),
                truncated: false,
                tree: vec![
                    TreeEntry { path: "skills/s/SKILL.md".into(), kind: "blob".into(), mode: None, size: Some(10) },
                    TreeEntry { path: bad_path.into(), kind: "blob".into(), mode: None, size: Some(10) },
                ],
            };
            if bad_path.starts_with("skills/s/") {
                assert!(select_skill_entries(&tree, "o/r", "s").is_err(), "{bad_path}");
            }
            assert!(validate_path(bad_path).is_err(), "{bad_path}");
        }
    }
}

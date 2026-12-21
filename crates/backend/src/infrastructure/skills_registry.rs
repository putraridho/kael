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
}

#[derive(Debug, Deserialize)]
struct TreeResponse {
    tree: Vec<TreeEntry>,
}

const BASE: &str = "https://skills.sh/api";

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

/// The most installed skills, for browsing without a search. Gives up sooner than the other
/// calls, since the local skill list waits on it.
pub async fn fetch_popular(client: &reqwest::Client) -> Result<Vec<Skill>, String> {
    fetch_listing(client.get(format!("{BASE}/skills/all-time/0")).timeout(Duration::from_secs(5))).await
}

/// Whether the leaderboard may be listed: `JEV_SKILLS_REGISTRY=off` keeps `/skill` offline.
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

/// The blob paths of a repo's `HEAD` (`{path, kind}`), or why it could not be read.
async fn fetch_tree(client: &reqwest::Client, owner: &str, repo: &str) -> Result<Vec<TreeEntry>, String> {
    let url = format!("https://api.github.com/repos/{owner}/{repo}/git/trees/HEAD");
    let resp = client.get(&url).query(&[("recursive", "1")]).send().await.map_err(|e| format!("could not reach GitHub: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err(format!("{owner}/{repo} is not a public repository"));
    }
    if !resp.status().is_success() {
        return Err(format!("GitHub answered {}", resp.status()));
    }
    let body = resp.text().await.map_err(|e| format!("could not read GitHub's answer: {e}"))?;
    serde_json::from_str::<TreeResponse>(&body).map(|r| r.tree).map_err(|e| format!("GitHub's tree was unreadable: {e}"))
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

/// One file's contents from `raw.githubusercontent.com`, as text (lossy, so a stray non-UTF-8
/// file does not fail the whole install).
async fn fetch_raw(client: &reqwest::Client, owner: &str, repo: &str, path: &str) -> Result<String, String> {
    let url = format!("https://raw.githubusercontent.com/{owner}/{repo}/HEAD/{path}");
    let resp = client.get(&url).send().await.map_err(|e| format!("could not read {path}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub answered {} for {path}", resp.status()));
    }
    let bytes = resp.bytes().await.map_err(|e| format!("could not read {path}: {e}"))?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// Every file of `skill` (`source` is `owner/repo`), each relative to the skill's folder, so
/// it can be written under `.jev/skills/<skill_id>/`. Errors when the repo cannot be read or
/// the skill has no `SKILL.md`.
pub async fn fetch_skill_files(client: &reqwest::Client, skill: &Skill) -> Result<Vec<SkillFile>, String> {
    let (owner, repo) = skill.source.split_once('/').ok_or_else(|| format!("`{}` is not a `owner/repo` source", skill.source))?;
    let tree = fetch_tree(client, owner, repo).await?;
    let paths: Vec<&str> = tree.iter().map(|e| e.path.as_str()).collect();
    let Some(prefix) = locate_prefix(&paths, &skill.skill_id) else {
        return Err(format!("{owner}/{repo} has no skill named `{}`", skill.skill_id));
    };
    let mut files = Vec::new();
    for entry in &tree {
        if entry.kind != "blob" {
            continue;
        }
        let Some(rel) = entry.path.strip_prefix(prefix).and_then(|r| r.strip_prefix('/')) else {
            continue;
        };
        if rel.contains("..") || rel.is_empty() {
            continue;
        }
        let contents = fetch_raw(client, owner, repo, &entry.path).await?;
        files.push(SkillFile { path: rel.to_string(), contents });
    }
    if !files.iter().any(|f| f.path == "SKILL.md") {
        return Err(format!("`{}` has no SKILL.md", skill.skill_id));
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
}

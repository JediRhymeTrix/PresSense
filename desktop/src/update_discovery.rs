//! Candidate discovery only. Response bytes, release IDs and the immutable flag
//! are not release authority; only the separate verifier can authorize a bundle.
use semver::Version;
use serde::{de::DeserializeOwned, Deserialize};
use std::{collections::BTreeSet, sync::atomic::{AtomicBool, Ordering}, time::Instant};

pub(crate) const HOST: &str = "api.github.com";
const API: &str = "https://api.github.com";
const REPO: &str = "/repos/JediRhymeTrix/PresSense";
const PUBLIC: &str = "https://github.com/JediRhymeTrix/PresSense/releases/tag/";
const REPOSITORY_ID: u64 = 1480203745;
const PAGE_LEN: usize = 20;
const PAGES: u8 = 3;
const MAX_LIST: usize = 512 * 1024;
const MAX_OBJECT: usize = 256 * 1024;
const MAX_CHANGELOG: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Error { Cancelled, TimedOut, Transfer, BadResponse, TooLarge, Malformed, WrongIdentity, Duplicate, Incomplete }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channel { Stable, Beta, Alpha }

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Candidate {
    tag: String,
    version: Version,
    release_id: u64,
    immutable_hint: bool,
    changelog: String,
    update_index_id: Option<u64>,
    manual_archives: std::collections::BTreeMap<String, u64>,
}

impl Candidate {
    pub(crate) fn tag(&self) -> &str { &self.tag }
    pub(crate) fn version(&self) -> &Version { &self.version }
    pub(crate) fn release_id(&self) -> u64 { self.release_id }
    pub(crate) fn immutable_hint(&self) -> bool { self.immutable_hint }
    /// Display as plain text only, not as Markdown, HTML, or automatic links.
    pub(crate) fn changelog(&self) -> &str { &self.changelog }
    pub(crate) fn release_page(&self) -> String { format!("{PUBLIC}{}", self.tag) }
    #[cfg(any(test, target_os = "macos", target_os = "linux"))]
    pub(crate) fn manual_checksum(&self) -> Option<String> {
        (!self.manual_archives.is_empty()).then(|| format!(
            "https://github.com/JediRhymeTrix/PresSense/releases/download/{}/SHA256SUMS",self.tag))
    }
    #[cfg(any(test, target_os = "macos", target_os = "linux"))]
    pub(crate) fn manual_archive_size(&self, name: &str) -> Option<u64> {
        self.manual_archives.get(name).copied()
    }
    #[cfg(any(test, target_os = "macos", target_os = "linux"))]
    pub(crate) fn manual_download(&self, name: &str) -> Option<String> {
        self.manual_archives.contains_key(name).then(|| format!(
            "https://github.com/JediRhymeTrix/PresSense/releases/download/{}/{}", self.tag, name))
    }
}

// The adapter may only open HTTPS on HOST, for path() as provided. No redirect,
// retry, cookies, Authorization, caller URL, Link, or automatic decompression.
// Reject redirect as a status (before a second request), and stop reading at the
// specified cap. Keep TLS certificate validation enabled.
#[derive(Debug, Clone)]
pub(crate) struct Request {
    path: String,
    limit: usize,
    kind: &'static str,
    value: String,
}
impl Request {
    fn new(kind: &'static str, value: String, path: String, limit: usize) -> Self {
        Self { kind, value, path, limit }
    }

    /// Serialize only the fixed operation and validated selector, never a URL.
    /// The owner still enforces its own absolute deadline and can kill/reap the
    /// exact helper; the helper's relative timeout is additional containment.
    pub(crate) fn wire_command(&self, scope: &Scope<'_>) -> Result<Vec<u8>, Error> {
        scope.check()?;
        let millis = scope.deadline.saturating_duration_since(Instant::now()).as_millis().min(8_000) as u64;
        if millis == 0 { return Err(Error::TimedOut); }
        serde_json::to_vec(&serde_json::json!({"kind":self.kind,"value":self.value,"timeout_ms":millis}))
            .map_err(|_| Error::Malformed)
    }
    pub(crate) fn path(&self) -> &str { &self.path }
    pub(crate) fn host(&self) -> &str { HOST }
    pub(crate) fn limit(&self) -> usize { self.limit }
    pub(crate) fn url(&self) -> String { format!("{API}{}", self.path) }
}

pub(crate) struct Response {
    pub status: u16,
    pub final_url: String,
    pub body: Vec<u8>,
}

pub(crate) struct Scope<'a> {
    pub stop: &'a AtomicBool,
    pub deadline: Instant,
}
impl Scope<'_> {
    pub(crate) fn check(&self) -> Result<(), Error> {
        if self.stop.load(Ordering::Acquire) { return Err(Error::Cancelled); }
        if Instant::now() >= self.deadline { return Err(Error::TimedOut); }
        Ok(())
    }
}

// Only invoked by an explicit updater job. Adapter owns bounded I/O and checks
// cancellation/deadline while waiting or reading; caller also checks before any
// result can escape. Helpers below do not create a thread, timer, or client.
pub(crate) type Reader<'a> = dyn FnMut(&Request, &Scope<'_>) -> Result<Response, Error> + 'a;
fn fetch(read: &mut Reader<'_>, scope: &Scope<'_>, request: Request) -> Result<Vec<u8>, Error> {
    scope.check()?;
    let response = read(&request, scope);
    scope.check()?;
    let response = response?;
    if response.status != 200 || response.final_url != request.url() { return Err(Error::BadResponse); }
    if response.body.len() > request.limit() { return Err(Error::TooLarge); }
    Ok(response.body)
}
fn json<T: DeserializeOwned>(body: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(body).map_err(|_| Error::Malformed)
}
fn repository(read: &mut Reader<'_>, scope: &Scope<'_>) -> Result<(), Error> {
    #[derive(Deserialize)]
    struct Repo { id: u64, full_name: String, private: bool, fork: bool }
    let record: Repo = json(&fetch(read, scope, Request::new("repo", String::new(), REPO.into(), MAX_OBJECT))?)?;
    if record.id != REPOSITORY_ID || record.full_name != "JediRhymeTrix/PresSense" || record.private || record.fork {
        return Err(Error::WrongIdentity);
    }
    scope.check()
}

#[derive(Deserialize)]
struct Release {
    id: u64,
    tag_name: String,
    html_url: String,
    draft: bool,
    prerelease: bool,
    #[serde(default)]
    immutable: bool,
    published_at: Option<String>,
    body: Option<String>,
    #[serde(default)]
    assets: Option<AssetList>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum AssetList {
    Valid(Vec<Asset>),
    Malformed(serde::de::IgnoredAny),
}
#[derive(Deserialize)]
struct Asset { id: u64, name: String, state: String, size: u64, browser_download_url: String }

fn version_of(tag: &str) -> Option<(Version, Channel)> {
    if tag.len() > 64 { return None; }
    let v = Version::parse(tag.strip_prefix('v')?).ok()?;
    if !v.build.is_empty() || format!("v{v}") != tag { return None; }
    use crate::app_update_policy::{release_channel, Channel as Track};
    let channel = match release_channel(&v)? {
        Track::Stable => Channel::Stable,
        Track::Beta => Channel::Beta,
        Track::Alpha => Channel::Alpha,
    };
    Some((v, channel))
}
fn allowed(selected: Channel, actual: Channel) -> bool {
    selected == actual || actual == Channel::Stable || selected == Channel::Alpha
}
fn timestamp(stamp: &str) -> bool {
    let bytes = stamp.as_bytes();
    bytes.len() == 20 && bytes.iter().enumerate().all(|(idx, b)| match idx {
        4 | 7 => *b == b'-', 10 => *b == b'T', 13 | 16 => *b == b':', 19 => *b == b'Z',
        _ => b.is_ascii_digit(),
    })
}
fn asset_name(name: &str) -> bool {
    (1..=127).contains(&name.len()) && !name.starts_with('.') &&
        name.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}
fn inert_changelog(body: String) -> String {
    let mut result = String::new();
    for ch in body.chars() {
        if result.len() + ch.len_utf8() > MAX_CHANGELOG { break; }
        if (!ch.is_control() || matches!(ch, '\n' | '\t')) &&
            !matches!(ch, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') {
            result.push(ch);
        }
    }
    result
}
fn update_index(row: &Release, seen_ids: &mut BTreeSet<u64>) -> Result<Option<u64>, Error> {
    let Some(AssetList::Valid(inventory)) = &row.assets else { return Err(Error::Malformed); };
    if inventory.len() > 64 { return Err(Error::TooLarge); }
    let mut seen_names = BTreeSet::new();
    let mut index = None;
    for asset in inventory {
        if !asset_name(&asset.name) || asset.id == 0 { return Err(Error::Malformed); }
        if !seen_names.insert(asset.name.to_ascii_lowercase()) || !seen_ids.insert(asset.id) { return Err(Error::Duplicate); }
        if asset.browser_download_url != format!(
            "https://github.com/JediRhymeTrix/PresSense/releases/download/{}/{}", row.tag_name, asset.name
        ) { return Err(Error::WrongIdentity); }
        if asset.name == "update-index.json" && asset.state == "uploaded" &&
            asset.size > 0 && asset.size <= MAX_OBJECT as u64 {
            index = Some(asset.id);
        }
    }
    Ok(index)
}

/// Bounded public release census. The cap is deliberate: incomplete inventory
/// cannot silently choose an older result on a long or changing release list.
/// Element zero is the newest official candidate, not the newest verified one;
/// an absent/failed sidecar for it must not silently substitute an older row.
pub(crate) fn discover(read: &mut Reader<'_>, scope: &Scope<'_>, installed: &Version,
                       selected: Channel) -> Result<Vec<Candidate>, Error> {
    repository(read, scope)?;
    let mut tags = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut assets = BTreeSet::new();
    let mut result = Vec::new();
    for page in 1..=PAGES {
        let rows: Vec<Release> = json(&fetch(read, scope,
            Request::new("releases", page.to_string(), format!("{REPO}/releases?per_page={PAGE_LEN}&page={page}"), MAX_LIST))?)?;
        let count = rows.len();
        if count > PAGE_LEN { return Err(Error::TooLarge); }
        for row in rows {
            scope.check()?;
            if row.draft { continue; }
            let Some((version, actual)) = version_of(&row.tag_name) else { continue; };
            // Skip unrelated historical and channel rows before validating their assets.
            if !version.cmp_precedence(installed).is_gt() || !allowed(selected, actual) { continue; }
            // GitHub's prerelease opt-in may change at beta promotion, but
            // SemVer channel admission never changes with that metadata.
            // Stable releases cannot be staged through this beta exception;
            // alpha and release candidates retain their explicit prerelease requirement.
            let beta_tag = actual == Channel::Beta && version.pre.as_str().starts_with("beta.");
            if row.id == 0 || !row.published_at.as_deref().is_some_and(timestamp) ||
                (!beta_tag && row.prerelease != (actual != Channel::Stable)) {
                return Err(Error::Malformed);
            }
            if row.html_url != format!("{PUBLIC}{}", row.tag_name) { return Err(Error::WrongIdentity); }
            if !tags.insert(row.tag_name.clone()) || !ids.insert(row.id) { return Err(Error::Duplicate); }
            let update_index_id = update_index(&row, &mut assets)?;
            let allowed_names = ["macos-arm64.tar.gz","linux-x64.tar.gz"]
                .map(|suffix| format!("PresSense-{}-{suffix}", row.tag_name));
            let manual_archives = match &row.assets {
                Some(AssetList::Valid(rows)) if rows.iter().any(|asset|
                    asset.name == "SHA256SUMS" && asset.state == "uploaded" && asset.size > 0) =>
                    rows.iter().filter(|asset| asset.state == "uploaded"
                        && asset.size > 0 && allowed_names.contains(&asset.name))
                    .map(|asset| (asset.name.clone(),asset.size)).collect(),
                _ => std::collections::BTreeMap::new(),
            };
            result.push(Candidate {
                tag: row.tag_name, version, release_id: row.id, immutable_hint: row.immutable,
                changelog: inert_changelog(row.body.unwrap_or_default()), update_index_id, manual_archives,
            });
        }
        if count < PAGE_LEN {
            result.sort_unstable_by(|a, b| b.version.cmp_precedence(&a.version));
            scope.check()?;
            return Ok(result);
        }
    }
    Err(Error::Incomplete)
}

fn object_id(value: &str, count: usize) -> bool {
    value.len() == count && value.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
        && value.bytes().any(|b| b != b'0')
}
#[derive(Deserialize)]
struct TagObject { #[serde(rename="type")] kind: String, sha: String }

/// Resolve an install candidate to its full source commit. This is discovery:
/// the verifier must still prove a protected, immutable release/tag, identity,
/// provenance, and artifact digest independently.
pub(crate) fn resolve_tag(read: &mut Reader<'_>, scope: &Scope<'_>, tag: &str) -> Result<String, Error> {
    if version_of(tag).is_none() { return Err(Error::Malformed); }
    #[derive(Deserialize)]
    struct Ref { #[serde(rename="ref")] name: String, object: TagObject }
    let canonical = format!("refs/tags/{tag}");
    let found: Ref = json(&fetch(read, scope, Request::new("tag-ref", tag.into(), format!("{REPO}/git/ref/tags/{tag}"), MAX_OBJECT))?)?;
    if found.name != canonical { return Err(Error::WrongIdentity); }
    let mut object = found.object;
    let mut seen = BTreeSet::new();
    for hop in 0..=2 {
        scope.check()?;
        if !object_id(&object.sha, 40) { return Err(Error::Malformed); }
        if object.kind == "commit" { return Ok(object.sha); }
        if object.kind != "tag" || hop == 2 { return Err(Error::Incomplete); }
        if !seen.insert(object.sha.clone()) { return Err(Error::Duplicate); }
        #[derive(Deserialize)]
        struct Annotated { tag: String, sha: String, object: TagObject }
        let next: Annotated = json(&fetch(read, scope, Request::new("annotated-tag", object.sha.clone(), format!("{REPO}/git/tags/{}", object.sha), MAX_OBJECT))?)?;
        if next.sha != object.sha || next.tag != tag { return Err(Error::WrongIdentity); }
        object = next.object;
    }
    Err(Error::Incomplete)
}

/// The listed sidecar asset path, never remotely supplied. Its download needs
/// a separate validated CDN policy; the discovery adapter follows no redirects.
pub(crate) fn update_index_request(candidate: &Candidate) -> Option<Request> {
    let id = candidate.update_index_id?;
    Some(Request::new("asset-meta", id.to_string(), format!("{REPO}/releases/assets/{id}"), MAX_OBJECT))
}

pub(crate) fn attestation_response(read: &mut Reader<'_>, scope: &Scope<'_>, local_sha256: &str)
    -> Result<Vec<u8>, Error> {
    if !object_id(local_sha256, 64) { return Err(Error::Malformed); }
    fetch(read, scope, Request::new("attestations", local_sha256.into(), format!("{REPO}/attestations/sha256:{local_sha256}"), MAX_OBJECT))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{collections::VecDeque, time::Duration};

    fn repo(id: u64) -> Vec<u8> {
        json!({"id":id,"full_name":"JediRhymeTrix/PresSense","private":false,"fork":false})
            .to_string().into_bytes()
    }
    fn release(tag: &str, id: u64) -> serde_json::Value {
        json!({"id":id,"tag_name":tag,"html_url":format!("{PUBLIC}{tag}"),"draft":false,
            "immutable":true,"prerelease":tag.contains('-'),"published_at":"2026-12-01T12:30:00Z",
            "body":"Release\u{202e}\u{0000}\nPlain notes",
            "assets":[{"id":id+1000,"name":"update-index.json","size":720,"state":"uploaded",
                "browser_download_url":format!("https://github.com/JediRhymeTrix/PresSense/releases/download/{tag}/update-index.json")} ]})
    }
    fn collect(selected: Channel, rows: Vec<serde_json::Value>) -> Result<Vec<Candidate>, Error> {
        collect_installed(selected, "0.2.0-alpha.17", rows)
    }
    fn collect_installed(selected: Channel, installed: &str, rows: Vec<serde_json::Value>) -> Result<Vec<Candidate>, Error> {
        let cut = Instant::now() + Duration::from_secs(2);
        let stop = AtomicBool::new(false);
        let gate = Scope { stop: &stop, deadline: cut };
        let mut queue = VecDeque::from([repo(REPOSITORY_ID), serde_json::to_vec(&rows).unwrap()]);
        let mut calls = 0;
        let result = discover(&mut |req, checked| {
            checked.check()?;
            assert_eq!(req.host(), "api.github.com");
            calls += 1;
            let wire: serde_json::Value = json(&req.wire_command(checked)?)?;
            assert_eq!(wire["kind"], if calls == 1 {"repo"} else {"releases"});
            assert_eq!(wire["value"], if calls == 1 {""} else {"1"});
            assert!((1..=2000).contains(&wire["timeout_ms"].as_u64().unwrap()));
            assert!(wire.get("url").is_none());
            assert_eq!(req.path(), if calls == 1 {REPO} else {"/repos/JediRhymeTrix/PresSense/releases?per_page=20&page=1"});
            Ok(Response { status: 200, final_url: req.url(), body: queue.pop_front().unwrap() })
        }, &gate, &Version::parse(installed).unwrap(), selected);
        assert_eq!(calls, 2);
        result
    }

    #[test]
    fn signed_hotfix_discovery_orders_the_single_dotted_alpha_without_replay() {
        let before = "0.2.0-alpha.19";
        let fix = "0.2.0-alpha.19.1";
        let after = "0.2.0-alpha.20";
        let rows = || vec![release("v0.2.0-alpha.19.1", 3), release("v0.2.0-alpha.19", 1),
                            release("v0.2.0-alpha.20", 2)];
        let found = collect_installed(Channel::Alpha, before, rows()).unwrap();
        assert_eq!(found.iter().map(Candidate::tag).collect::<Vec<_>>(),
                   ["v0.2.0-alpha.20", "v0.2.0-alpha.19.1"]);
        assert_eq!(collect_installed(Channel::Alpha, fix, rows()).unwrap().len(), 1);
        assert!(collect_installed(Channel::Alpha, after, rows()).unwrap().is_empty());
        assert!(collect_installed(Channel::Beta, before, rows()).unwrap().is_empty());
        assert!(collect_installed(Channel::Stable, before, rows()).unwrap().is_empty());
        assert_eq!(collect_installed(Channel::Beta, after, vec![release("v0.2.0-beta.1", 4)])
                   .unwrap()[0].tag(), "v0.2.0-beta.1");
        for tag in ["v0.2.0-alpha.19.01", "v0.2.0-alpha.019.1", "v0.2.0-alpha.19.1+meta",
                    "v0.2.0-alpha.19.2", "v0.2.0-beta.19.1", "v0.2.1-alpha.19.1",
                    "v0.2.0-alpha.19.1.0", "V0.2.0-alpha.19.1"] {
            assert!(version_of(tag).is_none(), "{tag}");
        }
    }

    #[test]
    fn manual_download_requires_exact_uploaded_canonical_current_archive() {
        let name="PresSense-v0.2.0-macos-arm64.tar.gz";
        let url=format!("https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0/{name}");
        let mut row=release("v0.2.0",9);
        let asset=json!({"id":1111,"name":name,"state":"uploaded","size":1234,"browser_download_url":url});
        row["assets"].as_array_mut().unwrap().push(asset);
        assert!(collect(Channel::Stable,vec![row.clone()]).unwrap()[0].manual_download(name).is_none());
        let checksum=json!({"id":1112,"name":"SHA256SUMS","state":"uploaded","size":96,
            "browser_download_url":"https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0/SHA256SUMS"});
        for (field,value) in [("size",json!(0)),("state",json!("new")),("name",json!("sha256sums"))] {
            let mut invalid=row.clone();
            let mut companion=checksum.clone();
            companion[field]=value;
            if field=="name" { companion["browser_download_url"]=json!(
                "https://github.com/JediRhymeTrix/PresSense/releases/download/v0.2.0/sha256sums"); }
            invalid["assets"].as_array_mut().unwrap().push(companion);
            assert!(collect(Channel::Stable,vec![invalid]).unwrap()[0].manual_download(name).is_none());
        }
        row["assets"].as_array_mut().unwrap().insert(0,checksum);
        let found=collect(Channel::Stable,vec![row.clone()]).unwrap();
        assert_eq!(found[0].manual_download(name),Some(url));
        assert!(found[0].manual_download("PresSense-v0.2.0-linux-x64.tar.gz").is_none());
        row["assets"].as_array_mut().unwrap().last_mut().unwrap()["state"]=json!("new");
        assert!(collect(Channel::Stable,vec![row.clone()]).unwrap()[0].manual_download(name).is_none());
        row["assets"].as_array_mut().unwrap().last_mut().unwrap()["browser_download_url"]=json!("https://other.example/download");
        assert_eq!(collect(Channel::Stable,vec![row]),Err(Error::WrongIdentity));
    }

    #[test]
    fn strict_mixed_channels_and_no_downgrade() {
        let rows = vec![release("v0.2.0-alpha.19", 1), release("v0.2.0", 2),
            release("v0.2.1-rc.1", 3), release("v0.2.0-alpha.16", 4)];
        for (channel, expected) in [(Channel::Stable, vec!["v0.2.0"]),
            (Channel::Beta, vec!["v0.2.1-rc.1","v0.2.0"]),
            (Channel::Alpha, vec!["v0.2.1-rc.1","v0.2.0","v0.2.0-alpha.19"])] {
            let found = collect(channel, rows.clone()).unwrap();
            assert_eq!(found.iter().map(|c| c.tag()).collect::<Vec<_>>(), expected);
            assert!(found[0].immutable_hint());
            assert!(found[0].version() > &Version::parse("0.2.0-alpha.17").unwrap());
            assert_eq!(found[0].changelog(), "Release\nPlain notes");
            assert!(found[0].release_page().starts_with(PUBLIC));
            assert_eq!(update_index_request(&found[0]).unwrap().url(),
                format!("{API}{REPO}/releases/assets/{}", found[0].release_id() + 1000));
        }
        for tag in ["v0.2.0-preview.1", "v0.2.0-alpha.01", "v0.2.0-alpha.1000000000", "old-nightly"] {
            let mut historical = release(tag, 7);
            historical["assets"] = json!({"unrecognized":"old asset schema"});
            let found = collect(Channel::Alpha, vec![historical, release("v0.2.0-alpha.19", 9)]).unwrap();
            assert_eq!(found.len(), 1);
            assert_eq!(found[0].tag(), "v0.2.0-alpha.19");
        }
        let mut other_channel = release("v0.2.1-alpha.1", 1);
        let mut old = release("v0.1.0", 2);
        other_channel["assets"] = json!([{"wrong":"shape"}]);
        old["assets"] = serde_json::Value::Null;
        let mut newest = release("v0.2.4", 3);
        newest["assets"] = json!([]);
        let mixed = collect(Channel::Stable, vec![release("v0.2.0", 4), newest, other_channel, old]).unwrap();
        assert_eq!(mixed.len(), 2);
        assert_eq!(mixed[0].tag(), "v0.2.4");
        assert!(update_index_request(&mixed[0]).is_none()); // Do not offer the older index in its place.
        let mut bad_eligible = release("v0.2.4", 3);
        bad_eligible["assets"] = json!([{"wrong":"shape"}]);
        assert_eq!(collect(Channel::Stable, vec![bad_eligible]), Err(Error::Malformed));
        let mut draft = release("v999.0.0", 1);
        draft["draft"] = json!(true);
        assert!(collect(Channel::Alpha, vec![draft]).unwrap().is_empty());
    }

    #[test]
    fn promoted_beta_is_same_candidate_not_stable_or_a_second_install() {
        let staged = release("v0.2.0-beta.2", 18);
        let mut promoted = staged.clone();
        promoted["prerelease"] = json!(false);
        let prior = collect(Channel::Beta, vec![staged.clone()]).unwrap();
        let final_release = collect(Channel::Beta, vec![promoted.clone()]).unwrap();
        assert_eq!(prior, final_release);
        assert_eq!(final_release[0].tag(), "v0.2.0-beta.2");
        assert!(collect(Channel::Stable, vec![staged.clone(), promoted.clone()]).unwrap().is_empty());
        assert_eq!(collect(Channel::Beta, vec![staged, promoted.clone()]), Err(Error::Duplicate));
        for installed in ["0.2.0-beta.2", "0.2.0-beta.3", "0.2.0"] {
            assert!(collect_installed(Channel::Beta, installed, vec![promoted.clone()]).unwrap().is_empty());
        }
        for tag in ["v0.2.0-alpha.21", "v0.2.0-rc.1"] {
            let mut wrong = release(tag, 19);
            wrong["prerelease"] = json!(false);
            assert_eq!(collect(Channel::Alpha, vec![wrong]), Err(Error::Malformed));
        }
        let mut false_stable = release("v0.2.0", 20);
        false_stable["prerelease"] = json!(true);
        assert_eq!(collect(Channel::Stable, vec![false_stable]), Err(Error::Malformed));
    }

    #[test]
    fn rejects_lookalike_repo_malformed_duplicate_and_big_payloads() {
        let stop = AtomicBool::new(false);
        let gate = Scope { stop: &stop, deadline: Instant::now() + Duration::from_secs(2) };
        let v = Version::parse("0.0.0").unwrap();
        for (body, expected) in [(repo(7), Error::WrongIdentity), (b"{".to_vec(), Error::Malformed),
          (vec![b'x'; MAX_OBJECT + 1], Error::TooLarge)] {
            assert_eq!(discover(&mut |req, _| Ok(Response {
                status: 200, final_url: req.url(), body: body.clone(),
            }), &gate, &v, Channel::Stable), Err(expected));
        }
        for (status, url) in [(302, format!("{API}{REPO}")),
            (200, format!("{API}.other.example{REPO}")),
            (200, format!("{API}{REPO}/")),
            (200, format!("http://{HOST}{REPO}"))] {
            assert_eq!(discover(&mut |_, _| Ok(Response {
                status, final_url: url.clone(), body: repo(REPOSITORY_ID),
            }), &gate, &v, Channel::Stable), Err(Error::BadResponse));
        }
        let release_good = release("v0.2.0", 1);
        let mut malicious = release_good.clone();
        malicious["assets"][0]["browser_download_url"] = json!("https://release-assets.githubusercontent.com/redirect");
        assert_eq!(collect(Channel::Stable, vec![malicious]), Err(Error::WrongIdentity));
        let mut asset_dupe = release_good.clone();
        asset_dupe["assets"].as_array_mut().unwrap().push(release_good["assets"][0].clone());
        assert_eq!(collect(Channel::Stable, vec![asset_dupe]), Err(Error::Duplicate));
        assert_eq!(collect(Channel::Stable, vec![release_good.clone(), release_good]), Err(Error::Duplicate));
    }

    #[test]
    fn late_cancel_and_incomplete_inventory_do_not_escape() {
        let stop = AtomicBool::new(false);
        let gate = Scope { stop: &stop, deadline: Instant::now() + Duration::from_secs(2) };
        let v = Version::parse("0.0.0").unwrap();
        assert_eq!(discover(&mut |req, _| {
            stop.store(true, Ordering::Release);
            Ok(Response { status: 200, final_url: req.url(), body: repo(REPOSITORY_ID) })
        }, &gate, &v, Channel::Alpha), Err(Error::Cancelled));
        stop.store(false, Ordering::Release);
        let mut calls = 0;
        assert_eq!(discover(&mut |req, _| {
            calls += 1;
            let body = if calls == 1 { repo(REPOSITORY_ID) } else {
                let rows: Vec<_> = (0..PAGE_LEN).map(|n| {
                    let id = (calls * PAGE_LEN + n) as u64;
                    release(&format!("v0.2.{id}"), id)
                }).collect();
                serde_json::to_vec(&rows).unwrap()
            };
            Ok(Response { status: 200, final_url: req.url(), body })
        }, &gate, &v, Channel::Stable), Err(Error::Incomplete));
        assert_eq!(calls, 1 + usize::from(PAGES));
        let expired = Scope { stop: &stop, deadline: Instant::now() };
        assert_eq!(discover(&mut |_, _| panic!("must not open a transport"), &expired, &v, Channel::Stable),
            Err(Error::TimedOut));
    }

    #[test]
    fn tag_resolution_only_uses_fixed_kind_and_digest_paths() {
        let stop = AtomicBool::new(false);
        let gate = Scope { stop: &stop, deadline: Instant::now() + Duration::from_secs(2) };
        let tagged = "a".repeat(40);
        let commit = "b".repeat(40);
        let latest = "v0.2.0-alpha.18";
        let mut routes = Vec::new();
        let resolved = resolve_tag(&mut |request, _| {
            routes.push(request.url());
            let body = if routes.len() == 1 {
                json!({"ref":format!("refs/tags/{latest}"),"object":{"type":"tag","sha":tagged,
                    "url":"https://an-injected.invalid/"}})
            } else {
                json!({"tag":latest,"sha":tagged,"object":{"type":"commit","sha":commit}})
            };
            Ok(Response { status: 200, final_url: request.url(), body: serde_json::to_vec(&body).unwrap() })
        }, &gate, latest).unwrap();
        assert_eq!(resolved, commit);
        assert_eq!(routes, [format!("{API}{REPO}/git/ref/tags/{latest}"), format!("{API}{REPO}/git/tags/{tagged}")]);
        assert_eq!(resolve_tag(&mut |_, _| panic!("no read"), &gate, "v0.2.0%2f"), Err(Error::Malformed));
        assert_eq!(attestation_response(&mut |_, _| panic!("no read"), &gate, "sha256:abc"), Err(Error::Malformed));
        let digest = "c".repeat(64);
        assert_eq!(attestation_response(&mut |req, _| {
            assert_eq!(req.url(), format!("{API}{REPO}/attestations/sha256:{digest}"));
            Ok(Response { status: 200, final_url: req.url(), body: b"unverified".to_vec() })
        }, &gate, &digest).unwrap(), b"unverified");
    }
}

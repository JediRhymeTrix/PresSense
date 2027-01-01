//! Transport-independent policy for verified application updates. Firmware and
//! operator-trusted local feeds keep their existing, separate code paths.
use semver::Version;
use serde::{Deserialize, Serialize};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Channel { #[default] Stable, Beta, Alpha }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Maturity { Stable, Beta, Alpha }

fn maturity(version: &Version) -> Option<Maturity> {
    if !version.build.is_empty() { return None; }
    if version.pre.is_empty() { return Some(Maturity::Stable); }
    // A single published-format exception. Keep dotted or metadata variants out.
    if (version.major, version.minor, version.patch, version.pre.as_str())
        == (0, 2, 0, "alpha.19.1") { return Some(Maturity::Alpha); }
    let (name, number) = version.pre.as_str().split_once('.')?;
    if number.is_empty() || number.len() > 9 || !number.bytes().all(|byte| byte.is_ascii_digit())
        || number.starts_with('0') { return None; }
    match name { "alpha" => Some(Maturity::Alpha), "beta" | "rc" => Some(Maturity::Beta), _ => None }
}

pub(crate) fn release_channel(version: &Version) -> Option<Channel> {
    Some(match maturity(version)? {
        Maturity::Stable => Channel::Stable,
        Maturity::Beta => Channel::Beta,
        Maturity::Alpha => Channel::Alpha,
    })
}

// Signed per-user packages currently ship on the explicit Beta channel.
// Match the native verifier's bounded canonical betaTag grammar. Public
// listings (including RC and stable) do not grant installation authority.
#[cfg(any(test, all(windows, feature = "verified-app-updates")))]
pub(crate) fn managed_beta(text: &str) -> Option<Version> {
    if text.len() > 44 { return None; }
    let version = Version::parse(text).ok()?;
    (version.pre.as_str().starts_with("beta.") && release_channel(&version) == Some(Channel::Beta)
        && version.major < 1_000_000_000 && version.minor < 1_000_000_000
        && version.patch < 1_000_000_000 && version.to_string() == text).then_some(version)
}

#[cfg(any(test, all(windows, feature = "verified-app-updates")))]
pub(crate) fn managed_upgrade(installed: &str, tag: &str, selected: Channel) -> bool {
    if selected != Channel::Beta { return false; }
    let Some(old) = managed_beta(installed) else { return false; };
    let Some(next) = tag.strip_prefix('v').and_then(managed_beta) else { return false; };
    next.cmp_precedence(&old).is_gt()
}

#[test]
fn managed_versions_match_native_admission() {
    for line in include_str!("../../tests/managed_versions.tsv").lines() {
        let [old, new, expected]: [&str; 3] = line.split_ascii_whitespace().collect::<Vec<_>>().try_into().unwrap();
        let old = old.strip_prefix('v').unwrap();
        assert_eq!(managed_upgrade(old, new, Channel::Beta), expected == "yes", "{line}");
        assert!(!managed_upgrade(old, new, Channel::Alpha), "{line}");
        assert!(!managed_upgrade(old, new, Channel::Stable), "{line}");
    }
}

impl Channel {
    pub(crate) fn allows(self, version: &Version) -> bool {
        match maturity(version) {
            Some(Maturity::Stable) => true,
            Some(Maturity::Beta) => matches!(self, Self::Beta | Self::Alpha),
            Some(Maturity::Alpha) => self == Self::Alpha,
            None => false,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct Settings {
    pub(crate) channel: Channel,
    pub(crate) check_on_launch: bool,
}

impl Default for Settings {
    fn default() -> Self { Self { channel: Channel::Stable, check_on_launch: true } }
}

// Target includes the package flavor, not just the OS or suffix. For example,
// a qualified transient Windows package never silently falls back to classic.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Target {
    WindowsX64, WindowsX64Transient,
    #[serde(rename = "windows-x64-managed-v1")]
    WindowsX64ManagedV1,
    MacosArm64, MacosX64, LinuxX64,
}

#[derive(Clone, Debug, Eq, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Release {
    #[serde(deserialize_with = "parse_version")]
    pub(crate) version: Version,
    pub(crate) target: Target,
    pub(crate) asset: String,
    pub(crate) size: u64,
    pub(crate) sha256: String,
}

fn parse_version<'de, D: serde::Deserializer<'de>>(input: D) -> Result<Version, D::Error> {
    let value = String::deserialize(input)?;
    if value.len() > 64 { return Err(serde::de::Error::custom("version too long")); }
    Version::parse(&value).map_err(serde::de::Error::custom)
}

impl Target {
    pub(crate) fn asset(self, version: &Version) -> String {
        let suffix = match self {
            Self::WindowsX64 => "windows-x64.zip",
            Self::WindowsX64Transient => "windows-x64-transient.zip",
            Self::WindowsX64ManagedV1 => "windows-x64-managed.zip",
            Self::MacosArm64 => "macos-arm64.tar.gz",
            Self::MacosX64 => "macos-x64.tar.gz",
            Self::LinuxX64 => "linux-x64.tar.gz",
        };
        format!("PresSense-v{version}-{suffix}")
    }
}

impl Release {
    pub(crate) fn fits(&self, target: Target) -> bool {
        self.target == target && (1..=128 * 1024 * 1024).contains(&self.size)
            && self.sha256.len() == 64 && self.sha256.bytes().all(|b| b.is_ascii_hexdigit())
            && self.asset == target.asset(&self.version)
    }
}

const REPOSITORY: &str = "JediRhymeTrix/PresSense";
const RELEASE_WORKFLOW: &str = "JediRhymeTrix/PresSense/.github/workflows/release.yml";
const RELEASE_SOURCE_REF: &str = "refs/heads/main";
const REPOSITORY_ID: u64 = 1_480_203_745;

// The production adapter must establish a pinned paired image and exact
// inherited pipes, bound and reap the process, and then supply only this
// result. A caller-supplied exit status never enters the renderer protocol.
struct CompletedVerifier<'a> {
    image_pinned: bool,
    exact_pipe: bool,
    retired: bool,
    successful: bool,
    bytes: &'a [u8],
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SidecarReceipt {
    protocol: u32,
    subject: String,
    sha256: String,
    source_commit: String,
    repository_id: String,
    signed_at: i64,
}

fn consume_sidecar(run: CompletedVerifier<'_>, subject: &str, digest: [u8; 32],
    commit: &str, clock_unix: i64) -> Option<VerifiedSubject>
{
    if !run.image_pinned || !run.exact_pipe || !run.retired || !run.successful
        || run.bytes.is_empty() || run.bytes.len() > 512
    { return None; }
    let receipt: SidecarReceipt = serde_json::from_slice(run.bytes).ok()?;
    if receipt.protocol != 1 || receipt.subject != subject || receipt.sha256 != hex::encode(digest)
        || receipt.source_commit != commit || receipt.repository_id != REPOSITORY_ID.to_string()
        || receipt.signed_at <= 0 || receipt.signed_at > clock_unix.checked_add(120)?
    { return None; }
    Some(VerifiedSubject {
        name: receipt.subject,
        repository_id: REPOSITORY_ID, repository: REPOSITORY.into(), workflow: RELEASE_WORKFLOW.into(),
        source_ref: RELEASE_SOURCE_REF.into(), source_commit: commit.into(), digest,
        hosted_runner: true,
    })
}


#[cfg(all(windows, feature = "verified-app-updates"))]
pub(crate) fn verified_companion_receipt(exit: crate::app_update_supervisor::ExactVerifierExit,
    subject: &str, digest: [u8; 32], commit: &str, clock_unix: i64) -> Option<VerifiedSubject> {
    // Sole production-side caller is the stage's role-checked supervised
    // EOF+zero-exit branch. No result value is supplied by the GUI.
    consume_sidecar(CompletedVerifier { image_pinned: true, exact_pipe: true, retired: true,
        successful: true, bytes: exit.bytes() }, subject, digest, commit, clock_unix)
}

// A future trusted verifier adapter must output this from independently
// verified certificate/subject fields, not from the untrusted index body.
// No runtime adapter constructs it in this foundation.
pub(crate) struct VerifiedSubject {
    name: String,
    repository_id: u64,
    repository: String,
    workflow: String,
    source_ref: String,
    source_commit: String,
    digest: [u8; 32],
    hosted_runner: bool,
}

impl VerifiedSubject {
    pub(crate) fn matches_held(&self, name: &str, digest: [u8; 32], commit: &str) -> bool {
        self.name == name && self.digest == digest && self.source_commit == commit
            && self.repository_id == REPOSITORY_ID && self.repository == REPOSITORY
            && self.workflow == RELEASE_WORKFLOW && self.source_ref == RELEASE_SOURCE_REF
            && self.hosted_runner
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Clone))]
#[serde(deny_unknown_fields)]
struct Index {
    #[serde(skip)]
    repository_id: u64,
    schema: u8,
    repository: String,
    tag: String,
    channel: Channel,
    source_commit: String,
    artifacts: Vec<Release>,
}

fn parse_index(bytes: &[u8], expected_repository_id: u64, expected_tag: &str,
    proof: &VerifiedSubject) -> Option<Index>
{
    use sha2::{Digest, Sha256};
    if bytes.is_empty() || bytes.len() > 8 * 1024 || expected_repository_id == 0
        || proof.name != "update-index.json"
        || proof.repository_id != expected_repository_id || proof.repository != REPOSITORY
        || proof.workflow != RELEASE_WORKFLOW || proof.source_ref != RELEASE_SOURCE_REF
        || !proof.hosted_runner || proof.source_commit.len() != 40
        || !proof.source_commit.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        || Sha256::digest(bytes)[..] != proof.digest
    { return None; }
    decode_attested_index(bytes, expected_repository_id, expected_tag, &proof.source_commit)
}

fn decode_attested_index(bytes: &[u8], expected_repository_id: u64, expected_tag: &str,
    exact_commit: &str) -> Option<Index> {
    if bytes.is_empty() || bytes.len() > 8 * 1024 || expected_repository_id == 0 {
        return None;
    }
    let mut index: Index = serde_json::from_slice(bytes).ok()?;
    let version = Version::parse(index.tag.strip_prefix('v')?).ok()?;
    let channel = release_channel(&version)?;
    if index.schema != 1 || index.repository != REPOSITORY || index.tag != expected_tag
        || index.tag != format!("v{version}") || index.channel != channel
        || index.source_commit != exact_commit || !(1..=5).contains(&index.artifacts.len())
    { return None; }
    for (slot, artifact) in index.artifacts.iter().enumerate() {
        if artifact.version != version || !artifact.fits(artifact.target)
            || index.artifacts[..slot].iter().any(|old| old.target == artifact.target)
        { return None; }
    }
    index.repository_id = expected_repository_id;
    Some(index)
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum CheckStatus {
    NoNewerDiscovered,
    OfficialHandoff { tag: String },
    CheckFailed,
    Verified(Selection),
}

// Separate publisher distribution authorization. The canonical build or
// release attestation must not be reused as this receipt. A future paired
// policy verifier is the only production issuer, anchored to the protected
// distribution workflow rather than to downloaded config or GitHub flags.
#[derive(Clone, Debug, Eq, PartialEq)]
struct DistributionAdmission {
    repository_id: u64,
    release_id: u64,
    tag: String,
    source_commit: String,
    artifact: Release,
    audience: DistributionAudience,
    not_before_ms: u64,
    expires_ms: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum DistributionAudience { Pilot([u8; 32]), Public }

impl DistributionAdmission {
    fn permits(&self, repository: u64, release_id: u64, index: &Index, artifact: &Release,
               enrolled_install: [u8;32], now_ms: u64) -> bool {
        repository != 0 && release_id != 0 && self.repository_id == repository && self.release_id == release_id
            && self.tag == index.tag && self.source_commit == index.source_commit
            && self.artifact == *artifact && artifact.target == Target::WindowsX64ManagedV1
            && enrolled_install != [0;32]
            && match self.audience {
                DistributionAudience::Public => true,
                DistributionAudience::Pilot(expected) => expected == enrolled_install,
            }
            && self.not_before_ms <= now_ms && now_ms < self.expires_ms
    }
}

// Private trusted adapter seam. Construction requires BOTH workflow build
// provenance and independently verified immutable release/index binding.
// Untrusted GitHub immutable/title flags do not produce this type.
pub(crate) struct PublishedIndex {
    index: Index,
    immutable_tag: String,
    immutable_commit: String,
    release_id: u64,
    distribution: Option<DistributionAdmission>,
}

// First enrollment is not an update. It is an explicit choice of one
// *already authenticated* published package; there is no installed version
// or reboot/owner predicate that can mint this seed.
#[cfg(all(windows, feature = "verified-app-updates"))]
#[must_use]
pub(crate) struct ApprovedManagedSeed {
    exact: Release,
    source: String,
    install: [u8; 32],
    expires: u64,
    job: Job,
    stage: crate::app_update_artifact_stage::ValidatedWindows,
}

#[cfg(all(windows, feature = "verified-app-updates"))]
impl ApprovedManagedSeed {
    pub(crate) fn selected(&self) -> (&Release, &str, [u8; 32]) { (&self.exact, &self.source, self.install) }

    // The caller supplies the previously protected private managed parent
    // and the same positive local enrollment confirmation guard. Outward
    // launch still requires the separate held pre-start running-image proof;
    // neither a fresh directory nor this projection grants it.
    pub(crate) fn extract_once(mut self, protected_parent: &std::path::Path, now_ms: impl Fn() -> u64)
        -> std::io::Result<crate::app_update_artifact_stage::ProvisionalManagedSlot> {
        self.stage.materialize_provisional(protected_parent,
            || now_ms() < self.expires && self.job.is_current() && now_ms() < self.expires)
    }
}

#[cfg(all(windows, feature = "verified-app-updates"))]
#[must_use]
struct InitialSeedTransfer {
    exact: Release,
    source: String,
    install: [u8; 32],
    expires: u64,
    job: Job,
}

#[cfg(all(windows, feature = "verified-app-updates"))]
impl InitialSeedTransfer {
    fn complete(self, stage: crate::app_update_artifact_stage::ValidatedWindows, now: impl Fn() -> u64)
        -> Option<ApprovedManagedSeed> {
        if now() >= self.expires || !self.job.is_current() || !stage.matches_managed_owner(&self.job,
            &self.exact.asset, &self.source, self.exact.size, &self.exact.sha256)
            || !self.job.is_current() || now() >= self.expires {
            return None;
        }
        Some(ApprovedManagedSeed { exact: self.exact, source: self.source, install: self.install,
            expires: self.expires, job: self.job, stage })
    }
}

// Issued only by the separate first-install authority after independently
// verifying the canonical final Alpha seed. This is not interchangeable
// with a pre-promotion/public Beta distribution grant, even if bytes match.
#[cfg(all(windows, feature = "verified-app-updates"))]
struct InitialEnrollmentAdmission {
    install: [u8;32],
    repository_id: u64,
    release_id: u64,
    tag: String,
    source_commit: String,
    exact: Release,
    not_before_ms: u64,
    expires_ms: u64,
}

#[cfg(all(windows, feature = "verified-app-updates"))]
impl InitialEnrollmentAdmission {
    fn allows(&self, publication: &PublishedIndex, release: &Release, install: [u8;32], now: u64) -> bool {
        self.install == install && self.repository_id == REPOSITORY_ID
            && self.release_id == publication.release_id && self.tag == publication.immutable_tag
            && self.source_commit == publication.immutable_commit && self.exact == *release
            && self.not_before_ms <= now && now < self.expires_ms
    }
}

#[cfg(all(windows, feature = "verified-app-updates"))]
fn begin_first_managed_seed(publication: PublishedIndex, authorization: InitialEnrollmentAdmission,
    wanted: &Version, assigned_install: [u8; 32],
    now_ms: impl Fn() -> u64, original: crate::alerts::PreviewGuard, explicit_choice: impl FnOnce(&Release) -> bool)
    -> Option<(InitialSeedTransfer, crate::app_update_artifact_stage::ArtifactRequest)> {
    if assigned_install == [0; 32] || publication.release_id == 0
        || publication.index.repository_id != REPOSITORY_ID || publication.index.repository != REPOSITORY
        || publication.index.tag != publication.immutable_tag
        || publication.index.source_commit != publication.immutable_commit || maturity(wanted) != Some(Maturity::Alpha)
        || publication.index.tag != format!("v{wanted}") { return None; }
    let exact = publication.index.artifacts.iter()
        .find(|row| row.version == *wanted && row.fits(Target::WindowsX64ManagedV1))?;
    let current = || authorization.allows(&publication, exact, assigned_install, now_ms());
    if !current() || !original() || !explicit_choice(exact) || !original() || !current() { return None; }
    let expires = authorization.expires_ms;
    let until = std::time::Instant::now().checked_add(std::time::Duration::from_millis(
        expires.checked_sub(now_ms())?.min(119_000)))?;
    let job = Job { lease: Arc::new(AtomicBool::new(true)), original: Some(original),
        channel: publication.index.channel, operation: Operation::Download };
    let source = publication.immutable_commit;
    let offer = Offer { release: exact.clone(), repository_id: REPOSITORY_ID,
        admitted_release_id: Some(publication.release_id), source_commit: source.clone(),
        install: assigned_install, until_ms: expires };
    let request = crate::app_update_artifact_stage::ArtifactRequest::authorized_managed(
        ManagedTransfer { offer, job: job.clone(), until })?;
    Some((InitialSeedTransfer { exact: exact.clone(), source, install: assigned_install, expires, job }, request))
}

#[cfg(all(test, windows, feature = "verified-app-updates"))]
#[test]
fn app_update_managed_first_enrollment_uses_exact_signed_seed_without_old_version() {
    use sha2::{Digest, Sha256};
    let temp = tempfile::tempdir().unwrap();
    let parent = temp.path().canonicalize().unwrap();
    let (archive, _) = crate::app_update_artifact_stage::enrollment_test_archive();
    let build = "7".repeat(40);
    let target = Target::WindowsX64ManagedV1;
    let version: Version = "0.2.0-alpha.18".parse().unwrap();
    let exact = Release { asset: target.asset(&version), version: version.clone(), target,
        size: archive.len() as u64, sha256: hex::encode(Sha256::digest(&archive)) };
    let make = || {
        let tag = format!("v{version}");
        let index = Index { repository_id: REPOSITORY_ID, schema: 1, repository: REPOSITORY.into(),
            tag: tag.clone(), channel: Channel::Alpha, source_commit: build.clone(), artifacts: vec![exact.clone()] };
        PublishedIndex { index, immutable_tag: tag, immutable_commit: build.clone(), release_id: 42, distribution: None }
    };
    let approved = |install| InitialEnrollmentAdmission { install, repository_id: REPOSITORY_ID, release_id: 42,
        tag: format!("v{version}"), source_commit: build.clone(), exact: exact.clone(),
        not_before_ms: 10, expires_ms: 1000 };
    assert!(begin_first_managed_seed(make(), approved([2;32]), &version, [1;32],
        || 11, Arc::new(|| true), |_| panic!("wrong installation cannot present a choice")).is_none());
    assert!(begin_first_managed_seed(make(), approved([1;32]), &version, [1;32],
        || 11, Arc::new(|| true), |_| false).is_none());
    let mut wrong = make();
    wrong.immutable_commit = "2".repeat(40);
    assert!(begin_first_managed_seed(wrong, approved([1;32]), &version, [1;32], || 11, Arc::new(|| true), |_| true).is_none());

    let (transfer, _) = begin_first_managed_seed(make(), approved([1;32]), &version, [1;32],
        || 11, Arc::new(|| true), |release| *release == exact).unwrap();
    let held = crate::app_update_artifact_stage::enrollment_test_held(&parent, &archive, &exact.asset,
        &build, transfer.job.clone()).unwrap();
    let seed = transfer.complete(held, || 12).unwrap();
    assert_eq!(seed.selected(), (&exact, build.as_str(), [1; 32]));
    let slot = seed.extract_once(&parent, || 13).unwrap();
    assert_eq!(slot.evidence().unwrap().1.len(), 4);
    assert_ne!(slot.evidence().unwrap().0, parent);
    let mut ordinary_updates = Owner::new(Settings { channel: Channel::Alpha, check_on_launch: false },
        target, Version::parse("0.2.0-alpha.17").unwrap(), [1;32], REPOSITORY_ID);
    let check = ordinary_updates.check_now().unwrap();
    assert_eq!(ordinary_updates.finish_check(&check, vec![make().index], 12), Some(Selection::InvalidInventory));

    let allowed = Arc::new(AtomicBool::new(true));
    let original = {
        let allowed = allowed.clone();
        Arc::new(move || allowed.load(Ordering::Acquire))
    };
    let (transfer, _) = begin_first_managed_seed(make(), approved([1;32]), &version, [1;32],
        || 11, original, |_| true).unwrap();
    let retained = transfer.job.clone();
    let held = crate::app_update_artifact_stage::enrollment_test_held(&parent, &archive, &exact.asset,
        &build, retained.clone()).unwrap();
    let seed = transfer.complete(held, || 12).unwrap();
    allowed.store(false, Ordering::Release);
    assert!(!retained.is_current());
    allowed.store(true, Ordering::Release);
    assert!(seed.extract_once(&parent, || 13).is_err());
}

fn discovery_channel(channel: Channel) -> crate::update_discovery::Channel {
    use crate::update_discovery::Channel as ApiChannel;
    match channel { Channel::Stable => ApiChannel::Stable, Channel::Beta => ApiChannel::Beta,
        Channel::Alpha => ApiChannel::Alpha }
}

fn qualify_check(owner: &mut Owner, job: &Job, scope: &crate::update_discovery::Scope<'_>,
    read: &mut crate::update_discovery::Reader<'_>, now_ms: impl Fn() -> u64,
    authenticate: impl FnOnce(&crate::update_discovery::Candidate, &str, &crate::update_discovery::Scope<'_>)
        -> Option<PublishedIndex>,
) -> Option<CheckStatus> {
    if !owner.owns(job, Operation::Check) || scope.check().is_err() { return None; }
    let discovered = crate::update_discovery::discover(read, scope, &owner.installed, discovery_channel(job.channel));
    if !owner.owns(job, Operation::Check) || scope.check().is_err() { return None; }
    let status = match discovered {
        Err(_) => CheckStatus::CheckFailed,
        Ok(found) => {
            // Never choose an older automatic update just because the latest
            // eligible candidate does not have a trusted index or asset.
            let newest = found.iter().max_by(|a,b| a.version().cmp_precedence(b.version()));
            if let Some(candidate) = newest {
                let manual = || CheckStatus::OfficialHandoff { tag: candidate.tag().into() };
                let approved = (candidate.immutable_hint()
                    && crate::update_discovery::update_index_request(candidate).is_some())
                    .then(|| crate::update_discovery::resolve_tag(read, scope, candidate.tag()).ok())
                    .flatten()
                    .and_then(|sha| {
                        if !owner.owns(job, Operation::Check) || scope.check().is_err() { return None; }
                        let proof = authenticate(candidate, &sha, scope)?;
                        (proof.release_id == candidate.release_id() && proof.immutable_commit == sha
                            && proof.immutable_tag == candidate.tag()
                            && proof.index.tag == candidate.tag() && proof.index.source_commit == sha).then_some(proof)
                    });
                if !owner.owns(job, Operation::Check) || scope.check().is_err() { return None; }
                if let Some(publication) = approved {
                    return owner.finish_with_distribution(job, vec![publication.index], now_ms(),
                        publication.distribution.as_ref().map(|proof| (publication.release_id, proof)))
                        .map(|result| match result {
                        result @ Selection::Available(_) => CheckStatus::Verified(result),
                        _ => manual(), // verified index without an eligible build is not a ready package
                    });
                }
                manual()
            } else {
                CheckStatus::NoNewerDiscovered
            }
        }
    };
    owner.revoke();
    Some(status)
}

#[cfg(all(windows, feature = "verified-app-updates"))]
pub(crate) mod enrolled_check {
    use super::*;
    use crate::{
        app_update_artifact_stage::{StageOutcome, VerifiedStageOutcome},
        app_update_image::{Role, VerifierImage},
        app_update_launcher_adapter::{CheckFactory, ManagedCheckResult, ManagedCheckScope, ManagedReviewPane, tick},
        app_update_supervisor::{MetadataPipe, Parked},
        update_discovery::{Candidate, Scope},
    };
    use std::{cell::RefCell, path::Path};

    // Implemented only by the independently enrolled companion factory.
    // Neither arbitrary credentials, network paths nor a raw signature
    // boolean can construct PublishedIndex or Parked<VerifierImage>.
    pub(crate) trait CompanionSet {
        fn park(&mut self, exact_role: Role) -> Option<Parked<VerifierImage>>;
        fn authenticate(&mut self, candidate: &Candidate, exact_commit: &str, scope: &ManagedCheckScope)
            -> Option<PublishedIndex>;
        fn bundle(&mut self, asset: &Release, scope: &ManagedCheckScope) -> Option<serde_json::Value>;
        fn wall_clock_unix(&self) -> i64;
    }

    // Separately verified immutable publication and distribution source.
    // A provider cannot supply a Ready bool or unverified GitHub listing;
    // it must possess the typed proof consumed by qualify_check.
    pub(crate) trait ImmutablePublicationSource: Send {
        fn authenticate(&mut self, candidate: &Candidate, exact_commit: &str, scope: &ManagedCheckScope)
            -> Option<PublishedIndex>;
        fn bundle(&mut self, asset: &Release, scope: &ManagedCheckScope) -> Option<serde_json::Value>;
        fn wall_clock_unix(&self) -> i64;
    }

    // The verifier, discovery and archive workers belong to the same held
    // companion admission. Original file holds prevent replacement while
    // each enrolled, bounded child receives its own pin for retirement.
    pub(crate) struct HeldCheckRoles {
        pins: crate::app_update_image::ManagedCompanionPins,
        original: crate::alerts::PreviewGuard,
    }

    impl HeldCheckRoles {
        pub(crate) fn capture(original: crate::alerts::PreviewGuard,
            take_owned_files: impl FnOnce() -> Option<crate::app_update_image::NativeCompanionFiles>) -> Option<Self> {
            if !original() { return None; }
            let pins = crate::app_update_image::ManagedCompanionPins::capture(take_owned_files()?)?;
            Self::adopt(original, pins)
        }

        pub(crate) fn adopt(original: crate::alerts::PreviewGuard,
            pins: crate::app_update_image::ManagedCompanionPins) -> Option<Self> {
            let held = Self { pins, original };
            held.current().then_some(held)
        }

        pub(crate) fn current(&self) -> bool {
            (self.original)() && self.pins.current() && (self.original)()
        }

        pub(crate) fn staging_root(&self) -> Option<&Path> {
            if !(self.original)() { return None; }
            self.pins.stage()
        }
    }

    pub(crate) struct HeldCheckCompanions {
        admission: Arc<crate::app_update_supervisor::EnrolledCompanionAdmission>,
        roles: Arc<HeldCheckRoles>,
        publication: Arc<std::sync::Mutex<Box<dyn ImmutablePublicationSource>>>,
        until: std::time::Instant,
    }

    impl HeldCheckCompanions {
        pub(crate) fn capture(
            admission: Arc<crate::app_update_supervisor::EnrolledCompanionAdmission>,
            publication: Arc<std::sync::Mutex<Box<dyn ImmutablePublicationSource>>>,
            roles: Arc<HeldCheckRoles>,
            until: std::time::Instant,
        ) -> Option<Self> {
            let held = Self { admission, roles, publication, until };
            held.current().then_some(held)
        }

        fn current(&self) -> bool {
            std::time::Instant::now() < self.until && self.roles.current() && std::time::Instant::now() < self.until
        }
    }

    impl CompanionSet for HeldCheckCompanions {
        fn park(&mut self, role: Role) -> Option<Parked<VerifierImage>> {
            if !self.current() { return None; }
            let image = self.roles.pins.repin(role)?;
            if !self.current() { return None; }
            let roles = self.roles.clone();
            self.admission.park(image, self.until, Arc::new(move || roles.current()))
        }

        fn authenticate(&mut self, candidate: &Candidate, exact_commit: &str, scope: &ManagedCheckScope)
            -> Option<PublishedIndex> {
            if !self.current() || !scope.current() { return None; }
            let accepted = self.publication.try_lock().ok()?.authenticate(candidate, exact_commit, scope)?;
            (self.current() && scope.current()).then_some(accepted)
        }

        fn bundle(&mut self, asset: &Release, scope: &ManagedCheckScope) -> Option<serde_json::Value> {
            if !self.current() || !scope.current() { return None; }
            let exact = self.publication.try_lock().ok()?.bundle(asset, scope)?;
            (self.current() && scope.current()).then_some(exact)
        }

        fn wall_clock_unix(&self) -> i64 {
            if !self.current() { return i64::MIN; }
            self.publication.try_lock().map_or(i64::MIN, |p| p.wall_clock_unix())
        }
    }

    #[test]
    fn held_check_roles_refuse_inactive_owner() {
        assert!(HeldCheckRoles::capture(Arc::new(|| false), || panic!("inactive provider must not be called")).is_none());
        assert!(HeldCheckRoles::capture(Arc::new(|| true), || None).is_none());
    }

    // Build-attested index admission only. The role-pinned verifier must
    // retire successfully and the held index must still match. This does
    // NOT establish immutable publication or distribution permission.
    pub(crate) struct AttestedBuildIndex(Index);

    #[must_use]
    pub(crate) enum BuildIndexOutcome {
        Attested(AttestedBuildIndex),
        Rejected,
        Quarantined(crate::app_update_supervisor::Retirement<VerifierImage>),
    }

    pub(crate) fn attest_build_index(
        pending: crate::app_update_artifact_stage::PendingArtifact,
        expected_tag: &str, exact_commit: &str, attestation: &serde_json::Value,
        current: &ManagedCheckScope,
        park_verifier: impl FnOnce() -> Option<Parked<VerifierImage>>,
        wall_clock_unix: impl Fn() -> i64,
    ) -> BuildIndexOutcome {
        if !current.current() || !pending.matches_index_subject(expected_tag, exact_commit) {
            return BuildIndexOutcome::Rejected;
        }
        let verified = match pending.verify_with_guarded_companion(attestation,
            park_verifier, wall_clock_unix, current.deadline(), || current.current()) {
            VerifiedStageOutcome::Verified(index) => index,
            VerifiedStageOutcome::Rejected => return BuildIndexOutcome::Rejected,
            VerifiedStageOutcome::Quarantined(held) => return BuildIndexOutcome::Quarantined(held),
        };
        let Some(index) = verified.read_index().and_then(|bytes|
            decode_attested_index(&bytes, REPOSITORY_ID, expected_tag, exact_commit))
            .filter(|_| current.current()) else { return BuildIndexOutcome::Rejected; };
        BuildIndexOutcome::Attested(AttestedBuildIndex(index))
    }

    // The protected owner supplies the exact enrolled companion factory and
    // held local parent, never a renderer-selected path or publisher.
    pub(crate) fn owner_check_factory(installed: Version, installation: [u8;32],
        protected_parent: std::path::PathBuf,
        mut companions: impl FnMut(Channel) -> Option<(crate::alerts::PreviewGuard, Box<dyn CompanionSet + Send>)>
            + Send + 'static,
    ) -> CheckFactory {
        Box::new(move |channel| {
            let (current, mut exact) = companions(channel)?;
            if !current() { return None; }
            let parent = protected_parent.clone();
            let installed = installed.clone();
            Some((current, Box::new(move |scope| execute(
                exact.as_mut(), installed, installation, channel, &parent, scope,
            ))))
        })
    }

    pub(crate) fn execute(companions: &mut dyn CompanionSet, installed: Version, install: [u8;32],
        channel: Channel, protected_parent: &Path, current: ManagedCheckScope) -> ManagedCheckResult {
        if !current.current() || install == [0;32] { return ManagedCheckResult::Failed; }
        let companions = RefCell::new(companions);
        let mut transport = MetadataPipe::new();
        let stop = AtomicBool::new(false);
        let bounded = Scope { stop: &stop, deadline: current.deadline() };
        let mut owner = Owner::new(Settings { channel, check_on_launch: false },
            Target::WindowsX64ManagedV1, installed, install, REPOSITORY_ID);
        owner.default_scope = Some(current.guard());
        let Some(job) = owner.check_now() else { return ManagedCheckResult::Failed; };
        let checked = qualify_check(&mut owner, &job, &bounded,
            &mut |request, scope| transport.read_guarded(request, scope,
                || companions.borrow_mut().park(Role::Metadata).filter(|child| child.has_role(Role::Metadata)),
                || current.current()), tick,
            |candidate, commit, _| {
                if !current.current() { return None; }
                let parsed = companions.borrow_mut().authenticate(candidate, commit, &current)?;
                current.current().then_some(parsed)
            });
        let exact = match checked {
            Some(CheckStatus::Verified(Selection::Available(exact))) if current.current() => exact,
            Some(CheckStatus::NoNewerDiscovered) => return ManagedCheckResult::Current,
            Some(CheckStatus::OfficialHandoff { .. }) => return ManagedCheckResult::ListedOnly,
            _ => return ManagedCheckResult::Failed,
        };
        let Some((job, request)) = owner.begin_managed_transfer(tick(), std::time::Instant::now())
            else { return ManagedCheckResult::Failed; };
        // The bundle is not proof until the exact held asset is presented
        // to the role-pinned verifier and its bounded child retires.
        let Some(bundle) = companions.borrow_mut().bundle(&exact, &current)
            else { return ManagedCheckResult::ListedOnly; };
        let pending = match request.download(protected_parent,
            || companions.borrow_mut().park(Role::Artifact)) {
            StageOutcome::Pending(stage) => stage,
            _ => return ManagedCheckResult::Failed,
        };
        let verified = match pending.verify_with_enrolled_companion(&bundle,
            || companions.borrow_mut().park(Role::Verify), || companions.borrow().wall_clock_unix()) {
            VerifiedStageOutcome::Verified(stage) => stage,
            _ => return ManagedCheckResult::Failed,
        };
        let Some(package) = verified.validate_windows() else { return ManagedCheckResult::Failed; };
        if !current.current() || !owner.finish_managed_transfer(&job, package, tick()) {
            return ManagedCheckResult::Failed;
        }
        ManagedReviewPane::new(owner, job, protected_parent.to_owned(), current.guard())
            .map_or(ManagedCheckResult::Failed, ManagedCheckResult::Ready)
    }

    #[cfg(test)]
    pub(crate) fn test_real_companions(root: &Path, parked: impl Fn(Role) -> Parked<VerifierImage> + Clone + Send + 'static) {
        use serde_json::json;
        use sha2::{Digest, Sha256};
        struct Fixture<P> { park: P, exact: Release, commit: String, sign: bool }
        impl<P: Fn(Role) -> Parked<VerifierImage>> CompanionSet for Fixture<P> {
            fn park(&mut self, role: Role) -> Option<Parked<VerifierImage>> { Some((self.park)(role)) }
            fn authenticate(&mut self, candidate: &Candidate, commit: &str, scope: &ManagedCheckScope)
                -> Option<PublishedIndex> {
                let id = candidate.release_id();
                let tag = candidate.tag().to_owned();
                if !self.sign || !scope.current() || commit != self.commit || id != 42 || tag != "v0.2.0-alpha.18" { return None; }
                let index = Index { repository_id: REPOSITORY_ID, schema: 1, repository: REPOSITORY.into(),
                    tag: tag.clone(), channel: Channel::Alpha, source_commit: commit.into(), artifacts: vec![self.exact.clone()] };
                let start = tick();
                let distribution = DistributionAdmission { repository_id: REPOSITORY_ID, release_id: id,
                    tag: tag.clone(), source_commit: commit.into(), artifact: self.exact.clone(),
                    audience: DistributionAudience::Pilot([1;32]), not_before_ms: start, expires_ms: start + 5000 };
                Some(PublishedIndex { index, immutable_tag: tag, immutable_commit: commit.into(), release_id: id,
                    distribution: Some(distribution) })
            }
            fn bundle(&mut self, asset: &Release, scope: &ManagedCheckScope) -> Option<serde_json::Value> {
                (scope.current() && *asset == self.exact).then_some(json!({"fixture_staged":true}))
            }
            fn wall_clock_unix(&self) -> i64 { 1001 }
        }
        let (archive, _) = crate::app_update_artifact_stage::enrollment_test_archive();
        let tag = "v0.2.0-alpha.18";
        let commit = "7".repeat(40);
        let target = Target::WindowsX64ManagedV1;
        let version = tag.strip_prefix('v').unwrap().parse::<Version>().unwrap();
        let exact = Release { asset: target.asset(&version), target, version,
            size: archive.len() as u64, sha256: hex::encode(Sha256::digest(&archive)) };
        let write = |name, body: serde_json::Value| std::fs::write(root.join(name), serde_json::to_vec(&body).unwrap()).unwrap();
        write("fixture-repo.json", json!({"id":REPOSITORY_ID,"full_name":REPOSITORY,"private":false,"fork":false}));
        write("fixture-releases.json", json!([{"id":42,"tag_name":tag,
            "html_url":format!("https://github.com/{REPOSITORY}/releases/tag/{tag}"),
            "draft":false,"prerelease":true,"immutable":true,"published_at":"2026-12-01T12:00:00Z",
            "assets":[{"id":314,"name":"update-index.json","state":"uploaded","size":500,
                "browser_download_url":format!("https://github.com/{REPOSITORY}/releases/download/{tag}/update-index.json")}]}]));
        write("fixture-tag.json", json!({"ref":format!("refs/tags/{tag}"),"object":{"type":"commit","sha":commit}}));
        write("fixture-signed-shape.json", json!({"protocol":1,"subject":exact.asset,"sha256":exact.sha256,
            "source_commit":commit,"repository_id":REPOSITORY_ID.to_string(),"signed_at":1000}));
        std::fs::write(root.join("fixture-managed.zip"), &archive).unwrap();
        let mut checks = crate::app_update_launcher_adapter::ManagedChecks::default();
        let installed = "0.2.0-alpha.17".parse::<Version>().unwrap();
        let mut attempts = 0;
        assert!(checks.attach_once(owner_check_factory(installed, [1;32], root.to_owned(),
            move |channel| {
                if channel != Channel::Alpha { return None; }
                attempts += 1;
                Some((Arc::new(|| true), Box::new(Fixture {
                    park: parked.clone(), exact: exact.clone(), commit: commit.clone(), sign: attempts == 2,
                })))
            })));
        let once = |checks: &mut crate::app_update_launcher_adapter::ManagedChecks| {
            let (wake, ready) = std::sync::mpsc::sync_channel(1);
            assert!(checks.begin(Channel::Alpha, move || { let _ = wake.send(()); }));
            ready.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            checks.take().expect("the worker delivered one managed Check result")
        };
        assert!(matches!(once(&mut checks), ManagedCheckResult::ListedOnly));
        let ManagedCheckResult::Ready(pane) = once(&mut checks)
            else { panic!("exact supervised owner Check must reach review"); };
        assert!(pane.current());
        crate::app::fixture_managed_check_dispatch_quit(root, pane);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) enum Selection { Available(Release), Current, WaitForChannel, InvalidInventory }

// Only call on an inventory authenticated independently of its download.
// Duplicate offers or malformed entries on the requested target fail closed.
pub(crate) fn select(inventory: &[Release], target: Target, channel: Channel, installed: &Version) -> Selection {
    if inventory.len() > 96 { return Selection::InvalidInventory; }
    let mut versions = std::collections::BTreeSet::new();
    let mut best: Option<&Release> = None;
    for release in inventory.iter().filter(|release| release.target == target) {
        if !release.fits(target) || maturity(&release.version).is_none() || !versions.insert(&release.version) {
            return Selection::InvalidInventory;
        }
        if channel.allows(&release.version) && best.is_none_or(|old| release.version.cmp_precedence(&old.version).is_gt()) {
            best = Some(release);
        }
    }
    match best {
        Some(release) if release.version.cmp_precedence(installed).is_gt() =>
            Selection::Available(release.clone()),
        Some(release) if release.version.cmp_precedence(installed).is_eq() => Selection::Current,
        Some(_) | None if !channel.allows(installed) => Selection::WaitForChannel,
        _ => Selection::Current,
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Operation { Check, Download, PrepareHandoff }

#[derive(Clone)]
pub(crate) struct Job {
    // Pointer identity is per admission and avoids counter wrap/reuse.
    lease: Arc<AtomicBool>,
    original: Option<crate::alerts::PreviewGuard>,
    pub(crate) channel: Channel,
    pub(crate) operation: Operation,
}

impl Job {

    pub(crate) fn is_current(&self) -> bool {
        if !self.lease.load(Ordering::Acquire) { return false; }
        if self.original.as_ref().is_some_and(|guard| !guard()) {
            self.lease.store(false, Ordering::Release);
            return false;
        }
        self.lease.load(Ordering::Acquire)
    }
    #[cfg(all(windows, feature = "verified-app-updates"))]
    pub(crate) fn same_admission(&self, other: &Self) -> bool { Arc::ptr_eq(&self.lease, &other.lease) }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Offer {
    release: Release,
    repository_id: u64,
    admitted_release_id: Option<u64>,
    source_commit: String,
    install: [u8; 32],
    until_ms: u64,
}

// This is deliberately memory-only verification, not an on-disk or install
// authorization. A future writer must additionally own the staged file pins.
struct VerifiedPayload { offer: Offer, bytes: Box<[u8]> }

fn verified_payload(offer: &Offer, bytes: Box<[u8]>, proof: &VerifiedSubject) -> Option<VerifiedPayload> {
    use sha2::{Digest, Sha256};
    if offer.release.target == Target::WindowsX64ManagedV1 || proof.name != offer.release.asset || proof.repository_id != offer.repository_id || proof.repository != REPOSITORY
        || proof.workflow != RELEASE_WORKFLOW || proof.source_ref != RELEASE_SOURCE_REF
        || !proof.hosted_runner || proof.source_commit != offer.source_commit
        || bytes.len() as u64 != offer.release.size
        || Sha256::digest(&bytes)[..] != proof.digest
        || !hex::encode(proof.digest).eq_ignore_ascii_case(&offer.release.sha256)
    { return None; }
    Some(VerifiedPayload { offer: offer.clone(), bytes })
}

#[must_use = "unsettled handoff keeps the update owner reserved"]
struct ReviewedHandoff { job: Job, payload: VerifiedPayload }

impl ReviewedHandoff {
    fn current(&self, now_ms: u64) -> bool {
        self.job.is_current() && now_ms < self.payload.offer.until_ms
    }
}

#[cfg(all(windows, feature = "verified-app-updates"))]
pub(crate) struct ManagedTransfer {
    offer: Offer,
    job: Job,
    until: std::time::Instant,
}

#[cfg(all(windows, feature = "verified-app-updates"))]
impl ManagedTransfer {
    pub(crate) fn into_parts(self) -> (String, String, String, u64, [u8;32], Job, std::time::Instant) {
        let Release { version, asset, size, sha256, .. } = self.offer.release;
        // offer() only comes from the authenticated, validated release index,
        // and begin_managed_transfer enforces the exact canonical digest.
        let digest: [u8;32] = hex::decode(sha256).expect("validated digest").try_into().expect("bounded digest");
        (format!("v{version}"), asset, self.offer.source_commit, size, digest, self.job, self.until)
    }
}

#[cfg(all(windows, feature = "verified-app-updates"))]
#[must_use = "dropping a reviewed managed transaction is fail-closed; the owner remains busy"]
pub(crate) struct ManagedHandoff {
    exact: Offer,
    job: Job,
    verified: crate::app_update_artifact_stage::ValidatedWindows,
    attempted: bool,
    offered_to_native: bool,
    current_review: crate::alerts::PreviewGuard,
}

#[cfg(all(windows, feature = "verified-app-updates"))]
#[must_use]
pub(crate) struct ManagedInstallRequest {
    exact: Offer,
    job: Job,
    slot: crate::app_update_artifact_stage::ProvisionalManagedSlot,
    current_review: crate::alerts::PreviewGuard,
}

#[cfg(all(windows, feature = "verified-app-updates"))]
pub(crate) struct ManagedInstallScope<'a> {
    pub(crate) install: [u8; 32],
    pub(crate) channel: Channel,
    pub(crate) repository_id: u64,
    pub(crate) release_id: u64,
    pub(crate) until_ms: u64,
    pub(crate) release: &'a Release,
    pub(crate) source_commit: &'a str,
}

// Borrowed once from the exact approved and still-held review. This is
// local intent and artifact identity, never native enrollment/grant.
#[cfg(all(windows, feature = "verified-app-updates"))]
pub(crate) struct NativeLocalReview<'a> {
    pub(crate) scope: ManagedInstallScope<'a>,
    pub(crate) nonce: [u8; 32],
}

#[cfg(all(windows, feature = "verified-app-updates"))]
impl ManagedInstallRequest {
    // The protected launcher transport must itself authenticate and consume
    // this request. Native retirement may begin only after positive admission.
    // The original review is still required during this last potentially slow
    // file identity check. Never grant via an untrusted path or UI projection.
    pub(crate) fn submit_once(self, now_ms: impl Fn() -> u64,
        send: impl FnOnce(ManagedInstallScope<'_>, &std::path::Path, &[(&'static str, [u8;32])],
            [std::os::windows::io::RawHandle; 5])
            -> crate::app_update_artifact_stage::Delivery) -> crate::app_update_artifact_stage::Delivery {
        use crate::app_update_artifact_stage::Delivery;
        let current = || self.job.is_current() && now_ms() < self.exact.until_ms
            && (self.current_review)() && self.job.is_current() && now_ms() < self.exact.until_ms;
        if !current() { return Delivery::NotSent; }
        let Some(release_id) = self.exact.admitted_release_id else { return Delivery::NotSent; };
        let scope = ManagedInstallScope { install: self.exact.install, channel: self.job.channel,
            repository_id: self.exact.repository_id, release_id, until_ms: self.exact.until_ms,
            release: &self.exact.release, source_commit: &self.exact.source_commit };
        self.slot.transfer_once(current, |path, inventory, handles| send(scope, path, inventory, handles))
    }
}

#[cfg(all(windows, feature = "verified-app-updates"))]
impl ManagedHandoff {
    pub(crate) fn bind_visible_confirmation(&mut self, visible: crate::alerts::PreviewGuard) {
        let old=self.current_review.clone();
        self.current_review=Arc::new(move || visible() && old() && visible());
    }

    pub(crate) fn offer_native_review(&mut self, now: impl Fn() -> u64, nonce: [u8;32])
        -> Option<NativeLocalReview<'_>> {
        if std::mem::replace(&mut self.offered_to_native,true) || nonce==[0;32]
            || !self.native_review_current(&now) { return None; }
        Some(NativeLocalReview { nonce, scope: ManagedInstallScope {
            install:self.exact.install, channel:self.job.channel, repository_id:self.exact.repository_id,
            release_id:self.exact.admitted_release_id?, until_ms:self.exact.until_ms,
            release:&self.exact.release, source_commit:&self.exact.source_commit,
        } })
    }

    pub(crate) fn native_review_current(&self, now: impl Fn() -> u64) -> bool {
        !self.attempted && now()<self.exact.until_ms && self.job.is_current() && (self.current_review)()
            && self.verified.matches_managed_owner(&self.job,&self.exact.release.asset,
                &self.exact.source_commit,self.exact.release.size,&self.exact.release.sha256)
            && (self.current_review)() && self.job.is_current() && now()<self.exact.until_ms
    }

    pub(crate) fn materialize_once(&mut self, parent: &std::path::Path, now_ms: impl Fn() -> u64,
        current_visible_review: impl Fn() -> bool)
        -> std::io::Result<crate::app_update_artifact_stage::ProvisionalManagedSlot> {
        if std::mem::replace(&mut self.attempted, true) {
            return Err(std::io::ErrorKind::PermissionDenied.into());
        }
        let expiry = self.exact.until_ms;
        let job = &self.job;
        self.verified.materialize_provisional(parent, || job.is_current() && now_ms() < expiry
            && (self.current_review)() && current_visible_review() && job.is_current() && now_ms() < expiry)
    }

    pub(crate) fn prepare_launcher_request(mut self, parent: &std::path::Path,
        now_ms: impl Fn() -> u64) -> std::io::Result<ManagedInstallRequest> {
        let slot = self.materialize_once(parent, &now_ms, || true)?;
        Ok(ManagedInstallRequest { exact: self.exact, job: self.job, slot, current_review: self.current_review })
    }
}

pub(crate) struct Owner {
    settings: Settings,
    target: Target,
    installed: Version,
    install: [u8; 32],
    repository_id: u64,
    default_scope: Option<crate::alerts::PreviewGuard>,
    launch_observed: bool,
    active: Option<Job>,
    available: Option<Offer>,
    staged: Option<VerifiedPayload>,
    #[cfg(all(windows, feature = "verified-app-updates"))]
    managed: Option<crate::app_update_artifact_stage::ValidatedWindows>,
    handoff: Option<Job>,
    uncertain: bool,
}

// An authenticated prior-owner transport request, not a new tray/CLI action.
#[cfg(all(windows, feature = "verified-app-updates"))]
pub(crate) struct ManagedRetirement {
    until: ManagedRetirementCutoff,
    live_authority: crate::alerts::PreviewGuard,
    ack: Box<dyn FnOnce() + Send>,
}

#[cfg(all(windows, feature = "verified-app-updates"))]
enum ManagedRetirementCutoff {
    NativeTick(u64),
    #[cfg(test)]
    Fixture(std::time::Instant),
}

#[cfg(all(windows, feature = "verified-app-updates"))]
impl ManagedRetirement {
    pub(crate) fn current(&self) -> bool {
        let current = || match self.until {
            ManagedRetirementCutoff::NativeTick(cutoff) => crate::app_update_launcher_adapter::tick() < cutoff,
            #[cfg(test)]
            ManagedRetirementCutoff::Fixture(cutoff) => std::time::Instant::now() < cutoff,
        };
        current() && (self.live_authority)() && current()
    }

    pub(crate) fn retained_by(mut self, grant_cutoff: u64,
        original_owner: crate::alerts::PreviewGuard) -> Option<Self> {
        let native = self.live_authority;
        self.live_authority = std::sync::Arc::new(move || {
            let now = crate::app_update_launcher_adapter::tick;
            now() < grant_cutoff && original_owner() && native()
                && original_owner() && now() < grant_cutoff
        });
        self.current().then_some(self)
    }

    // The parent still corroborates actual clean process/job retirement and
    // obtains the writer lease. This event grants neither install nor Restart.
    pub(crate) fn acknowledge(self) {
        if self.current() { (self.ack)(); }
    }

    /// Only after the native prior-owner endpoint observed the exact accepted
    /// request's existing deadline and retained its identity/owner lease.
    /// No new deadline is calculated when the request enters the UI queue.
    pub(crate) unsafe fn from_native_request(original_cutoff: u64,
        live_authority: crate::alerts::PreviewGuard, ack: impl FnOnce() + Send + 'static) -> Option<Self> {
        let request = Self { until: ManagedRetirementCutoff::NativeTick(original_cutoff),
            live_authority, ack: Box::new(ack) };
        request.current().then_some(request)
    }

    #[cfg(test)]
    pub(crate) fn fixture(until: std::time::Instant, live_authority: crate::alerts::PreviewGuard,
        ack: impl FnOnce() + Send + 'static) -> Self {
        Self { until: ManagedRetirementCutoff::Fixture(until), live_authority, ack: Box::new(ack) }
    }
}

impl Owner {
    pub(crate) fn new(settings: Settings, target: Target, installed: Version, install: [u8; 32], repository_id: u64) -> Self {
        Self { settings, target, installed, install, repository_id, default_scope: None, launch_observed: false,
            active: None, available: None, staged: None,
            #[cfg(all(windows, feature = "verified-app-updates"))]
            managed: None, handoff: None, uncertain: false }
    }

    fn revoke(&mut self) {
        if let Some(job) = &self.handoff { job.lease.store(false, Ordering::Release); }
        if let Some(job) = self.active.take() { job.lease.store(false, Ordering::Release); }
    }

    pub(crate) fn revoke_view(&mut self) {
        self.revoke();
        self.available = None;
        self.staged = None;
        #[cfg(all(windows, feature = "verified-app-updates"))]
        { self.managed = None; }
    }

    pub(crate) fn change_settings(&mut self, settings: Settings) {
        if self.settings == settings { return; }
        self.revoke_view();
        self.settings = settings;
    }

    fn begin(&mut self, operation: Operation) -> Job {
        self.revoke();
        let job = Job { lease: Arc::new(AtomicBool::new(true)), original: self.default_scope.clone(),
            channel: self.settings.channel, operation };
        self.active = Some(job.clone());
        job
    }

    // A disabled launch check consumes the launch opportunity without asking
    // the transport to do anything. Toggling the setting later is not a timer.
    pub(crate) fn on_launch(&mut self) -> Option<Job> {
        if std::mem::replace(&mut self.launch_observed, true) || !self.settings.check_on_launch {
            return None;
        }
        self.check_now()
    }

    pub(crate) fn check_now(&mut self) -> Option<Job> {
        if self.handoff.is_some() || self.uncertain { return None; }
        self.revoke_view();
        Some(self.begin(Operation::Check))
    }

    fn owns(&self, job: &Job, mode: Operation) -> bool {
        job.is_current() && job.channel == self.settings.channel && job.operation == mode
            && self.active.as_ref().is_some_and(|active| Arc::ptr_eq(&job.lease, &active.lease))
    }

    fn finish_check(&mut self, job: &Job, indexes: Vec<Index>, now_ms: u64) -> Option<Selection> {
        self.finish_with_distribution(job, indexes, now_ms, None)
    }

    fn finish_with_distribution(&mut self, job: &Job, indexes: Vec<Index>, now_ms: u64,
        distribution: Option<(u64, &DistributionAdmission)>) -> Option<Selection> {
        if !self.owns(job, Operation::Check) { return None; }
        self.revoke();
        if indexes.len() > 24 || self.repository_id == 0 || self.install == [0; 32] {
            return Some(Selection::InvalidInventory);
        }
        let offers: Vec<Release> = indexes.iter().filter(|index| index.repository_id == self.repository_id)
            .flat_map(|index| index.artifacts.iter().cloned()).collect();
        let result = select(&offers, self.target, job.channel, &self.installed);
        if let Selection::Available(release) = &result {
            let index = indexes.iter().find(|index| index.repository_id == self.repository_id && index.artifacts.contains(release))?;
            let mut until_ms = now_ms.checked_add(15 * 60 * 1000)?;
            let admitted_release_id = if release.target == Target::WindowsX64ManagedV1 {
                let Some((release_id, clearance)) = distribution.filter(|(id, grant)|
                    grant.permits(self.repository_id, *id, index, release, self.install, now_ms))
                else { return Some(Selection::InvalidInventory); };
                debug_assert_eq!(release_id, clearance.release_id);
                until_ms = until_ms.min(clearance.expires_ms);
                Some(release_id)
            } else { None };
            self.available = Some(Offer { release: release.clone(), repository_id: self.repository_id,
                admitted_release_id, source_commit: index.source_commit.clone(), install: self.install, until_ms });
        }
        Some(result)
    }

    fn current_offer(&self, offer: &Offer, now_ms: u64) -> bool {
        now_ms < offer.until_ms && self.available.as_ref() == Some(offer)
            && offer.install == self.install && offer.release.target == self.target
            && offer.release.version.cmp_precedence(&self.installed).is_gt()
            && self.settings.channel.allows(&offer.release.version)
    }

    fn begin_download(&mut self, now_ms: u64) -> Option<(Job, Offer)> {
        if self.active.is_some() { return None; }
        let offer = self.available.clone().filter(|offer| self.current_offer(offer, now_ms))?;
        self.staged = None;
        Some((self.begin(Operation::Download), offer))
    }

    #[cfg(all(windows, feature = "verified-app-updates"))]
    pub(crate) fn begin_managed_transfer(&mut self, now_ms: u64, now: std::time::Instant)
        -> Option<(Job, crate::app_update_artifact_stage::ArtifactRequest)> {
        if self.target != Target::WindowsX64ManagedV1 || self.handoff.is_some() || self.uncertain { return None; }
        let (job, offer) = self.begin_download(now_ms)?;
        if !offer.release.sha256.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            self.revoke_view();
            return None;
        }
        let until = now.checked_add(std::time::Duration::from_millis(offer.until_ms.checked_sub(now_ms)?.min(119_000)))?;
        let transfer = ManagedTransfer { offer, job: job.clone(), until };
        let request = crate::app_update_artifact_stage::ArtifactRequest::authorized_managed(transfer);
        if request.is_none() { self.revoke_view(); }
        request.map(|request| (job, request))
    }

    #[cfg(all(windows, feature = "verified-app-updates"))]
    pub(crate) fn finish_managed_transfer(&mut self, job: &Job,
        verified: crate::app_update_artifact_stage::ValidatedWindows, now_ms: u64) -> bool {
        if self.target != Target::WindowsX64ManagedV1 || self.managed.is_some() || !self.owns(job, Operation::Download) {
            return false;
        }
        let exact = self.available.as_ref().filter(|offer| self.current_offer(offer, now_ms));
        if !exact.is_some_and(|o| verified.matches_managed_owner(job, &o.release.asset, &o.source_commit,
            o.release.size, &o.release.sha256)) {
            self.revoke_view();
            return false;
        }
        // Keep this same supervised transfer's lease alive for reviewed
        // extraction. Another Check revokes and drops this provisional stage.
        self.managed = Some(verified);
        true
    }

    #[cfg(all(windows, feature = "verified-app-updates"))]
    pub(crate) fn managed_review_release(&self, job: &Job, now_ms: u64) -> Option<&Release> {
        if self.handoff.is_some() || !self.owns(job, Operation::Download) { return None; }
        let stage = self.managed.as_ref()?;
        self.available.as_ref().filter(|offer| self.current_offer(offer, now_ms)
            && stage.matches_managed_owner(job, &offer.release.asset, &offer.source_commit,
                offer.release.size, &offer.release.sha256)).map(|offer| &offer.release)
    }

    #[cfg(all(windows, feature = "verified-app-updates"))]
    pub(crate) fn consume_managed_review(&mut self, job: &Job, now_ms: u64,
        current_review: crate::alerts::PreviewGuard,
        exact_local_consent: impl FnOnce(&Release) -> bool) -> Option<ManagedHandoff> {
        if self.handoff.is_some() || !self.owns(job, Operation::Download) { return None; }
        let exact = self.available.clone().filter(|offer| self.current_offer(offer, now_ms))?;
        if self.managed_review_release(job, now_ms).is_none() || !current_review() || !exact_local_consent(&exact.release)
            || !current_review() || !job.is_current() { return None; }
        let verified = self.managed.take()?;
        self.available = None;
        self.handoff = Some(job.clone());
        Some(ManagedHandoff { exact, job: job.clone(), verified, attempted: false, offered_to_native: false, current_review })
    }

    fn finish_download(&mut self, job: &Job, verified: Option<VerifiedPayload>, now_ms: u64) -> bool {
        if !self.owns(job, Operation::Download) { return false; }
        self.revoke();
        self.staged = verified.filter(|payload| self.current_offer(&payload.offer, now_ms));
        self.staged.is_some()
    }

    fn prepare_handoff(&mut self, reviewed: &Offer, now_ms: u64) -> Option<Job> {
        if self.active.is_some() || !self.current_offer(reviewed, now_ms)
            || self.staged.as_ref().map(|payload| &payload.offer) != Some(reviewed)
        { return None; }
        Some(self.begin(Operation::PrepareHandoff))
    }

    // Consume the staged offer once, but keep the active reservation until
    // the adapter positively reconciles. This is not enrollment or Ready.
    fn take_handoff(&mut self, job: &Job, displayed: &Offer, now_ms: u64) -> Option<ReviewedHandoff> {
        if !self.owns(job, Operation::PrepareHandoff) || !self.current_offer(displayed, now_ms)
            || self.staged.as_ref().map(|payload| &payload.offer) != Some(displayed)
        { return None; }
        let payload = self.staged.take()?;
        self.available = None;
        self.handoff = Some(job.clone());
        Some(ReviewedHandoff { job: job.clone(), payload })
    }

    fn settle_handoff(&mut self, receipt: ReviewedHandoff, positively_reconciled: bool) -> bool {
        if !self.handoff.as_ref().is_some_and(|job| Arc::ptr_eq(&job.lease, &receipt.job.lease)) {
            return false;
        }
        self.handoff = None;
        self.revoke();
        if !positively_reconciled { self.uncertain = true; }
        positively_reconciled
    }

}

impl Drop for Owner {
    fn drop(&mut self) { self.revoke(); }
}

// No current archive implies this layout or creates an enrollment. Installer
// adapters must establish it independently, under a single per-root writer.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ManagedHost { EnrolledWindows, EnrolledLinux, ExternalManager }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum LaunchSlot { Previous, Pending, Refuse }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Journal {
    // Old paired slot is always left intact before committing the pointer.
    Prepared,
    // Pointer to the pending slot installed, but no authoritative ready receipt yet.
    AwaitingReady,
    // Durable exact same-slot owner ready receipt consumed.
    Committed,
}

// Revision comparisons are of exact pinned profile bytes. These observations
// must be made under the owned writer with the previous parser and exact pair.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProfileRecovery {
    OriginalOrCompatibleEdits,
    // Explicit restoration of the exact earlier snapshot was completed and
    // reverified. Merely possessing a backup does not grant launch.
    ExactRestoreConfirmed,
    // No new user edits, but migration means the old parser rejects this file.
    NeedsReviewedRestore,
    // New incompatible edits, unreadable bytes, or uncertain identity.
    PreserveAndQuarantine,
}

fn prior_profile(pre_update: [u8; 32], migrated: Option<[u8; 32]>,
    observed: Option<[u8; 32]>, old_parser_accepts: bool, restored: bool,
) -> ProfileRecovery {
    let Some(observed) = observed else { return ProfileRecovery::PreserveAndQuarantine; };
    if observed == pre_update && old_parser_accepts {
        return if restored { ProfileRecovery::ExactRestoreConfirmed } else { ProfileRecovery::OriginalOrCompatibleEdits };
    }
    if old_parser_accepts && !restored { return ProfileRecovery::OriginalOrCompatibleEdits; }
    if migrated == Some(observed) && !restored { return ProfileRecovery::NeedsReviewedRestore; }
    ProfileRecovery::PreserveAndQuarantine
}

#[derive(Clone, Copy)]
struct Recovery {
    layout: ManagedHost,
    journal: Journal,
    previous_verified: bool,
    profile: ProfileRecovery,
    pending_verified: bool,
    pending_retired: bool,
    // Represents positively verified shutdown (including display restoration),
    // no competing owner, exact enrollment, and exclusive journal ownership.
    authority: bool,
}

fn recover(state: Recovery) -> LaunchSlot {
    use Journal::*;
    use LaunchSlot::*;
    if !state.authority || state.layout == ManagedHost::ExternalManager { return Refuse; }
    let old_pair = state.previous_verified && matches!(state.profile,
        ProfileRecovery::OriginalOrCompatibleEdits | ProfileRecovery::ExactRestoreConfirmed);
    match state.journal {
        Committed if state.pending_verified => Pending,
        Prepared if old_pair => Previous,
        AwaitingReady if state.pending_retired && old_pair => Previous,
        Committed | Prepared | AwaitingReady => Refuse,
    }
}

// Logical owner seam for the future native adapter. One in-flight revision
// and expected exact slots are retained through confirmation and settlement.
// All callbacks here are model fixtures; no native file or process API.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ActivationScope {
    install: [u8; 32],
    profile: [u8; 32],
    previous_slot: [u8; 32],
    pending_slot: [u8; 32],
    consent: u64,
}

struct Activation {
    exact: ActivationScope,
    state: Journal,
    spawned: bool,
    unknown: bool,
}

impl Activation {
    fn prepare(exact: ActivationScope) -> Option<Self> {
        if exact.install == [0; 32] || exact.profile == [0; 32] || exact.consent == 0
            || exact.previous_slot == exact.pending_slot || exact.previous_slot == [0; 32]
            || exact.pending_slot == [0; 32]
        { return None; }
        Some(Self { exact, state: Journal::Prepared, spawned: false, unknown: false })
    }

    // The concrete native implementation must hold pins and the owner writer
    // while invoking the final gate and writing the journal. In-flight install
    // intents cannot be replaced by channel switch or generic profile writes.
    fn reserve_launch(&mut self, live: ActivationScope, retired_and_restored: bool,
        durable: impl FnOnce(Journal) -> bool) -> bool
    {
        if self.unknown || self.state != Journal::Prepared || !retired_and_restored || live != self.exact {
            return false;
        }
        if !durable(Journal::AwaitingReady) { self.unknown = true; return false; }
        self.state = Journal::AwaitingReady;
        true
    }

    fn spawn_once(&mut self, live: ActivationScope, launch: impl FnOnce([u8; 32]) -> bool) -> bool {
        if self.unknown || self.state != Journal::AwaitingReady || self.spawned || live != self.exact {
            return false;
        }
        self.spawned = true;
        if !launch(self.exact.pending_slot) { self.unknown = true; return false; }
        true
    }

    fn settle_ready(&mut self, live: ActivationScope, observed_slot: [u8; 32],
        durable: impl FnOnce(Journal) -> bool) -> bool
    {
        if self.unknown || !self.spawned || self.state != Journal::AwaitingReady || live != self.exact
            || observed_slot != self.exact.pending_slot
        { return false; }
        if !durable(Journal::Committed) { self.unknown = true; return false; }
        self.state = Journal::Committed;
        true
    }
}

#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[path = "app_update_journal_windows.rs"]
mod journal_windows;
#[cfg(all(test, windows, any(debug_assertions, pressense_transient)))]
#[path = "app_update_settings_windows.rs"]
mod settings_windows;

#[cfg(all(test, windows, feature = "verified-app-updates"))]
pub(crate) fn approved_managed_test_offer(body: &[u8], commit: &str) -> (Owner, Job) {
    use sha2::{Digest, Sha256};
    let target = Target::WindowsX64ManagedV1;
    let mut owner = Owner::new(Settings { channel: Channel::Alpha, check_on_launch: false },
        target, "0.2.0-alpha.17".parse().unwrap(), [1; 32], REPOSITORY_ID);
    let version = "0.2.0-alpha.18".parse().unwrap();
    let release = Release { asset: target.asset(&version), version, target,
        size: body.len() as u64, sha256: hex::encode(Sha256::digest(body)) };
    let check = owner.check_now().unwrap();
    let index = Index { schema: 1, repository: REPOSITORY.into(), channel: Channel::Alpha,
        repository_id: REPOSITORY_ID, tag: "v0.2.0-alpha.18".into(),
        source_commit: commit.into(), artifacts: vec![release] };
    let admission = DistributionAdmission { repository_id: REPOSITORY_ID, release_id: 77,
        tag: index.tag.clone(), source_commit: commit.into(), artifact: index.artifacts[0].clone(),
        audience: DistributionAudience::Pilot([1;32]), not_before_ms: 0, expires_ms: 30_000 };
    assert!(matches!(owner.finish_with_distribution(&check, vec![index], 1, Some((77, &admission))),
        Some(Selection::Available(_))));
    let (job, _) = owner.begin_managed_transfer(2, std::time::Instant::now()).unwrap();
    (owner, job)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn version(v: &str) -> Version { Version::parse(v).unwrap() }
    fn offer(v: &str, target: Target) -> Release {
        let version = version(v);
        let asset = target.asset(&version);
        Release { version, target, asset,
            size: 10, sha256: "a".repeat(64) }
    }

    #[test]
    fn app_update_recovery_never_loses_verified_previous_slot_or_reopens_while_pending_owner_lives() {
        for host in [ManagedHost::EnrolledWindows, ManagedHost::EnrolledLinux] {
            let old = Recovery { layout: host, journal: Journal::Prepared, previous_verified: true,
                profile: ProfileRecovery::OriginalOrCompatibleEdits, pending_verified: true, pending_retired: false, authority: true };
            assert_eq!(recover(old), LaunchSlot::Previous);
            let launched = Recovery { journal: Journal::AwaitingReady, ..old };
            assert_eq!(recover(launched), LaunchSlot::Refuse);
            assert_eq!(recover(Recovery { pending_retired: true, ..launched }), LaunchSlot::Previous);
            let committed = Recovery { journal: Journal::Committed, ..launched };
            assert_eq!(recover(committed), LaunchSlot::Pending);
            assert_eq!(recover(Recovery { pending_verified: false, ..committed }), LaunchSlot::Refuse);
            assert_eq!(recover(Recovery { authority: false, ..old }), LaunchSlot::Refuse);
            assert_eq!(recover(Recovery { layout: ManagedHost::ExternalManager, ..old }), LaunchSlot::Refuse);
        }
    }

    #[test]
    fn app_update_discovery_untrusted_newest_never_falls_back_or_gets_a_download_slot() {
        use crate::update_discovery::{Response, Scope};
        use std::{time::{Duration, Instant}, cell::RefCell, collections::VecDeque};
        let release = |version: &str, id: u64| serde_json::json!({
            "id": id, "tag_name": version, "draft":false, "prerelease":false, "immutable":true,
            "published_at":"2026-12-01T12:30:00Z",
            "html_url":format!("https://github.com/JediRhymeTrix/PresSense/releases/tag/{version}"),
            "assets":[{"id":100+id,"name":"update-index.json","state":"uploaded","size":512,
                "browser_download_url":format!("https://github.com/JediRhymeTrix/PresSense/releases/download/{version}/update-index.json")}]
        });
        let source_commit = "b".repeat(40);
        let replies = RefCell::new(VecDeque::from([
            serde_json::json!({"id":REPOSITORY_ID,"full_name":REPOSITORY,"private":false,"fork":false}),
            serde_json::json!([release("v4.0.0",7),release("v3.0.0",8)]),
            serde_json::json!({"ref":"refs/tags/v4.0.0","object":{"type":"commit","sha":source_commit}}),
        ]));
        let stop = AtomicBool::new(false);
        let scope = Scope { stop:&stop, deadline:Instant::now()+Duration::from_secs(2) };
        let mut owner = owner(Settings::default());
        owner.repository_id = REPOSITORY_ID;
        let job = owner.check_now().unwrap();
        let mut hits = 0;
        let result = qualify_check(&mut owner, &job, &scope, &mut |request, _| {
            Ok(Response { status:200, final_url:request.url(),
                body:serde_json::to_vec(&replies.borrow_mut().pop_front().expect("bounded exact request")).unwrap() })
        }, || 10, |candidate, sha, _| {
            hits += 1;
            assert_eq!(candidate.tag(), "v4.0.0");
            assert_eq!(sha, source_commit);
            None
        });
        assert_eq!(hits, 1);
        assert_eq!(result, Some(CheckStatus::OfficialHandoff { tag:"v4.0.0".into() }));
        assert!(owner.begin_download(11).is_none());
    }

    #[test]
    fn app_update_sidecar_requires_exact_paired_image_retirement_subject_and_no_ambiguous_output() {
        let digest = [4; 32];
        let commit = "a".repeat(40);
        let reply = serde_json::json!({
            "protocol":1,"subject":"update-index.json","sha256":hex::encode(digest),
            "source_commit":commit,"repository_id":REPOSITORY_ID.to_string(),"signed_at":1000
        });
        let bytes = serde_json::to_vec(&reply).unwrap();
        let completed = || CompletedVerifier { image_pinned: true, exact_pipe: true, retired: true,
            successful: true, bytes: &bytes };
        assert!(consume_sidecar(completed(), "update-index.json", digest, &commit, 1001).is_some());
        assert!(consume_sidecar(completed(), "different.json", digest, &commit, 1001).is_none());
        assert!(consume_sidecar(completed(), "update-index.json", [5; 32], &commit, 1001).is_none());
        assert!(consume_sidecar(CompletedVerifier { retired: false, ..completed() },
            "update-index.json", digest, &commit, 1001).is_none());
        assert!(consume_sidecar(CompletedVerifier { image_pinned: false, ..completed() },
            "update-index.json", digest, &commit, 1001).is_none());
        assert!(consume_sidecar(CompletedVerifier { exact_pipe: false, ..completed() },
            "update-index.json", digest, &commit, 1001).is_none());
        assert!(consume_sidecar(CompletedVerifier { successful: false, ..completed() },
            "update-index.json", digest, &commit, 1001).is_none());
        assert!(consume_sidecar(completed(), "update-index.json", digest, &commit, 800).is_none());
        let mut duplicate = bytes.clone();
        duplicate.extend_from_slice(&bytes);
        assert!(consume_sidecar(CompletedVerifier { bytes: &duplicate, ..completed() },
            "update-index.json", digest, &commit, 1001).is_none());
    }

    #[test]
    fn app_update_journals_pending_before_spawn_and_retires_ambiguous_activation() {
        let scope = ActivationScope { install: [1; 32], profile: [2; 32], previous_slot: [3; 32],
            pending_slot: [4; 32], consent: 12 };
        let newer = ActivationScope { profile: [5; 32], ..scope };
        let mut job = Activation::prepare(scope).unwrap();
        assert!(!job.spawn_once(scope, |_| panic!("before durable journal")));
        assert!(!job.reserve_launch(newer, true, |_| panic!("stale profile")));
        assert!(!job.reserve_launch(scope, false, |_| panic!("old process not retired")));
        assert!(job.reserve_launch(scope, true, |queued| queued == Journal::AwaitingReady));
        assert_eq!(job.state, Journal::AwaitingReady); // crash here must not start both slots
        assert!(!job.spawn_once(newer, |_| panic!("wrong scope")));
        assert!(job.spawn_once(scope, |slot| slot == scope.pending_slot));
        assert!(!job.spawn_once(scope, |_| panic!("one spawn only")));
        assert!(!job.settle_ready(scope, scope.previous_slot, |_| panic!("not the candidate")));
        assert!(job.settle_ready(scope, scope.pending_slot, |record| record == Journal::Committed));
        let mut uncertain = Activation::prepare(scope).unwrap();
        assert!(!uncertain.reserve_launch(scope, true, |_| false));
        assert!(!uncertain.reserve_launch(scope, true, |_| panic!("ambiguous journal")));
    }

    #[test]
    fn app_update_rollback_requires_previous_parser_compatible_bytes_and_preserves_new_edits() {
        use ProfileRecovery::*;
        let original = [1; 32];
        let migration = [2; 32];
        let user_edit = [3; 32];
        assert_eq!(prior_profile(original, Some(migration), Some(user_edit), false, false), PreserveAndQuarantine);
        assert_eq!(prior_profile(original, Some(migration), Some(user_edit), true, false), OriginalOrCompatibleEdits);
        assert_eq!(prior_profile(original, Some(migration), Some(migration), false, false), NeedsReviewedRestore);
        assert_eq!(prior_profile(original, Some(migration), Some(original), true, true), ExactRestoreConfirmed);
        assert_eq!(prior_profile(original, Some(migration), None, true, false), PreserveAndQuarantine);
        for profile in [NeedsReviewedRestore, PreserveAndQuarantine, ExactRestoreConfirmed] {
            let recovered = recover(Recovery {
                layout: ManagedHost::EnrolledWindows, journal: Journal::AwaitingReady,
                previous_verified: true, profile, pending_verified: true, pending_retired: true, authority: true,
            });
            assert_eq!(recovered, if profile == ExactRestoreConfirmed { LaunchSlot::Previous } else { LaunchSlot::Refuse });
        }
    }

    #[test]
    fn app_update_index_is_bound_to_trusted_subject_repo_workflow_ref_commit_and_channel() {
        use sha2::{Digest, Sha256};
        let commit = "b".repeat(40);
        let body = serde_json::json!({
            "schema": 1, "repository": REPOSITORY, "tag": "v2.0.0-rc.1", "channel": "beta",
            "source_commit": commit, "artifacts": [{
                "version": "2.0.0-rc.1", "target": "windows-x64", "asset": "PresSense-v2.0.0-rc.1-windows-x64.zip",
                "size": 512, "sha256": "a".repeat(64)
            }]
        });
        let bytes = serde_json::to_vec(&body).unwrap();
        let mut proof = VerifiedSubject {
            name: "update-index.json".into(),
            repository_id: 42, repository: REPOSITORY.into(), workflow: RELEASE_WORKFLOW.into(),
            source_ref: RELEASE_SOURCE_REF.into(), source_commit: commit, digest: Sha256::digest(&bytes).into(),
            hosted_runner: true,
        };
        assert!(parse_index(&bytes, 42, "v2.0.0-rc.1", &proof).is_some());
        proof.name = "PresSense-v2.0.0-rc.1-windows-x64.zip".into();
        assert!(parse_index(&bytes, 42, "v2.0.0-rc.1", &proof).is_none());
        proof.name = "update-index.json".into();
        assert!(parse_index(&bytes, 43, "v2.0.0-rc.1", &proof).is_none());
        assert!(parse_index(&bytes, 42, "v2.0.0-rc.2", &proof).is_none());
        proof.hosted_runner = false;
        assert!(parse_index(&bytes, 42, "v2.0.0-rc.1", &proof).is_none());
        proof.hosted_runner = true;
        proof.workflow.push_str(".old");
        assert!(parse_index(&bytes, 42, "v2.0.0-rc.1", &proof).is_none());
        proof.workflow = RELEASE_WORKFLOW.into();
        let mut edited = body;
        edited["channel"] = serde_json::Value::String("stable".into());
        let edited = serde_json::to_vec(&edited).unwrap();
        assert!(parse_index(&edited, 42, "v2.0.0-rc.1", &proof).is_none());
        proof.digest = Sha256::digest(&edited).into();
        assert!(parse_index(&edited, 42, "v2.0.0-rc.1", &proof).is_none());
    }

    #[test]
    fn app_update_managed_target_never_crosses_legacy_zip_or_buffered_activation() {
        let mut managed = offer("3.0.0", Target::WindowsX64ManagedV1);
        let old = offer("4.0.0", Target::WindowsX64);
        assert_eq!(managed.asset, "PresSense-v3.0.0-windows-x64-managed.zip");
        assert_eq!(select(&[old.clone(), managed.clone()], Target::WindowsX64ManagedV1,
            Channel::Stable, &version("2.0.0")), Selection::Available(managed.clone()));
        assert_eq!(select(&[old.clone(), managed.clone()], Target::WindowsX64,
            Channel::Stable, &version("2.0.0")), Selection::Available(old));
        let mut proof = fake_subject(b"app-update");
        proof.name = managed.asset.clone();
        managed.sha256 = hex::encode(proof.digest);
        let mut owner = Owner::new(Settings::default(), Target::WindowsX64ManagedV1, version("2.0.0"), [3;32], 42);
        let check = owner.check_now().unwrap();
        let index = fake_verified_index(&managed);
        let permit = DistributionAdmission { repository_id: 42, release_id: 77, tag: index.tag.clone(),
            source_commit: index.source_commit.clone(), artifact: managed.clone(), audience: DistributionAudience::Public,
            not_before_ms: 0, expires_ms: 30_000 };
        assert!(matches!(owner.finish_with_distribution(&check, vec![index], 1, Some((77, &permit))),
            Some(Selection::Available(_))));
        let (_, offer) = owner.begin_download(2).unwrap();
        assert!(verified_payload(&offer, b"app-update"[..].into(), &proof).is_none());
        managed.asset = "PresSense-v3.0.0-windows-x64.zip".into();
        assert!(!managed.fits(Target::WindowsX64ManagedV1));
    }

    #[test]
    fn app_update_staged_beta_only_exact_enrolled_pilot_can_install_until_public_admission() {
        let release = offer("3.0.0-beta.1", Target::WindowsX64ManagedV1);
        let mut index = fake_verified_index(&release);
        index.channel = Channel::Beta;
        let pilot = DistributionAdmission { repository_id: 42, release_id: 77,
            tag: index.tag.clone(), source_commit: index.source_commit.clone(), artifact: release.clone(),
            audience: DistributionAudience::Pilot([3;32]), not_before_ms: 2, expires_ms: 20 };
        let settings = Settings { channel: Channel::Beta, check_on_launch: false };
        let enroll = |id| Owner::new(settings, release.target, version("2.0.0"), [id;32], 42);
        let mut ordinary = enroll(1);
        let job = ordinary.check_now().unwrap();
        assert_eq!(ordinary.finish_check(&job, vec![index.clone()], 3), Some(Selection::InvalidInventory));
        let job = ordinary.check_now().unwrap();
        assert_eq!(ordinary.finish_with_distribution(&job, vec![index.clone()], 3, Some((77, &pilot))),
            Some(Selection::InvalidInventory));
        assert!(ordinary.begin_download(4).is_none());

        let mut designated = enroll(3);
        let mut wrong = pilot.clone();
        wrong.artifact.sha256 = "c".repeat(64);
        for (release_id, policy) in [(78, &pilot), (77, &wrong)] {
            let job = designated.check_now().unwrap();
            assert_eq!(designated.finish_with_distribution(&job, vec![index.clone()], 3,
                Some((release_id, policy))), Some(Selection::InvalidInventory));
        }
        let job = designated.check_now().unwrap();
        assert_eq!(designated.finish_with_distribution(&job, vec![index.clone()], 3, Some((77, &pilot))),
            Some(Selection::Available(release.clone())));
        assert!(designated.begin_download(20).is_none());

        let published = DistributionAdmission { audience: DistributionAudience::Public, ..pilot };
        let job = ordinary.check_now().unwrap();
        assert_eq!(ordinary.finish_with_distribution(&job, vec![index], 3, Some((77, &published))),
            Some(Selection::Available(release)));
    }

    #[test]
    fn app_update_channels_prefer_newer_eligible_semver_without_downgrading() {
        let target = Target::WindowsX64;
        let alpha = offer("3.0.0-alpha.10", target);
        let beta = offer("3.0.0-beta.2", target);
        let stable = offer("2.0.0", target);
        let list = [offer("3.0.0-alpha.2", target), alpha, beta.clone(), stable.clone()];
        assert_eq!(select(&list, target, Channel::Alpha, &version("1.0.0")), Selection::Available(beta.clone()));
        assert_eq!(select(&list, target, Channel::Beta, &version("3.0.0-alpha.2")), Selection::Available(beta));
        assert_eq!(select(&list, target, Channel::Stable, &version("1.0.0")), Selection::Available(stable));
        assert_eq!(select(&list, target, Channel::Stable, &version("3.0.0-beta.2")), Selection::WaitForChannel);
        assert_eq!(select(&list, target, Channel::Stable, &version("2.0.0+local")), Selection::Current);
    }

    #[test]
    fn app_update_targets_flavors_versions_and_inventory_fail_closed() {
        let target = Target::WindowsX64Transient;
        let a = offer("2.0.0-alpha.1", Target::WindowsX64);
        assert_eq!(select(&[a], target, Channel::Alpha, &version("1.0.0")), Selection::Current);
        let x = offer("3.0.0-preview.2", target);
        assert_eq!(select(&[x], target, Channel::Alpha, &version("1.0.0")), Selection::InvalidInventory);
        let x = offer("3.0.0", target);
        assert_eq!(select(&[x.clone(), x], target, Channel::Alpha, &version("1.0.0")), Selection::InvalidInventory);
        let rc = offer("3.0.0-rc.1", target);
        assert_eq!(select(&[rc.clone()], target, Channel::Beta, &version("1.0.0")), Selection::Available(rc));
        let mut path = offer("3.0.0", target);
        path.asset = "PresSense-../../other.zip".into();
        assert_eq!(select(&[path], target, Channel::Alpha, &version("1.0.0")), Selection::InvalidInventory);
    }

    fn owner(settings: Settings) -> Owner {
        Owner::new(settings, Target::WindowsX64, version("1.0.0"), [3; 32], 42)
    }

    fn fake_verified_index(chosen: &Release) -> Index {
        Index { schema: 1, repository: REPOSITORY.into(), tag: format!("v{}", chosen.version),
            channel: Channel::Stable, source_commit: "b".repeat(40), repository_id: 42, artifacts: vec![chosen.clone()] }
    }

    fn fake_subject(bytes: &[u8]) -> VerifiedSubject {
        use sha2::{Digest, Sha256};
        VerifiedSubject { name: Target::WindowsX64.asset(&version("3.0.0")),
            repository_id: 42, repository: REPOSITORY.into(), workflow: RELEASE_WORKFLOW.into(),
            source_ref: RELEASE_SOURCE_REF.into(), source_commit: "b".repeat(40),
            digest: Sha256::digest(bytes).into(), hosted_runner: true }
    }

    #[test]
    fn app_update_no_launch_job_if_disabled_and_manual_still_works() {
        let mut owner = owner(Settings { check_on_launch: false, ..Settings::default() });
        assert!(owner.on_launch().is_none());
        owner.change_settings(Settings::default());
        assert!(owner.on_launch().is_none());
        assert_eq!(owner.check_now().unwrap().operation, Operation::Check);
    }

    #[test]
    fn app_update_consumed_review_keeps_reservation_through_revocation_and_recovery() {
        for reconciled in [true, false] {
            let mut owner = owner(Settings::default());
            let bytes = b"app-update";
            let proof = fake_subject(bytes);
            let mut release = offer("3.0.0", Target::WindowsX64);
            release.sha256 = hex::encode(proof.digest);
            release.size = bytes.len() as u64;
            let job = owner.check_now().unwrap();
            assert!(matches!(owner.finish_check(&job, vec![fake_verified_index(&release)], 1),
                Some(Selection::Available(_))));
            let (download, offer) = owner.begin_download(2).unwrap();
            assert!(owner.finish_download(&download, verified_payload(&offer, bytes[..].into(), &proof), 3));
            let review = owner.prepare_handoff(&offer, 4).unwrap();
            let handoff = owner.take_handoff(&review, &offer, 4).unwrap();
            assert!(handoff.current(4));
            assert!(!handoff.current(offer.until_ms));
            assert!(owner.take_handoff(&review, &offer, 4).is_none());
            assert!(owner.check_now().is_none());
            owner.revoke_view();
            assert!(!handoff.current(5));
            assert!(owner.check_now().is_none());
            assert_eq!(owner.settle_handoff(handoff, reconciled), reconciled);
            assert_eq!(owner.check_now().is_some(), reconciled);
        }
    }

    #[cfg(all(windows, any(debug_assertions, pressense_transient)))]
    #[test]
    fn app_update_review_uses_same_locked_input_through_synthetic_ready() {
        use crate::{pinned_settings_file::PinnedLocalFile,
            app_update_view::{fixture_click, Intent, Status}};
        use std::{cell::Cell, ffi::OsStr};

        let bytes = b"app-update";
        let proof = fake_subject(bytes);
        let mut release = offer("3.0.0", Target::WindowsX64);
        release.sha256 = hex::encode(proof.digest);
        release.size = bytes.len() as u64;
        let preferences = Settings { check_on_launch: false, ..Settings::default() };
        let mut owner = owner(preferences);
        let installed = version("1.0.0");
        assert!(owner.on_launch().is_none());
        assert_eq!(fixture_click("Check now", true, Status::VerificationUnavailable, &installed, preferences), None);
        assert_eq!(fixture_click("Check now", true, Status::Idle, &installed, preferences), Some(Intent::CheckNow));
        let check = owner.check_now().unwrap();
        assert!(matches!(owner.finish_check(&check, vec![fake_verified_index(&release)], 1),
            Some(Selection::Available(_))));
        let (download, offer) = owner.begin_download(2).unwrap();
        assert!(owner.finish_download(&download, verified_payload(&offer, bytes[..].into(), &proof), 3));
        assert_eq!(fixture_click("Review verified update", false, Status::Available(&offer.release.version),
            &installed, preferences), None);
        assert_eq!(fixture_click("Review verified update", true, Status::Available(&offer.release.version),
            &installed, preferences), Some(Intent::ReviewVerifiedUpdate));
        let review = owner.prepare_handoff(&offer, 4).unwrap();
        let handoff = owner.take_handoff(&review, &offer, 4).unwrap();
        let scope = ActivationScope { install: offer.install, profile: [5;32], previous_slot: [6;32],
            pending_slot: proof.digest, consent: 7 };
        let state = Cell::new(Journal::Prepared);
        let mut activation = Activation::prepare(scope).unwrap();
        let result = PinnedLocalFile::with_immutable_input(OsStr::new(&offer.release.asset),
            &handoff.payload.bytes, 64, |path| {
                assert_eq!(std::fs::read(path).unwrap(), bytes);
                assert!(std::fs::write(path, bytes).is_err());
                assert!(handoff.current(5));
                assert!(!activation.reserve_launch(scope, false, |_| panic!("unrestored owner")));
                assert!(activation.reserve_launch(scope, true, |next| { state.set(next); true }));
                assert!(activation.spawn_once(scope, |slot| {
                    assert_eq!(state.get(), Journal::AwaitingReady);
                    assert_eq!(slot, proof.digest);
                    std::fs::read(path).is_ok_and(|held| held == bytes)
                }));
                assert!(!activation.settle_ready(scope, [7;32], |_| panic!("wrong slot")));
                assert!(handoff.current(6));
                assert!(activation.settle_ready(scope, proof.digest, |next| { state.set(next); true }));
                Ok(())
            });
        assert!(result.is_ok());
        assert_eq!(state.get(), Journal::Committed);
        assert!(owner.settle_handoff(handoff, true));
    }

    #[test]
    fn app_update_manual_check_and_consumed_review_obey_channel_and_build_precedence() {
        let mut owner = Owner::new(Settings { channel: Channel::Alpha, check_on_launch: false },
            Target::WindowsX64, version("0.2.0-alpha.18+build1"), [3;32], 42);
        let same = offer("0.2.0-alpha.18+build2", Target::WindowsX64);
        let check = owner.check_now().unwrap();
        assert_eq!(owner.finish_check(&check, vec![fake_verified_index(&same)], 10),
            Some(Selection::InvalidInventory));
        let mut same = offer("0.2.0-alpha.18", Target::WindowsX64);
        same.sha256 = "f".repeat(64);
        let check = owner.check_now().unwrap();
        assert_eq!(owner.finish_check(&check, vec![fake_verified_index(&same)], 11),
            Some(Selection::Current));
        assert!(owner.begin_download(12).is_none());

        let body = b"app-update";
        let mut alpha = offer("0.2.0-alpha.19", Target::WindowsX64);
        let mut proof = fake_subject(body);
        proof.name = alpha.asset.clone();
        alpha.sha256 = hex::encode(proof.digest);
        let check = owner.check_now().unwrap();
        let stable = Settings { channel: Channel::Stable, check_on_launch: false };
        owner.change_settings(stable);
        assert!(owner.finish_check(&check, vec![fake_verified_index(&alpha)], 13).is_none());
        assert!(owner.begin_download(14).is_none());
        owner.change_settings(Settings { channel: Channel::Alpha, ..stable });
        let check = owner.check_now().unwrap();
        assert_eq!(owner.finish_check(&check, vec![fake_verified_index(&alpha)], 15),
            Some(Selection::Available(alpha)));
        let (download, offer) = owner.begin_download(16).unwrap();
        assert!(owner.finish_download(&download, verified_payload(&offer, body[..].into(), &proof), 17));
        let review = owner.prepare_handoff(&offer, 18).unwrap();
        let actual = owner.take_handoff(&review, &offer, 18).unwrap();
        owner.change_settings(stable);
        assert!(!actual.current(19));
        owner.change_settings(Settings { channel: Channel::Alpha, ..stable });
        assert!(!actual.current(20));
        assert!(owner.check_now().is_none());
        assert!(owner.settle_handoff(actual, true));
    }

    #[test]
    fn app_update_channel_switch_revokes_check_download_review_and_no_late_revive() {
        let bytes: &[u8] = b"app-update";
        let subject = fake_subject(bytes);
        let mut chosen = offer("3.0.0", Target::WindowsX64);
        chosen.sha256 = hex::encode(subject.digest);
        let mut owner = owner(Settings::default());
        let old = owner.on_launch().unwrap();
        owner.change_settings(Settings { channel: Channel::Beta, ..Settings::default() });
        let job = owner.check_now().unwrap();
        assert!(!old.is_current());
        assert!(owner.finish_check(&old, vec![fake_verified_index(&chosen)], 10).is_none());
        assert_eq!(owner.finish_check(&job, vec![fake_verified_index(&chosen)], 10),
            Some(Selection::Available(chosen.clone())));
        let (download, offered) = owner.begin_download(12).unwrap();
        let valid = || verified_payload(&offered, bytes.into(), &subject);
        assert!(verified_payload(&offered, b"xxp-update"[..].into(), &subject).is_none());
        assert!(valid().is_some());
        owner.change_settings(Settings::default());
        assert!(!download.is_current());
        assert!(!owner.finish_download(&download, valid(), 12));
        let check = owner.check_now().unwrap();
        assert_eq!(owner.finish_check(&check, vec![fake_verified_index(&chosen)], 10),
            Some(Selection::Available(chosen)));
        let (download, fresh_offer) = owner.begin_download(12).unwrap();
        assert!(owner.finish_download(&download, verified_payload(&fresh_offer, bytes.into(), &subject), 13));
        assert!(owner.prepare_handoff(&fresh_offer, fresh_offer.until_ms).is_none());
        let review = owner.prepare_handoff(&fresh_offer, 14).unwrap();
        owner.revoke_view();
        assert!(owner.take_handoff(&review, &fresh_offer, 14).is_none());
        assert!(!review.is_current());
    }
}

#[cfg(all(test, windows, feature = "verified-app-updates"))]
pub(super) fn subject_for_held_stage_test(name: &str, digest: [u8; 32], commit: &str) -> VerifiedSubject {
    let wire = serde_json::to_vec(&serde_json::json!({
        "protocol": 1, "subject": name, "sha256": hex::encode(digest), "source_commit": commit,
        "repository_id": REPOSITORY_ID.to_string(), "signed_at": 1000
    })).unwrap();
    consume_sidecar(CompletedVerifier {
        image_pinned: true, exact_pipe: true, retired: true, successful: true, bytes: &wire,
    }, name, digest, commit, 1001).unwrap()
}
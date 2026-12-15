//! The AAG file-proposal effect owns only explicit text targets in an admitted
//! worktree. The caller supplies the attempt fence and persists the outcome.

use std::collections::BTreeMap;

use thiserror::Error;
use vibemux_harness::dispatch::writable_profile::WritableGrant;
use vibemux_types::a2a::RunWorkspace;
use vibemux_workflow::{
    file_proposal::{AdmittedProposal, FileBaseline, validate_targets},
    snapshot::ScopePolicy,
};
use vibemux_workspace::WorkspaceManager;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Error)]
pub enum ApplyError {
    #[error("file_proposal_unsupported")]
    Unsupported,
    #[error("file_proposal_owner_mismatch")]
    Owner,
    #[error("file_proposal_fence_lost")]
    Fence,
    #[error("file_proposal_target_changed")]
    Target,
    #[error("file_proposal_limit")]
    Limit,
    #[error("file_proposal_io")]
    Io,
    /// The owner must retain the worktree and reconcile the attempt before replay.
    #[error("file_proposal_outcome_unknown")]
    OutcomeUnknown,
}

pub struct TargetSnapshot {
    workspace: RunWorkspace,
    grant: WritableGrant,
    max_file_bytes: u64,
    max_total_bytes: u64,
    baseline: FileBaseline,
    readable: BTreeMap<String, String>,
    #[cfg(target_os = "macos")]
    root_identity: (u64, u64),
}

impl TargetSnapshot {
    pub fn baseline(&self) -> &FileBaseline {
        &self.baseline
    }

    pub fn readable(&self) -> &BTreeMap<String, String> {
        &self.readable
    }
}

async fn verify_owner(
    manager: &WorkspaceManager,
    workspace: &RunWorkspace,
) -> Result<(), ApplyError> {
    if manager
        .head_commit(workspace)
        .await
        .map_err(|_| ApplyError::Owner)?
        != workspace.base_commit
    {
        return Err(ApplyError::Owner);
    }
    Ok(())
}

/// Capture only the explicitly named targets after verifying the Git ownership
/// receipt, branch, base and worktree identity. A write-only grant receives
/// before-digests for conflict detection without disclosing source text.
pub async fn capture_targets(
    manager: &WorkspaceManager,
    workspace: &RunWorkspace,
    paths: Vec<String>,
    scope: ScopePolicy<'_>,
    grant: WritableGrant,
) -> Result<TargetSnapshot, ApplyError> {
    if !cfg!(target_os = "macos") {
        return Err(ApplyError::Unsupported);
    }
    validate_targets(paths.iter().map(String::as_str), scope).map_err(|_| ApplyError::Target)?;
    verify_owner(manager, workspace).await?;
    #[cfg(target_os = "macos")]
    {
        let workspace = workspace.clone();
        let max_total = scope
            .max_total_bytes
            .min(vibemux_workflow::file_proposal::MAX_PROPOSAL_BYTES as u64);
        let max_file = scope.max_file_bytes.min(max_total);
        tokio::task::spawn_blocking(move || {
            macos::capture(workspace, paths, max_file, max_total, grant)
        })
        .await
        .map_err(|_| ApplyError::Io)?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = grant;
        Err(ApplyError::Unsupported)
    }
}

/// Publish in the captured worktree under the caller's exclusive attempt.
/// The fence must check cancellation and current owner authority, including
/// the exact attempt generation or A2A Run version. A refused preflight has
/// zero file effects. Once any edit or directory creation may have happened,
/// failure is OutcomeUnknown. The caller retains that worktree for recovery
/// and resolves duplicate requests through its durable attempt record.
pub async fn apply(
    manager: &WorkspaceManager,
    workspace: &RunWorkspace,
    snapshot: &TargetSnapshot,
    proposal: AdmittedProposal,
    fence: impl Fn() -> bool + Send + 'static,
) -> Result<(), ApplyError> {
    if !cfg!(target_os = "macos") {
        return Err(ApplyError::Unsupported);
    }
    if !fence() {
        return Err(ApplyError::Fence);
    }
    if workspace != &snapshot.workspace || workspace.base_commit != proposal.base_commit() {
        return Err(ApplyError::Owner);
    }
    let mut remaining = snapshot.max_total_bytes;
    for file in proposal.files() {
        let bytes = file.content.len() as u64;
        if bytes > snapshot.max_file_bytes || bytes > remaining {
            return Err(ApplyError::Limit);
        }
        remaining -= bytes;
        let grant = if file.expected_sha256.is_some() {
            snapshot.grant.edit_files
        } else {
            snapshot.grant.write_files
        };
        if !grant || snapshot.baseline.get(&file.path) != Some(&file.expected_sha256) {
            return Err(ApplyError::Owner);
        }
    }
    verify_owner(manager, workspace).await?;
    #[cfg(target_os = "macos")]
    {
        let root = workspace.path.clone();
        let expected = snapshot.root_identity;
        let maximum = snapshot.max_file_bytes;
        // Keep this blocking effect inside its caller's supervised future. A
        // dropped async JoinHandle must never leave a detached writer behind.
        if tokio::runtime::Handle::current().runtime_flavor()
            != tokio::runtime::RuntimeFlavor::MultiThread
        {
            return Err(ApplyError::Unsupported);
        }
        tokio::task::block_in_place(|| macos::publish(&root, expected, maximum, &proposal, fence))
    }
    #[cfg(not(target_os = "macos"))]
    {
        Err(ApplyError::Unsupported)
    }
}

#[cfg(target_os = "macos")]
mod macos;

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{
        fs,
        os::unix::fs::{PermissionsExt, symlink},
        path::Path,
        process::Command,
    };
    use vibemux_types::RunId;
    use vibemux_workflow::{PathPattern, Sha256Digest, file_proposal::admit};

    fn git(root: &Path, args: &[&str]) -> String {
        let out = Command::new("/usr/bin/git")
            .current_dir(root)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgSign=false",
            ])
            .args(args)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap().trim().into()
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn actual_managed_worktree_checks_ownership_grants_baseline_and_fence() {
        let tmp = tempfile::tempdir().unwrap();
        let primary = tmp.path().join("repo");
        fs::create_dir(&primary).unwrap();
        git(&primary, &["init", "-b", "main"]);
        fs::create_dir(primary.join("src")).unwrap();
        fs::write(primary.join("src/old"), "original").unwrap();
        fs::set_permissions(primary.join("src/old"), fs::Permissions::from_mode(0o755)).unwrap();
        git(&primary, &["add", "."]);
        git(&primary, &["commit", "-m", "initial"]);
        let base = git(&primary, &["rev-parse", "HEAD"]);
        let manager = WorkspaceManager::new("/usr/bin/git".into(), primary.clone(), base.clone())
            .await
            .unwrap();
        let worker = manager.create(RunId::new()).await.unwrap();
        let other = manager.create(RunId::new()).await.unwrap();
        let root = Path::new(&worker.path);
        fs::write(root.join("review.json"), "existing daemon receipt").unwrap();
        let owned = [PathPattern::new("src/**").unwrap()];
        let scope = ScopePolicy {
            owned: &owned,
            forbidden: &[],
            protected: &[],
            max_files: 4,
            max_file_bytes: 256,
            max_total_bytes: 1024,
        };
        let grant = WritableGrant {
            edit_files: true,
            write_files: true,
            ..WritableGrant::NONE
        };
        let targets = vec!["src/new/score".into(), "src/old".into()];
        let snap = capture_targets(&manager, &worker, targets, scope, grant)
            .await
            .unwrap();
        assert!(snap.readable().is_empty());
        let readable = capture_targets(
            &manager,
            &worker,
            vec!["src/old".into()],
            scope,
            WritableGrant::READ_ONLY,
        )
        .await
        .unwrap();
        assert_eq!(readable.readable()["src/old"], "original");
        let raw=serde_json::to_vec(&json!({"schema_version":1,"files":[
            {"op":"create","path":"src/new/score","content":"won"},
            {"op":"edit","path":"src/old","expected_sha256":Sha256Digest::of(b"original"),"content":"extended"}
        ]})).unwrap();
        let proposed = || admit(&raw, &base, snap.baseline(), grant, scope).unwrap();
        assert_eq!(
            apply(&manager, &other, &snap, proposed(), || true).await,
            Err(ApplyError::Owner)
        );
        assert_eq!(
            apply(&manager, &worker, &snap, proposed(), || false).await,
            Err(ApplyError::Fence)
        );
        symlink(&primary, root.join("src/new")).unwrap();
        assert_eq!(
            apply(&manager, &worker, &snap, proposed(), || true).await,
            Err(ApplyError::Target)
        );
        assert!(!primary.join("score").exists());
        fs::remove_file(root.join("src/new")).unwrap();
        fs::write(root.join("src/old"), "user change").unwrap();
        assert_eq!(
            apply(&manager, &worker, &snap, proposed(), || true).await,
            Err(ApplyError::Target)
        );
        assert!(!root.join("src/new").exists());
        fs::write(root.join("src/old"), "original").unwrap();
        apply(&manager, &worker, &snap, proposed(), || true)
            .await
            .unwrap();
        assert_eq!(
            fs::read_to_string(root.join("src/new/score")).unwrap(),
            "won"
        );
        assert_eq!(
            fs::read_to_string(root.join("src/old")).unwrap(),
            "extended"
        );
        assert_eq!(
            fs::metadata(root.join("src/old"))
                .unwrap()
                .permissions()
                .mode()
                & 0o777,
            0o755
        );
        assert_eq!(
            fs::read_to_string(primary.join("src/old")).unwrap(),
            "original"
        );
        assert!(
            apply(&manager, &worker, &snap, proposed(), || true)
                .await
                .is_err()
        );
        let next = capture_targets(
            &manager,
            &other,
            vec!["src/first".into(), "src/second".into()],
            scope,
            grant,
        )
        .await
        .unwrap();
        let bytes=serde_json::to_vec(&json!({"schema_version":1,"files":[
            {"op":"create","path":"src/first","content":"1"},{"op":"create","path":"src/second","content":"2"}]})).unwrap();
        let plan = admit(&bytes, &base, next.baseline(), grant, scope).unwrap();
        let first = Path::new(&other.path).join("src/first");
        let root_first = first.clone();

        assert_eq!(
            apply(&manager, &other, &next, plan, move || {
                !root_first.exists()
            })
            .await,
            Err(ApplyError::OutcomeUnknown)
        );
        assert!(first.exists());
        assert!(!Path::new(&other.path).join("src/second").exists());
        assert_eq!(
            fs::read_to_string(root.join("review.json")).unwrap(),
            "existing daemon receipt"
        );
        fs::remove_file(root.join("review.json")).unwrap();
        fs::remove_file(first).unwrap();
        fs::remove_file(root.join("src/new/score")).unwrap();
        fs::remove_dir(root.join("src/new")).unwrap();
        fs::write(root.join("src/old"), "original").unwrap();
        for worktree in [worker, other] {
            manager.plan_cleanup(&worktree).await.unwrap();
            manager.cleanup(&worktree).await.unwrap();
        }
        assert_eq!(
            git(&primary, &["worktree", "list", "--porcelain"])
                .matches("worktree ")
                .count(),
            1
        );
    }
}

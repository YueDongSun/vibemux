//! Content-only file proposals for an AAG worker. The daemon owns the baseline,
//! grants, request identity and candidate acceptance. Model output supplies bytes.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use thiserror::Error;
use vibemux_harness::dispatch::writable_profile::WritableGrant;

use crate::{
    Sha256Digest,
    identifiers::is_relative_path,
    snapshot::{
        ObservedChange, ObservedChangeKind, ObservedContent, ObservedFileType, ScopePolicy,
        build_manifest,
    },
};

pub const MAX_PROPOSAL_BYTES: usize = 256 * 1024;
pub type FileBaseline = BTreeMap<String, Option<Sha256Digest>>;

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum ProposalError {
    #[error("file_proposal_invalid")]
    Invalid,
    #[error("file_proposal_limit")]
    Limit,
    #[error("file_proposal_scope")]
    Scope,
    #[error("file_proposal_grant_denied")]
    Grant,
    #[error("file_proposal_baseline_mismatch")]
    Baseline,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WireProposal {
    schema_version: serde_json::Number,
    files: Vec<WireChange>,
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
enum WireChange {
    Create {
        path: String,
        content: String,
    },
    Edit {
        path: String,
        expected_sha256: Sha256Digest,
        content: String,
    },
}

/// A validated proposal is bound to its original target set and base commit.
/// It contains untrusted source text and deliberately does not implement Debug.
pub struct AdmittedProposal {
    base_commit: String,
    files: Vec<AdmittedFile>,
}

pub struct AdmittedFile {
    pub path: String,
    pub expected_sha256: Option<Sha256Digest>,
    pub content: String,
}

impl AdmittedProposal {
    pub fn files(&self) -> &[AdmittedFile] {
        &self.files
    }

    pub fn base_commit(&self) -> &str {
        &self.base_commit
    }
}

/// Check concrete targets before any filesystem reads. Directories which
/// would alias files (including case aliases on default macOS volumes) cannot
/// participate in the same proposal.
pub fn validate_targets<'a>(
    paths: impl IntoIterator<Item = &'a str>,
    scope: ScopePolicy<'_>,
) -> Result<(), ProposalError> {
    let mut files = BTreeSet::new();
    let mut directories = BTreeMap::new();
    for path in paths {
        if files.len() >= scope.max_files {
            return Err(ProposalError::Limit);
        }
        if !is_relative_path(path)
            || path
                .split('/')
                .any(|p| p.eq_ignore_ascii_case(".git") || p.eq_ignore_ascii_case(".vibemux"))
            || !scope.owned.iter().any(|pattern| pattern.matches(path))
            || scope
                .forbidden
                .iter()
                .chain(scope.protected)
                .any(|pattern| {
                    let base = pattern.base();
                    path.eq_ignore_ascii_case(base)
                        || (pattern.is_recursive()
                            && path.as_bytes().get(base.len()) == Some(&b'/')
                            && path[..base.len()].eq_ignore_ascii_case(base))
                })
        {
            return Err(ProposalError::Scope);
        }
        let key = path.to_ascii_lowercase();
        if directories.contains_key(&key) || !files.insert(key) {
            return Err(ProposalError::Scope);
        }
        for (end, _) in path.match_indices('/') {
            let dir = &path[..end];
            let key = dir.to_ascii_lowercase();
            if files.contains(&key) || directories.insert(key, dir).is_some_and(|old| old != dir) {
                return Err(ProposalError::Scope);
            }
        }
    }
    Ok(())
}

pub fn admit(
    bytes: &[u8],
    base_commit: &str,
    baseline: &FileBaseline,
    grant: WritableGrant,
    scope: ScopePolicy<'_>,
) -> Result<AdmittedProposal, ProposalError> {
    if bytes.len() > MAX_PROPOSAL_BYTES {
        return Err(ProposalError::Limit);
    }
    let wire: WireProposal = serde_json::from_slice(bytes).map_err(|_| ProposalError::Invalid)?;
    // A2A protobuf Struct represents integral JSON numbers as doubles.
    if wire.schema_version.as_f64() != Some(1.0) || wire.files.is_empty() {
        return Err(ProposalError::Invalid);
    }
    if wire.files.len() > scope.max_files {
        return Err(ProposalError::Limit);
    }
    let mut files = Vec::with_capacity(wire.files.len());
    let mut observations = Vec::with_capacity(wire.files.len());
    for change in wire.files {
        let (path, content, expected_sha256, allowed) = match change {
            WireChange::Create { path, content } => (path, content, None, grant.write_files),
            WireChange::Edit {
                path,
                expected_sha256,
                content,
            } => (path, content, Some(expected_sha256), grant.edit_files),
        };
        if !allowed {
            return Err(ProposalError::Grant);
        }
        if baseline.get(&path) != Some(&expected_sha256) {
            return Err(ProposalError::Baseline);
        }
        observations.push(ObservedChange {
            path: path.clone(),
            kind: if expected_sha256.is_some() {
                ObservedChangeKind::Modified
            } else {
                ObservedChangeKind::Added
            },
            file_type: ObservedFileType::Regular,
            mode_changed: false,
            content: Some(ObservedContent {
                byte_count: content.len() as u64,
                sha256: Sha256Digest::of(content.as_bytes()),
                is_text: !content.contains('\0'),
            }),
        });
        files.push(AdmittedFile {
            path,
            content,
            expected_sha256,
        });
    }
    validate_targets(files.iter().map(|file| file.path.as_str()), scope)?;
    // Use the collector's file, content, total-byte and protected-path policy.
    build_manifest(base_commit, &observations, scope).map_err(|_| ProposalError::Scope)?;
    Ok(AdmittedProposal {
        base_commit: base_commit.to_owned(),
        files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PathPattern;
    use serde_json::json;

    fn scope(owned: &[PathPattern]) -> ScopePolicy<'_> {
        ScopePolicy {
            owned,
            forbidden: &[],
            protected: &[],
            max_files: 4,
            max_file_bytes: 32,
            max_total_bytes: 64,
        }
    }
    #[test]
    fn create_and_edit_require_distinct_grants_and_the_owner_baseline() {
        let owned = [PathPattern::new("src/**").unwrap()];
        let grant = WritableGrant {
            edit_files: true,
            write_files: true,
            ..WritableGrant::NONE
        };
        let old = Sha256Digest::of(b"old");
        let baseline = BTreeMap::from([("src/new".into(), None), ("src/old".into(), Some(old))]);
        let proposed = serde_json::to_vec(&json!({"schema_version":1,"files":[
            {"op":"create","path":"src/new","content":"new"},
            {"op":"edit","path":"src/old","expected_sha256":old,"content":"edited"}
        ]}))
        .unwrap();
        let accepted = admit(&proposed, "base", &baseline, grant, scope(&owned)).unwrap();
        assert_eq!(accepted.files().len(), 2);
        for removed in [
            WritableGrant {
                write_files: false,
                ..grant
            },
            WritableGrant {
                edit_files: false,
                ..grant
            },
        ] {
            assert_eq!(
                admit(&proposed, "base", &baseline, removed, scope(&owned)).err(),
                Some(ProposalError::Grant)
            );
        }
        assert_eq!(
            admit(
                &proposed,
                "base",
                &FileBaseline::new(),
                grant,
                scope(&owned)
            )
            .err(),
            Some(ProposalError::Baseline)
        );
        let invalid=serde_json::to_vec(&json!({"schema_version":1,"files":[{"op":"edit","path":"src/old","expected_sha256":Sha256Digest::of(b"stale"),"content":"edited"}]})).unwrap();
        assert_eq!(
            admit(&invalid, "base", &baseline, grant, scope(&owned)).err(),
            Some(ProposalError::Baseline)
        );
    }
    #[test]
    fn protobuf_numeric_schema_version_is_accepted_only_for_one() {
        let owned = [PathPattern::new("game.html").unwrap()];
        let baseline = BTreeMap::from([("game.html".into(), None)]);
        let grant = WritableGrant {
            write_files: true,
            ..WritableGrant::NONE
        };
        for (wire, expected) in [
            ("1", true),
            ("1.0", true),
            ("1.5", false),
            ("2.0", false),
            (r#""1""#, false),
        ] {
            let json = format!(
                r#"{{"schema_version":{wire},"files":[{{"op":"create","path":"game.html","content":"game"}}]}}"#
            );
            assert_eq!(
                admit(json.as_bytes(), "base", &baseline, grant, scope(&owned)).is_ok(),
                expected
            );
        }
    }

    #[test]
    fn paths_and_content_must_fit_the_admitted_scope() {
        let owned = [PathPattern::new("src/**").unwrap()];
        let scope = scope(&owned);
        let blocked = [PathPattern::new("src/private/**").unwrap()];
        for paths in [
            vec!["../escape"],
            vec!["src/.GiT/head"],
            vec!["src/.VibeMux/state"],
            vec!["other"],
            vec!["src/a", "src/A"],
            vec!["src/a", "src/a/b"],
            vec!["src/one/a", "src/ONE/b"],
            vec!["src/a/b", "src/a"],
            vec!["src/PRIVATE/a"],
        ] {
            assert!(
                validate_targets(
                    paths,
                    ScopePolicy {
                        protected: &blocked,
                        ..scope
                    }
                )
                .is_err()
            );
        }
        let baseline = BTreeMap::from([("src/game".into(), None)]);
        let grant = WritableGrant {
            write_files: true,
            ..WritableGrant::NONE
        };
        for value in [
            json!({"op":"create","path":"src/game","content":"\0"}),
            json!({"op":"create","path":"src/game","content":"a".repeat(33)}),
            json!({"op":"create","path":"src/game","content":"test","execute":true}),
            json!({"op":"delete","path":"src/game"}),
        ] {
            let bytes = serde_json::to_vec(&json!({"schema_version":1,"files":[value]})).unwrap();
            assert!(admit(&bytes, "base", &baseline, grant, scope).is_err());
        }
        assert_eq!(
            admit(
                &vec![b' '; MAX_PROPOSAL_BYTES + 1],
                "base",
                &baseline,
                grant,
                scope
            )
            .err(),
            Some(ProposalError::Limit)
        );
    }
}

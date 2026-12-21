use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Component, Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use subtle::ConstantTimeEq;

use crate::approval::{
    ActionApprovalSpec, ApprovalActionKind, ApprovalError, ApprovalGrant, ApprovalService,
    DataDisclosure, HostOperatorAuthority,
};

const FORBIDDEN_PATH_TOKENS: &[&str] = &[
    ".ssh",
    ".aws",
    ".gnupg",
    "docker.sock",
    "docker_engine",
    "host_screen",
    "host_keyboard",
    "host_keychain",
    "host_browser_profile",
    "host_home_dir",
    "vm_manager_socket",
];

/// Pure-Rust FIPS 180-4 SHA-256 returning `sha256:<64 lowercase hex>`.
pub fn sha256_hex(input: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(input.len() + 72);
    padded.extend_from_slice(input);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes([word[0], word[1], word[2], word[3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = String::with_capacity(7 + 64);
    out.push_str("sha256:");
    for word in h {
        out.push_str(&format!("{word:08x}"));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerError {
    InvalidPath(String),
    ArbitraryHostPathForbidden,
    SymlinkRejected(String),
    CapabilityExpired,
    CapabilityRevoked,
    SizeLimitExceeded { actual: u64, limit: u64 },
    DigestMismatch,
    ManifestTampered(String),
    ApprovalFailed(String),
    Io(String),
}

impl std::fmt::Display for BrokerError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidPath(msg) => write!(f, "invalid broker path: {msg}"),
            Self::ArbitraryHostPathForbidden => {
                write!(
                    f,
                    "arbitrary host paths from models or MCP callers are forbidden"
                )
            }
            Self::SymlinkRejected(msg) => write!(f, "symlink rejected: {msg}"),
            Self::CapabilityExpired => write!(f, "import capability has expired"),
            Self::CapabilityRevoked => write!(f, "import capability has been revoked"),
            Self::SizeLimitExceeded { actual, limit } => {
                write!(f, "file size {actual} exceeds capability limit {limit}")
            }
            Self::DigestMismatch => write!(f, "file digest does not match capability"),
            Self::ManifestTampered(msg) => write!(f, "export manifest tampered: {msg}"),
            Self::ApprovalFailed(msg) => write!(f, "host approval failed: {msg}"),
            Self::Io(msg) => write!(f, "broker I/O error: {msg}"),
        }
    }
}

impl std::error::Error for BrokerError {}

impl From<ApprovalError> for BrokerError {
    fn from(err: ApprovalError) -> Self {
        Self::ApprovalFailed(err.to_string())
    }
}

/// Validates a relative path item, rejecting absolute paths, traversal, ADS colons,
/// control chars, and forbidden host-resource path tokens.
pub fn validate_relative_item_path(raw: &str) -> Result<PathBuf, BrokerError> {
    if raw.is_empty()
        || raw.starts_with('/')
        || raw.starts_with('\\')
        || raw.contains(':')
        || raw.bytes().any(|b| b.is_ascii_control() || b == 0)
    {
        return Err(BrokerError::InvalidPath(
            "path must be relative and free of drive/ADS colons or control characters".to_owned(),
        ));
    }

    let lower = raw.to_ascii_lowercase();
    if FORBIDDEN_PATH_TOKENS
        .iter()
        .any(|token| lower.contains(token))
    {
        return Err(BrokerError::InvalidPath(
            "path references a forbidden host resource".to_owned(),
        ));
    }

    let normalized = raw.replace('\\', "/");
    let mut out = PathBuf::new();
    for part in normalized.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err(BrokerError::InvalidPath(
                "path must not contain empty, '.', or '..' components".to_owned(),
            ));
        }
        out.push(part);
    }

    for comp in out.components() {
        if !matches!(comp, Component::Normal(_)) {
            return Err(BrokerError::InvalidPath(
                "path must contain only normal relative components".to_owned(),
            ));
        }
    }
    Ok(out)
}

fn validate_single_id(label: &str, value: &str) -> Result<String, BrokerError> {
    let rel = validate_relative_item_path(value)?;
    if rel.components().count() != 1 {
        return Err(BrokerError::InvalidPath(format!(
            "{label} must be a single path segment"
        )));
    }
    Ok(value.to_owned())
}

fn ensure_no_symlinks_under(root: &Path, relative: &Path) -> Result<PathBuf, BrokerError> {
    let mut cursor = root.to_path_buf();
    for comp in relative.components() {
        cursor.push(comp);
        if let Ok(meta) = fs::symlink_metadata(&cursor)
            && meta.file_type().is_symlink()
        {
            return Err(BrokerError::SymlinkRejected(
                "symlink traversal is forbidden in host broker".to_owned(),
            ));
        }
    }
    Ok(cursor)
}

/// Exact-item host import capability. Can only be issued via `HostOperatorAuthority`;
/// intentionally does not implement `Deserialize`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostImportCapability {
    pub task_id: String,
    pub item_id: String,
    pub relative_path: String,
    pub expected_sha256: String,
    pub max_bytes: u64,
    pub expires_at_epoch_secs: u64,
    pub issued_by: String,
}

impl HostImportCapability {
    #[allow(clippy::too_many_arguments)]
    pub fn issue_by_host_operator(
        operator: &HostOperatorAuthority,
        task_id: impl Into<String>,
        item_id: impl Into<String>,
        relative_path: impl Into<String>,
        expected_sha256: impl Into<String>,
        max_bytes: u64,
        expires_at_epoch_secs: u64,
    ) -> Result<Self, BrokerError> {
        let task_id = validate_single_id("task_id", &task_id.into())?;
        let item_id = validate_single_id("item_id", &item_id.into())?;
        let relative_path = relative_path.into();
        let _ = validate_relative_item_path(&relative_path)?;
        let expected_sha256 = expected_sha256.into();
        if !expected_sha256.starts_with("sha256:") || expected_sha256.len() != 7 + 64 {
            return Err(BrokerError::InvalidPath(
                "expected_sha256 must be formatted as sha256:<64 hex chars>".to_owned(),
            ));
        }
        if max_bytes == 0 {
            return Err(BrokerError::InvalidPath(
                "max_bytes must be greater than zero".to_owned(),
            ));
        }
        Ok(Self {
            task_id,
            item_id,
            relative_path,
            expected_sha256,
            max_bytes,
            expires_at_epoch_secs,
            issued_by: operator.operator_id().to_owned(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StagedImportRecord {
    pub task_id: String,
    pub item_id: String,
    pub staged_relative_path: String,
    pub byte_length: u64,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffSummary {
    pub is_new_file: bool,
    pub added_lines: usize,
    pub removed_lines: usize,
    pub summary: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportManifestEntry {
    pub relative_path: String,
    pub byte_length: u64,
    pub sha256: String,
    pub diff: DiffSummary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportManifest {
    pub task_id: String,
    pub entries: Vec<ExportManifestEntry>,
    pub total_bytes: u64,
    pub manifest_digest: String,
}

impl ExportManifest {
    pub fn to_approval_spec(
        &self,
        destination_label: impl Into<String>,
        ttl_secs: u64,
    ) -> ActionApprovalSpec {
        ActionApprovalSpec {
            action: ApprovalActionKind::WriteStagedOutputToHost,
            target: format!("task:{}:export_manifest", self.task_id),
            data_sent: DataDisclosure {
                summary: format!(
                    "Apply {} staged file(s) ({} bytes) to approved export root",
                    self.entries.len(),
                    self.total_bytes
                ),
                byte_length: self.total_bytes,
                content_digest: self.manifest_digest.clone(),
            },
            destination: destination_label.into(),
            ttl_secs,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppliedExportReport {
    pub task_id: String,
    pub manifest_digest: String,
    pub applied_files: Vec<String>,
    pub total_bytes: u64,
}

fn compute_diff_summary(existing: Option<&[u8]>, staged: &[u8]) -> DiffSummary {
    let staged_text = String::from_utf8_lossy(staged);
    let staged_lines: Vec<&str> = staged_text.lines().collect();
    match existing {
        None => DiffSummary {
            is_new_file: true,
            added_lines: staged_lines.len(),
            removed_lines: 0,
            summary: format!("new file (+{} lines)", staged_lines.len()),
        },
        Some(prev) => {
            let prev_text = String::from_utf8_lossy(prev);
            let prev_lines: Vec<&str> = prev_text.lines().collect();
            let mut prev_counts: BTreeMap<&str, usize> = BTreeMap::new();
            for line in &prev_lines {
                *prev_counts.entry(*line).or_insert(0) += 1;
            }
            let mut added = 0usize;
            for line in &staged_lines {
                if let Some(count) = prev_counts.get_mut(line)
                    && *count > 0
                {
                    *count -= 1;
                } else {
                    added += 1;
                }
            }
            let removed: usize = prev_counts.values().sum();
            DiffSummary {
                is_new_file: false,
                added_lines: added,
                removed_lines: removed,
                summary: format!("modified (+{added} / -{removed} lines)"),
            }
        }
    }
}

fn compute_manifest_digest(task_id: &str, entries: &[ExportManifestEntry]) -> String {
    let mut canonical = format!("task:{task_id}\n");
    for entry in entries {
        canonical.push_str(&format!(
            "{}|{}|{}\n",
            entry.relative_path, entry.byte_length, entry.sha256
        ));
    }
    sha256_hex(canonical.as_bytes())
}

/// Task-scoped host file broker that stages exact-item imports and applies
/// manifest-reviewed exports only after independent host-operator approval.
pub struct HostFileBroker {
    approved_import_root: PathBuf,
    approved_export_root: PathBuf,
    staging_root: PathBuf,
    revoked_import_items: BTreeSet<String>,
}

impl HostFileBroker {
    pub fn new(
        approved_import_root: PathBuf,
        approved_export_root: PathBuf,
        staging_root: PathBuf,
    ) -> Self {
        Self {
            approved_import_root,
            approved_export_root,
            staging_root,
            revoked_import_items: BTreeSet::new(),
        }
    }

    /// Explicitly rejects any arbitrary host path passed directly by a model or MCP caller.
    pub fn reject_arbitrary_model_path(&self, _raw_path: &str) -> Result<(), BrokerError> {
        Err(BrokerError::ArbitraryHostPathForbidden)
    }

    pub fn revoke_import_capability(&mut self, _operator: &HostOperatorAuthority, item_id: &str) {
        self.revoked_import_items.insert(item_id.to_owned());
    }

    pub fn import_staged_item(
        &self,
        cap: &HostImportCapability,
        now_epoch_secs: u64,
    ) -> Result<StagedImportRecord, BrokerError> {
        if now_epoch_secs >= cap.expires_at_epoch_secs {
            return Err(BrokerError::CapabilityExpired);
        }
        if self.revoked_import_items.contains(&cap.item_id) {
            return Err(BrokerError::CapabilityRevoked);
        }

        let rel = validate_relative_item_path(&cap.relative_path)?;
        let src_path = ensure_no_symlinks_under(&self.approved_import_root, &rel)?;
        let meta = fs::symlink_metadata(&src_path)
            .map_err(|e| BrokerError::Io(format!("read source metadata: {e}")))?;
        if !meta.file_type().is_file() {
            return Err(BrokerError::InvalidPath(
                "import target must be a regular file".to_owned(),
            ));
        }

        let bytes =
            fs::read(&src_path).map_err(|e| BrokerError::Io(format!("read source file: {e}")))?;
        let actual_len = bytes.len() as u64;
        if actual_len > cap.max_bytes {
            return Err(BrokerError::SizeLimitExceeded {
                actual: actual_len,
                limit: cap.max_bytes,
            });
        }

        let actual_digest = sha256_hex(&bytes);
        if !bool::from(
            actual_digest
                .as_bytes()
                .ct_eq(cap.expected_sha256.as_bytes()),
        ) {
            return Err(BrokerError::DigestMismatch);
        }

        let task_import_dir = self.staging_root.join(&cap.task_id).join("imports");
        let dst_path = ensure_no_symlinks_under(&task_import_dir, &rel)?;
        if let Some(parent) = dst_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| BrokerError::Io(format!("create staging dir: {e}")))?;
        }
        fs::write(&dst_path, &bytes)
            .map_err(|e| BrokerError::Io(format!("write staged import: {e}")))?;

        Ok(StagedImportRecord {
            task_id: cap.task_id.clone(),
            item_id: cap.item_id.clone(),
            staged_relative_path: format!("imports/{}", cap.relative_path.replace('\\', "/")),
            byte_length: actual_len,
            sha256: actual_digest,
        })
    }

    pub fn prepare_export_manifest(
        &self,
        task_id: &str,
        staged_relative_paths: &[String],
    ) -> Result<ExportManifest, BrokerError> {
        let task_id = validate_single_id("task_id", task_id)?;
        if staged_relative_paths.is_empty() {
            return Err(BrokerError::InvalidPath(
                "export manifest must include at least one staged file".to_owned(),
            ));
        }

        let task_export_dir = self.staging_root.join(&task_id).join("exports");
        let mut normalized_paths: BTreeSet<String> = BTreeSet::new();
        for raw in staged_relative_paths {
            let rel = validate_relative_item_path(raw)?;
            normalized_paths.insert(rel.to_string_lossy().replace('\\', "/"));
        }

        let mut entries = Vec::with_capacity(normalized_paths.len());
        let mut total_bytes = 0u64;

        for rel_str in normalized_paths {
            let rel = validate_relative_item_path(&rel_str)?;
            let staged_path = ensure_no_symlinks_under(&task_export_dir, &rel)?;
            let meta = fs::symlink_metadata(&staged_path)
                .map_err(|e| BrokerError::Io(format!("read staged export metadata: {e}")))?;
            if !meta.file_type().is_file() {
                return Err(BrokerError::InvalidPath(
                    "staged export entry must be a regular file".to_owned(),
                ));
            }
            let staged_bytes = fs::read(&staged_path)
                .map_err(|e| BrokerError::Io(format!("read staged export file: {e}")))?;

            let existing_path = ensure_no_symlinks_under(&self.approved_export_root, &rel)?;
            let existing_bytes = if existing_path.exists() {
                Some(
                    fs::read(&existing_path)
                        .map_err(|e| BrokerError::Io(format!("read existing target: {e}")))?,
                )
            } else {
                None
            };

            let len = staged_bytes.len() as u64;
            total_bytes = total_bytes.saturating_add(len);
            let digest = sha256_hex(&staged_bytes);
            let diff = compute_diff_summary(existing_bytes.as_deref(), &staged_bytes);

            entries.push(ExportManifestEntry {
                relative_path: rel_str,
                byte_length: len,
                sha256: digest,
                diff,
            });
        }

        let manifest_digest = compute_manifest_digest(&task_id, &entries);
        Ok(ExportManifest {
            task_id,
            entries,
            total_bytes,
            manifest_digest,
        })
    }

    pub fn apply_export_with_approval(
        &self,
        approval_service: &mut ApprovalService,
        grant: &ApprovalGrant,
        manifest: &ExportManifest,
        destination_label: &str,
        ttl_secs: u64,
        now_epoch_secs: u64,
    ) -> Result<AppliedExportReport, BrokerError> {
        let task_id = validate_single_id("task_id", &manifest.task_id)?;
        let task_export_dir = self.staging_root.join(&task_id).join("exports");

        // Re-verify staged files on disk before consuming approval or writing to host.
        let mut verified_files: Vec<(PathBuf, String, Vec<u8>)> =
            Vec::with_capacity(manifest.entries.len());
        let mut recomputed_entries = Vec::with_capacity(manifest.entries.len());

        for entry in &manifest.entries {
            let rel = validate_relative_item_path(&entry.relative_path)?;
            let staged_path = ensure_no_symlinks_under(&task_export_dir, &rel)?;
            let bytes = fs::read(&staged_path)
                .map_err(|e| BrokerError::Io(format!("re-read staged export: {e}")))?;
            let actual_digest = sha256_hex(&bytes);
            if bytes.len() as u64 != entry.byte_length || actual_digest != entry.sha256 {
                return Err(BrokerError::ManifestTampered(format!(
                    "staged file '{}' changed after manifest review",
                    entry.relative_path
                )));
            }
            recomputed_entries.push(entry.clone());
            verified_files.push((rel, entry.relative_path.clone(), bytes));
        }

        let recomputed_digest = compute_manifest_digest(&task_id, &recomputed_entries);
        if recomputed_digest != manifest.manifest_digest {
            return Err(BrokerError::ManifestTampered(
                "manifest_digest does not match manifest entries".to_owned(),
            ));
        }

        // Consume independent host-operator approval bound to the exact manifest digest.
        let expected_spec = manifest.to_approval_spec(destination_label, ttl_secs);
        approval_service.consume_grant(grant, &expected_spec, now_epoch_secs)?;

        let mut applied_files = Vec::with_capacity(verified_files.len());
        for (rel, rel_str, bytes) in verified_files {
            let dst_path = ensure_no_symlinks_under(&self.approved_export_root, &rel)?;
            if let Some(parent) = dst_path.parent() {
                fs::create_dir_all(parent)
                    .map_err(|e| BrokerError::Io(format!("create export parent dir: {e}")))?;
            }
            fs::write(&dst_path, &bytes)
                .map_err(|e| BrokerError::Io(format!("write exported file: {e}")))?;
            applied_files.push(rel_str);
        }

        Ok(AppliedExportReport {
            task_id,
            manifest_digest: manifest.manifest_digest.clone(),
            applied_files,
            total_bytes: manifest.total_bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::approval::CallerActor;

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("iaw-broker-test-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn sha256_matches_nist_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "sha256:e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "sha256:ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn rejects_arbitrary_paths_traversal_and_forbidden_resources() {
        let root = temp_test_dir("paths");
        let broker = HostFileBroker::new(
            root.join("import"),
            root.join("export"),
            root.join("staging"),
        );

        assert_eq!(
            broker.reject_arbitrary_model_path("C:\\Users\\alfie\\secret.txt"),
            Err(BrokerError::ArbitraryHostPathForbidden)
        );
        for bad in [
            "/etc/passwd",
            "../secret.txt",
            "a/../../b",
            "C:/Windows/win.ini",
            "file.txt:stream",
            ".ssh/id_ed25519",
            "/var/run/docker.sock",
        ] {
            assert!(
                validate_relative_item_path(bad).is_err(),
                "expected {bad} to fail"
            );
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn staged_import_enforces_exact_capability_digest_size_expiry_and_revocation() {
        let root = temp_test_dir("import");
        let import_root = root.join("import");
        let export_root = root.join("export");
        let staging_root = root.join("staging");
        fs::create_dir_all(&import_root).unwrap();

        let payload = b"hello synthetic dataset\n";
        fs::write(import_root.join("sample.csv"), payload).unwrap();
        let digest = sha256_hex(payload);

        let operator = HostOperatorAuthority::new_host_verified("alfie", "host-picker").unwrap();
        let mut broker = HostFileBroker::new(import_root, export_root, staging_root.clone());

        let cap = HostImportCapability::issue_by_host_operator(
            &operator,
            "task-1",
            "item-1",
            "sample.csv",
            digest.clone(),
            1024,
            2000,
        )
        .unwrap();

        // Valid import succeeds.
        let rec = broker.import_staged_item(&cap, 1500).unwrap();
        assert_eq!(rec.staged_relative_path, "imports/sample.csv");
        assert_eq!(rec.sha256, digest);
        assert!(staging_root.join("task-1/imports/sample.csv").is_file());

        // Expired capability fails closed.
        assert_eq!(
            broker.import_staged_item(&cap, 2000),
            Err(BrokerError::CapabilityExpired)
        );

        // Revoked capability fails closed.
        broker.revoke_import_capability(&operator, "item-1");
        assert_eq!(
            broker.import_staged_item(&cap, 1500),
            Err(BrokerError::CapabilityRevoked)
        );

        // Digest mismatch fails closed.
        let wrong_cap = HostImportCapability::issue_by_host_operator(
            &operator,
            "task-1",
            "item-2",
            "sample.csv",
            sha256_hex(b"different"),
            1024,
            2000,
        )
        .unwrap();
        assert_eq!(
            broker.import_staged_item(&wrong_cap, 1500),
            Err(BrokerError::DigestMismatch)
        );

        // Size limit exceeded fails closed.
        let tiny_cap = HostImportCapability::issue_by_host_operator(
            &operator,
            "task-1",
            "item-3",
            "sample.csv",
            digest,
            4,
            2000,
        )
        .unwrap();
        assert!(matches!(
            broker.import_staged_item(&tiny_cap, 1500),
            Err(BrokerError::SizeLimitExceeded { .. })
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn staged_export_requires_manifest_review_and_independent_approval_and_blocks_tampering() {
        let root = temp_test_dir("export");
        let import_root = root.join("import");
        let export_root = root.join("export");
        let staging_root = root.join("staging");
        fs::create_dir_all(&export_root).unwrap();
        fs::create_dir_all(staging_root.join("task-9/exports")).unwrap();

        // Existing target file so diff summary records modification.
        fs::write(export_root.join("index.html"), b"<h1>Old</h1>\n").unwrap();
        fs::write(
            staging_root.join("task-9/exports/index.html"),
            b"<h1>New</h1>\n<p>Verified</p>\n",
        )
        .unwrap();

        let broker = HostFileBroker::new(import_root, export_root.clone(), staging_root.clone());
        let manifest = broker
            .prepare_export_manifest("task-9", &["index.html".to_owned()])
            .unwrap();
        assert_eq!(manifest.entries.len(), 1);
        assert!(!manifest.entries[0].diff.is_new_file);
        assert_eq!(manifest.entries[0].diff.added_lines, 2);
        assert_eq!(manifest.entries[0].diff.removed_lines, 1);

        let mut approval_svc = ApprovalService::new();
        let caller = CallerActor::McpCaller {
            client_id: "cursor".to_owned(),
            session_id: "sess-9".to_owned(),
        };
        let operator = HostOperatorAuthority::new_host_verified("alfie", "host-review").unwrap();
        let spec = manifest.to_approval_spec("approved-export-root", 120);
        let req_id = approval_svc
            .submit_request(&caller, spec.clone(), 1000)
            .unwrap();

        // Self-approval fails.
        assert!(
            approval_svc
                .attempt_caller_approval(&caller, &req_id, 1001)
                .is_err()
        );

        let grant = approval_svc
            .approve_as_host_operator(&operator, &req_id, &spec, 1005)
            .unwrap();

        // If staged file is tampered after review, apply fails closed and host file is untouched.
        fs::write(
            staging_root.join("task-9/exports/index.html"),
            b"<h1>Tampered</h1>\n",
        )
        .unwrap();
        assert!(matches!(
            broker.apply_export_with_approval(
                &mut approval_svc,
                &grant,
                &manifest,
                "approved-export-root",
                120,
                1010
            ),
            Err(BrokerError::ManifestTampered(_))
        ));
        assert_eq!(
            fs::read(export_root.join("index.html")).unwrap(),
            b"<h1>Old</h1>\n"
        );

        // Restore reviewed content: apply succeeds once and writes host file.
        fs::write(
            staging_root.join("task-9/exports/index.html"),
            b"<h1>New</h1>\n<p>Verified</p>\n",
        )
        .unwrap();
        let report = broker
            .apply_export_with_approval(
                &mut approval_svc,
                &grant,
                &manifest,
                "approved-export-root",
                120,
                1015,
            )
            .unwrap();
        assert_eq!(report.applied_files, vec!["index.html".to_owned()]);
        assert_eq!(
            fs::read(export_root.join("index.html")).unwrap(),
            b"<h1>New</h1>\n<p>Verified</p>\n"
        );

        // Replay of consumed grant fails closed.
        assert!(matches!(
            broker.apply_export_with_approval(
                &mut approval_svc,
                &grant,
                &manifest,
                "approved-export-root",
                120,
                1020
            ),
            Err(BrokerError::ApprovalFailed(_))
        ));

        let _ = fs::remove_dir_all(&root);
    }
}

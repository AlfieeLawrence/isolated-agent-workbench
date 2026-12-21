use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub const MAX_VCPUS: u32 = 16;
pub const MIN_MEMORY_MIB: u32 = 64;
pub const MAX_MEMORY_MIB: u32 = 65_536;
pub const MIN_DISK_MIB: u32 = 64;
pub const MAX_DISK_MIB: u32 = 131_072;
pub const MIN_PIDS: u32 = 16;
pub const MAX_PIDS: u32 = 4096;
pub const MIN_SESSION_DURATION_SECS: u64 = 30;
pub const MAX_SESSION_DURATION_SECS: u64 = 86_400;

/// Unique opaque identifier for a guest instance.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct GuestId(String);

impl GuestId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Unique opaque identifier for a guest snapshot.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SnapshotId(String);

impl SnapshotId {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Concrete backend kind. Docker is strictly a development convenience; VM backends
/// are the trusted target for arbitrary app installers and hostile workloads.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderKind {
    DockerDevContainer,
    VirtualMachine { hypervisor: String },
}

/// Security isolation class offered by a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationBoundary {
    /// Shares the host kernel; convenience isolation only, NOT equivalent to a VM.
    SharedKernelContainer,
    /// Dedicated guest kernel and virtualized hardware boundary.
    HardwareVirtualMachine,
}

/// Trust classification of the workload requested for a guest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkloadTrustClass {
    ReadOnlyStatusPrototype,
    TrustedLocalProject,
    ArbitraryAppInstall,
    UntrustedTargetAnalysis,
}

impl IsolationBoundary {
    /// Returns true only when this isolation class is permitted to run the workload.
    /// Shared-kernel containers are never accepted for arbitrary installers or untrusted targets.
    pub fn supports_workload(self, workload: WorkloadTrustClass) -> bool {
        match self {
            Self::SharedKernelContainer => matches!(
                workload,
                WorkloadTrustClass::ReadOnlyStatusPrototype
                    | WorkloadTrustClass::TrustedLocalProject
            ),
            Self::HardwareVirtualMachine => true,
        }
    }

    /// Returns true if `self` meets or exceeds the `minimum` required boundary.
    pub fn satisfies_minimum(self, minimum: Self) -> bool {
        match (self, minimum) {
            (Self::HardwareVirtualMachine, _) => true,
            (Self::SharedKernelContainer, Self::SharedKernelContainer) => true,
            (Self::SharedKernelContainer, Self::HardwareVirtualMachine) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestLifecycleState {
    Created,
    Starting,
    Running,
    Stopping,
    Stopped,
    Resetting,
    Destroyed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum GuestDisplayProtocol {
    X11Virtual,
    WaylandVirtual,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "mode", rename_all = "snake_case")]
pub enum DisplayMode {
    Headless,
    IsolatedGuestDisplay { protocol: GuestDisplayProtocol },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DisplayAttachmentDescriptor {
    pub guest_id: GuestId,
    pub mode: DisplayMode,
    pub viewer_surface_isolated: bool,
    pub host_display_access: bool,
    pub host_input_passthrough: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ResourceLimits {
    pub max_vcpus: u32,
    pub max_memory_mib: u32,
    pub max_disk_mib: u32,
    pub max_pids: u32,
    pub max_session_duration_secs: u64,
}

impl ResourceLimits {
    pub fn prototype_default() -> Self {
        Self {
            max_vcpus: 1,
            max_memory_mib: 128,
            max_disk_mib: 256,
            max_pids: 64,
            max_session_duration_secs: 3600,
        }
    }

    pub fn validate(&self) -> Result<(), ProviderError> {
        if self.max_vcpus == 0 || self.max_vcpus > MAX_VCPUS {
            return Err(ProviderError::InvalidConfig(format!(
                "max_vcpus must be between 1 and {MAX_VCPUS}"
            )));
        }
        if self.max_memory_mib < MIN_MEMORY_MIB || self.max_memory_mib > MAX_MEMORY_MIB {
            return Err(ProviderError::InvalidConfig(format!(
                "max_memory_mib must be between {MIN_MEMORY_MIB} and {MAX_MEMORY_MIB}"
            )));
        }
        if self.max_disk_mib < MIN_DISK_MIB || self.max_disk_mib > MAX_DISK_MIB {
            return Err(ProviderError::InvalidConfig(format!(
                "max_disk_mib must be between {MIN_DISK_MIB} and {MAX_DISK_MIB}"
            )));
        }
        if self.max_pids < MIN_PIDS || self.max_pids > MAX_PIDS {
            return Err(ProviderError::InvalidConfig(format!(
                "max_pids must be between {MIN_PIDS} and {MAX_PIDS}"
            )));
        }
        if self.max_session_duration_secs < MIN_SESSION_DURATION_SECS
            || self.max_session_duration_secs > MAX_SESSION_DURATION_SECS
        {
            return Err(ProviderError::InvalidConfig(format!(
                "max_session_duration_secs must be between {MIN_SESSION_DURATION_SECS} and {MAX_SESSION_DURATION_SECS}"
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EgressRule {
    pub host: String,
    pub port: u16,
    pub protocol: String,
}

impl EgressRule {
    pub fn validate(&self) -> Result<(), ProviderError> {
        let host = self.host.trim();
        if host.is_empty()
            || host.contains('*')
            || host
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
        {
            return Err(ProviderError::InvalidConfig(
                "egress rule host must be an explicit non-wildcard host".to_owned(),
            ));
        }
        if self.port == 0 {
            return Err(ProviderError::InvalidConfig(
                "egress rule port must be between 1 and 65535".to_owned(),
            ));
        }
        if self.protocol != "https" && self.protocol != "tls" {
            return Err(ProviderError::InvalidConfig(
                "egress rule protocol must be https or tls".to_owned(),
            ));
        }
        Ok(())
    }
}

/// Guest network egress policy. Defaults to `DenyAll`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "policy", rename_all = "snake_case")]
pub enum EgressPolicy {
    #[default]
    DenyAll,
    Allowlist {
        approval_id: String,
        rules: Vec<EgressRule>,
    },
}

impl EgressPolicy {
    pub fn validate(&self) -> Result<(), ProviderError> {
        match self {
            Self::DenyAll => Ok(()),
            Self::Allowlist { approval_id, rules } => {
                if approval_id.trim().is_empty() {
                    return Err(ProviderError::InvalidConfig(
                        "egress allowlist requires a non-empty approval_id".to_owned(),
                    ));
                }
                if rules.is_empty() {
                    return Err(ProviderError::InvalidConfig(
                        "egress allowlist must specify at least one explicit rule".to_owned(),
                    ));
                }
                for rule in rules {
                    rule.validate()?;
                }
                Ok(())
            }
        }
    }
}

/// Host resources that must remain unavailable to every guest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HostIsolationInvariants {
    pub no_host_screen: bool,
    pub no_host_keyboard: bool,
    pub no_host_keychain: bool,
    pub no_host_browser_profiles: bool,
    pub no_host_home_mount: bool,
    pub no_docker_socket: bool,
    pub no_vm_manager_socket: bool,
}

impl HostIsolationInvariants {
    pub fn enforced() -> Self {
        Self {
            no_host_screen: true,
            no_host_keyboard: true,
            no_host_keychain: true,
            no_host_browser_profiles: true,
            no_host_home_mount: true,
            no_docker_socket: true,
            no_vm_manager_socket: true,
        }
    }

    pub fn validate(&self) -> Result<(), ProviderError> {
        if !(self.no_host_screen
            && self.no_host_keyboard
            && self.no_host_keychain
            && self.no_host_browser_profiles
            && self.no_host_home_mount
            && self.no_docker_socket
            && self.no_vm_manager_socket)
        {
            return Err(ProviderError::BoundaryViolation(
                "all host isolation invariants must remain enforced".to_owned(),
            ));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GuestSpec {
    pub required_provider: ProviderKind,
    pub minimum_boundary: IsolationBoundary,
    pub workload: WorkloadTrustClass,
    pub display_mode: DisplayMode,
    pub limits: ResourceLimits,
    pub egress: EgressPolicy,
    pub host_isolation: HostIsolationInvariants,
}

impl GuestSpec {
    pub fn validate(&self) -> Result<(), ProviderError> {
        self.limits.validate()?;
        self.egress.validate()?;
        self.host_isolation.validate()?;
        if !self.minimum_boundary.supports_workload(self.workload) {
            return Err(ProviderError::BoundaryViolation(format!(
                "minimum boundary {:?} does not support workload {:?}",
                self.minimum_boundary, self.workload
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReadinessStatus {
    pub guest_id: GuestId,
    pub ready: bool,
    pub state: GuestLifecycleState,
    pub guest_loopback_reachable: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SnapshotInfo {
    pub snapshot_id: SnapshotId,
    pub guest_id: GuestId,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    InvalidConfig(String),
    BoundaryViolation(String),
    ProviderMismatch {
        requested: ProviderKind,
        actual: ProviderKind,
    },
    ProviderUnavailable(ProviderKind),
    GuestNotFound(GuestId),
    SnapshotNotFound(SnapshotId),
    InvalidStateTransition {
        state: GuestLifecycleState,
        operation: &'static str,
    },
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidConfig(msg) => write!(f, "invalid guest config: {msg}"),
            Self::BoundaryViolation(msg) => write!(f, "isolation boundary violation: {msg}"),
            Self::ProviderMismatch { requested, actual } => {
                write!(
                    f,
                    "silent provider switch forbidden: requested {requested:?}, provider is {actual:?}"
                )
            }
            Self::ProviderUnavailable(kind) => {
                write!(f, "requested provider {kind:?} is not registered")
            }
            Self::GuestNotFound(id) => write!(f, "guest {} not found", id.as_str()),
            Self::SnapshotNotFound(id) => write!(f, "snapshot {} not found", id.as_str()),
            Self::InvalidStateTransition { state, operation } => {
                write!(f, "cannot {operation} guest while in state {state:?}")
            }
        }
    }
}

impl std::error::Error for ProviderError {}

/// Platform-independent guest lifecycle contract implemented by future VM adapters
/// and synthetic test providers.
pub trait GuestProvider {
    fn kind(&self) -> &ProviderKind;
    fn isolation_boundary(&self) -> IsolationBoundary;

    fn create(&mut self, spec: GuestSpec) -> Result<GuestId, ProviderError>;
    fn start(&mut self, id: &GuestId) -> Result<(), ProviderError>;
    fn readiness(&self, id: &GuestId) -> Result<ReadinessStatus, ProviderError>;
    fn display_attachment(
        &self,
        id: &GuestId,
    ) -> Result<DisplayAttachmentDescriptor, ProviderError>;
    fn snapshot(&mut self, id: &GuestId, label: &str) -> Result<SnapshotInfo, ProviderError>;
    fn reset_to_snapshot(
        &mut self,
        id: &GuestId,
        snapshot_id: &SnapshotId,
    ) -> Result<(), ProviderError>;
    fn stop(&mut self, id: &GuestId) -> Result<(), ProviderError>;
    fn destroy(&mut self, id: &GuestId) -> Result<(), ProviderError>;
}

/// Registry that resolves providers strictly by exact `ProviderKind` and refuses
/// any silent fallback to a weaker or different backend.
pub struct ProviderRegistry {
    providers: BTreeMap<ProviderKind, Box<dyn GuestProvider>>,
}

impl Default for ProviderRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self {
            providers: BTreeMap::new(),
        }
    }

    pub fn register(&mut self, provider: Box<dyn GuestProvider>) {
        self.providers.insert(provider.kind().clone(), provider);
    }

    pub fn create_guest(&mut self, spec: GuestSpec) -> Result<GuestId, ProviderError> {
        spec.validate()?;
        let provider = self
            .providers
            .get_mut(&spec.required_provider)
            .ok_or_else(|| ProviderError::ProviderUnavailable(spec.required_provider.clone()))?;
        provider.create(spec)
    }

    pub fn get(&self, kind: &ProviderKind) -> Option<&dyn GuestProvider> {
        self.providers.get(kind).map(Box::as_ref)
    }

    pub fn get_mut(&mut self, kind: &ProviderKind) -> Option<&mut (dyn GuestProvider + 'static)> {
        self.providers.get_mut(kind).map(Box::as_mut)
    }
}

struct SyntheticGuest {
    spec: GuestSpec,
    state: GuestLifecycleState,
    ephemeral_packages: BTreeSet<String>,
    snapshots: BTreeMap<SnapshotId, BTreeSet<String>>,
}

/// In-memory synthetic provider for local unit and policy tests.
/// Does not spawn real containers, VMs, or desktop sessions.
pub struct InMemoryGuestProvider {
    kind: ProviderKind,
    boundary: IsolationBoundary,
    next_guest_seq: u64,
    next_snapshot_seq: u64,
    guests: BTreeMap<GuestId, SyntheticGuest>,
}

impl InMemoryGuestProvider {
    pub fn docker_dev_stub() -> Self {
        Self {
            kind: ProviderKind::DockerDevContainer,
            boundary: IsolationBoundary::SharedKernelContainer,
            next_guest_seq: 1,
            next_snapshot_seq: 1,
            guests: BTreeMap::new(),
        }
    }

    pub fn vm_test_stub(hypervisor: impl Into<String>) -> Self {
        Self {
            kind: ProviderKind::VirtualMachine {
                hypervisor: hypervisor.into(),
            },
            boundary: IsolationBoundary::HardwareVirtualMachine,
            next_guest_seq: 1,
            next_snapshot_seq: 1,
            guests: BTreeMap::new(),
        }
    }

    /// Test helper: records a synthetic ephemeral package inside a running guest so
    /// snapshot/reset tests can verify disposable cleanup.
    pub fn record_ephemeral_package(
        &mut self,
        id: &GuestId,
        package: impl Into<String>,
    ) -> Result<(), ProviderError> {
        let guest = self
            .guests
            .get_mut(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        if guest.state != GuestLifecycleState::Running {
            return Err(ProviderError::InvalidStateTransition {
                state: guest.state,
                operation: "record_ephemeral_package",
            });
        }
        guest.ephemeral_packages.insert(package.into());
        Ok(())
    }

    pub fn ephemeral_packages(&self, id: &GuestId) -> Result<Vec<String>, ProviderError> {
        let guest = self
            .guests
            .get(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        Ok(guest.ephemeral_packages.iter().cloned().collect())
    }
}

impl GuestProvider for InMemoryGuestProvider {
    fn kind(&self) -> &ProviderKind {
        &self.kind
    }

    fn isolation_boundary(&self) -> IsolationBoundary {
        self.boundary
    }

    fn create(&mut self, spec: GuestSpec) -> Result<GuestId, ProviderError> {
        spec.validate()?;
        if spec.required_provider != self.kind {
            return Err(ProviderError::ProviderMismatch {
                requested: spec.required_provider,
                actual: self.kind.clone(),
            });
        }
        if !self.boundary.satisfies_minimum(spec.minimum_boundary) {
            return Err(ProviderError::BoundaryViolation(format!(
                "provider boundary {:?} is weaker than required {:?}",
                self.boundary, spec.minimum_boundary
            )));
        }
        if !self.boundary.supports_workload(spec.workload) {
            return Err(ProviderError::BoundaryViolation(format!(
                "provider boundary {:?} does not support workload {:?}",
                self.boundary, spec.workload
            )));
        }

        let id = GuestId(format!("guest-{}", self.next_guest_seq));
        self.next_guest_seq += 1;
        self.guests.insert(
            id.clone(),
            SyntheticGuest {
                spec,
                state: GuestLifecycleState::Created,
                ephemeral_packages: BTreeSet::new(),
                snapshots: BTreeMap::new(),
            },
        );
        Ok(id)
    }

    fn start(&mut self, id: &GuestId) -> Result<(), ProviderError> {
        let guest = self
            .guests
            .get_mut(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        match guest.state {
            GuestLifecycleState::Created | GuestLifecycleState::Stopped => {
                guest.state = GuestLifecycleState::Running;
                Ok(())
            }
            state => Err(ProviderError::InvalidStateTransition {
                state,
                operation: "start",
            }),
        }
    }

    fn readiness(&self, id: &GuestId) -> Result<ReadinessStatus, ProviderError> {
        let guest = self
            .guests
            .get(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        let ready = guest.state == GuestLifecycleState::Running;
        Ok(ReadinessStatus {
            guest_id: id.clone(),
            ready,
            state: guest.state,
            guest_loopback_reachable: ready,
            detail: if ready {
                "synthetic guest loopback ready".to_owned()
            } else {
                format!("guest is {:?}", guest.state)
            },
        })
    }

    fn display_attachment(
        &self,
        id: &GuestId,
    ) -> Result<DisplayAttachmentDescriptor, ProviderError> {
        let guest = self
            .guests
            .get(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        if guest.state == GuestLifecycleState::Destroyed {
            return Err(ProviderError::InvalidStateTransition {
                state: guest.state,
                operation: "display_attachment",
            });
        }
        Ok(DisplayAttachmentDescriptor {
            guest_id: id.clone(),
            mode: guest.spec.display_mode.clone(),
            viewer_surface_isolated: true,
            host_display_access: false,
            host_input_passthrough: false,
        })
    }

    fn snapshot(&mut self, id: &GuestId, label: &str) -> Result<SnapshotInfo, ProviderError> {
        if label.trim().is_empty()
            || label
                .bytes()
                .any(|b| b.is_ascii_control() || b == b'/' || b == b'\\')
        {
            return Err(ProviderError::InvalidConfig(
                "snapshot label must be non-empty and free of path/control characters".to_owned(),
            ));
        }
        let guest = self
            .guests
            .get_mut(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        if matches!(
            guest.state,
            GuestLifecycleState::Destroyed | GuestLifecycleState::Resetting
        ) {
            return Err(ProviderError::InvalidStateTransition {
                state: guest.state,
                operation: "snapshot",
            });
        }

        let snapshot_id = SnapshotId(format!("snap-{}", self.next_snapshot_seq));
        self.next_snapshot_seq += 1;
        guest
            .snapshots
            .insert(snapshot_id.clone(), guest.ephemeral_packages.clone());
        Ok(SnapshotInfo {
            snapshot_id,
            guest_id: id.clone(),
            label: label.to_owned(),
        })
    }

    fn reset_to_snapshot(
        &mut self,
        id: &GuestId,
        snapshot_id: &SnapshotId,
    ) -> Result<(), ProviderError> {
        let guest = self
            .guests
            .get_mut(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        if guest.state == GuestLifecycleState::Destroyed {
            return Err(ProviderError::InvalidStateTransition {
                state: guest.state,
                operation: "reset_to_snapshot",
            });
        }
        let saved = guest
            .snapshots
            .get(snapshot_id)
            .cloned()
            .ok_or_else(|| ProviderError::SnapshotNotFound(snapshot_id.clone()))?;
        guest.state = GuestLifecycleState::Resetting;
        guest.ephemeral_packages = saved;
        guest.state = GuestLifecycleState::Stopped;
        Ok(())
    }

    fn stop(&mut self, id: &GuestId) -> Result<(), ProviderError> {
        let guest = self
            .guests
            .get_mut(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        match guest.state {
            GuestLifecycleState::Running
            | GuestLifecycleState::Starting
            | GuestLifecycleState::Stopped
            | GuestLifecycleState::Created => {
                guest.state = GuestLifecycleState::Stopped;
                Ok(())
            }
            state => Err(ProviderError::InvalidStateTransition {
                state,
                operation: "stop",
            }),
        }
    }

    fn destroy(&mut self, id: &GuestId) -> Result<(), ProviderError> {
        let guest = self
            .guests
            .get_mut(id)
            .ok_or_else(|| ProviderError::GuestNotFound(id.clone()))?;
        guest.ephemeral_packages.clear();
        guest.snapshots.clear();
        guest.state = GuestLifecycleState::Destroyed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vm_spec(workload: WorkloadTrustClass) -> GuestSpec {
        GuestSpec {
            required_provider: ProviderKind::VirtualMachine {
                hypervisor: "test-vm".to_owned(),
            },
            minimum_boundary: IsolationBoundary::HardwareVirtualMachine,
            workload,
            display_mode: DisplayMode::IsolatedGuestDisplay {
                protocol: GuestDisplayProtocol::X11Virtual,
            },
            limits: ResourceLimits::prototype_default(),
            egress: EgressPolicy::DenyAll,
            host_isolation: HostIsolationInvariants::enforced(),
        }
    }

    fn docker_spec(workload: WorkloadTrustClass) -> GuestSpec {
        GuestSpec {
            required_provider: ProviderKind::DockerDevContainer,
            minimum_boundary: IsolationBoundary::SharedKernelContainer,
            workload,
            display_mode: DisplayMode::Headless,
            limits: ResourceLimits::prototype_default(),
            egress: EgressPolicy::DenyAll,
            host_isolation: HostIsolationInvariants::enforced(),
        }
    }

    #[test]
    fn docker_container_cannot_run_arbitrary_installers_or_untrusted_targets() {
        let mut docker = InMemoryGuestProvider::docker_dev_stub();
        assert!(matches!(
            docker.create(docker_spec(WorkloadTrustClass::ArbitraryAppInstall)),
            Err(ProviderError::BoundaryViolation(_))
        ));
        assert!(matches!(
            docker.create(docker_spec(WorkloadTrustClass::UntrustedTargetAnalysis)),
            Err(ProviderError::BoundaryViolation(_))
        ));
        assert!(
            docker
                .create(docker_spec(WorkloadTrustClass::ReadOnlyStatusPrototype))
                .is_ok()
        );
    }

    #[test]
    fn registry_refuses_silent_provider_switch() {
        let mut registry = ProviderRegistry::new();
        registry.register(Box::new(InMemoryGuestProvider::docker_dev_stub()));

        let err = registry
            .create_guest(vm_spec(WorkloadTrustClass::ArbitraryAppInstall))
            .unwrap_err();
        assert!(matches!(err, ProviderError::ProviderUnavailable(_)));

        // Direct call to Docker provider with VM spec must also fail closed.
        let mut docker = InMemoryGuestProvider::docker_dev_stub();
        let err = docker
            .create(vm_spec(WorkloadTrustClass::ArbitraryAppInstall))
            .unwrap_err();
        assert!(matches!(err, ProviderError::ProviderMismatch { .. }));
    }

    #[test]
    fn vm_lifecycle_snapshot_reset_and_destroy_work_cleanly() {
        let mut vm = InMemoryGuestProvider::vm_test_stub("test-vm");
        let id = vm
            .create(vm_spec(WorkloadTrustClass::ArbitraryAppInstall))
            .unwrap();

        assert!(!vm.readiness(&id).unwrap().ready);
        let baseline_snap = vm.snapshot(&id, "clean-base").unwrap();

        vm.start(&id).unwrap();
        let ready = vm.readiness(&id).unwrap();
        assert!(ready.ready);
        assert!(ready.guest_loopback_reachable);

        let display = vm.display_attachment(&id).unwrap();
        assert!(display.viewer_surface_isolated);
        assert!(!display.host_display_access);
        assert!(!display.host_input_passthrough);

        vm.record_ephemeral_package(&id, "untrusted-installer-pkg")
            .unwrap();
        assert_eq!(
            vm.ephemeral_packages(&id).unwrap(),
            vec!["untrusted-installer-pkg".to_owned()]
        );

        vm.reset_to_snapshot(&id, &baseline_snap.snapshot_id)
            .unwrap();
        assert!(vm.ephemeral_packages(&id).unwrap().is_empty());
        assert_eq!(
            vm.readiness(&id).unwrap().state,
            GuestLifecycleState::Stopped
        );

        vm.destroy(&id).unwrap();
        assert!(matches!(
            vm.start(&id),
            Err(ProviderError::InvalidStateTransition { .. })
        ));
    }

    #[test]
    fn rejects_invalid_limits_egress_and_host_isolation_violations() {
        let mut spec = docker_spec(WorkloadTrustClass::ReadOnlyStatusPrototype);
        spec.limits.max_memory_mib = 0;
        assert!(matches!(
            spec.validate(),
            Err(ProviderError::InvalidConfig(_))
        ));

        let mut spec = docker_spec(WorkloadTrustClass::ReadOnlyStatusPrototype);
        spec.egress = EgressPolicy::Allowlist {
            approval_id: String::new(),
            rules: vec![EgressRule {
                host: "example.com".to_owned(),
                port: 443,
                protocol: "https".to_owned(),
            }],
        };
        assert!(matches!(
            spec.validate(),
            Err(ProviderError::InvalidConfig(_))
        ));

        let mut spec = docker_spec(WorkloadTrustClass::ReadOnlyStatusPrototype);
        spec.egress = EgressPolicy::Allowlist {
            approval_id: "appr-1".to_owned(),
            rules: vec![EgressRule {
                host: "*.example.com".to_owned(),
                port: 443,
                protocol: "https".to_owned(),
            }],
        };
        assert!(matches!(
            spec.validate(),
            Err(ProviderError::InvalidConfig(_))
        ));

        let mut spec = docker_spec(WorkloadTrustClass::ReadOnlyStatusPrototype);
        spec.host_isolation.no_docker_socket = false;
        assert!(matches!(
            spec.validate(),
            Err(ProviderError::BoundaryViolation(_))
        ));
    }
}

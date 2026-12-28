use std::fmt;

pub const RULE_NAME: &str = "MusicBee Remote: Listening Port";

#[derive(Debug)]
pub enum Error {
    AccessDenied,
    Com(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::AccessDenied => {
                f.write_str("access denied; the firewall rule requires administrative rights")
            }
            Error::Com(msg) => write!(f, "firewall COM call failed: {msg}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

pub const PUBLIC_PROFILE: i32 = 0x4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleState {
    protocol: i32,
    application: String,
    remote: String,
    description: String,
    pub enabled: bool,
    action: i32,
    direction: i32,
    pub local_ports: String,
    pub profiles: i32,
}

pub trait FirewallPolicy {
    type Rule;

    fn is_enabled(&self) -> Result<bool>;

    fn rules(&self) -> Result<Vec<(String, Self::Rule)>>;

    fn write(&self, existing: Option<&Self::Rule>, name: &str, state: &RuleState) -> Result<()>;
    fn remove(&self, name: &str) -> Result<()>;

    fn active_profiles(&self) -> Result<i32>;

    fn rule_state(&self, rule: &Self::Rule) -> Result<RuleState>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleStatus {
    Unmanaged,
    Legacy,
    Conflict,
    Obsolete,
    OtherScope,
    Off,
    Missing,
    Disabled,
    Blocking,
    OtherPort,
    OtherProfile,
    TrustedOnly,
    OpenPublic,
    Open,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tristate {
    On,
    Off,
    Unknown,
}

impl From<Option<bool>> for Tristate {
    fn from(value: Option<bool>) -> Self {
        match value {
            Some(true) => Tristate::On,
            Some(false) => Tristate::Off,
            None => Tristate::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct Check {
    pub rule: RuleStatus,
    pub discovery: RuleStatus,
    pub mdns: RuleStatus,
    pub managed: bool,
    pub legacy_port: u16,
    pub firewall: Tristate,
    pub public_network: Tristate,
}

const DISCOVERY: &str = "MusicBee Remote: UDP Discovery";
const MDNS: &str = "MusicBee Remote: mDNS";
const OWNER: &str = "Managed by MusicBee Remote (mbrc-helper)";
const TRUSTED: i32 = 3;
const TCP: i32 = 6;
const UDP: i32 = 17;

pub struct Request {
    pub port: u16,
    pub application: String,
    pub public: bool,
    pub mdns: bool,
    pub remove: bool,
    pub migrate: u16,
}

pub struct Target<'a> {
    name: &'static str,
    protocol: i32,
    port: u16,
    application: &'a str,
    profiles: i32,
    required: bool,
}

impl Request {
    fn targets(&self) -> [Target<'_>; 3] {
        let target = |name, protocol, port, enabled: bool| Target {
            name,
            protocol,
            port,
            application: &self.application,
            profiles: TRUSTED | if self.public { PUBLIC_PROFILE } else { 0 },
            required: enabled && !self.remove,
        };
        [
            target(RULE_NAME, TCP, self.port, true),
            target(DISCOVERY, UDP, 45345, true),
            target(MDNS, UDP, 5353, self.mdns),
        ]
    }
}

impl RuleState {
    fn owned(&self, target: &Target) -> bool {
        self.description == OWNER && self.application.eq_ignore_ascii_case(target.application)
    }

    fn legacy_port(&self, target: &Target) -> Option<u16> {
        if target.name == RULE_NAME
            && self.description.is_empty()
            && self.application.is_empty()
            && self.protocol == TCP
            && self.action == 1
            && self.direction == 1
            && self.profiles == i32::MAX
            && !self.remote.is_empty()
        {
            self.local_ports.parse().ok().filter(|port| *port != 0)
        } else {
            None
        }
    }

    fn status(&self, target: &Target, active: i32) -> RuleStatus {
        if self.legacy_port(target).is_some() {
            RuleStatus::Legacy
        } else if !self.owned(target) {
            RuleStatus::Unmanaged
        } else if !target.required {
            RuleStatus::Obsolete
        } else if !self.enabled {
            RuleStatus::Disabled
        } else if self.action != 1 || self.direction != 1 {
            RuleStatus::Blocking
        } else if self.protocol != target.protocol || self.local_ports != target.port.to_string() {
            RuleStatus::OtherPort
        } else if self.profiles & TRUSTED != TRUSTED {
            RuleStatus::OtherProfile
        } else if (target.protocol == UDP && !self.remote.eq_ignore_ascii_case("LocalSubnet"))
            || self.profiles & !(TRUSTED | PUBLIC_PROFILE) != 0
        {
            RuleStatus::OtherScope
        } else if self.profiles & PUBLIC_PROFILE != 0 {
            RuleStatus::OpenPublic
        } else if active & PUBLIC_PROFILE != 0 {
            RuleStatus::TrustedOnly
        } else {
            RuleStatus::Open
        }
    }

    fn matches_target(&self, target: &Target) -> bool {
        self.profiles == target.profiles
            && matches!(
                self.status(target, 0),
                RuleStatus::Open | RuleStatus::OpenPublic
            )
    }
}

fn lookup<'a, P: FirewallPolicy>(
    policy: &P,
    rules: &'a [(String, P::Rule)],
    target: &Target,
) -> Result<Option<(&'a P::Rule, RuleState)>> {
    let mut matches = rules
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case(target.name));
    let Some((name, handle)) = matches.next() else {
        return Ok(None);
    };
    if name != target.name || matches.next().is_some() {
        return Err(Error::Com(format!("ambiguous rule {}", target.name)));
    }
    Ok(Some((handle, policy.rule_state(handle)?)))
}

pub fn check_rules<P: FirewallPolicy>(policy: &P, request: &Request) -> Result<Check> {
    let active = policy.active_profiles().ok().filter(|mask| *mask != 0);
    let rules = policy.rules()?;
    let mut managed = false;
    let mut legacy_port = 0;
    let [rule, discovery, mdns] =
        request
            .targets()
            .map(|target| match lookup(policy, &rules, &target) {
                Ok(Some((_, state))) => {
                    managed |= state.owned(&target);
                    if let Some(port) = state.legacy_port(&target) {
                        legacy_port = port;
                    }
                    state.status(&target, active.unwrap_or_default())
                }
                Ok(None) if !target.required => RuleStatus::Off,
                Ok(None) => RuleStatus::Missing,
                Err(_) => RuleStatus::Conflict,
            });
    Ok(Check {
        rule,
        discovery,
        mdns,
        managed,
        legacy_port,
        firewall: policy.is_enabled().ok().into(),
        public_network: active.map(|mask| mask & PUBLIC_PROFILE != 0).into(),
    })
}

fn apply_target<P: FirewallPolicy>(
    policy: &P,
    target: &Target,
    existing: Option<(&P::Rule, RuleState)>,
    migrate: u16,
) -> Result<()> {
    let mut desired = RuleState {
        protocol: target.protocol,
        application: target.application.into(),
        remote: "LocalSubnet".into(),
        description: OWNER.into(),
        enabled: true,
        action: 1,
        direction: 1,
        local_ports: target.port.to_string(),
        profiles: target.profiles,
    };
    let Some((handle, previous)) = existing else {
        return if target.required {
            policy.write(None, target.name, &desired)
        } else {
            Ok(())
        };
    };
    if !target.required {
        return if previous.owned(target) {
            policy.remove(target.name)
        } else {
            Ok(())
        };
    }
    if !previous.owned(target) && previous.legacy_port(target) != Some(migrate) {
        return Err(Error::Com(format!("unmanaged rule {}", target.name)));
    }
    if target.protocol == TCP {
        desired.remote.clone_from(&previous.remote);
    }
    if previous.matches_target(target) {
        return Ok(());
    }
    let update = policy
        .write(Some(handle), target.name, &desired)
        .and_then(|()| {
            let actual = policy.rule_state(handle)?;
            if actual.matches_target(target) {
                Ok(())
            } else {
                Err(Error::Com(format!(
                    "verification failed for {}",
                    target.name
                )))
            }
        });
    if let Err(error) = update {
        if policy.rule_state(handle).as_ref().ok() != Some(&previous)
            && let Err(rollback) = policy.write(Some(handle), target.name, &previous)
        {
            return Err(Error::Com(format!("{error}, rollback failed: {rollback}")));
        }
        return Err(error);
    }
    Ok(())
}

pub fn reconcile<P: FirewallPolicy>(policy: &P, request: &Request) -> Result<()> {
    let rules = policy.rules()?;
    let mut failure = None;
    for target in request.targets() {
        let result = lookup(policy, &rules, &target)
            .and_then(|existing| apply_target(policy, &target, existing, request.migrate));
        if let Err(error) = result {
            crate::log::line(&format!("{}: {error}", target.name));
            failure.get_or_insert(error);
        }
    }
    failure.map_or(Ok(()), Err)
}

#[cfg(windows)]
pub mod com;

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct Policy {
        rules: RefCell<BTreeMap<String, RuleState>>,
        writes: Cell<usize>,
        active: i32,
        denied: Option<&'static str>,
        fail_after_disable: Cell<bool>,
        ignore_write: Cell<bool>,
    }

    impl FirewallPolicy for Policy {
        type Rule = String;

        fn rules(&self) -> Result<Vec<(String, String)>> {
            Ok(self
                .rules
                .borrow()
                .keys()
                .map(|name| (name.clone(), name.clone()))
                .collect())
        }

        fn rule_state(&self, rule: &String) -> Result<RuleState> {
            Ok(self.rules.borrow()[rule].clone())
        }

        fn active_profiles(&self) -> Result<i32> {
            Ok(self.active)
        }

        fn is_enabled(&self) -> Result<bool> {
            Ok(false)
        }

        fn write(&self, existing: Option<&String>, name: &str, state: &RuleState) -> Result<()> {
            assert_eq!(existing.is_some(), self.rules.borrow().contains_key(name));
            if self.denied == Some(name) {
                return Err(Error::AccessDenied);
            }
            if self.ignore_write.replace(false) {
                return Ok(());
            }
            if self.fail_after_disable.replace(false) {
                self.rules.borrow_mut().get_mut(name).unwrap().enabled = false;
                return Err(Error::Com("interrupted".into()));
            }
            self.writes.set(self.writes.get() + 1);
            self.rules.borrow_mut().insert(name.into(), state.clone());
            Ok(())
        }

        fn remove(&self, name: &str) -> Result<()> {
            self.rules.borrow_mut().remove(name).unwrap();
            Ok(())
        }
    }

    fn request() -> Request {
        Request {
            port: 3101,
            application: r"C:\Music Bee\MusicBee.exe".into(),
            public: false,
            mdns: true,
            remove: false,
            migrate: 0,
        }
    }

    #[test]
    fn disabled_firewall_still_gets_three_scoped_rules_once() {
        let policy = Policy::default();
        let req = request();
        assert_eq!(
            check_rules(&policy, &req).unwrap().rule,
            RuleStatus::Missing
        );
        for _ in 0..3 {
            reconcile(&policy, &req).unwrap();
        }
        let status = check_rules(&policy, &req).unwrap();
        assert_eq!(status.firewall, Tristate::Off);
        assert_eq!(status.public_network, Tristate::Unknown);
        assert_eq!(policy.writes.get(), 3);
        let rules = policy.rules.borrow();
        for (name, protocol, port) in [
            (RULE_NAME, 6, "3101"),
            (DISCOVERY, 17, "45345"),
            (MDNS, 17, "5353"),
        ] {
            let rule = &rules[name];
            assert_eq!(rule.protocol, protocol);
            assert_eq!(rule.local_ports, port);
            assert_eq!(rule.profiles, 3);
            assert_eq!(rule.application, req.application);
            assert_eq!(rule.remote, "LocalSubnet");
        }
    }

    #[test]
    fn legacy_tcp_upgrade_preserves_name_and_adds_discovery() {
        let policy = Policy::default();
        let mut req = request();
        policy.rules.borrow_mut().insert(
            RULE_NAME.into(),
            RuleState {
                protocol: TCP,
                application: String::new(),
                remote: "10.1.0.0/16".into(),
                description: String::new(),
                enabled: true,
                action: 1,
                direction: 1,
                local_ports: "3000".into(),
                profiles: i32::MAX,
            },
        );
        assert_eq!(check_rules(&policy, &req).unwrap().legacy_port, 3000);
        assert!(reconcile(&policy, &req).is_err());
        req.remove = true;
        reconcile(&policy, &req).unwrap();
        assert_eq!(policy.rules.borrow()[RULE_NAME].description, "");
        req.remove = false;
        req.migrate = 3000;
        reconcile(&policy, &req).unwrap();
        req.port = 3200;
        reconcile(&policy, &req).unwrap();
        assert_eq!(policy.rules.borrow()[RULE_NAME].remote, "10.1.0.0/16");
        reconcile(&policy, &req).unwrap();
        assert_eq!(policy.rules.borrow().len(), 3);
        assert_eq!(policy.rules.borrow()[RULE_NAME].local_ports, "3200");
        assert_eq!(
            check_rules(&policy, &req).unwrap().discovery,
            RuleStatus::Open
        );
    }

    #[test]
    fn successful_write_with_the_wrong_port_fails_verification() {
        let policy = Policy::default();
        let mut req = request();
        reconcile(&policy, &req).unwrap();
        policy.ignore_write.set(true);
        req.port = 3102;
        assert!(reconcile(&policy, &req).is_err());
        assert_eq!(
            check_rules(&policy, &req).unwrap().rule,
            RuleStatus::OtherPort
        );
    }

    #[test]
    fn failed_update_restores_the_working_rule() {
        let policy = Policy::default();
        let mut req = request();
        reconcile(&policy, &req).unwrap();
        let before = policy.rules.borrow().clone();
        policy.fail_after_disable.set(true);
        req.port = 3102;
        assert!(reconcile(&policy, &req).is_err());
        assert_eq!(*policy.rules.borrow(), before);
    }

    #[test]
    fn another_installation_cannot_adopt_or_remove_rules() {
        let policy = Policy::default();
        let mut req = request();
        reconcile(&policy, &req).unwrap();
        let before = policy.rules.borrow().clone();
        req.application = "D:/MusicBee.exe".into();
        assert!(!check_rules(&policy, &req).unwrap().managed);
        assert!(reconcile(&policy, &req).is_err());
        req.remove = true;
        reconcile(&policy, &req).unwrap();
        assert_eq!(*policy.rules.borrow(), before);
    }

    #[test]
    fn public_requires_consent_even_with_private_also_active() {
        let policy = Policy {
            active: 6,
            ..Policy::default()
        };
        let mut req = request();
        for public in [false, true, false] {
            req.public = public;
            reconcile(&policy, &req).unwrap();
            let status = check_rules(&policy, &req).unwrap();
            assert_eq!(status.public_network, Tristate::On);
            let expected = if public {
                RuleStatus::OpenPublic
            } else {
                RuleStatus::TrustedOnly
            };
            assert_eq!([status.rule, status.discovery, status.mdns], [expected; 3]);
        }
    }

    #[test]
    fn a_private_network_does_not_hide_existing_public_access() {
        let policy = Policy {
            active: 2,
            ..Policy::default()
        };
        let mut req = request();
        req.public = true;
        reconcile(&policy, &req).unwrap();
        req.public = false;
        assert_eq!(
            check_rules(&policy, &req).unwrap().rule,
            RuleStatus::OpenPublic
        );
        reconcile(&policy, &req).unwrap();
        assert_eq!(check_rules(&policy, &req).unwrap().rule, RuleStatus::Open);
    }

    #[test]
    fn disabling_mdns_and_uninstall_only_remove_owned_rules() {
        let policy = Policy::default();
        let mut req = request();
        reconcile(&policy, &req).unwrap();
        req.mdns = false;
        assert_eq!(
            check_rules(&policy, &req).unwrap().mdns,
            RuleStatus::Obsolete
        );
        reconcile(&policy, &req).unwrap();
        let status = check_rules(&policy, &req).unwrap();
        assert_eq!(status.mdns, RuleStatus::Off);
        assert_eq!(status.discovery, RuleStatus::Open);
        policy
            .rules
            .borrow_mut()
            .get_mut(DISCOVERY)
            .unwrap()
            .description = "User".into();
        assert!(reconcile(&policy, &req).is_err());
        req.remove = true;
        reconcile(&policy, &req).unwrap();
        assert_eq!(policy.rules.borrow().len(), 1);
        assert_eq!(policy.rules.borrow()[DISCOVERY].description, "User");
    }

    #[test]
    fn failed_discovery_does_not_skip_mdns_or_report_success() {
        let policy = Policy {
            denied: Some(DISCOVERY),
            ..Policy::default()
        };
        let req = request();
        assert!(matches!(reconcile(&policy, &req), Err(Error::AccessDenied)));
        let status = check_rules(&policy, &req).unwrap();
        assert_eq!(status.rule, RuleStatus::Open);
        assert_eq!(status.discovery, RuleStatus::Missing);
        assert_eq!(status.mdns, RuleStatus::Open);
    }

    #[test]
    fn check_is_read_only_and_repair_restores_protocol_direction_and_scope() {
        let policy = Policy::default();
        let req = request();
        reconcile(&policy, &req).unwrap();
        {
            let mut rules = policy.rules.borrow_mut();
            rules.get_mut(RULE_NAME).unwrap().action = 0;
            rules.get_mut(DISCOVERY).unwrap().protocol = TCP;
            rules.get_mut(MDNS).unwrap().remote = "*".into();
        }
        let status = check_rules(&policy, &req).unwrap();
        assert_eq!(status.rule, RuleStatus::Blocking);
        assert_eq!(status.discovery, RuleStatus::OtherPort);
        assert_eq!(status.mdns, RuleStatus::OtherScope);
        assert_eq!(policy.writes.get(), 3);
        reconcile(&policy, &req).unwrap();
        assert_eq!(policy.writes.get(), 6);
    }

    #[test]
    fn check_serializes_as_the_core_reads_it() {
        let report = Check {
            rule: RuleStatus::OtherProfile,
            discovery: RuleStatus::Disabled,
            mdns: RuleStatus::Off,
            managed: true,
            legacy_port: 0,
            firewall: Tristate::Unknown,
            public_network: Tristate::On,
        };
        assert_eq!(
            serde_json::to_string(&report).unwrap(),
            include_str!("../../../tests/golden/firewall-check.json").trim()
        );
    }
}

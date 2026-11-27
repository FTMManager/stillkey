//! The test policies (docs/11 section 9): what decides in place of a person
//! when a test runs. A run without a test has none.

use stillkey_abi::actor;
use stillkey_abi::msg::{
    EVENT_REVOKE_WELCOME, SCENARIO_M3, SCENARIO_M3_BROKERKILL, SCENARIO_M3_DUP, SCENARIO_M3_PROBER,
};

/// The paths every policy allows. The last names no file.
const ALLOWED: [&[u8]; 3] = [WELCOME, b"/docs/large.bin", b"/docs/absent.txt"];
const WELCOME: &[u8] = b"/docs/welcome.txt";

/// What a cue from `init` makes `permd` do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Nothing,
    /// Revoke, twice, the newest grant the process has for `path`.
    RevokeTwice {
        path: &'static [u8],
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Policy {
    name: &'static str,
    actor: u32,
    scenario: u32,
    duplicate: bool,
}

const POLICIES: [Policy; 4] = [
    Policy { name: "m3", actor: actor::POLICY_M3, scenario: SCENARIO_M3, duplicate: false },
    Policy { name: "m3-dup", actor: actor::POLICY_M3_DUP, scenario: SCENARIO_M3_DUP, duplicate: true },
    Policy { name: "m3-prober", actor: actor::POLICY_M3_PROBER, scenario: SCENARIO_M3_PROBER, duplicate: false },
    Policy {
        name: "m3-brokerkill",
        actor: actor::POLICY_M3_BROKERKILL,
        scenario: SCENARIO_M3_BROKERKILL,
        duplicate: false,
    },
];

impl Policy {
    pub fn named(name: &str) -> Option<Policy> {
        POLICIES.into_iter().find(|policy| policy.name == name)
    }

    /// The policy of the scenario a launch message names.
    pub fn of_scenario(scenario: u32) -> Option<Policy> {
        POLICIES.into_iter().find(|policy| policy.scenario == scenario)
    }

    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The actor of what this policy decides (`stillkey_abi::actor`).
    pub fn actor(&self) -> u32 {
        self.actor
    }

    /// Whether the request for `path` is allowed.
    pub fn decide(&self, path: &[u8]) -> bool {
        ALLOWED.contains(&path)
    }

    /// Whether a grant is created with `DUPLICATE`.
    pub fn with_duplicate(&self) -> bool {
        self.duplicate
    }

    pub fn on_cue(&self, code: u32) -> Action {
        match code {
            EVENT_REVOKE_WELCOME => Action::RevokeTwice { path: WELCOME },
            _ => Action::Nothing,
        }
    }
}

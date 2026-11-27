//! `sk_broker::policy` (docs/11 section 9): the test policies.

use sk_broker::policy::{Action, Policy};
use stillkey_abi::actor;
use stillkey_abi::msg::{
    EVENT_FLOOD_IN_PLACE, EVENT_KILL_BROKER, EVENT_REVOKE_WELCOME, SCENARIO_M3, SCENARIO_M3_BROKERKILL,
    SCENARIO_M3_DUP, SCENARIO_M3_PROBER, SCENARIO_NONE,
};

const NAMES: [(&str, u32, u32, bool); 4] = [
    ("m3", SCENARIO_M3, actor::POLICY_M3, false),
    ("m3-dup", SCENARIO_M3_DUP, actor::POLICY_M3_DUP, true),
    ("m3-prober", SCENARIO_M3_PROBER, actor::POLICY_M3_PROBER, false),
    ("m3-brokerkill", SCENARIO_M3_BROKERKILL, actor::POLICY_M3_BROKERKILL, false),
];

#[test]
fn the_four_policies_have_their_names_actors_and_rights() {
    for (name, scenario, actor_code, duplicate) in NAMES {
        let policy = Policy::named(name).unwrap();
        assert_eq!(policy, Policy::of_scenario(scenario).unwrap());
        assert_eq!(policy.name(), name);
        assert_eq!(policy.actor(), actor_code);
        // The audit line names the policy with the same word.
        assert_eq!(actor::name(policy.actor()).unwrap().strip_prefix("policy:"), Some(name));
        assert_eq!(policy.with_duplicate(), duplicate, "{name}");
    }
}

#[test]
fn every_policy_allows_the_same_three_paths_and_nothing_else() {
    for (name, ..) in NAMES {
        let policy = Policy::named(name).unwrap();
        for path in ["/docs/welcome.txt", "/docs/large.bin", "/docs/absent.txt"] {
            assert!(policy.decide(path.as_bytes()), "{name} {path}");
        }
        let refused = [
            "/docs/secret.txt",
            "/docs/none-1.txt",
            "/docs/welcome.txt2",
            "/docs/welcome.tx",
            "/docs",
            "docs/welcome.txt",
            "/DOCS/WELCOME.TXT",
            "/bin/init",
            "/",
            "",
        ];
        for path in refused {
            assert!(!policy.decide(path.as_bytes()), "{name} {path}");
        }
    }
}

#[test]
fn a_run_without_a_test_has_no_policy() {
    for name in ["", "default", "m2", "m3-shell", "m3-initexit", "M3", "m3 ", "policy:m3"] {
        assert!(Policy::named(name).is_none(), "{name}");
    }
    assert!(Policy::of_scenario(SCENARIO_NONE).is_none());
    assert!(Policy::of_scenario(5).is_none());
    assert!(Policy::of_scenario(u32::MAX).is_none());
}

#[test]
fn the_revoke_cue_revokes_the_welcome_grant_twice_and_other_cues_do_nothing() {
    for (name, ..) in NAMES {
        let policy = Policy::named(name).unwrap();
        assert_eq!(policy.on_cue(EVENT_REVOKE_WELCOME), Action::RevokeTwice { path: b"/docs/welcome.txt" });
        for code in [0, EVENT_KILL_BROKER, EVENT_FLOOD_IN_PLACE, 4, u32::MAX] {
            assert_eq!(policy.on_cue(code), Action::Nothing, "{name} {code}");
        }
    }
}

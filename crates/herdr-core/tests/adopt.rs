//! `hc adopt` on terminals that had no parent, are ending, or reach other machines.

mod common;

use common::*;
use serde_json::Value;

fn session() -> Session {
    let mut s = Session::new();
    s.env.push(("HC_QUIET_MS".into(), "300".into()));
    s.env.push(("HC_STARTED_MS".into(), "1000".into()));
    s
}

fn run(s: &Session, extra: &[&str], body: &str) -> String {
    let script = script(s, body);
    let mut args = vec!["run", "--bg"];
    args.extend_from_slice(extra);
    args.extend(["sh", "-c", script.as_str()]);
    s.json(&args)["address"].as_str().unwrap().to_string()
}

/// `hc --json <args>` as typed inside terminal `parent` of `s`.
fn as_parent(s: &Session, parent: &str, args: &[&str]) -> Value {
    let out = s.cmd().env("HC_TERMINAL_ID", parent).arg("--json").args(args).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn a_terminal_that_never_had_a_parent_is_adopted_and_outlives_it() {
    let s = session();
    let echo = "stty -echo; r state=idle; while read -r l; do echo \"got:$l\"; done";
    let lead = run(&s, &[], echo);
    let worker = run(&s, &[], "r state=working; w go; r state=blocked; sleep 100");
    wait_until("ready", || get(&s, &lead)["reported"] == true && get(&s, &worker)["reported"] == true);
    assert_eq!(get(&s, &worker)["parent"], Value::Null);
    assert_eq!(as_parent(&s, &lead, &["adopt", &worker])["terminals"][0]["parent"], lead.as_str());
    touch(&s, "go");
    wait_until("note", || text(&s, &lead).contains(&format!("<hc>{worker} is blocked")));
    s.json(&["kill", &lead]);
    std::thread::sleep(std::time::Duration::from_secs(1));
    assert_eq!(get(&s, &worker)["state"], "live", "it never asked to end with a parent");
}

#![cfg(unix)] // Windows: tests/windows.rs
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

#[test]
fn a_child_already_being_ended_is_not_adopted() {
    let s = session();
    let old = run(&s, &[], "sleep 100");
    let new = run(&s, &[], "sleep 100");
    let other = run(&s, &[], "sleep 100");
    // Notes the hangup, then lives on until the final kill.
    let hup = s.root.join("hup");
    let stubborn =
        format!("trap ': >{}' HUP; trap '' TERM; r state=working; while :; do sleep 0.05; done", hup.display());
    let kid = run(&s, &["--parent", &old], &stubborn);
    wait_until("ready", || get(&s, &kid)["reported"] == true);
    s.json(&["kill", &old]);
    wait_until("ending", || hup.exists());
    let (_, error) = s.err(&["adopt", &other, &kid, "--parent", &new]);
    assert_eq!(error["error"]["kind"], "unavailable", "{error}");
    assert_eq!(get(&s, &other)["parent"], Value::Null, "nothing moved");
    assert_eq!(get(&s, &kid)["parent"], old.as_str());
}

/// `hc run --on <machine>` as typed inside terminal `t` of `s`; its id there.
fn run_on(s: &Session, t: &str, machine: &str) -> String {
    let r = as_parent(s, t, &["run", "--bg", "--on", machine, "sleep", "100"]);
    r["address"].as_str().unwrap().rsplit('/').next().unwrap().to_string()
}

#[test]
fn a_parent_cycle_through_another_machine_is_refused() {
    let mut a = session();
    let mut b = session();
    let to_b = fake_ssh(&a, &[("rohan", &b)]);
    let to_a = fake_ssh(&b, &[("gondor", &a)]);
    a.env.push(to_b);
    b.env.push(to_a);
    a.json(&["server", "status"]);
    b.json(&["server", "status"]);
    a.json(&["machine", "add", "rohan"]);
    b.json(&["machine", "add", "gondor"]);
    let x = run(&a, &[], "sleep 100");
    let bystander = run(&a, &[], "sleep 100");
    let y = run_on(&a, &x, "rohan");
    let z = run_on(&b, &y, "gondor");
    let (_, error) = a.err(&["adopt", &bystander, &x, "--parent", &z]);
    assert_eq!(error["error"]["kind"], "invalid_params", "{error}");
    assert_eq!(get(&a, &x)["parent"], Value::Null);
    assert_eq!(get(&a, &bystander)["parent"], Value::Null, "nothing moved");
    // A terminal that started nothing elsewhere can't close a cycle.
    a.json(&["adopt", &bystander, "--parent", &z]);
    assert_eq!(get(&a, &bystander)["parent"], z.as_str());
    // Each has added the other: stop the dialing, or it restarts a stopped core.
    b.json(&["machine", "rm", "gondor"]);
    a.json(&["machine", "rm", "rohan"]);
}

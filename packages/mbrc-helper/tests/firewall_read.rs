#[cfg(windows)]
#[test]
fn standard_user_can_read_firewall_rules() {
    let output = std::process::Command::new(env!("CARGO_BIN_EXE_mbrc-helper"))
        .args(["firewall", "--check", "--port", "3101", "--application"])
        .arg(std::env::current_exe().unwrap())
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let status: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for field in ["rule", "discovery", "mdns", "firewall", "public_network"] {
        assert!(status[field].is_string(), "{status}");
    }
}

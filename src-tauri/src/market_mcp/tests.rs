use super::*;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

#[derive(Default)]
struct MemoryVault {
    items: RefCell<HashMap<String, Vec<u8>>>,
    fail_after: Cell<Option<usize>>,
    reads: Cell<usize>,
}
impl Vault for MemoryVault {
    fn put(&self, account: &str, bytes: &[u8]) -> Result<()> {
        if let Some(left) = self.fail_after.get() {
            ensure!(left > 0, "fixture keychain failure");
            self.fail_after.set(Some(left - 1));
        }
        self.items.borrow_mut().insert(account.into(), bytes.into());
        Ok(())
    }
    fn get(&self, account: &str) -> Result<Vec<u8>> {
        self.reads.set(self.reads.get() + 1);
        self.items
            .borrow()
            .get(account)
            .cloned()
            .context("missing fixture key")
    }
    fn remove(&self, account: &str) {
        self.items.borrow_mut().remove(account);
    }
}

#[test]
fn standard_definitions_keep_env_references_and_never_start_a_command_on_import() {
    let dir = tempfile::tempdir().unwrap();
    let config = json!({"mcpServers":{
        "同花顺":{"type":"streamable-http","description":"行情工具",
          "url":"http://127.0.0.1:8970/mcp?token=${env:HOME}",
          "headers":{"Authorization":"Bearer ${HOME}"}},
        "通达信":{"command":"/nonexistent/fixture-only", "args":["${env:HOME}"],
          "env":{"MARKET_ROOT":"${HOME}"}}
    }});
    let vault = MemoryVault::default();
    let shown = import_with(dir.path(), &config, &vault).unwrap();
    assert_eq!(shown.as_array().unwrap().len(), 2);
    for (entry, (name, transport)) in shown
        .as_array()
        .unwrap()
        .iter()
        .zip([("同花顺", "http"), ("通达信", "stdio")])
    {
        assert_eq!(entry.as_object().unwrap().len(), 3);
        assert_eq!(entry["name"], name);
        assert_eq!(entry["transport"], transport);
        assert!(
            entry["revision"]
                .as_str()
                .is_some_and(|v| v.starts_with("r1-"))
        );
    }
    assert_eq!(list(dir.path()).unwrap(), shown);
    assert!(vault.items.borrow().is_empty());
    let home = std::env::var("HOME").unwrap();
    let stored = fs::read_to_string(dir.path().join(FILENAME)).unwrap();
    assert!(stored.contains("${env:HOME}") && !stored.contains(&home));
    let http = resolve(dir.path(), "同花顺").unwrap();
    assert_eq!(http["headers"]["Authorization"], format!("Bearer {home}"));
    let endpoint = url::Url::parse(http["url"].as_str().unwrap()).unwrap();
    assert_eq!(endpoint.query_pairs().next().unwrap().1, home);
    let local = resolve(dir.path(), "通达信").unwrap();
    assert_eq!(local["args"], json!([home]));
    assert_eq!(local["env"]["MARKET_ROOT"], home);
}

#[test]
fn credentials_and_opaque_arguments_only_live_in_the_vault_and_failed_updates_are_atomic() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemoryVault::default();
    let config = json!({"servers":{
        "h":{"url":"https://example.com/mcp?token=fixture-query-secret",
            "headers":{"Authorization":"Bearer fixture-header-secret"}},
        "t":{"command":"/fixture/runner","args":["--token=fixture-arg-secret"],
            "env":{"SESSION":"fixture-env-secret"}}
    }});
    let visible = import_with(dir.path(), &config, &vault).unwrap();
    assert_eq!(vault.items.borrow().len(), 2);
    let stored = fs::read_to_string(dir.path().join(FILENAME)).unwrap();
    let before = vault.items.borrow().clone();
    for secret in [
        "fixture-query-secret",
        "fixture-header-secret",
        "fixture-arg-secret",
        "fixture-env-secret",
    ] {
        assert!(!stored.contains(secret) && !visible.to_string().contains(secret));
    }
    assert_eq!(
        resolve_with(dir.path(), "t", visible[1]["revision"].as_str(), &vault).unwrap()["args"],
        json!(["--token=fixture-arg-secret"])
    );
    vault.fail_after.set(Some(1));
    assert!(import_with(dir.path(), &config, &vault).is_err());
    assert_eq!(
        fs::read_to_string(dir.path().join(FILENAME)).unwrap(),
        stored
    );
    assert_eq!(*vault.items.borrow(), before);
    vault.fail_after.set(None);
    let updated = import_with(
        dir.path(),
        &json!({"name":"h","command":"/usr/bin/true"}),
        &vault,
    )
    .unwrap();
    assert_eq!(updated[0]["transport"], "stdio");
    assert_ne!(updated[0]["revision"], visible[0]["revision"]);
    assert_eq!(updated[1], visible[1]);
    assert_eq!(vault.items.borrow().len(), 1);
    assert_eq!(
        resolve(dir.path(), "h").unwrap()["command"],
        "/usr/bin/true"
    );
}

#[test]
fn stale_private_bindings_stop_before_the_keychain_and_unchanged_reimports_get_new_ids() {
    let dir = tempfile::tempdir().unwrap();
    let vault = MemoryVault::default();
    let config = json!({"name":"行情","url":"https://example.org/mcp?token=fixture-private"});
    let old = import_with(dir.path(), &config, &vault).unwrap();
    let current = import_with(dir.path(), &config, &vault).unwrap();
    let old_id = old[0]["revision"].as_str().unwrap();
    let current_id = current[0]["revision"].as_str().unwrap();
    assert_ne!(old_id, current_id);
    let err = resolve_with(dir.path(), "行情", Some(old_id), &vault).unwrap_err();
    assert!(err.to_string().contains("已更新"));
    assert_eq!(vault.reads.get(), 0);
    resolve_with(dir.path(), "行情", Some(current_id), &vault).unwrap();
    assert_eq!(vault.reads.get(), 1);
}

#[test]
fn profiles_saved_before_revisions_have_stable_bindings_without_opening_the_keychain() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join(FILENAME);
    let legacy = json!({
        "public":{"transport":"http","definition":{"transport":"http","url":"https://example.org/mcp","headers":{}}},
        "vault":{"transport":"stdio","keychain":"legacy-private-locator"}
    });
    fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    let old = list(dir.path()).unwrap();
    assert!(!old.to_string().contains("legacy-private-locator"));
    assert_eq!(old, list(dir.path()).unwrap());
    let id = old[0]["revision"].as_str().unwrap();
    assert!(id.starts_with("r0-"));
    assert_eq!(
        resolve_checked(dir.path(), "public", Some(id)).unwrap()["url"],
        "https://example.org/mcp"
    );
    import(
        dir.path(),
        &json!({"name":"z","command":"/path/to/fixture"}),
    )
    .unwrap();
    assert_eq!(list(dir.path()).unwrap()[0], old[0]);
    import(
        dir.path(),
        &json!({"name":"public","url":"https://example.org/mcp"}),
    )
    .unwrap();
    assert!(resolve_checked(dir.path(), "public", Some(id)).is_err());
}

#[test]
fn validation_and_missing_variables_never_include_raw_connections() {
    let dir = tempfile::tempdir().unwrap();
    for bad in [
        json!({"url":"http://remote.invalid/mcp?secret=fixture-sensitive-value"}),
        json!({"url":"http://remote.invalid/mcp?secret=${HOME}"}),
        json!({"url":"https://name:fixture-sensitive-value@example.org/mcp"}),
        json!({"url":"https://example.org/mcp","headers":{"Host":"fixture-sensitive-value"}}),
        json!({"url":"https://example.org/mcp","command":"fixture-sensitive-value"}),
        json!({"command":"ls","args":["${bad-variable-fixture-sensitive-value}"]}),
    ] {
        let failure = import(dir.path(), &json!({"mcpServers":{"bad":bad}})).unwrap_err();
        assert!(!format!("{failure:#}").contains("fixture-sensitive-value"));
        assert_eq!(list(dir.path()).unwrap(), json!([]));
    }
    import(
        dir.path(),
        &json!({"mcp_servers":{"env":{"url":"${AF_MARKET_MCP_TEST_ABSENT_ENV_7B0FC1}"}}}),
    )
    .unwrap();
    assert!(
        resolve(dir.path(), "env")
            .unwrap_err()
            .to_string()
            .contains("AF_MARKET_MCP_TEST_ABSENT_ENV_7B0FC1")
    );
}

#[test]
fn concurrent_additions_do_not_overwrite_other_profiles() {
    let dir = tempfile::tempdir().unwrap();
    std::thread::scope(|scope| {
        for i in 0..8 {
            let path = dir.path();
            scope.spawn(move || {
                import(
                    path,
                    &json!({"name":format!("fixture-{i}"),"url":"https://example.org/mcp"}),
                )
                .unwrap()
            });
        }
    });
    assert_eq!(list(dir.path()).unwrap().as_array().unwrap().len(), 8);
}

#[test]
fn concurrent_replacements_never_resolve_a_different_revision_under_a_checked_name() {
    let dir = tempfile::tempdir().unwrap();
    let revisions = std::thread::scope(|scope| {
        (0..16)
            .map(|i| {
                let path = dir.path();
                scope.spawn(move || {
                    let url = format!("http://127.0.0.1:{}/mcp", 2000 + i);
                    let saved = import(path, &json!({"name":"行情","url":url})).unwrap();
                    let revision = saved[0]["revision"].as_str().unwrap().to_owned();
                    std::thread::yield_now();
                    if let Ok(selected) = resolve_checked(path, "行情", Some(&revision)) {
                        assert_eq!(selected["url"], url);
                    }
                    (revision, url)
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect::<Vec<_>>()
    });
    let current = list(dir.path()).unwrap();
    for (revision, url) in revisions {
        let selected = resolve_checked(dir.path(), "行情", Some(&revision));
        if current[0]["revision"] == revision {
            assert_eq!(selected.unwrap()["url"], url);
        } else {
            assert!(selected.unwrap_err().to_string().contains("已更新"));
        }
    }
}

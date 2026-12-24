//! #3123 の「端末の変更を誰が・どこから頼んだか」の記録のテスト（`remote.rs` の子）。
//!
//! daemon は本番と同じ組み立て（[`Daemon`]）で、頼む側も本番の口を使う: 管理の口は [`devices_revoke`] /
//! [`devices_set_role`] / [`admin_request`]（PID・ポート・トークンのファイルを砂場へ書いて、動いている daemon に
//! 見せる）。MCP の dispatch と GUI のボタンが経路を名乗ることは番犬
//! `tests/issue2533_remote_request_origin_watchdog.rs` が縛る。
//!
//! env を書き換えるので、各テストは `run_alone!` の子で走らせる

use super::transfer_encoding_tests::{
    forwarded, Daemon, ADMIN_ID, ADMIN_IP, ADMIN_TOKEN, HOST, OBSERVER_ID, OBSERVER_IP,
    STRANGER_ID, STRANGER_IP,
};
use super::*;
use tako_core::test_residue::ScratchDir;

/// 端末が変わったことを言う行（断った行 `role_change_denied` は含まない）
const CHANGE_EVENTS: [&str; 7] = [
    "pair_approved",
    "pair_denied",
    "upgrade_approved",
    "upgrade_denied",
    "role_changed",
    "role_change_allowed",
    "device_revoked",
];

/// daemon を立て、管理の口の呼び手が読む state（PID・ポート・トークン）を砂場へ書く。
/// 返す 2 つ目は GUI を探す置き場（空 = 本番の GUI へ繋がない）で、テストの間だけ持つ
fn start() -> (Daemon, ScratchDir) {
    tako_core::test_child::assert_alone("device_change_audit_tests::start");
    let no_gui = ScratchDir::new("device-change-3123-no-gui");
    std::env::set_var("TAKO_DISCOVERY_DIR", no_gui.as_os_str());
    std::env::set_var("TAKO_REMOTE_NO_NOTIFY", "1");
    std::env::remove_var(crate::remote_role::TRUSTED_ADMIN_NAMES_ENV);
    let d = Daemon::start();
    for (path, content) in [
        (pid_path(), std::process::id().to_string()),
        (port_path(), d.port.to_string()),
        (token_path(), ADMIN_TOKEN.to_string()),
    ] {
        std::fs::write(path, content).expect("state を書ける");
    }
    (d, no_gui)
}

/// 自分（テストの実行ファイル）を GUI の名前として宣言する = 昇格・承認が通る
fn act_as_gui() {
    tako_core::test_child::assert_alone("device_change_audit_tests::act_as_gui");
    let own = std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .expect("自分の実行ファイル名");
    std::env::set_var(crate::remote_role::TRUSTED_ADMIN_NAMES_ENV, own);
}

/// 端末（`ip` のノード）からの POST の状態コード
fn phone(d: &Daemon, ip: &str, path: &str, body: &Value) -> Option<u16> {
    let body = body.to_string();
    d.first_status(&format!(
        "POST {path} HTTP/1.1\r\nHost: localhost\r\n{}Content-Type: application/json\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        forwarded(ip),
        body.len()
    ))
}

fn rows_of(log: &str, event: &str) -> Vec<Value> {
    log.lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("JSONL"))
        .filter(|v| v["event"] == json!(event))
        .collect()
}

/// `event` の最後の行
fn last_row(d: &Daemon, event: &str) -> Value {
    rows_of(&d.audit_log(), event)
        .pop()
        .unwrap_or_else(|| panic!("{event} の行が無い:\n{}", d.audit_log()))
}

/// 端末が変わったことを言う行の数
fn change_rows(d: &Daemon) -> usize {
    let log = d.audit_log();
    CHANGE_EVENTS.iter().map(|e| rows_of(&log, e).len()).sum()
}

/// 管理の口の要求元の形（#2533 と同じ 4 つのキー・経路・自分の pid）を確かめる
fn assert_admin_requester(row: &Value, via: Value) {
    let who = row["requester"].as_object().expect("要求元が無い");
    let mut keys: Vec<&str> = who.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(keys, ["ancestry", "exe", "pid", "via"], "{row}");
    assert_eq!(who["via"], via, "{row}");
    // 接続元を OS から引ける OS では、頼んだのは自分（このテストのプロセス）
    #[cfg(any(target_os = "macos", windows))]
    {
        assert_eq!(who["pid"], json!(std::process::id()), "{row}");
        assert!(who["exe"].is_string(), "{row}");
        assert!(
            who["ancestry"].as_array().is_some_and(|a| !a.is_empty()),
            "{row}"
        );
    }
}

/// 受け入れ条件 1・5: スマホの API からの取り消しに、要求した端末の ID と経路が載る（自分自身の取り消しでも）。
/// 記録にトークン・ヘッダの値・IP アドレスは載らない
#[test]
fn issue3123_スマホからの取り消しに要求した端末と経路が残る() {
    if tako_core::run_alone!(issue3123_スマホからの取り消しに要求した端末と経路が残る)
    {
        return;
    }
    let (d, _no_gui) = start();
    let want = json!({ "via": "pwa", "device_id": ADMIN_ID });

    let revoke = |target: &str| {
        phone(
            &d,
            ADMIN_IP,
            "/api/devices/revoke",
            &json!({ "device_id": target }),
        )
    };
    assert_eq!(revoke(OBSERVER_ID), Some(200));
    let row = last_row(&d, "device_revoked");
    assert_eq!(
        row["device_id"],
        json!(OBSERVER_ID),
        "変えられた端末: {row}"
    );
    assert_eq!(row["requester"], want, "{row}");

    // 自分自身の取り消し（行を書く時点で登録は消えている）
    assert_eq!(revoke(ADMIN_ID), Some(200));
    let row = last_row(&d, "device_revoked");
    assert_eq!(row["device_id"], json!(ADMIN_ID), "{row}");
    assert_eq!(row["requester"], want, "{row}");
    assert!(d.device_ids().is_empty(), "2 台とも消えた");

    let log = d.audit_log();
    for secret in [ADMIN_TOKEN, ADMIN_IP, HOST, "127.0.0.1"] {
        assert!(!log.contains(secret), "`{secret}` が記録された:\n{log}");
    }
    assert!(d.panics().is_empty(), "{:?}", d.panics());
}

/// 受け入れ条件 2・5: 管理の口からの変更に、名乗った経路と頼んだプロセスが載る。スマホからの変更とは
/// 経路でも形（`device_id` の有無）でも見分けられ、管理の口からスマホの経路は名乗れない
#[test]
fn issue3123_管理の口からの変更に経路と頼んだプロセスが残る() {
    if tako_core::run_alone!(issue3123_管理の口からの変更に経路と頼んだプロセスが残る)
    {
        return;
    }
    let (d, _no_gui) = start();
    act_as_gui();

    // role の変更（弱める側 = CLI / MCP の口）
    with_origin(RequestOrigin::Cli, || {
        devices_set_role(ADMIN_ID, "interact")
    })
    .expect("CLI からの降格");
    for event in ["role_changed", "role_change_allowed"] {
        assert_admin_requester(&last_row(&d, event), json!("cli"));
    }
    with_origin(RequestOrigin::Dispatch, || {
        devices_set_role(ADMIN_ID, "observe")
    })
    .expect("MCP からの降格");
    let row = last_row(&d, "role_changed");
    assert_admin_requester(&row, json!("dispatch"));
    assert_eq!(
        (&row["from"], &row["to"]),
        (&json!("interact"), &json!("observe"))
    );

    // 画面のボタン（承認・昇格の拒否・権限の変更）
    let panel = |path: &str, body: Value| {
        with_origin(RequestOrigin::Panel, || {
            admin_request("POST", path, Some(&body))
        })
        .unwrap_or_else(|e| panic!("{path}: {e}"))
    };
    let ask = |role: &str| {
        phone(
            &d,
            STRANGER_IP,
            "/api/pair",
            &json!({ "name": "stranger", "role": role }),
        )
    };
    assert_eq!(ask("observe"), Some(200));
    panel(
        "/api/admin/pair/approve",
        json!({ "device_id": STRANGER_ID }),
    );
    assert_admin_requester(&last_row(&d, "pair_approved"), json!("panel"));
    assert_eq!(ask("manage"), Some(200));
    panel("/api/admin/pair/deny", json!({ "device_id": STRANGER_ID }));
    assert_admin_requester(&last_row(&d, "upgrade_denied"), json!("panel"));
    panel(
        "/api/admin/devices/role",
        json!({ "device_id": STRANGER_ID, "role": "manage" }),
    );
    assert_admin_requester(&last_row(&d, "role_changed"), json!("panel"));

    // 取り消し: CLI・名乗らない呼び手（`unspecified`）
    with_origin(RequestOrigin::Cli, || devices_revoke(OBSERVER_ID)).expect("CLI からの取り消し");
    assert_admin_requester(&last_row(&d, "device_revoked"), json!("cli"));
    devices_revoke(STRANGER_ID).expect("名乗らない取り消し");
    assert_admin_requester(&last_row(&d, "device_revoked"), json!(ORIGIN_UNSPECIFIED));

    // 管理トークンを持つ者がスマホの経路や知らない値を名乗っても写さない
    let body = json!({ "device_id": ADMIN_ID }).to_string();
    assert_eq!(
        d.first_status(&format!(
            "POST /api/admin/devices/revoke HTTP/1.1\r\nHost: localhost\r\n\
             X-Tako-Admin: {ADMIN_TOKEN}\r\nX-Tako-Requester-Via: pwa\r\n\
             Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )),
        Some(200)
    );
    assert_admin_requester(&last_row(&d, "device_revoked"), Value::Null);

    let log = d.audit_log();
    for secret in [ADMIN_TOKEN, STRANGER_IP, HOST, "127.0.0.1"] {
        assert!(!log.contains(secret), "`{secret}` が記録された:\n{log}");
    }
    assert!(d.panics().is_empty(), "{:?}", d.panics());
}

/// 受け入れ条件 7: 断った変更（権限が足りない・未登録・相手がいない・昇格の門）で、端末が変わったことを言う行を
/// 書かない。昇格を断った行には、頼んだ相手が載る
#[test]
fn issue3123_断った変更で変更の行を書かない() {
    if tako_core::run_alone!(issue3123_断った変更で変更の行を書かない) {
        return;
    }
    let (d, _no_gui) = start();
    let ids = d.device_ids();
    let before = change_rows(&d);

    let revoke = |ip: &str, body: Value| phone(&d, ip, "/api/devices/revoke", &body);
    assert_eq!(
        revoke(OBSERVER_IP, json!({ "device_id": ADMIN_ID })),
        Some(403)
    );
    assert_eq!(
        revoke(OBSERVER_IP, json!({ "device_id": OBSERVER_ID })),
        Some(403)
    );
    assert_eq!(
        revoke(STRANGER_IP, json!({ "device_id": ADMIN_ID })),
        Some(403)
    );
    assert_eq!(revoke(ADMIN_IP, json!({ "device_id": "nNOPE" })), Some(404));
    assert_eq!(revoke(ADMIN_IP, json!({})), Some(400));

    with_origin(RequestOrigin::Cli, || {
        assert!(devices_revoke("nNOPE").is_err());
        assert!(devices_set_role("nNOPE", "observe").is_err());
        // 上げる向きは daemon へ行く前に断る（#1452）
        assert!(devices_set_role(OBSERVER_ID, "admin").is_err());
    });
    assert!(rows_of(&d.audit_log(), "role_change_denied").is_empty());
    // 管理 API を直に叩いた昇格は daemon の門が断り、誰が頼んだかを残す。接続元を OS から引けない OS では
    // 門が開く（FR-6.21）ので、引ける OS でだけ確かめる
    #[cfg(any(target_os = "macos", windows))]
    {
        let raised = with_origin(RequestOrigin::Cli, || {
            admin_request(
                "POST",
                "/api/admin/devices/role",
                Some(&json!({ "device_id": OBSERVER_ID, "role": "admin" })),
            )
        });
        assert!(raised.is_err(), "{raised:?}");
        assert_admin_requester(&last_row(&d, "role_change_denied"), json!("cli"));
    }

    assert_eq!(
        change_rows(&d),
        before,
        "変更の行が増えた:\n{}",
        d.audit_log()
    );
    assert_eq!(d.device_ids(), ids);

    // 同じ role への変更は今までどおり通り、`from` と `to` が同じ行になる
    with_origin(RequestOrigin::Cli, || {
        devices_set_role(OBSERVER_ID, "observe")
    })
    .expect("同じ role");
    let row = last_row(&d, "role_changed");
    assert_eq!(row["from"], row["to"], "{row}");
    assert_admin_requester(&row, json!("cli"));
}

/// 受け入れ条件 2: daemon の停止中は頼まれたプロセスが自分でレジストリを変えるので、同じ形で自分を残す
#[test]
fn issue3123_daemonの停止中の変更にも同じ形で残る() {
    if tako_core::run_alone!(issue3123_daemonの停止中の変更にも同じ形で残る) {
        return;
    }
    let scratch = ScratchDir::new("device-change-3123");
    std::env::set_var("TAKO_REMOTE_STATE_DIR", scratch.as_os_str());
    let who = crate::tailscale::WhoisInfo {
        stable_id: OBSERVER_ID.to_string(),
        node_name: "observer.tail0000.ts.net".to_string(),
        hostname: "observer".to_string(),
        login: "user@example.com".to_string(),
    };
    let mut registry = DeviceRegistry::open(scratch.path()).expect("レジストリ");
    registry.request_pairing(&who, "observer", DeviceRole::Manage, "");
    registry
        .approve(OBSERVER_ID, None, &own_change_requester())
        .expect("承認");
    drop(registry);
    assert!(!daemon_running(), "前提: daemon は居ない");

    with_origin(RequestOrigin::Cli, || {
        devices_set_role(OBSERVER_ID, "observe")
    })
    .expect("降格");
    with_origin(RequestOrigin::Dispatch, || devices_revoke(OBSERVER_ID)).expect("取り消し");

    let log = std::fs::read_to_string(crate::remote_auth::audit_log_path(scratch.path()))
        .expect("audit.log");
    for (event, via) in [("role_changed", "cli"), ("device_revoked", "dispatch")] {
        let rows = rows_of(&log, event);
        assert_eq!(rows.len(), 1, "{event}:\n{log}");
        assert_admin_requester(&rows[0], json!(via));
        assert_eq!(rows[0]["pid"], json!(std::process::id()));
    }
}

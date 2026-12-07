//! **#3010 の番犬**: ソケット表（`net.inet.tcp.pcblist_n`）で接続元を引けなければ nettop へ落とし、
//! 落とした先でも所有者ゲートの材料（uid）をカーネルから取る形を固定する。
//!
//! ## なぜ止めるのか
//!
//! macOS 27 では `pcblist_n` が**呼び手自身のソケットしか返さない**（ad-hoc 署名の tako から引くと、
//! root の tailscaled も同じユーザーの App Store 版の拡張も表に載らない）。修正前は表で引けないと
//! そのまま `peer_unresolved` で、serve 経由の接続が**全部** 403 になった（報告 #3010）。
//! 修正は「表で引けなければ Apple 署名の `/usr/bin/nettop` で同じ 4 つ組の持ち主の pid を引き、
//! uid はその pid の実効 uid（`PROC_PIDT_SHORTBSDINFO`）にする」形。
//!
//! 1 行で戻せる形と、戻すと何が起きるか:
//!
//! 1. [`表で引けなければnettopへ落とす`] — 落とし先が消える = macOS 27 で全部 403 に戻る
//! 2. [`nettopは絶対パスで上限つきで起こす`] — 素の名前（PATH の偽物を起こす）・上限なし（daemon が固まる）
//! 3. [`nettopで引いた接続元にもカーネルのuidを添える`] — uid を `None` にすると所有者ゲートが素通り
//!    （別 OS ユーザーの偽 tailscaled が通る）
//! 4. [`修正前へ戻すゲートは1か所`] — A/B の env が散る
//! 5. [`注入の口は検証プロセスの門の内側`] — 本番の daemon で表を絞れてしまう
//! 6. [`app_store版の名前は完全一致で足す`] — 部分一致にすると名前のゲートが緩む
//! 7. [`nettopで通したことはstatusに出る`] — 落とし先で通ったことが CLI / MCP から読めなくなる
//!
//! 規則そのもの（何を通し何を弾くか・nettop の出力の読み方）は tako-core の
//! `procinfo::issue3010_tests` と `local_endpoint` の単体テストが実物と注入で持つ。

use std::path::{Path, PathBuf};

// 本番コードの範囲取りは 1 実装（#1420）
#[path = "common/production_range.rs"]
mod production_range;

const PROCINFO: &str = "crates/tako-core/src/platform/procinfo.rs";
const ENDPOINT: &str = "crates/tako-control/src/platform/local_endpoint.rs";
const REMOTE: &str = "crates/tako-control/src/remote.rs";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("リポジトリルート")
}

fn production(rel: &str) -> String {
    let path = repo_root().join(rel);
    let src = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("{} を読めない: {e}", path.display()));
    production_range::production(&src, rel)
}

/// 関数 1 本の本文（シグネチャ行から同インデントの `}` まで）。
/// 戻り値は `(シグネチャ行の行番号, コメントを落とした本文)`
fn fn_body(source: &str, rel: &str, signature: &str) -> (usize, String) {
    let start = source
        .find(signature)
        .unwrap_or_else(|| panic!("{rel} に `{signature}` が見つからない（改名したら番犬も直す）"));
    let head_line = source[..start].lines().count() + 1;
    let sig_line = signature.trim_start_matches('\n');
    let indent = " ".repeat(sig_line.len() - sig_line.trim_start().len());
    let close = format!("\n{indent}}}");
    let end = source[start..]
        .find(&close)
        .map(|i| start + i)
        .unwrap_or(source.len());
    let body = source[start..end]
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .collect::<Vec<_>>()
        .join("\n");
    (head_line, body)
}

/// macOS の口（`mod imp` の中の `loopback_tcp_peer`）。Windows / 他の unix の口と同じ名前なので、
/// `cfg(target_os = "macos")` の直後のものを取る
const MACOS_ENTRY: &str = "#[cfg(target_os = \"macos\")]\n    pub(super) fn loopback_tcp_peer(";

#[test]
fn 表で引けなければnettopへ落とす() {
    let src = production(PROCINFO);
    let (line, body) = fn_body(&src, PROCINFO, MACOS_ENTRY);
    for needle in [
        "resolve_loopback_peer(",
        "socket_list_peer(",
        "nettop_peer(",
        "issue3010_legacy()",
    ] {
        assert!(
            body.contains(needle),
            "{PROCINFO}:{line} macOS の `loopback_tcp_peer` が `{needle}` を通っていない（#3010）。\
             macOS 27 のソケット表は呼び手自身のソケットしか返さないので、表だけで引くと\
             serve 経由の接続が全部 `peer_unresolved` に戻る"
        );
    }
    let (line, body) = fn_body(&src, PROCINFO, "\nfn resolve_loopback_peer(");
    let list = body.find("socket_list()");
    let legacy = body.find("None if legacy => None");
    let top = body.find("nettop()");
    assert!(
        matches!((list, legacy, top), (Some(a), Some(b), Some(c)) if a < b && b < c),
        "{PROCINFO}:{line} `resolve_loopback_peer` の順が「ソケット表 → A/B → nettop」でない（#3010）。\
         表で引けたら nettop は起こさない・A/B は落とさない・それ以外は nettop へ落とす"
    );
    assert!(
        !body.contains("Trusted") && !body.contains("uid"),
        "{PROCINFO}:{line} `resolve_loopback_peer` が信頼や所有者を決めている（#3010）。\
         ここは引き方の順だけで、ゲートは `local_endpoint::verify_peer` が必ず通す"
    );
}

#[test]
fn nettopは絶対パスで上限つきで起こす() {
    let src = production(PROCINFO);
    assert!(
        src.contains("const NETTOP: &str = \"/usr/bin/nettop\";"),
        "{PROCINFO} の nettop が絶対パス `/usr/bin/nettop` でない（#3010）。\
         素の名前で起こすと PATH の先に置いた同名の偽物が持ち主を名乗れる（`/usr/bin` は SIP で守られている）"
    );
    let (line, body) = fn_body(&src, PROCINFO, "\n    pub(super) fn nettop_peer(");
    assert!(
        body.contains("crate::probe::output_with_timeout(")
            && body.contains("super::NETTOP")
            && body.contains("super::NETTOP_BUDGET"),
        "{PROCINFO}:{line} `nettop_peer` が上限つきの門番 `probe::output_with_timeout` で \
         `NETTOP` を起こしていない（#3010 / #1503）。上限が無いと daemon の要求の処理が固まる"
    );
    for raw in ["Command::new", ".output()", ".spawn()"] {
        assert!(
            !body.contains(raw),
            "{PROCINFO}:{line} `nettop_peer` が `{raw}` で子を直に起こしている（#3010 / #1503）"
        );
    }
}

#[test]
fn nettopで引いた接続元にもカーネルのuidを添える() {
    let src = production(PROCINFO);
    let (line, body) = fn_body(&src, PROCINFO, "\n    pub(super) fn nettop_peer(");
    assert!(
        body.contains("short_info(") && body.contains("uid: Some(uid)"),
        "{PROCINFO}:{line} `nettop_peer` が所有者ゲートの uid をカーネル（`short_info` = \
         `PROC_PIDT_SHORTBSDINFO`）から取っていない（#3010）"
    );
    assert!(
        !body.contains("uid: None"),
        "{PROCINFO}:{line} `nettop_peer` が uid を `None` で返している（#3010）。\
         `verify_peer` は `None` を「所有者を引く手段が無い OS」と読んで所有者ゲートを飛ばすので、\
         別 OS ユーザーの偽 tailscaled が通る"
    );
    assert!(
        body.contains("via: PeerLookup::Nettop"),
        "{PROCINFO}:{line} `nettop_peer` が引き元を名乗っていない（#3010。status の印が出ない）"
    );
}

#[test]
fn 修正前へ戻すゲートは1か所() {
    let root = repo_root();
    let mut hits = Vec::new();
    for crate_dir in ["tako-core", "tako-control", "tako-cli", "tako-app"] {
        let src_dir = root.join("crates").join(crate_dir).join("src");
        let mut stack = vec![src_dir];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                if path.extension().is_none_or(|e| e != "rs") {
                    continue;
                }
                let rel = path
                    .strip_prefix(&root)
                    .expect("リポジトリの中")
                    .to_string_lossy()
                    .replace('\\', "/");
                // 素のソースを見る（本番の範囲取りは 1 ファイルずつ下限を持つので、全ファイルの走査には
                // 使わない。テストは env 名を定数 `ISSUE3010_LEGACY_ENV` で引くのでリテラルは本番だけに出る）
                let src = std::fs::read_to_string(&path).unwrap_or_default();
                for (i, l) in src.lines().enumerate() {
                    if l.contains("\"TAKO_3010_LEGACY\"") {
                        hits.push(format!("{rel}:{}", i + 1));
                    }
                }
            }
        }
    }
    assert_eq!(
        hits.len(),
        1,
        "`TAKO_3010_LEGACY` の読み口が 1 つではない（#3010）: {hits:?}。\
         読むのは `procinfo::issue3010_legacy` だけにし、名前の判定もそこを読む"
    );
    let endpoint = production(ENDPOINT);
    let (line, body) = fn_body(&endpoint, ENDPOINT, "\npub fn looks_like_tailscale_daemon(");
    assert!(
        body.contains("procinfo::issue3010_legacy()"),
        "{ENDPOINT}:{line} App Store 版の名前の判定が A/B のゲートを読んでいない（#3010）"
    );
}

#[test]
fn 注入の口は検証プロセスの門の内側() {
    let src = production(PROCINFO);
    let (line, body) = fn_body(&src, PROCINFO, "\nfn scoped_socket_list_injected(");
    let gate = body.find("is_verification_process()");
    let read = body.find("std::env::var(");
    assert!(
        matches!((gate, read), (Some(g), Some(r)) if g < r),
        "{PROCINFO}:{line} ソケット表を絞る注入（`TAKO_3010_INJECT`）が検証プロセスの門より前で env を読む\
         （#3010）。本番の daemon で表を絞れると、正規の接続が nettop に頼る形を外から作れる"
    );
}

#[test]
fn app_store版の名前は完全一致で足す() {
    let src = production(ENDPOINT);
    assert!(
        src.contains("const KNOWN_DAEMON_NAMES: &[&str] = &[\"ipnextension\"];"),
        "{ENDPOINT} の `KNOWN_DAEMON_NAMES` が App Store 版の拡張（`ipnextension`）だけでない（#3010）。\
         足すなら実測の根拠と一緒に足す"
    );
    let (line, body) = fn_body(&src, ENDPOINT, "\nfn known_daemon_name(");
    assert!(
        body.contains("KNOWN_DAEMON_NAMES.contains(&stem)") && !body.contains("stem.contains("),
        "{ENDPOINT}:{line} App Store 版の名前を部分一致で数えている（#3010）。\
         `my-ipnextension` のような名前まで tailscale デーモンと数えないよう、完全一致で比べる"
    );
    let (line, body) = fn_body(&src, ENDPOINT, "\npub fn verify_peer(");
    assert!(
        body.contains("procinfo::loopback_tcp_peer"),
        "{ENDPOINT}:{line} `verify_peer` が本番の解決器 `procinfo::loopback_tcp_peer` を渡していない（#3010）"
    );
}

#[test]
fn nettopで通したことはstatusに出る() {
    let src = production(REMOTE);
    let (line, body) = fn_body(&src, REMOTE, "\nfn forwarded_identity(");
    assert!(
        body.contains("PeerLookup::Nettop") && body.contains("record_nettop_pid()"),
        "{REMOTE}:{line} `forwarded_identity` が nettop で通したことを記録していない（#3010）。\
         `tako remote status` / MCP `tako_remote_status` の `peer_verification.pid_from_nettop_at` が出ない"
    );
    assert!(
        src.contains("pub pid_from_nettop_at: Option<u64>,"),
        "{REMOTE} の `PeerGuardState` に `pid_from_nettop_at` が無い（#3010）"
    );
}

//! remote_auth — tako remote の二層認証（機器ペアリング）と監査 metadata（#283）
//!
//! 認証設計（計画 `.agent/plans/tako-remote-plan.md` §4 が正）:
//! - 層① Tailscale device identity: `tailscale serve` が付与する `X-Forwarded-For` の
//!   接続元 IP を `tailscale whois` で照合し、tailnet 上の実在ノードであることを検証する。
//!   ヘッダ無し（ローカル直結）や `peer not found`（偽装 IP）は拒否する
//!   （弾 0 実測: serve はクライアントの偽ヘッダを完全上書きする。
//!   `.agent/investigations/tailscale-serve-poc.md`）
//! - 層② tako 機器ペアリング: ノードの恒久 ID（`Node.StableID`）をデバイス識別子として
//!   レジストリ（`<state_dir>/devices.json`）と照合する。未登録デバイスは
//!   ペアリング要求（`POST /api/pair`）だけができ、Mac 画面の承認ダイアログで
//!   許可されるまで画面データを一切受け取れない
//!
//! role は 4 段階（強い順に包含）: Observe（画面閲覧のみ・既定）⊂ Interact（+ 入力）⊂
//! Manage（+ close / resize）⊂ Admin（+ 端末管理）。
//! **ペアリング承認と role 昇格は Mac 側 GUI 限定**（AI フルコントロール不変条件の例外。
//! 理由は `.agent/requirements.md` FR-6 節に明記）。承認 API はローカル管理トークン
//! （`<state_dir>/tako-remote.token`、0600）で保護され、tako-app の承認ダイアログだけが呼ぶ。
//!
//! 監査 metadata: 接続開始終了・ペアリング・入力 byte 数・revoke を
//! `<state_dir>/audit.log`（JSONL）へ記録する。**ペイン内容・入力テキストは記録しない**
//! （ログ規約 = AGENTS.md 絶対ルールの維持）。端末の変更の行には、変えられた端末に加えて頼んだ相手
//! （[`ChangeRequester`]）を載せる（#3123）。

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use tako_core::monotonic::{self, Stamp};

use crate::tailscale::{WhoisError, WhoisInfo};
use crate::RemoteRefusal;

/// interact session の idle timeout 既定値（最終入力からこの時間で session 終了）
const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// whois 照合結果のキャッシュ TTL（LocalAPI 呼び出しの頻度を抑える）
const WHOIS_CACHE_TTL: Duration = Duration::from_secs(60);
/// 監査ログのローテート閾値（persist.log と同じ方式: 超えたら .1 へ 1 世代退避）
const AUDIT_LOG_MAX_BYTES: u64 = 256 * 1024;
/// 拒否記録の保持期間（PWA が「拒否されました」を表示するためのメモリ内記録）
const DENIED_TTL: Duration = Duration::from_secs(10 * 60);

/// デバイスの role（権限は強い順に包含: Observe ⊂ Interact ⊂ Manage ⊂ Admin）
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DeviceRole {
    /// 画面閲覧のみ（既定）
    Observe,
    /// + テキスト入力・承認応答
    Interact,
    /// + close / resize
    Manage,
    /// + 端末管理（devices list / revoke）
    Admin,
}

impl DeviceRole {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Observe => "observe",
            Self::Interact => "interact",
            Self::Manage => "manage",
            Self::Admin => "admin",
        }
    }

    /// 文字列から解析する（不正値は None）
    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "observe" => Some(Self::Observe),
            "interact" => Some(Self::Interact),
            "manage" => Some(Self::Manage),
            "admin" => Some(Self::Admin),
            _ => None,
        }
    }
}

/// 登録済みデバイス（devices.json に永続化）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Device {
    /// Tailscale ノードの恒久 ID（`Node.StableID`）
    pub id: String,
    /// 表示名（ペアリング要求時に端末が申告。既定はノードのマシン名）
    pub name: String,
    /// ノード所有ユーザーのログイン名
    pub login: String,
    /// ノードの MagicDNS 名
    pub node_name: String,
    pub role: DeviceRole,
    /// 登録時刻（unix epoch 秒）
    pub created_at: u64,
    /// 最終アクセス時刻（unix epoch 秒。永続化はベストエフォート）
    #[serde(default)]
    pub last_seen: u64,
}

/// スマホの API（層②で端末を認可した口）から変えたときの経路の値（#3123）。
/// 管理の口の名乗り（`remote::RequestOrigin`）には無い値なので、管理の口からは名乗れない
const DEVICE_API_VIA: &str = "pwa";

/// 端末の変更（承認・拒否・role の変更・失効）を頼んだ相手（#3123）。audit.log の変更の行へ
/// `requester` として載る。形は daemon の停止の要求元（#2533 の `daemon_shutdown_requested`）と同じで、
/// 経路は `via` に置く。
///
/// 変更系の口（[`DeviceRegistry::revoke_typed`] ほか）が**必須の引数**で受け取るので、渡し忘れた呼び手は
/// コンパイルで落ちる。**載せるのは識別だけ**: ヘッダの値・トークン・接続元の IP は載せない（FR-6.8）
#[derive(Debug, Clone, PartialEq)]
pub struct ChangeRequester(Value);

impl ChangeRequester {
    /// スマホの API。`device` は入口（層②）で認可した端末で、残すのはその ID だけ
    /// （名前と login は、その端末自身の行から ID で引ける）
    pub(crate) fn device(device: &Device) -> Self {
        Self(json!({ "via": DEVICE_API_VIA, "device_id": device.id }))
    }

    /// 管理の口（GUI / CLI / MCP）。中身は `remote::requester_json` の 1 実装が組む
    pub(crate) fn admin(requester: Value) -> Self {
        Self(requester)
    }
}

/// ペアリング / role 昇格の保留リクエスト（メモリ内のみ。daemon 再起動で消える =
/// 端末が再要求する。安全側に倒す）
#[derive(Debug, Clone, Serialize)]
pub struct PendingRequest {
    /// リクエスト ID = デバイス ID（1 ノードにつき保留は常に 1 件。再要求は上書き）
    pub device_id: String,
    pub name: String,
    pub login: String,
    pub node_name: String,
    pub requested_role: DeviceRole,
    /// 新規ペアリングか、登録済みデバイスの role 変更要求か
    pub kind: RequestKind,
    pub requested_at: u64,
    /// 端末が書いた理由（#1452。整形は `remote_role::sanitize_reason`）。
    /// **監査ログには載せない**（FR-6.8: 監査に内容を残さない）。出すのは
    /// 承認ダイアログとユーザータスクの本文だけ
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RequestKind {
    Pair,
    Upgrade,
}

/// devices.json のトップレベル形式
#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct DevicesFile {
    #[serde(default)]
    devices: Vec<Device>,
}

fn now_epoch() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// デバイスレジストリ + 保留リクエスト + interact session + whois キャッシュ。
/// daemon が 1 個持ち、全リクエストハンドラから共有する
pub struct DeviceRegistry {
    /// devices.json のパス
    path: PathBuf,
    /// 監査ログのパス
    audit_path: PathBuf,
    devices: HashMap<String, Device>,
    pending: HashMap<String, PendingRequest>,
    /// 拒否したデバイス → 拒否時刻（PWA の「拒否されました」表示用。メモリ内のみ）
    denied: HashMap<String, Instant>,
    /// whois 照合キャッシュ（IP → 結果）
    whois_cache: HashMap<String, (Instant, WhoisInfo)>,
    /// interact session: デバイス ID → 最終入力時刻。
    /// 単調時計 + 壁時計の組で持つ（#3106: `Instant` だけだと Mac のスリープ中の時間が抜け、
    /// 前夜の入力の続きと判定されて「操作を開始しました」の通知と `session_start` が出なかった）
    interact_sessions: HashMap<String, Stamp>,
    /// idle timeout（TAKO_REMOTE_IDLE_TIMEOUT_SECS で差し替え可能・テスト用）
    idle_timeout: Duration,
    /// #3106 の A/B（開いた時点の門 = `monotonic::issue3106_legacy`。テストは [`Self::set_clock_legacy`] で腕を選ぶ）
    clock_legacy: bool,
}

impl DeviceRegistry {
    /// state ディレクトリ配下の devices.json を読み込んで開く。
    /// ファイル不在は空レジストリ。破損 JSON は読み捨てず起動エラーにする
    /// （黙って全デバイス失効させない）。
    ///
    /// 断りの文は日本語のまま（daemon の起動時の断り。#2365）。CLI / MCP（dispatch）は表示言語で返す
    /// [`Self::open_typed`] を通る
    pub fn open(state_dir: &std::path::Path) -> Result<Self, String> {
        Self::open_typed(state_dir).map_err(RemoteRefusal::into_ja)
    }

    /// [`Self::open`] の型の口
    pub fn open_typed(state_dir: &std::path::Path) -> Result<Self, RemoteRefusal> {
        let path = state_dir.join("devices.json");
        let audit_path = state_dir.join("audit.log");
        let devices = match std::fs::read_to_string(&path) {
            Ok(content) => {
                let file: DevicesFile =
                    serde_json::from_str(&content).map_err(|e| RemoteRefusal::DevicesParse {
                        path: path.display().to_string(),
                        reason: tako_core::load_issue::JsonReason::of(&e),
                    })?;
                file.devices
                    .into_iter()
                    .map(|d| (d.id.clone(), d))
                    .collect()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
            Err(e) => return Err(RemoteRefusal::DevicesRead(e.to_string())),
        };
        let idle_timeout = std::env::var("TAKO_REMOTE_IDLE_TIMEOUT_SECS")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .map(Duration::from_secs)
            .unwrap_or(DEFAULT_IDLE_TIMEOUT);
        Ok(Self {
            path,
            audit_path,
            devices,
            pending: HashMap::new(),
            denied: HashMap::new(),
            whois_cache: HashMap::new(),
            interact_sessions: HashMap::new(),
            idle_timeout,
            clock_legacy: monotonic::issue3106_legacy(),
        })
    }

    /// idle timeout を明示設定する（テスト用）
    pub fn set_idle_timeout(&mut self, timeout: Duration) {
        self.idle_timeout = timeout;
    }

    /// #3106 の A/B の腕を明示する（テスト用。`true` = 修正前 = 単調時計の差だけで測る）
    pub fn set_clock_legacy(&mut self, legacy: bool) {
        self.clock_legacy = legacy;
    }

    /// 最終入力 `last` から `now` までの経過（#3106: `max(単調時計の差, 壁時計の差)`。
    /// スリープをまたいでも縮まず、壁時計が後退しても単調時計の差を下回らない）
    fn idle_gap(&self, last: &Stamp, now: &Stamp) -> Duration {
        monotonic::gap(last, now, self.clock_legacy)
    }

    /// devices.json へ永続化する（0600・atomic rename。secrets ではないが
    /// identity 情報を含むため secret ファイルと同じ扱い）。断りは `RemoteRefusal`
    fn save_typed(&self) -> Result<(), RemoteRefusal> {
        let file = DevicesFile {
            devices: {
                let mut v: Vec<Device> = self.devices.values().cloned().collect();
                v.sort_by_key(|d| d.created_at);
                v
            },
        };
        let content = serde_json::to_string_pretty(&file)
            .map_err(|e| RemoteRefusal::DevicesBuild(e.to_string()))?;
        crate::remote::write_state_file(&self.path, &content)
            .map_err(|e| RemoteRefusal::DevicesWrite(e.to_string()))
    }

    /// 登録済みデバイスを返す（未登録は None）
    pub fn device(&self, device_id: &str) -> Option<&Device> {
        self.devices.get(device_id)
    }

    /// 登録済みデバイス一覧（作成順）
    pub fn devices(&self) -> Vec<Device> {
        let mut v: Vec<Device> = self.devices.values().cloned().collect();
        v.sort_by_key(|d| d.created_at);
        v
    }

    /// 保留リクエスト一覧（要求順）
    pub fn pending(&self) -> Vec<PendingRequest> {
        let mut v: Vec<PendingRequest> = self.pending.values().cloned().collect();
        v.sort_by_key(|p| p.requested_at);
        v
    }

    /// このデバイスが拒否直後か（PWA の状態表示用）
    pub fn recently_denied(&mut self, device_id: &str) -> bool {
        if let Some(at) = self.denied.get(device_id) {
            if at.elapsed() < DENIED_TTL {
                return true;
            }
            self.denied.remove(device_id);
        }
        false
    }

    /// ペアリング / 昇格リクエストを受け付ける。
    /// - 未登録デバイス: kind=Pair の保留を作る（既存の保留は上書き）
    /// - 登録済みデバイス: 現 role と異なる要求なら kind=Upgrade の保留を作る
    /// - 登録済みかつ同 role: 何もしない（already_registered を返す）
    pub fn request_pairing(
        &mut self,
        who: &WhoisInfo,
        name: &str,
        requested_role: DeviceRole,
        reason: &str,
    ) -> Value {
        let name = if name.trim().is_empty() {
            who.hostname.clone()
        } else {
            name.trim().chars().take(64).collect()
        };
        let kind = match self.devices.get(&who.stable_id) {
            Some(existing) if existing.role == requested_role => {
                return json!({
                    "status": "already_registered",
                    "role": existing.role.as_str(),
                });
            }
            // 現より弱い role の要求は「承認待ち」にしない。放っておくと
            // 承認ダイアログが**降格の伺い**を出すことになり、押し忘れた保留が
            // 端末ごとに 1 件しか持てない枠を塞ぐ（#1452）
            Some(existing) if requested_role < existing.role => {
                return json!({
                    "status": "already_registered",
                    "role": existing.role.as_str(),
                });
            }
            Some(_) => RequestKind::Upgrade,
            None => RequestKind::Pair,
        };
        self.denied.remove(&who.stable_id);
        let req = PendingRequest {
            device_id: who.stable_id.clone(),
            name: name.clone(),
            login: who.login.clone(),
            node_name: who.node_name.clone(),
            requested_role,
            kind,
            requested_at: now_epoch(),
            reason: crate::remote_role::sanitize_reason(reason),
        };
        self.pending.insert(who.stable_id.clone(), req);
        self.audit(
            match kind {
                RequestKind::Pair => "pair_requested",
                RequestKind::Upgrade => "upgrade_requested",
            },
            &who.stable_id,
            &name,
            json!({ "login": who.login, "requested_role": requested_role.as_str() }),
        );
        json!({ "status": "pending" })
    }

    /// 保留リクエストを承認する（Mac GUI 専用経路から呼ばれる）。
    /// role は承認時にダイアログで選び直せる（省略時は要求 role）
    pub fn approve(
        &mut self,
        device_id: &str,
        role: Option<DeviceRole>,
        requester: &ChangeRequester,
    ) -> Result<Device, String> {
        self.approve_typed(device_id, role, requester)
            .map_err(RemoteRefusal::into_ja)
    }

    /// [`Self::approve`] の型の口（daemon の admin API は daemon の表示言語で本文にする。#2365）
    pub fn approve_typed(
        &mut self,
        device_id: &str,
        role: Option<DeviceRole>,
        requester: &ChangeRequester,
    ) -> Result<Device, RemoteRefusal> {
        let req = self
            .pending
            .remove(device_id)
            .ok_or_else(|| RemoteRefusal::PairingRequestNotPending(device_id.to_string()))?;
        let role = role.unwrap_or(req.requested_role);
        let now = now_epoch();
        let device = match self.devices.get(device_id) {
            Some(existing) => Device {
                role,
                last_seen: now,
                ..existing.clone()
            },
            None => Device {
                id: req.device_id.clone(),
                name: req.name.clone(),
                login: req.login.clone(),
                node_name: req.node_name.clone(),
                role,
                created_at: now,
                last_seen: now,
            },
        };
        self.devices.insert(device_id.to_string(), device.clone());
        self.save_typed()?;
        self.audit_change(
            match req.kind {
                RequestKind::Pair => "pair_approved",
                RequestKind::Upgrade => "upgrade_approved",
            },
            device_id,
            &device.name,
            requester,
            json!({ "login": device.login, "role": role.as_str() }),
        );
        Ok(device)
    }

    /// 保留リクエストを拒否する（Mac GUI 専用経路から呼ばれる）
    pub fn deny(&mut self, device_id: &str, requester: &ChangeRequester) -> Result<(), String> {
        self.deny_typed(device_id, requester)
            .map_err(RemoteRefusal::into_ja)
    }

    /// [`Self::deny`] の型の口（daemon の admin API は daemon の表示言語で本文にする。#2365）
    pub fn deny_typed(
        &mut self,
        device_id: &str,
        requester: &ChangeRequester,
    ) -> Result<(), RemoteRefusal> {
        let req = self
            .pending
            .remove(device_id)
            .ok_or_else(|| RemoteRefusal::PairingRequestNotPending(device_id.to_string()))?;
        self.denied.insert(device_id.to_string(), Instant::now());
        self.audit_change(
            match req.kind {
                RequestKind::Pair => "pair_denied",
                RequestKind::Upgrade => "upgrade_denied",
            },
            device_id,
            &req.name,
            requester,
            json!({ "login": req.login, "requested_role": req.requested_role.as_str() }),
        );
        Ok(())
    }

    /// デバイスを失効させる。登録を削除し、interact session も破棄する。
    /// WS の即時切断は呼び出し側（daemon）が broadcaster 経由で行う
    pub fn revoke(
        &mut self,
        device_id: &str,
        requester: &ChangeRequester,
    ) -> Result<Device, String> {
        self.revoke_typed(device_id, requester)
            .map_err(RemoteRefusal::into_ja)
    }

    /// [`Self::revoke`] の型の口（daemon の admin API は断りの `kind` を本文へ載せる。#2365）
    pub fn revoke_typed(
        &mut self,
        device_id: &str,
        requester: &ChangeRequester,
    ) -> Result<Device, RemoteRefusal> {
        let device = self
            .devices
            .remove(device_id)
            .ok_or_else(|| RemoteRefusal::DeviceNotRegistered(device_id.to_string()))?;
        self.pending.remove(device_id);
        self.interact_sessions.remove(device_id);
        self.save_typed()?;
        self.audit_change(
            "device_revoked",
            device_id,
            &device.name,
            requester,
            json!({ "login": device.login }),
        );
        Ok(device)
    }

    /// 保留リクエストを 1 件引く（`/api/me` が「PC で承認待ち」を返すのに使う。#1452）
    pub fn pending_of(&self, device_id: &str) -> Option<&PendingRequest> {
        self.pending.get(device_id)
    }

    /// 保留を介さず role を直接置く（#1452: 設定画面の権限編集 / CLI・MCP の降格）。
    ///
    /// **上げてよいかの判断はここではしない**。方向と呼び出し元の判断は
    /// [`crate::remote_role::decide`] の 1 実装が持ち、ここは言われたとおりに置くだけ
    /// （判断を 2 か所に置くと片方だけ緩む）。
    ///
    /// 同じ端末の保留は落とす: 人が role を明示したのに承認ダイアログが残ると、
    /// 同じ端末について 2 つの伺いが同時に立つ。落とした保留は戻り値の 2 番目に返すので、
    /// 呼び出し側がユーザータスクを閉じられる
    pub fn set_role(
        &mut self,
        device_id: &str,
        role: DeviceRole,
        requester: &ChangeRequester,
    ) -> Result<(Device, Option<PendingRequest>), String> {
        self.set_role_typed(device_id, role, requester)
            .map_err(RemoteRefusal::into_ja)
    }

    /// [`Self::set_role`] の型の口（daemon の admin API は断りの `kind` を本文へ載せる。#2365）
    pub fn set_role_typed(
        &mut self,
        device_id: &str,
        role: DeviceRole,
        requester: &ChangeRequester,
    ) -> Result<(Device, Option<PendingRequest>), RemoteRefusal> {
        let device = self
            .devices
            .get_mut(device_id)
            .ok_or_else(|| RemoteRefusal::DeviceNotRegistered(device_id.to_string()))?;
        let before = device.role;
        device.role = role;
        device.last_seen = now_epoch();
        let device = device.clone();
        let resolved = self.pending.remove(device_id);
        self.denied.remove(device_id);
        self.save_typed()?;
        self.audit_change(
            "role_changed",
            device_id,
            &device.name,
            requester,
            json!({
                "login": device.login,
                "from": before.as_str(),
                "to": role.as_str(),
            }),
        );
        Ok((device, resolved))
    }

    /// アクセスを記録する（last_seen 更新。永続化は revoke / approve 時に乗る）
    pub fn touch(&mut self, device_id: &str) {
        if let Some(d) = self.devices.get_mut(device_id) {
            d.last_seen = now_epoch();
        }
    }

    /// whois キャッシュを引く（TTL 内のみ）
    pub fn cached_whois(&mut self, ip: &str) -> Option<WhoisInfo> {
        if let Some((at, info)) = self.whois_cache.get(ip) {
            if at.elapsed() < WHOIS_CACHE_TTL {
                return Some(info.clone());
            }
            self.whois_cache.remove(ip);
        }
        None
    }

    /// whois 照合結果をキャッシュへ入れる
    pub fn cache_whois(&mut self, ip: &str, info: WhoisInfo) {
        self.whois_cache
            .insert(ip.to_string(), (Instant::now(), info));
    }

    /// input 実行を記録する。idle timeout を超えた（または初回の）input なら
    /// 新しい interact session の開始として true を返す（呼び出し側が通知を出す）
    pub fn record_input(&mut self, device_id: &str) -> bool {
        self.record_input_at(device_id, Stamp::now())
    }

    /// [`Self::record_input`] の時刻を注入できる口（#3106。スリープ・時計の後退をテストで与える）。
    /// 経過は [`Self::idle_gap`]（スリープをまたいでも縮まない）。ちょうど idle timeout で新しい session
    pub fn record_input_at(&mut self, device_id: &str, now: Stamp) -> bool {
        let is_new = match self.interact_sessions.get(device_id) {
            Some(last) => self.idle_gap(last, &now) >= self.idle_timeout,
            None => true,
        };
        self.interact_sessions.insert(device_id.to_string(), now);
        if is_new {
            let name = self
                .devices
                .get(device_id)
                .map(|d| d.name.clone())
                .unwrap_or_default();
            self.audit("session_start", device_id, &name, json!({}));
        }
        is_new
    }

    /// idle timeout を超えた interact session を回収する。
    /// 終了した session のデバイス ID を返す（定期スイープから呼ぶ）
    pub fn sweep_idle_sessions(&mut self) -> Vec<String> {
        self.sweep_idle_sessions_at(Stamp::now())
    }

    /// [`Self::sweep_idle_sessions`] の時刻を注入できる口（#3106）。経過の測り方は [`Self::record_input_at`] と同じ
    pub fn sweep_idle_sessions_at(&mut self, now: Stamp) -> Vec<String> {
        let timeout = self.idle_timeout;
        let expired: Vec<String> = self
            .interact_sessions
            .iter()
            .filter(|(_, last)| self.idle_gap(last, &now) >= timeout)
            .map(|(id, _)| id.clone())
            .collect();
        for id in &expired {
            self.interact_sessions.remove(id);
            let name = self
                .devices
                .get(id)
                .map(|d| d.name.clone())
                .unwrap_or_default();
            self.audit("session_end", id, &name, json!({}));
        }
        expired
    }

    /// 端末の変更（と、断った変更）の行を追記する（#3123）。[`Self::audit`] の行に、頼んだ相手を
    /// `requester` として足すだけで、`extra` のキーは変えない
    pub(crate) fn audit_change(
        &self,
        event: &str,
        device_id: &str,
        device_name: &str,
        requester: &ChangeRequester,
        mut extra: Value,
    ) {
        if let Some(obj) = extra.as_object_mut() {
            obj.insert("requester".into(), requester.0.clone());
        }
        self.audit(event, device_id, device_name, extra);
    }

    /// 監査 metadata を JSONL で追記する。**内容（テキスト・画面）は記録しない**。
    /// AUDIT_LOG_MAX_BYTES を超えたら .1 へローテート（1 世代）
    pub fn audit(&self, event: &str, device_id: &str, device_name: &str, extra: Value) {
        let mut entry = json!({
            "device_id": device_id,
            "device_name": device_name,
        });
        if let (Some(obj), Some(ex)) = (entry.as_object_mut(), extra.as_object()) {
            for (k, v) in ex {
                obj.insert(k.clone(), v.clone());
            }
        }
        append_audit(&self.audit_path, event, entry);
    }
}

/// 端末に紐づかない監査行を追記する（#1049: serve 設定の増減の記録）。
///
/// `DeviceRegistry` を開けない文脈（`tako remote stop` を打った CLI・GUI）からも
/// 書けるように自由関数にしてある。**「誰が」を必ず載せる**のが目的:
/// serve を消した犯人が世代違いの tako なのかを後から追えるようにする
pub fn append_audit(path: &Path, event: &str, extra: Value) {
    let mut entry = json!({
        "ts": now_epoch(),
        "event": event,
        "pid": std::process::id(),
        "exe": std::env::current_exe().unwrap_or_default().display().to_string(),
    });
    if let (Some(obj), Some(ex)) = (entry.as_object_mut(), extra.as_object()) {
        for (k, v) in ex {
            obj.insert(k.clone(), v.clone());
        }
    }
    rotate_if_needed(path);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
    {
        // **1 行を 1 回の write で出す**（#1403）。`writeln!` は本文と改行を
        // 別々に書くので、O_APPEND でも**行が混ざる**。#1403 で HTTP の受信が
        // 4 ワーカーになり、ここへ同時に書く者（受信 / serve 自己検査 / セッション
        // スイープ / WS 中継）が増えたため、組んでから 1 回で書く形へ寄せた
        let line = format!("{entry}\n");
        let _ = f.write_all(line.as_bytes());
    }
}

/// state ディレクトリの audit.log のパス（`DeviceRegistry` と同じ場所）
pub fn audit_log_path(state_dir: &Path) -> std::path::PathBuf {
    state_dir.join("audit.log")
}

/// audit.log が閾値を超えていたら .1 へ退避する
fn rotate_if_needed(path: &std::path::Path) {
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.len() >= AUDIT_LOG_MAX_BYTES {
            let rotated = path.with_extension("log.1");
            let _ = std::fs::rename(path, rotated);
        }
    }
}

/// リクエストの識別結果（層①）
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Identity {
    /// serve 経由の tailnet ノード（whois 照合済み）
    Tailnet(WhoisInfo),
    /// ローカル直結（`X-Forwarded-For` 無し）。管理 API 以外はアクセス不可
    Local,
}

/// 層①の識別: `X-Forwarded-For` + `X-Forwarded-Host` ヘッダと whois 照合から
/// 接続元を特定する。
/// - ヘッダ無し → Local（serve を経由していない）
/// - XFF あり + XFH が期待ホスト名と一致 + whois 成功 → Tailnet
/// - XFF あり + XFH 不一致/欠落 → Err（XFF 偽装の可能性。拒否）
/// - XFF あり + peer not found → Err（偽装 or 不正経路。拒否）
/// - whois 実行失敗 → Err（安全側に拒否）
///
/// `expected_host`: daemon 起動時に `tailscale status --json` から取得した自ノードの
/// ts.net ホスト名（例: `mac.tail1234.ts.net`）。`tailscale serve` は
/// `X-Forwarded-Host` をこの値に設定する。ローカルプロセスが XFF を偽装する場合、
/// XFH も正しく設定する必要があり、攻撃の敷居を上げる（#287 P1-1）
pub fn identify(
    registry: &Mutex<DeviceRegistry>,
    ts_cli: &str,
    forwarded_for: Option<&str>,
    forwarded_host: Option<&str>,
    expected_host: &str,
) -> Result<Identity, RemoteRefusal> {
    let Some(xff) = forwarded_for else {
        return Ok(Identity::Local);
    };
    // X-Forwarded-For は「client, proxy1, proxy2」形式がありうる。先頭が接続元
    let ip = xff.split(',').next().unwrap_or("").trim().to_string();
    if ip.is_empty() {
        return Err(RemoteRefusal::ForwardedForEmpty);
    }
    // XFF がある場合、X-Forwarded-Host も serve が付与するはず。
    // 欠落または期待値と不一致なら偽装の可能性が高い
    match forwarded_host {
        None => return Err(RemoteRefusal::ForwardedHostMissing),
        Some(xfh) if !host_matches(xfh, expected_host) => {
            return Err(RemoteRefusal::ForwardedHostMismatch(xfh.to_string()));
        }
        _ => {}
    }
    if let Ok(mut reg) = registry.lock() {
        if let Some(info) = reg.cached_whois(&ip) {
            return Ok(Identity::Tailnet(info));
        }
    }
    match crate::tailscale::whois(ts_cli, &ip) {
        Ok(info) => {
            if let Ok(mut reg) = registry.lock() {
                reg.cache_whois(&ip, info.clone());
            }
            Ok(Identity::Tailnet(info))
        }
        Err(WhoisError::PeerNotFound) => Err(RemoteRefusal::PeerNotInTailnet(ip)),
        Err(WhoisError::Failed(e)) => Err(RemoteRefusal::WhoisFailed(e)),
    }
}

/// X-Forwarded-Host が期待するホスト名と一致するか判定する。
/// serve は `<hostname>.<tailnet>.ts.net` を設定する。大文字小文字は無視する
fn host_matches(xfh: &str, expected: &str) -> bool {
    xfh.eq_ignore_ascii_case(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn who(id: &str) -> WhoisInfo {
        WhoisInfo {
            stable_id: id.to_string(),
            node_name: format!("{id}.tail1234.ts.net"),
            hostname: format!("host-{id}"),
            login: "user@example.com".to_string(),
        }
    }

    /// テスト用の一時ディレクトリ（drop で削除。既存 config_io テストと同パターン）
    struct TempDir(PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "tako-remote-auth-test-{tag}-{}-{:?}",
                std::process::id(),
                std::thread::current().id()
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("テスト dir 作成");
            Self(dir)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// 要求元を見ないテストで渡す値
    fn by() -> ChangeRequester {
        ChangeRequester(json!({ "via": "test" }))
    }

    fn temp_registry(tag: &str) -> (TempDir, DeviceRegistry) {
        let dir = TempDir::new(tag);
        let reg = DeviceRegistry::open(dir.path()).expect("open");
        (dir, reg)
    }

    #[test]
    fn ペアリングの要求から承認までの流れ() {
        let (_dir, mut reg) = temp_registry("pair-flow");
        let w = who("nDEV1");
        let resp = reg.request_pairing(&w, "My iPhone", DeviceRole::Observe, "");
        assert_eq!(resp["status"], "pending");
        assert_eq!(reg.pending().len(), 1);
        assert!(reg.device("nDEV1").is_none(), "承認前は未登録のまま");

        let device = reg.approve("nDEV1", None, &by()).expect("承認");
        assert_eq!(device.role, DeviceRole::Observe);
        assert_eq!(device.name, "My iPhone");
        assert!(reg.pending().is_empty());
        assert!(reg.device("nDEV1").is_some());
    }

    #[test]
    fn 承認時にroleを差し替えられる() {
        let (_dir, mut reg) = temp_registry("approve-role");
        reg.request_pairing(&who("nDEV1"), "pad", DeviceRole::Admin, "");
        let device = reg
            .approve("nDEV1", Some(DeviceRole::Observe), &by())
            .expect("承認");
        assert_eq!(
            device.role,
            DeviceRole::Observe,
            "要求 Admin でも Observe で登録"
        );
    }

    #[test]
    fn 拒否は登録されずdenied記録が残る() {
        let (_dir, mut reg) = temp_registry("deny");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        reg.deny("nDEV1", &by()).expect("拒否");
        assert!(reg.device("nDEV1").is_none());
        assert!(reg.pending().is_empty());
        assert!(reg.recently_denied("nDEV1"));
    }

    #[test]
    fn 昇格要求はupgrade種別になり承認でroleが変わる() {
        let (_dir, mut reg) = temp_registry("upgrade");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        reg.approve("nDEV1", None, &by()).expect("承認");

        let resp = reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Interact, "");
        assert_eq!(resp["status"], "pending");
        assert_eq!(reg.pending()[0].kind, RequestKind::Upgrade);
        // 昇格の保留中も既存 role のまま
        assert_eq!(reg.device("nDEV1").unwrap().role, DeviceRole::Observe);

        reg.approve("nDEV1", None, &by()).expect("昇格承認");
        assert_eq!(reg.device("nDEV1").unwrap().role, DeviceRole::Interact);
    }

    #[test]
    fn 同一roleの再要求はalready_registered() {
        let (_dir, mut reg) = temp_registry("same-role");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        reg.approve("nDEV1", None, &by()).expect("承認");
        let resp = reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        assert_eq!(resp["status"], "already_registered");
        assert!(reg.pending().is_empty());
    }

    #[test]
    fn 現より弱いroleの要求は承認待ちにしない() {
        // #1452: PWA は今より強いものしか出さないが、古い端末・手打ちの要求で
        // 降格の伺いがダイアログに出ると、1 端末 1 件の保留の枠を無駄に塞ぐ
        let (_dir, mut reg) = temp_registry("weaker-role");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Manage, "");
        reg.approve("nDEV1", None, &by()).expect("承認");
        let resp = reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        assert_eq!(resp["status"], "already_registered");
        assert_eq!(resp["role"], "manage", "今持っている role を返す");
        assert!(reg.pending().is_empty(), "降格の保留は作らない");
    }

    #[test]
    fn 理由は保留に載り整形される() {
        let (_dir, mut reg) = temp_registry("reason");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        reg.approve("nDEV1", None, &by()).expect("承認");
        reg.request_pairing(
            &who("nDEV1"),
            "x",
            DeviceRole::Interact,
            "  ログを\n見たい  ",
        );
        assert_eq!(reg.pending()[0].reason, "ログを 見たい");
        assert_eq!(
            reg.pending_of("nDEV1").map(|p| p.requested_role),
            Some(DeviceRole::Interact),
            "pending_of が同じ 1 件を引ける（/api/me が使う）"
        );
    }

    #[test]
    fn set_roleは保留を畳んで監査へ残す() {
        let (dir, mut reg) = temp_registry("set-role");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        reg.approve("nDEV1", None, &by()).expect("承認");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Manage, "why");
        let (device, resolved) = reg
            .set_role("nDEV1", DeviceRole::Interact, &by())
            .expect("変更");
        assert_eq!(device.role, DeviceRole::Interact);
        assert_eq!(
            resolved.map(|p| p.requested_role),
            Some(DeviceRole::Manage),
            "畳んだ保留を返す（呼び出し側がタスクを閉じられる）"
        );
        assert!(reg.pending().is_empty());
        let audit = std::fs::read_to_string(dir.path().join("audit.log")).expect("監査");
        assert!(audit.contains("role_changed"));
        assert!(
            !audit.contains("why"),
            "理由の本文は監査へ載せない（FR-6.8）"
        );
        // 未登録は失敗する
        assert!(reg.set_role("nNOPE", DeviceRole::Observe, &by()).is_err());
    }

    #[test]
    fn revokeで登録が消えて永続化される() {
        let (dir, mut reg) = temp_registry("revoke");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Manage, "");
        reg.approve("nDEV1", None, &by()).expect("承認");
        reg.revoke("nDEV1", &by()).expect("revoke");
        assert!(reg.device("nDEV1").is_none());

        // 再オープンしても消えたまま（devices.json 反映確認）
        let reg2 = DeviceRegistry::open(dir.path()).expect("再オープン");
        assert!(reg2.device("nDEV1").is_none());
    }

    /// 監査ログの最後の行
    fn last_audit(dir: &TempDir) -> Value {
        let text = std::fs::read_to_string(dir.path().join("audit.log")).expect("監査");
        serde_json::from_str(text.lines().last().expect("1 行以上")).expect("JSONL")
    }

    /// 行のキー（並べて返す）
    fn keys(row: &Value) -> Vec<&str> {
        let mut keys: Vec<&str> = row
            .as_object()
            .expect("オブジェクト")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        keys
    }

    /// #3123: 端末の変更の行の形を固定する。#3123 より前からあるキー（全行共通の 4 つ・端末の 2 つ・
    /// 種類ごとのもの）はすべて残り、増えるのは `requester` だけ。値は渡した要求元そのもの
    #[test]
    fn issue3123_端末の変更の行は既存のキーを残して要求元だけを足す() {
        let (dir, mut reg) = temp_registry("change-shape");
        let requester = ChangeRequester::admin(
            json!({ "via": "panel", "pid": 1, "exe": null, "ancestry": [] }),
        );
        let mut seen = Vec::new();
        let mut check = |event: &str, own: &[&str]| {
            let row = last_audit(&dir);
            assert_eq!(row["event"], event);
            let mut want = vec![
                "ts",
                "event",
                "pid",
                "exe",
                "device_id",
                "device_name",
                "requester",
            ];
            want.extend(own);
            want.sort_unstable();
            assert_eq!(keys(&row), want, "{event} の行のキー: {row}");
            assert_eq!(row["device_id"], "nDEV1", "変えられた端末");
            assert_eq!(row["device_name"], "x");
            assert_eq!(row["requester"], requester.0, "{event}");
            seen.push(event.to_string());
        };

        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        reg.deny("nDEV1", &requester).expect("拒否");
        check("pair_denied", &["login", "requested_role"]);

        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Observe, "");
        reg.approve("nDEV1", None, &requester).expect("承認");
        check("pair_approved", &["login", "role"]);

        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Manage, "");
        reg.deny("nDEV1", &requester).expect("昇格の拒否");
        check("upgrade_denied", &["login", "requested_role"]);

        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Manage, "");
        reg.approve("nDEV1", None, &requester).expect("昇格の承認");
        check("upgrade_approved", &["login", "role"]);

        reg.set_role("nDEV1", DeviceRole::Observe, &requester)
            .expect("降格");
        check("role_changed", &["login", "from", "to"]);

        reg.revoke("nDEV1", &requester).expect("取り消し");
        check("device_revoked", &["login"]);
        assert_eq!(seen.len(), 6);

        // 相手がいない変更は断られ、行は増えない
        let before = std::fs::read_to_string(dir.path().join("audit.log")).expect("監査");
        assert!(reg.revoke("nDEV1", &requester).is_err());
        assert!(reg
            .set_role("nDEV1", DeviceRole::Observe, &requester)
            .is_err());
        assert!(reg.approve("nDEV1", None, &requester).is_err());
        assert!(reg.deny("nDEV1", &requester).is_err());
        let after = std::fs::read_to_string(dir.path().join("audit.log")).expect("監査");
        assert_eq!(before, after, "断った変更で行が増えた");
    }

    /// #3123: スマホの API の要求元は経路と端末の ID だけ（名前・login・ノード名は載せない）
    #[test]
    fn issue3123_スマホの要求元は経路と端末のidだけ() {
        let (_dir, mut reg) = temp_registry("change-device");
        reg.request_pairing(&who("nDEV1"), "x", DeviceRole::Admin, "");
        let device = reg.approve("nDEV1", None, &by()).expect("承認");
        assert_eq!(
            ChangeRequester::device(&device).0,
            json!({ "via": "pwa", "device_id": "nDEV1" })
        );
    }

    #[test]
    fn 永続化と再読み込みでデバイスが保持される() {
        let (dir, mut reg) = temp_registry("persist");
        reg.request_pairing(&who("nDEV1"), "iPhone", DeviceRole::Interact, "");
        reg.approve("nDEV1", None, &by()).expect("承認");

        let reg2 = DeviceRegistry::open(dir.path()).expect("再オープン");
        let d = reg2.device("nDEV1").expect("永続化されている");
        assert_eq!(d.name, "iPhone");
        assert_eq!(d.role, DeviceRole::Interact);
    }

    #[test]
    fn 破損したdevicesjsonはエラーになる() {
        let dir = TempDir::new("corrupt");
        std::fs::write(dir.path().join("devices.json"), "{ broken").expect("write");
        assert!(DeviceRegistry::open(dir.path()).is_err());
    }

    #[test]
    fn interact_sessionはidle_timeoutで期限切れになる() {
        let dir = TempDir::new("session-idle");
        let mut reg = DeviceRegistry::open(dir.path()).expect("open");
        reg.set_idle_timeout(Duration::from_secs(0));

        assert!(reg.record_input("nDEV1"), "初回は session 開始");
        // timeout=0 なので即期限切れ → 次も新 session
        assert!(reg.record_input("nDEV1"), "idle 経過後は再び session 開始");
        let expired = reg.sweep_idle_sessions();
        assert_eq!(expired, vec!["nDEV1".to_string()]);
        assert!(reg.sweep_idle_sessions().is_empty(), "二重回収しない");
    }

    #[test]
    fn interact_sessionは連続入力では開始扱いにならない() {
        let (_dir, mut reg) = temp_registry("session-cont");
        assert!(reg.record_input("nDEV1"));
        assert!(
            !reg.record_input("nDEV1"),
            "timeout 内の連続入力は同一 session"
        );
    }

    // --- #3106: 操作セッションの区切りはスリープをまたいで測る ---
    // 時刻はすべて注入（本物のスリープ・OS の時刻の変更はしない）。`Instant` は起点から足すだけで組む（#1627）

    const MINUTE: Duration = Duration::from_secs(60);
    const EIGHT_HOURS: Duration = Duration::from_secs(8 * 60 * 60);

    /// 起点から単調時計を `mono`・壁時計を `wall` だけ進めた時刻
    fn after(base: Stamp, mono: Duration, wall: Duration) -> Stamp {
        Stamp::at(base.mono() + mono, base.wall() + wall)
    }

    /// 監査ログ（JSONL）のその event の行数
    fn audit_count(dir: &TempDir, event: &str) -> usize {
        std::fs::read_to_string(dir.path().join("audit.log"))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| serde_json::from_str::<Value>(l).ok())
            .filter(|v| v["event"] == event)
            .count()
    }

    /// 既定の idle timeout（15 分）のレジストリを A/B の腕を決めて開く
    fn session_registry(tag: &str, legacy: bool) -> (TempDir, DeviceRegistry) {
        let (dir, mut reg) = temp_registry(tag);
        reg.set_idle_timeout(DEFAULT_IDLE_TIMEOUT);
        reg.set_clock_legacy(legacy);
        (dir, reg)
    }

    /// 前夜に入力 → 蓋を閉じて 8 時間 → 朝に入力（起きていた時間は 1 分）。
    /// 修正後は新しい session（通知 + `session_start`）、修正前は前夜の続き
    #[test]
    fn issue3106_スリープをまたいだ入力は新しいsessionになる() {
        for (legacy, want_new) in [(false, true), (true, false)] {
            let (dir, mut reg) = session_registry(&format!("3106-sleep-{legacy}"), legacy);
            let night = Stamp::now();
            assert!(reg.record_input_at("nDEV1", night), "前夜の初回は開始");
            let morning = after(night, MINUTE, EIGHT_HOURS);
            assert_eq!(
                reg.record_input_at("nDEV1", morning),
                want_new,
                "legacy={legacy}: 起きていた時間 1 分・壁時計 8 時間の後の入力"
            );
            let starts = if want_new { 2 } else { 1 };
            assert_eq!(
                audit_count(&dir, "session_start"),
                starts,
                "legacy={legacy}"
            );
        }
    }

    /// 定期スイープも同じ測り方: 寝ていた 8 時間の後の見回りで session_end を記録して回収する
    #[test]
    fn issue3106_スリープをまたいだ見回りはsessionを回収する() {
        for (legacy, want_swept) in [(false, true), (true, false)] {
            let (dir, mut reg) = session_registry(&format!("3106-sweep-{legacy}"), legacy);
            let night = Stamp::now();
            assert!(reg.record_input_at("nDEV1", night));
            let morning = after(night, MINUTE, EIGHT_HOURS);
            let swept = reg.sweep_idle_sessions_at(morning);
            let want: Vec<String> = if want_swept {
                vec!["nDEV1".to_string()]
            } else {
                Vec::new()
            };
            assert_eq!(swept, want, "legacy={legacy}");
            assert_eq!(
                audit_count(&dir, "session_end"),
                usize::from(want_swept),
                "legacy={legacy}"
            );
            // 回収した後の入力は新しい session（修正前は前夜の続きのまま）
            assert_eq!(
                reg.record_input_at("nDEV1", after(morning, MINUTE, MINUTE)),
                want_swept,
                "legacy={legacy}"
            );
        }
    }

    /// 境界: ちょうど 15 分は新しい session、1 秒手前は続き（単調時計だけ進めても壁時計だけ進めても同じ）
    #[test]
    fn issue3106_ちょうど15分で区切り1秒手前は続き() {
        let just = DEFAULT_IDLE_TIMEOUT;
        let short = DEFAULT_IDLE_TIMEOUT - Duration::from_secs(1);
        let cases = [
            ("両方の時計", just, just, true),
            ("単調時計だけ", just, Duration::ZERO, true),
            ("壁時計だけ", Duration::ZERO, just, true),
            ("両方 1 秒手前", short, short, false),
            ("壁時計だけ 1 秒手前", Duration::ZERO, short, false),
        ];
        for (what, mono, wall, want_new) in cases {
            let (_dir, mut reg) = session_registry("3106-boundary", false);
            let first = Stamp::now();
            assert!(reg.record_input_at("nDEV1", first));
            assert_eq!(
                reg.record_input_at("nDEV1", after(first, mono, wall)),
                want_new,
                "{what}"
            );
            let (_dir, mut reg) = session_registry("3106-boundary-sweep", false);
            assert!(reg.record_input_at("nDEV1", first));
            assert_eq!(
                reg.sweep_idle_sessions_at(after(first, mono, wall)).len(),
                usize::from(want_new),
                "見回り: {what}"
            );
        }
    }

    /// 壁時計が後退しても（NTP の巻き戻し・手で戻す）session は短く切れない = 単調時計の差で測る
    #[test]
    fn issue3106_壁時計が後退してもsessionは短く切れない() {
        let (dir, mut reg) = session_registry("3106-wall-back", false);
        let first = Stamp::now();
        assert!(reg.record_input_at("nDEV1", first));
        let back = first
            .wall()
            .checked_sub(EIGHT_HOURS)
            .expect("壁時計は 8 時間戻せる");
        // 単調時計は 5 分（idle timeout の内側）・壁時計は 8 時間戻った = 差は負
        let next = Stamp::at(first.mono() + 5 * MINUTE, back);
        assert!(!reg.record_input_at("nDEV1", next), "後退で区切らない");
        assert!(
            reg.sweep_idle_sessions_at(next).is_empty(),
            "後退で回収しない"
        );
        // 後退した壁時計のまま単調時計が 15 分進めば区切る（後退が窓を延ばし続けない）
        let later = Stamp::at(next.mono() + DEFAULT_IDLE_TIMEOUT, back);
        assert!(reg.record_input_at("nDEV1", later), "単調時計の差で区切る");
        assert_eq!(audit_count(&dir, "session_start"), 2);
    }

    #[test]
    fn roleのparseとas_strが往復する() {
        for role in [
            DeviceRole::Observe,
            DeviceRole::Interact,
            DeviceRole::Manage,
            DeviceRole::Admin,
        ] {
            assert_eq!(DeviceRole::parse(role.as_str()), Some(role));
        }
        assert_eq!(DeviceRole::parse("root"), None);
        assert!(DeviceRole::Observe < DeviceRole::Interact);
        assert!(DeviceRole::Interact < DeviceRole::Manage);
        assert!(DeviceRole::Manage < DeviceRole::Admin);
    }

    #[test]
    fn 監査ログはjsonlで追記されローテートする() {
        let (dir, reg) = temp_registry("audit");
        reg.audit("conn_open", "nDEV1", "iPhone", json!({ "route": "/ws" }));
        reg.audit("input", "nDEV1", "iPhone", json!({ "bytes": 12 }));
        let content = std::fs::read_to_string(dir.path().join("audit.log")).expect("read");
        let lines: Vec<&str> = content.lines().collect();
        assert_eq!(lines.len(), 2);
        let first: Value = serde_json::from_str(lines[0]).expect("JSONL");
        assert_eq!(first["event"], "conn_open");
        assert_eq!(first["device_id"], "nDEV1");
        assert_eq!(first["route"], "/ws");
        let second: Value = serde_json::from_str(lines[1]).expect("JSONL");
        assert_eq!(second["bytes"], 12);

        // ローテート: 閾値超えの状態で書き込むと .1 へ退避される
        let big = "x".repeat(AUDIT_LOG_MAX_BYTES as usize + 1);
        std::fs::write(dir.path().join("audit.log"), &big).expect("write");
        reg.audit("conn_close", "nDEV1", "iPhone", json!({}));
        let rotated = dir.path().join("audit.log.1");
        assert!(rotated.exists(), "ローテート先が存在する");
        let fresh = std::fs::read_to_string(dir.path().join("audit.log")).expect("read");
        assert_eq!(fresh.lines().count(), 1, "新ログは 1 行から始まる");
    }

    // --- P1-1: XFF 偽装対策のテスト (#287) ---

    #[test]
    fn xffなしはlocal() {
        let (_dir, reg) = temp_registry("id-local");
        let reg = Mutex::new(reg);
        let result = identify(&reg, "tailscale", None, None, "mac.tail1234.ts.net");
        assert_eq!(result.unwrap(), Identity::Local);
    }

    #[test]
    fn xffありxfh欠落は拒否() {
        let (_dir, reg) = temp_registry("id-no-xfh");
        let reg = Mutex::new(reg);
        let result = identify(
            &reg,
            "tailscale",
            Some("100.1.2.3"),
            None,
            "mac.tail1234.ts.net",
        );
        assert!(result.is_err(), "XFH 欠落は偽装として拒否されるべき");
        assert_eq!(result.unwrap_err(), RemoteRefusal::ForwardedHostMissing);
    }

    #[test]
    fn xffありxfh不一致は拒否() {
        let (_dir, reg) = temp_registry("id-xfh-mismatch");
        let reg = Mutex::new(reg);
        let result = identify(
            &reg,
            "tailscale",
            Some("100.1.2.3"),
            Some("attacker.evil.ts.net"),
            "mac.tail1234.ts.net",
        );
        assert!(result.is_err(), "XFH 不一致は偽装として拒否されるべき");
        assert!(matches!(
            result.unwrap_err(),
            RemoteRefusal::ForwardedHostMismatch(_)
        ));
    }

    #[test]
    fn xffが空文字は拒否() {
        let (_dir, reg) = temp_registry("id-xff-empty");
        let reg = Mutex::new(reg);
        let result = identify(
            &reg,
            "tailscale",
            Some(""),
            Some("mac.tail1234.ts.net"),
            "mac.tail1234.ts.net",
        );
        assert!(result.is_err());
    }

    #[test]
    fn host_matchesは大文字小文字を無視する() {
        assert!(host_matches("Mac.Tail1234.ts.net", "mac.tail1234.ts.net"));
        assert!(!host_matches("other.ts.net", "mac.tail1234.ts.net"));
    }
}

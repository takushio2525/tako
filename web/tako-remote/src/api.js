const TIMEOUT_MS = 10000;

// このタブの WS の印（#3047）。daemon は「同じ端末・同じペイン・同じ印」の WS が来たら、
// つなぎ直しとして前の購読を外す（届かなくなった古い接続が残り続けない）。
// 読み込みごとに作り直して保存しない = 同じ端末の別のタブは別の印なので互いを外さない
const WS_CLIENT_KEY = (() => {
  const bytes = new Uint8Array(8);
  crypto.getRandomValues(bytes);
  return Array.from(bytes, b => b.toString(16).padStart(2, '0')).join('');
})();

// PWA は daemon 自身（Tailscale Serve 経由の固定 ts.net URL）から配信されるため、
// API は常に同一 origin。認証は機器ペアリング二層認証がサーバー側で行う（#283）:
// - 層①: tailscale serve が付与する identity ヘッダ（クライアント側の作業なし）
// - 層②: Mac 画面で承認された端末か（未登録なら /api/me が registered=false を返す）
// 旧方式の bearer token・localStorage 保存は全廃した。
export function createClient() {
  const base = window.location.origin;

  async function request(method, path, body) {
    const headers = {};
    if (body !== undefined) {
      headers['Content-Type'] = 'application/json';
    }
    const resp = await fetch(`${base}${path}`, {
      method,
      headers,
      body: body !== undefined ? JSON.stringify(body) : undefined,
      signal: AbortSignal.timeout(TIMEOUT_MS),
    });
    if (!resp.ok) {
      const err = await resp.json().catch(() => ({}));
      const e = new Error(err.error || `HTTP ${resp.status}`);
      e.status = resp.status;
      // 応答の中身（#2050: 鍵らしき文字の 409 は伏せ字の `paste_guard` を持つ）
      e.body = err;
      throw e;
    }
    return resp.json();
  }

  return {
    health() {
      return fetch(`${base}/api/health`, {
        signal: AbortSignal.timeout(5000),
      }).then(r => {
        if (!r.ok) throw new Error(`HTTP ${r.status}`);
        return r.json();
      });
    },
    // この端末の登録状態（registered / pending / denied / role）
    me() {
      return request('GET', '/api/me');
    },
    // ペアリング / 権限の更新を要求する（Mac 画面に承認ダイアログが出る）。
    // #1452 の「権限の更新をリクエスト」も**この 1 本**を使う（新しい API を足さない）
    pair(name, role = 'observe', reason = '') {
      return request('POST', '/api/pair', { name, role, reason });
    },
    panes() {
      return request('GET', '/api/v2/panes');
    },
    screen(id, lines, ansi = false) {
      const params = [];
      if (lines) params.push(`lines=${lines}`);
      if (ansi) params.push('ansi=1');
      const qs = params.length ? `?${params.join('&')}` : '';
      return request('GET', `/api/panes/${encodeURIComponent(id)}/screen${qs}`);
    },
    scrollback(id, lines = 1000) {
      return request('GET', `/api/panes/${encodeURIComponent(id)}/scrollback?lines=${lines}`);
    },
    // #2050: 鍵らしき文字で 409 が返ったら確認して `confirmSecret` で送り直す（components/paste-guard.jsx）
    input(id, text, newline = true, opts = {}) {
      const body = { text, newline };
      if (opts.confirmSecret) body.confirm_secret = true;
      return request('POST', `/api/panes/${encodeURIComponent(id)}/input`, body);
    },
    sendKeys(id, keys) {
      return request('POST', `/api/panes/${encodeURIComponent(id)}/input`, { keys });
    },
    // permission ダイアログへの応答（#425）。choice は 1 始まりの選択肢番号。
    // サーバー側でダイアログ実在を再検証してから番号キー + Enter を送る
    respond(id, choice) {
      return request('POST', `/api/panes/${encodeURIComponent(id)}/respond`, { choice: String(choice) });
    },
    close(id) {
      return request('POST', `/api/panes/${encodeURIComponent(id)}/close`);
    },
    agents() {
      return request('GET', '/api/agents');
    },
    // #1078: master を立てられるプロファイルの一覧（Observe で引ける）。
    // 中身は `tako orchestrator profiles list` と同じ 1 実装が作る
    masterProfiles() {
      return request('GET', '/api/master/profiles');
    },
    // #1078: 新しいタブを作る（Manage role 必須）。cwd 未指定なら PC 側の既定
    createTab(cwd) {
      return request('POST', '/api/tabs', cwd ? { cwd } : {});
    },
    // #1078: そのタブで master を起動する（Manage role 必須）。
    // 組み立て（プロファイル検証 / system prompt / 起動コマンド）は daemon 側が正
    launchMaster(tabId, profile) {
      return request('POST', `/api/tabs/${encodeURIComponent(tabId)}/master`, { profile });
    },
    messages(sessionId, tail = 30) {
      return request('GET', `/api/sessions/${encodeURIComponent(sessionId)}/messages?tail=${tail}`);
    },
    // --- SSH の切り替え / 新規接続（#1080。role は manage）---
    // ~/.ssh/config の Host 一覧。押せる先が無い端末には配らない（manage 必須）
    sshHosts() {
      return request('GET', '/api/ssh-hosts');
    },
    // このペインをそのまま SSH にする（#1006 の target=pane。pane ID は変わらない）。
    // target を渡せばそのペインを分割元にして新しいペイン / タブへも開ける
    sshPane(id, host, opts = {}) {
      return request('POST', `/api/panes/${encodeURIComponent(id)}/ssh`, { host, ...opts });
    },
    // ペインを指定しない接続（既定 = いま開いているタブへ新ペイン = #1006 の既定）
    sshOpen(host, opts = {}) {
      return request('POST', '/api/ssh', { host, ...opts });
    },
    // --- ユーザー向けタスク（#1450 B3。経路は `remote_tasks::TASK_ROUTES` が正）---
    // 一覧は詳細まで丸ごと返る（`show` を撃たない = 往復を増やさない）。
    // 既定は未完了のみ・`open_count` がバッジの正本
    tasks(opts = {}) {
      const params = [];
      if (opts.status) params.push(`status=${encodeURIComponent(opts.status)}`);
      if (opts.kind) params.push(`kind=${encodeURIComponent(opts.kind)}`);
      if (opts.all) params.push('all=1');
      const qs = params.length ? `?${params.join('&')}` : '';
      return request('GET', `/api/tasks${qs}`);
    },
    // 返答（decision + comment）。起票した master の入力欄へ daemon が配送する
    respondTask(id, decision, comment = '') {
      return request('POST', `/api/tasks/${encodeURIComponent(id)}/respond`, { decision, comment });
    },
    doneTask(id) {
      return request('POST', `/api/tasks/${encodeURIComponent(id)}/done`);
    },
    dismissTask(id) {
      return request('POST', `/api/tasks/${encodeURIComponent(id)}/dismiss`);
    },
    // --- コマンド提案カード（#1724。経路は `remote_cards::CARD_ROUTES` が正）---
    // そのペインに PC で出ているカード（論理文字列 + 実行記録）。observe で読める
    commandCards(paneId) {
      return request('GET', `/api/cards?pane=${encodeURIComponent(paneId)}`);
    },
    // カードの 1 件を PC で実行する（interact 以上）。**送るのは番号だけ**で、
    // 走る文字列は AI が PC に置いたもの（本文をスマホから渡す口は無い）
    runCommandCard(cardId, index) {
      return request('POST', `/api/cards/${encodeURIComponent(cardId)}/run`, { index });
    },
    // --- PC の負荷と順番待ち（#1999。経路は `remote_resources::RESOURCE_ROUTES` が正）---
    // 機の状態・実行中・待ち（`tako queue --json` の machine / queue の節と同じ答え）。observe で読める
    resources() {
      return request('GET', '/api/resources');
    },
    // 受付番号の処理の段（`tako queue priority <id> <段>`。manage 以上）
    setJobPriority(id, priority) {
      return request('POST', `/api/resources/jobs/${encodeURIComponent(id)}/priority`, { priority });
    },
    // ペインから出る処理の段の既定（`tako queue priority --pane N <段>`。manage 以上）
    setPanePriority(pane, priority) {
      return request('POST', `/api/resources/panes/${encodeURIComponent(pane)}/priority`, { priority });
    },
    // 取り消し（`tako queue cancel <id>`。manage 以上）。走っている処理は wrapper が止める
    cancelJob(id) {
      return request('POST', `/api/resources/jobs/${encodeURIComponent(id)}/cancel`);
    },
    // リサイズ要求は存在しない: リモート表示は PC 側のペインサイズに一切影響しない（#63）
    wsUrl(paneId) {
      const proto = base.startsWith('https') ? 'wss' : 'ws';
      const hostPart = base.replace(/^https?:\/\//, '');
      return `${proto}://${hostPart}/ws?pane=${encodeURIComponent(paneId)}&client=${WS_CLIENT_KEY}`;
    },
    // ファイルアップロード（#285: POST /api/upload。Interact role 必須）
    async upload(paneId, file) {
      const form = new FormData();
      form.append('file', file);
      form.append('pane', paneId);
      const resp = await fetch(`${base}/api/upload`, {
        method: 'POST',
        body: form,
        signal: AbortSignal.timeout(60000),
      });
      if (!resp.ok) {
        const err = await resp.json().catch(() => ({}));
        const e = new Error(err.error || `HTTP ${resp.status}`);
        e.status = resp.status;
        throw e;
      }
      return resp.json();
    },
    // WS の認証もサーバー側の identity + ペアリング照合（サブプロトコルに secret を載せない）
    wsProtocols() {
      return ['tako-remote'];
    },
    base() {
      return base;
    },
  };
}

/**
 * 指数バックオフ付きリトライ。接続復旧を待つ用途。
 * callback が成功するまで最大 maxRetries 回リトライし、成功した結果を返す。
 * 全リトライ失敗時は最後のエラーを throw する。
 */
export async function withRetry(callback, { maxRetries = 5, baseDelay = 1000 } = {}) {
  let lastError;
  for (let i = 0; i <= maxRetries; i++) {
    try {
      return await callback();
    } catch (e) {
      lastError = e;
      if (i < maxRetries) {
        const delay = baseDelay * Math.pow(2, i) + Math.random() * 500;
        await new Promise(r => setTimeout(r, delay));
      }
    }
  }
  throw lastError;
}

// Issue #3075: チャット ↔ ターミナルを切り替えても、ターミナルの表示（履歴・画面）が消えない。
//
// ターミナルの DOM は term を見ている間しか無い（chat の間は外れる）。WS（`/ws`）は表示に
// 関係なく届くので、修正前は DOM が無い間の update を捨て、保留 init も 1 回目の term で
// 使い切っていた = 2 回目の term が空になった。chat の間の保留 init の履歴も上限なしに積み、
// 初めて term を開いたときに全行を DOM へ積んだ。
//
// ここでは API を page.route でモックし、WS を `page.routeWebSocket` で偽物にして
// （サーバーへは繋がない）テストの側から init / update を送り、画面の DOM を読む。
import { test, expect } from '@playwright/test';
import { TAKO_VERSION } from './support.js';

const BASE = `http://localhost:${process.env.TAKO_PWA_PORT || 5174}`;
const CLAUDE_PANE = 1;
const SHELL_PANE = 9;
// terminal.jsx の MAX_HISTORY_DOM と同じ値（履歴の DOM の上限）
const MAX_HISTORY_DOM = 6000;

const FAKE_ME = {
  registered: true,
  device_id: 'test-iphone',
  name: 'iPhone',
  role: 'interact',
  login: 'user@example.com',
  host: 'test-mac',
  version: TAKO_VERSION,
  app_connected: true,
};

const FAKE_PANES = {
  panes: [
    {
      id: CLAUDE_PANE, title: 'fix-auth', role: 'orchestrator-worker-claude',
      agent_type: 'claude', cwd: '/dev/project', state: 'idle',
      surface: 'foreground', position: '1/2', tab_id: 1, tab_title: 'work',
      cols: 80, rows: 24, focused: true, session_id: 'abc-def-123', tmux_target: 'tako-a:0.0',
    },
    {
      id: SHELL_PANE, title: 'shell', role: '', agent_type: 'plain',
      cwd: '/tmp/work', state: 'idle', surface: 'foreground',
      position: '2/2', tab_id: 1, tab_title: 'work', cols: 80, rows: 24,
      focused: false, tmux_target: 'tako-s9:0.0',
    },
  ],
  api_version: 2,
};

const FAKE_MESSAGES = {
  session_id: 'abc-def-123',
  messages: [
    { role: 'user', text: 'テストを直して', timestamp: '2026-12-07T10:00:00Z' },
    { role: 'assistant', text: '直しました。', timestamp: '2026-12-07T10:01:00Z' },
  ],
};

function json(route, body) {
  return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(body) });
}

async function setupMocks(page) {
  // Playwright は後から足した route を先に当てるので、包括の口を最初に足す
  await page.route('**/api/**', route => json(route, {}));
  await page.route('**/api/me', route => json(route, FAKE_ME));
  await page.route('**/api/v2/panes', route => json(route, FAKE_PANES));
  await page.route('**/api/sessions/*/messages*', route => json(route, FAKE_MESSAGES));
  await page.route('**/api/agents', route => json(route, { agents: [] }));
  await page.route('**/api/health', route => json(route, { status: 'ok', version: TAKO_VERSION }));
  await page.route('**/manifest.json', route => json(route, { name: 'tako remote' }));
  await page.route('**/sw.js', route =>
    route.fulfill({ status: 200, contentType: 'application/javascript', body: '' })
  );
}

/**
 * 偽の WS。PWA が開いた `/ws` をペインごとに順に溜める（サーバーへは繋がない）。
 * テストは `send(pane, msg)` でそのペインの最新の WS へ 1 通送る
 */
async function fakeWs(page) {
  const sockets = new Map();
  await page.routeWebSocket('**/ws?*', ws => {
    const pane = new URL(ws.url()).searchParams.get('pane');
    if (!sockets.has(pane)) sockets.set(pane, []);
    sockets.get(pane).push(ws);
  });
  const count = pane => (sockets.get(String(pane)) || []).length;
  return {
    count,
    /** そのペインの WS が n 本目まで開くのを待つ */
    async waitOpen(pane, n = 1) {
      await expect.poll(() => count(pane), { timeout: 15000 }).toBeGreaterThanOrEqual(n);
    },
    send(pane, msg) {
      const list = sockets.get(String(pane));
      list[list.length - 1].send(JSON.stringify(msg));
    },
    close(pane) {
      const list = sockets.get(String(pane));
      list[list.length - 1].close();
    },
  };
}

const termBtn = page => page.locator('.view-toggle-btn', { hasText: 'term' });
const chatBtn = page => page.locator('.view-toggle-btn', { hasText: 'chat' });

async function openTerm(page) {
  await termBtn(page).click();
  await page.waitForSelector('.reader-screen', { state: 'attached', timeout: 10000 });
}

async function openChat(page) {
  await chatBtn(page).click();
  await page.waitForSelector('.chat-scroll', { timeout: 10000 });
  // chat の間はターミナルの DOM が外れている（この Issue の前提）
  await expect(page.locator('.reader-screen')).toHaveCount(0);
}

/** 履歴の行（`.reader-history` の子）の文字列を上から順に */
function historyLines(page) {
  return page.locator('.reader-history > .tl').allTextContents();
}

function screenText(page) {
  return page.locator('.reader-screen').textContent();
}

test.describe('#3075 チャット ↔ ターミナルの切り替えで端末の表示を失わない', () => {
  test('term → chat → term の 2 回目の term に init の画面と履歴が出る', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['h1', 'h2'], screen: ['S1'], cursor: { x: 0, y: 0 } });

    // 1 回目（#426 / #428 の保留 init の経路）
    await openTerm(page);
    await expect.poll(() => screenText(page)).toContain('S1');
    expect(await historyLines(page)).toEqual(['h1', 'h2']);

    await openChat(page);

    // 2 回目: 修正前はここが空（保留 init は 1 回目で使い切り、DOM を作り直しても何も当てない）
    await openTerm(page);
    await expect.poll(() => screenText(page), { timeout: 3000 }).toContain('S1');
    expect(await historyLines(page)).toEqual(['h1', 'h2']);
    await expect(page.locator('.reader-loading')).toHaveCount(0);
  });

  test('chat を表示している間に届いた update も次の term に出る', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['h1'], screen: ['S1'], cursor: { x: 0, y: 0 } });

    await openTerm(page);
    await expect.poll(() => screenText(page)).toContain('S1');
    await openChat(page);

    // chat の間に 2 通: 押し出しつきと、画面だけの update
    ws.send(CLAUDE_PANE, { type: 'update', pushed: ['h2', 'h3'], screen: ['S2'], cursor: { x: 0, y: 0 } });
    ws.send(CLAUDE_PANE, { type: 'update', pushed: [], screen: ['S3'], cursor: { x: 0, y: 0 } });
    // 届いたのを確かめる手段が DOM に無いので、2 通が処理される時間を置く
    await page.waitForTimeout(300);

    await openTerm(page);
    await expect.poll(() => screenText(page), { timeout: 3000 }).toContain('S3');
    expect(await historyLines(page)).toEqual(['h1', 'h2', 'h3']);
  });

  test('term を一度も開かずに 7000 行を受けても、初めての term の履歴は上限以下', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['h0'], screen: ['S1'], cursor: { x: 0, y: 0 } });
    // 先頭の行で前景を赤にして戻さない = 以降の行はすべて赤（行を跨ぐ SGR）。
    // 上限で前を切っても、残った先頭の行の色が切った行から持ち越されることを見る
    const pushed = Array.from({ length: 7000 }, (_, i) => (i === 0 ? '\x1b[31mL0' : `L${i}`));
    ws.send(CLAUDE_PANE, { type: 'update', pushed, screen: ['S2'], cursor: { x: 0, y: 0 } });
    await page.waitForTimeout(500);

    await openTerm(page);
    await expect.poll(() => screenText(page), { timeout: 5000 }).toContain('S2');
    const count = await page.locator('.reader-history > .tl').count();
    expect(count, `履歴の DOM が ${count} 行 = 上限 ${MAX_HISTORY_DOM} を超えて積んだ`).toBeLessThanOrEqual(MAX_HISTORY_DOM);
    // 残すのは新しい側（h0 + 7000 行のうち後ろの 6000 行 = L1000〜L6999）
    const first = page.locator('.reader-history > .tl').first();
    await expect(first).toHaveText('L1000');
    await expect(page.locator('.reader-history > .tl').last()).toHaveText('L6999');
    // 切った L0 の赤が残った先頭の行へ持ち越されている
    const color = await first.locator('span').first().evaluate(el => el.style.color);
    expect(color).toBe('var(--tc1)');
  });

  test('1 回目の term（chat の間の init と update）が出る（#426 / #428 の退行なし）', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['h1'], screen: ['S1'], cursor: { x: 0, y: 0 } });
    ws.send(CLAUDE_PANE, { type: 'update', pushed: ['h2'], screen: ['S2'], cursor: { x: 1, y: 0 } });
    await page.waitForTimeout(300);

    await openTerm(page);
    await expect.poll(() => screenText(page)).toContain('S2');
    expect(await historyLines(page)).toEqual(['h1', 'h2']);
    // カーソルは x=1 の位置（S2 の 2 文字目）
    await expect(page.locator('.reader-screen .cur')).toHaveText('2');
    await expect(page.locator('.reader-loading')).toHaveCount(0);
  });

  test('ふつうのシェルのペインは init と update をそのまま描く（退行なし）', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${SHELL_PANE}`);
    // チャットの無いペインは term だけ（切り替えのボタンが無い）
    await page.waitForSelector('.reader-screen', { state: 'attached', timeout: 10000 });
    await expect(page.locator('.view-toggle')).toHaveCount(0);
    await ws.waitOpen(SHELL_PANE);
    // init の前はスピナー
    await expect(page.locator('.reader-loading')).toHaveCount(1);
    ws.send(SHELL_PANE, { type: 'init', history: ['$ ls', 'a.txt'], screen: ['$ '], cursor: { x: 2, y: 0 } });
    await expect.poll(() => screenText(page)).toContain('$');
    await expect(page.locator('.reader-loading')).toHaveCount(0);
    expect(await historyLines(page)).toEqual(['$ ls', 'a.txt']);

    ws.send(SHELL_PANE, { type: 'update', pushed: ['$ pwd', '/tmp/work'], screen: ['$ echo'], cursor: { x: 6, y: 0 } });
    await expect.poll(() => screenText(page)).toContain('echo');
    expect(await historyLines(page)).toEqual(['$ ls', 'a.txt', '$ pwd', '/tmp/work']);
    // 描いている間の update は最下段へ追う
    const atBottom = await page.locator('.reader').evaluate(el => el.scrollHeight - el.scrollTop - el.clientHeight < 60);
    expect(atBottom).toBe(true);
  });

  test('描いている間の update: 追っていれば上限で切り、遡って読んでいれば切らずに latest を出す', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${SHELL_PANE}`);
    await page.waitForSelector('.reader-screen', { state: 'attached', timeout: 10000 });
    await ws.waitOpen(SHELL_PANE);
    const history = Array.from({ length: MAX_HISTORY_DOM - 10 }, (_, i) => `i${i}`);
    ws.send(SHELL_PANE, { type: 'init', history, screen: ['$ '], cursor: { x: 2, y: 0 } });
    await expect(page.locator('.reader-history > .tl')).toHaveCount(MAX_HISTORY_DOM - 10);

    // 最下段を追っている: 上限を超えたぶんを前から切る
    ws.send(SHELL_PANE, { type: 'update', pushed: Array.from({ length: 20 }, (_, i) => `u${i}`), screen: ['$ a'], cursor: { x: 3, y: 0 } });
    await expect(page.locator('.reader-history > .tl')).toHaveCount(MAX_HISTORY_DOM);
    await expect(page.locator('.reader-history > .tl').first()).toHaveText('i10');
    await expect(page.locator('.reader-history > .tl').last()).toHaveText('u19');

    // 遡って読んでいる: 読んでいる位置がずれないよう DOM は切らず、latest のボタンを出す
    await page.locator('.reader').evaluate(el => { el.scrollTop = 0; el.dispatchEvent(new Event('scroll')); });
    ws.send(SHELL_PANE, { type: 'update', pushed: ['v0', 'v1'], screen: ['$ b'], cursor: { x: 3, y: 0 } });
    await expect(page.locator('.jump-latest')).toHaveCount(1);
    await expect(page.locator('.reader-history > .tl')).toHaveCount(MAX_HISTORY_DOM + 2);
    expect(await page.locator('.reader').evaluate(el => el.scrollTop)).toBe(0);
  });

  test('init が来る前に term を開き、後から来た init を描き、切り替えても残る', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);

    await openTerm(page);
    await expect(page.locator('.reader-loading')).toHaveCount(1);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['h1'], screen: ['S1'], cursor: { x: 0, y: 0 } });
    await expect.poll(() => screenText(page)).toContain('S1');
    await expect(page.locator('.reader-loading')).toHaveCount(0);

    await openChat(page);
    await openTerm(page);
    await expect.poll(() => screenText(page), { timeout: 3000 }).toContain('S1');
    expect(await historyLines(page)).toEqual(['h1']);
  });

  test('term ↔ chat を素早く 4 回切り替え、その間の update をすべて残す', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['h0'], screen: ['S0'], cursor: { x: 0, y: 0 } });

    for (let i = 1; i <= 4; i++) {
      await termBtn(page).click();
      ws.send(CLAUDE_PANE, { type: 'update', pushed: [`t${i}`], screen: [`T${i}`], cursor: { x: 0, y: 0 } });
      await chatBtn(page).click();
      ws.send(CLAUDE_PANE, { type: 'update', pushed: [`c${i}`], screen: [`C${i}`], cursor: { x: 0, y: 0 } });
    }
    await page.waitForTimeout(300);
    await openTerm(page);
    await expect.poll(() => screenText(page), { timeout: 3000 }).toContain('C4');
    expect(await historyLines(page)).toEqual(['h0', 't1', 'c1', 't2', 'c2', 't3', 'c3', 't4', 'c4']);
  });

  test('chat の間につなぎ直した WS の init は前の表示を置き換える', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['old1'], screen: ['OLD'], cursor: { x: 0, y: 0 } });
    await openTerm(page);
    await expect.poll(() => screenText(page)).toContain('OLD');
    await openChat(page);

    // daemon が閉じた → PWA は 3 秒でつなぎ直す → 新しい購読の init
    ws.close(CLAUDE_PANE);
    await ws.waitOpen(CLAUDE_PANE, 2);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['new1', 'new2'], screen: ['NEW'], cursor: { x: 0, y: 0 } });
    await page.waitForTimeout(300);

    await openTerm(page);
    await expect.poll(() => screenText(page), { timeout: 3000 }).toContain('NEW');
    expect(await historyLines(page)).toEqual(['new1', 'new2']);
  });

  test('別のペインへ移ると前のペインの表示を持ち込まない', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
    await page.waitForSelector('.chat-scroll', { timeout: 10000 });
    await ws.waitOpen(CLAUDE_PANE);
    ws.send(CLAUDE_PANE, { type: 'init', history: ['claude-h'], screen: ['CLAUDE'], cursor: { x: 0, y: 0 } });
    await openTerm(page);
    await expect.poll(() => screenText(page)).toContain('CLAUDE');

    await page.evaluate(id => { window.location.hash = `#/panes/${id}`; }, SHELL_PANE);
    // PWA はペインが変わった時点と、新しいペインの情報が届いた時点の 2 回 WS を張る。
    // 情報が届いた（見出しが変わった）後に、最後に張った WS へ送る
    await expect(page.locator('.pane-header-title')).toContainText('shell');
    await ws.waitOpen(SHELL_PANE);
    await page.waitForTimeout(300);
    // 新しいペインの init の前は前のペインの行を出さない
    await expect.poll(() => historyLines(page)).toEqual([]);
    ws.send(SHELL_PANE, { type: 'init', history: ['shell-h'], screen: ['SHELL'], cursor: { x: 0, y: 0 } });
    await expect.poll(() => screenText(page)).toContain('SHELL');
    expect(await historyLines(page)).toEqual(['shell-h']);
    // 前のペインの WS が後から送っても混ざらない（PWA は前の WS の受け口を外して閉じている。
    // 閉じた WS への送りは Playwright が断ることがあるので、断られても続ける）
    try {
      ws.send(CLAUDE_PANE, { type: 'update', pushed: ['stray'], screen: ['STRAY'], cursor: { x: 0, y: 0 } });
    } catch {}
    await page.waitForTimeout(300);
    expect(await historyLines(page)).toEqual(['shell-h']);
    expect(await screenText(page)).not.toContain('STRAY');
  });
});

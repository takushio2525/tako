// Issue #3121: ターミナル画面が、ペインの閉鎖・端末の削除を読まずにつなぎ直しを続ける。
//
// 修正前は WS（`/ws`）が閉じるたびに理由を見ずに 3 秒後につなぎ直し（回数の上限・間隔の伸びなし）、
// ペイン一覧（`/api/v2/panes`）の失敗は `catch {}` で捨てていた。PC でペインを閉じても、
// この端末を削除しても、「Disconnected — reconnecting...」の帯のまま 3 秒ごとに `/ws` を撃ち続けた。
//
// ここでは API を page.route でモックし、WS を `page.routeWebSocket` で偽物にする（サーバーへは
// 繋がない）。WS の upgrade の 404 / 403 はブラウザから読めない（閉じるだけ）ので、偽の WS は
// テストの側から閉じる。
import { test, expect } from '@playwright/test';
import { TAKO_VERSION, evidencePath } from './support.js';

const BASE = `http://localhost:${process.env.TAKO_PWA_PORT || 5174}`;
const SHELL_PANE = 9;
const PREVIEW_PANE = 12;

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

// 削除された端末の /api/me（daemon は未登録として答える）
const FAKE_ME_UNPAIRED = {
  registered: false,
  host: 'test-mac',
  version: TAKO_VERSION,
};

const SHELL = {
  id: SHELL_PANE, title: 'shell', role: '', agent_type: 'plain',
  cwd: '/tmp/work', state: 'idle', surface: 'foreground',
  position: '1/2', tab_id: 1, tab_title: 'work', cols: 80, rows: 24,
  focused: true, tmux_target: 'tako-s9:0.0',
};
const OTHER = {
  id: 10, title: 'other', role: '', agent_type: 'plain',
  cwd: '/tmp/work', state: 'idle', surface: 'foreground',
  position: '2/2', tab_id: 1, tab_title: 'work', cols: 80, rows: 24,
  focused: false, tmux_target: 'tako-s10:0.0',
};
// 端末の無いペイン（プレビュー等。tmux_target が空）
const PREVIEW = {
  id: PREVIEW_PANE, title: 'README.md', role: '', agent_type: 'plain',
  cwd: '/tmp/work', state: 'idle', surface: 'foreground',
  position: '1/1', tab_id: 2, tab_title: 'docs', cols: 80, rows: 24,
  focused: false, tmux_target: '',
};

/** app 経由の一覧（daemon が GUI と繋がっている = ID は GUI の数値） */
const appList = panes => ({ panes, api_version: 2, app_connected: true });
// GUI が居ない一覧（daemon が tmux を直に読んだ = ID は tmux のターゲット文字列）
const APP_ABSENT_LIST = {
  panes: [{ ...SHELL, id: 'tako-s9:0.0', title: 'tako-s9 (zsh)', surface: 'background' }],
  api_version: 2,
  app_connected: false,
};

function json(route, body, status = 200) {
  return route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
}

/**
 * API のモック。`state.panes` = 一覧の答え（`403` なら 403）、`state.me` = /api/me の答え。
 * テストの途中で書き換えると次の問い合わせから効く
 */
async function setupMocks(page, state) {
  // Playwright は後から足した route を先に当てるので、包括の口を最初に足す
  await page.route('**/api/**', route => json(route, {}));
  await page.route('**/api/me', route => json(route, state.me));
  await page.route('**/api/v2/panes', route => {
    state.panesCalls = (state.panesCalls || 0) + 1;
    if (state.panes === 403) {
      return json(route, { error: 'この端末は登録されていません' }, 403);
    }
    return json(route, state.panes);
  });
  await page.route('**/api/health', route => json(route, { status: 'ok', version: TAKO_VERSION }));
  await page.route('**/manifest.json', route => json(route, { name: 'tako remote' }));
  await page.route('**/sw.js', route =>
    route.fulfill({ status: 200, contentType: 'application/javascript', body: '' })
  );
}

/**
 * 偽の WS。PWA が開いた `/ws` をペインごとに開いた時刻と一緒に溜める。
 * `refuse` が true の間は開いた直後に閉じる（upgrade の 404 / 403 の代わり）
 */
async function fakeWs(page) {
  const sockets = new Map();
  const ctl = { refuse: false };
  await page.routeWebSocket('**/ws?*', ws => {
    const pane = new URL(ws.url()).searchParams.get('pane');
    if (!sockets.has(pane)) sockets.set(pane, []);
    const entry = { ws, openedAt: Date.now(), closed: false };
    ws.onClose(() => { entry.closed = true; });
    sockets.get(pane).push(entry);
    if (ctl.refuse) {
      entry.closed = true;
      ws.close();
    }
  });
  const list = pane => sockets.get(String(pane)) || [];
  return {
    ctl,
    count: pane => list(pane).length,
    opens: pane => list(pane).map(e => e.openedAt),
    /** そのペインの WS が n 本目まで開くのを待つ */
    async waitOpen(pane, n = 1, timeout = 15000) {
      await expect.poll(() => list(pane).length, { timeout }).toBeGreaterThanOrEqual(n);
    },
    send(pane, msg) {
      const l = list(pane);
      l[l.length - 1].ws.send(JSON.stringify(msg));
    },
    /** 最新の WS をサーバーの側から閉じ、閉じた時刻を返す */
    close(pane) {
      const l = list(pane);
      const e = l[l.length - 1];
      e.closed = true;
      e.ws.close();
      return Date.now();
    },
    /** まだ開いている WS の本数 */
    openNow: pane => list(pane).filter(e => !e.closed).length,
  };
}

const INIT = { type: 'init', history: ['h1'], screen: ['$ '], cursor: { x: 2, y: 0 } };

async function openShell(page, state, ws) {
  await page.goto(`${BASE}/#/panes/${SHELL_PANE}`);
  await ws.waitOpen(SHELL_PANE);
  ws.send(SHELL_PANE, INIT);
  await expect.poll(() => page.locator('.reader-screen').textContent()).toContain('$');
}

test.describe('#3121 ペインの閉鎖・端末の削除を読み、つなぎ直しを止める', () => {
  test('一覧からペインが消えたら「閉じられました」を出し、以後 /ws を撃たない', async ({ page }) => {
    test.setTimeout(60000);
    const state = { me: FAKE_ME, panes: appList([SHELL, OTHER]) };
    await setupMocks(page, state);
    const ws = await fakeWs(page);
    await openShell(page, state, ws);

    // PC でペインを閉じた: 一覧から消え、daemon は購読を切り、つなぎ直しは 404 で閉じる
    state.panes = appList([OTHER]);
    ws.ctl.refuse = true;
    const before = ws.count(SHELL_PANE);
    ws.close(SHELL_PANE);
    await page.waitForTimeout(12000);
    const retried = ws.count(SHELL_PANE) - before;
    console.log(`[3121] 閉じた後 12 秒の /ws のつなぎ直し: ${retried} 回`);

    await expect(page.getByTestId('pane-gone')).toBeVisible();
    await expect(page.getByTestId('pane-gone')).toContainText('このペインは閉じられました');
    await expect(page.locator('.reconnect-bar')).toHaveCount(0);
    // 以後 /ws を撃たない
    const atGone = ws.count(SHELL_PANE);
    await page.waitForTimeout(7000);
    expect(ws.count(SHELL_PANE)).toBe(atGone);
    expect(ws.openNow(SHELL_PANE)).toBe(0);
    await page.screenshot({ path: evidencePath('pane-gone-ja.png') });

    // 一覧へ戻る導線
    await page.getByTestId('pane-gone-back').click();
    await expect(page).toHaveURL(/#\/$/);
  });

  test('一覧が 403 ならペアリング画面へ移り、以後 /ws を撃たない', async ({ page }) => {
    test.setTimeout(60000);
    const state = { me: FAKE_ME, panes: appList([SHELL, OTHER]) };
    await setupMocks(page, state);
    const ws = await fakeWs(page);
    await openShell(page, state, ws);

    // PC でこの端末を削除した: daemon は購読を切り、以後の要求は 403
    state.panes = 403;
    state.me = FAKE_ME_UNPAIRED;
    ws.ctl.refuse = true;
    const before = ws.count(SHELL_PANE);
    ws.close(SHELL_PANE);
    await page.waitForTimeout(12000);
    const retried = ws.count(SHELL_PANE) - before;
    console.log(`[3121] 削除の後 12 秒の /ws のつなぎ直し: ${retried} 回`);

    await expect(page.locator('h1', { hasText: 'この端末をペアリング' })).toBeVisible();
    const atPairing = ws.count(SHELL_PANE);
    const panesAtPairing = state.panesCalls;
    await page.waitForTimeout(7000);
    expect(ws.count(SHELL_PANE)).toBe(atPairing);
    // ターミナル画面の一覧の問い合わせも止まる（画面ごと外れる）
    expect(state.panesCalls).toBe(panesAtPairing);
  });

  test('つなぎ直しの間隔が伸び、init が届けば 3 秒へ戻る', async ({ page }) => {
    test.setTimeout(60000);
    const state = { me: FAKE_ME, panes: appList([SHELL, OTHER]) };
    await setupMocks(page, state);
    const ws = await fakeWs(page);
    await openShell(page, state, ws);

    // 1 回目: init を受けた後に切れる → 3 秒
    const c1 = ws.close(SHELL_PANE);
    await ws.waitOpen(SHELL_PANE, 2);
    const gap1 = ws.opens(SHELL_PANE)[1] - c1;
    // 2 回目: init が届かないまま切れる → 6 秒
    const c2 = ws.close(SHELL_PANE);
    await ws.waitOpen(SHELL_PANE, 3, 20000);
    const gap2 = ws.opens(SHELL_PANE)[2] - c2;
    // 3 回目: init が届いてから切れる → 3 秒へ戻る
    ws.send(SHELL_PANE, INIT);
    await page.waitForTimeout(300);
    const c3 = ws.close(SHELL_PANE);
    await ws.waitOpen(SHELL_PANE, 4, 20000);
    const gap3 = ws.opens(SHELL_PANE)[3] - c3;
    console.log(`[3121] つなぎ直しの間隔: ${gap1}ms → ${gap2}ms → (init の後) ${gap3}ms`);

    expect(gap1).toBeGreaterThan(2500);
    expect(gap1).toBeLessThan(4500);
    expect(gap2).toBeGreaterThan(5500);
    expect(gap2).toBeLessThan(8000);
    expect(gap3).toBeGreaterThan(2500);
    expect(gap3).toBeLessThan(4500);
  });

  test('GUI が居ない一覧（ID の形が違う）では閉じたと言わない', async ({ page }) => {
    test.setTimeout(60000);
    const state = { me: FAKE_ME, panes: appList([SHELL, OTHER]) };
    await setupMocks(page, state);
    const ws = await fakeWs(page);
    await openShell(page, state, ws);

    // PC の tako が落ちた: daemon は tmux を直に読み、ID は tmux のターゲット文字列になる
    state.panes = APP_ABSENT_LIST;
    ws.ctl.refuse = true;
    ws.close(SHELL_PANE);
    await page.waitForTimeout(12000);
    await expect(page.getByTestId('pane-gone')).toHaveCount(0);
    // 帯（日本語）を出したまま、つなぎ直しは続ける
    await expect(page.locator('.reconnect-bar')).toContainText('つなぎ直しています');
    expect(ws.count(SHELL_PANE)).toBeGreaterThanOrEqual(2);
  });

  test('閉じたと出した後にペインが一覧へ戻れば、画面を戻してつなぎ直す', async ({ page }) => {
    test.setTimeout(60000);
    const state = { me: FAKE_ME, panes: appList([SHELL, OTHER]) };
    await setupMocks(page, state);
    const ws = await fakeWs(page);
    await openShell(page, state, ws);

    state.panes = appList([OTHER]);
    ws.ctl.refuse = true;
    ws.close(SHELL_PANE);
    await expect(page.getByTestId('pane-gone')).toBeVisible({ timeout: 15000 });
    const atGone = ws.count(SHELL_PANE);

    // 一覧へ戻った（GUI の再起動で同じ ID のペインが戻った等）
    state.panes = appList([SHELL, OTHER]);
    ws.ctl.refuse = false;
    await expect(page.getByTestId('pane-gone')).toHaveCount(0, { timeout: 10000 });
    await ws.waitOpen(SHELL_PANE, atGone + 1, 10000);
    ws.send(SHELL_PANE, { ...INIT, screen: ['$ back'] });
    await expect.poll(() => page.locator('.reader-screen').textContent()).toContain('back');
  });

  test('端末の無いペインへ移ったら、前のペインの WS を畳み、新しく撃たない', async ({ page }) => {
    test.setTimeout(60000);
    const state = { me: FAKE_ME, panes: appList([SHELL, OTHER, PREVIEW]) };
    await setupMocks(page, state);
    const ws = await fakeWs(page);
    await openShell(page, state, ws);

    await page.evaluate(id => { window.location.hash = `#/panes/${id}`; }, PREVIEW_PANE);
    await expect(page.locator('.no-terminal-view')).toBeVisible({ timeout: 10000 });
    await page.waitForTimeout(8000);
    console.log(`[3121] 端末の無いペインの /ws: ${ws.count(PREVIEW_PANE)} 本・前のペインの開いた WS: ${ws.openNow(SHELL_PANE)} 本`);
    expect(ws.count(PREVIEW_PANE)).toBe(0);
    expect(ws.openNow(SHELL_PANE)).toBe(0);
  });

  test('英語表示では閉じた旨と帯を英語で出す', async ({ page }) => {
    test.setTimeout(60000);
    const state = { me: { ...FAKE_ME, lang: 'en' }, panes: appList([SHELL, OTHER]) };
    await setupMocks(page, state);
    const ws = await fakeWs(page);
    await openShell(page, state, ws);

    ws.ctl.refuse = true;
    ws.close(SHELL_PANE);
    await expect(page.locator('.reconnect-bar')).toContainText('reconnecting');
    state.panes = appList([OTHER]);
    await expect(page.getByTestId('pane-gone')).toContainText('This pane was closed', { timeout: 15000 });
    await expect(page.getByTestId('pane-gone-back')).toContainText('Back to the list');
    await page.screenshot({ path: evidencePath('pane-gone-en.png') });
  });
});

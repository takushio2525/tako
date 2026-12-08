// Issue #3122: ターミナル画面で遡って読んでいる最中に init が届くと、読んでいる位置を捨てて最下段へ飛ぶ。
//
// init は、つなぎ直しのたび・購読のキューの溢れ（#3047）・動いているペインへの購読（#3074）で届く。
// 修正前の `applyInit` は必ず `renderModel()`（履歴の DOM を作り直して最下段へ移す）を呼び、
// update の経路（遡って読んでいる間は位置を守り「新着」を出すだけ）の約束から外れていた。
//
// ここでは API を page.route でモックし、WS を `page.routeWebSocket` で偽物にして
// （サーバーへは繋がない）テストの側から init を送り直す。
import { test, expect } from '@playwright/test';
import { TAKO_VERSION, evidencePath } from './support.js';

const BASE = `http://localhost:${process.env.TAKO_PWA_PORT || 5174}`;
const SHELL_PANE = 9;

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
      id: SHELL_PANE, title: 'shell', role: '', agent_type: 'plain',
      cwd: '/tmp/work', state: 'idle', surface: 'foreground',
      position: '1/1', tab_id: 1, tab_title: 'work', cols: 80, rows: 24,
      focused: true, tmux_target: 'tako-s9:0.0',
    },
  ],
  api_version: 2,
  app_connected: true,
};

function json(route, body) {
  return route.fulfill({ status: 200, contentType: 'application/json', body: JSON.stringify(body) });
}

async function setupMocks(page, me = FAKE_ME) {
  // Playwright は後から足した route を先に当てるので、包括の口を最初に足す
  await page.route('**/api/**', route => json(route, {}));
  await page.route('**/api/me', route => json(route, me));
  await page.route('**/api/v2/panes', route => json(route, FAKE_PANES));
  await page.route('**/api/health', route => json(route, { status: 'ok', version: TAKO_VERSION }));
  await page.route('**/manifest.json', route => json(route, { name: 'tako remote' }));
  await page.route('**/sw.js', route =>
    route.fulfill({ status: 200, contentType: 'application/javascript', body: '' })
  );
}

/** 偽の WS。テストは `send(msg)` で最新の WS へ 1 通送る */
async function fakeWs(page) {
  const sockets = [];
  await page.routeWebSocket('**/ws?*', ws => { sockets.push(ws); });
  return {
    async waitOpen() {
      await expect.poll(() => sockets.length, { timeout: 15000 }).toBeGreaterThanOrEqual(1);
    },
    send(msg) {
      sockets[sockets.length - 1].send(JSON.stringify(msg));
    },
  };
}

const lines = (from, to, fmt = i => `L${i}`) => Array.from({ length: to - from }, (_, k) => fmt(from + k));
const init = history => ({ type: 'init', history, screen: ['$ '], cursor: { x: 2, y: 0 } });

/** 窓の上端に見えている履歴の行（何行目か・文字列）。履歴が窓より上なら null */
function topRow(page) {
  return page.locator('.reader').evaluate(reader => {
    const top = reader.getBoundingClientRect().top;
    const rows = reader.querySelectorAll('.reader-history > .tl');
    for (let i = 0; i < rows.length; i++) {
      if (rows[i].getBoundingClientRect().bottom > top + 1) return { idx: i, text: rows[i].textContent };
    }
    return null;
  });
}

/** 履歴の idx 行目を窓の上端へ合わせ、遡って読んでいる状態にする */
async function scrollToRow(page, idx) {
  await page.locator('.reader').evaluate((reader, i) => {
    const row = reader.querySelectorAll('.reader-history > .tl')[i];
    reader.scrollTop += row.getBoundingClientRect().top - reader.getBoundingClientRect().top;
    reader.dispatchEvent(new Event('scroll'));
  }, idx);
  await page.waitForTimeout(200);
}

const atBottom = page =>
  page.locator('.reader').evaluate(el => el.scrollHeight - el.scrollTop - el.clientHeight < 60);

async function openWithHistory(page, ws, history) {
  await page.goto(`${BASE}/#/panes/${SHELL_PANE}`);
  await page.waitForSelector('.reader-screen', { state: 'attached', timeout: 10000 });
  await ws.waitOpen();
  ws.send(init(history));
  await expect(page.locator('.reader-history > .tl')).toHaveCount(history.length);
  expect(await atBottom(page)).toBe(true);
}

test.describe('#3122 遡って読んでいる間の init で最下段へ飛ばない', () => {
  test('遡り中に init が届いても、読んでいた行が見えたまま留まり「新着」が出る', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await openWithHistory(page, ws, lines(0, 300));

    // 120 行目を窓の上端に置いて読んでいる
    await scrollToRow(page, 120);
    expect(await topRow(page)).toEqual({ idx: 120, text: 'L120' });

    // つなぎ直し: 古い 5 行は daemon の履歴の窓から押し出され、新しい 5 行が増えた init
    ws.send(init(lines(5, 305)));
    await expect(page.locator('.reader-history > .tl').first()).toHaveText('L5');
    await page.waitForTimeout(300);
    const top = await topRow(page);
    console.log(`[3122] init の後の窓の上端: ${JSON.stringify(top)}・最下段: ${await atBottom(page)}`);
    expect(await atBottom(page)).toBe(false);
    // 読んでいた行（L120）が窓の上端のまま（DOM の位置は 5 行ずれて 115 行目）
    expect(top).toEqual({ idx: 115, text: 'L120' });
    await expect(page.locator('.jump-latest')).toBeVisible();
    await expect(page.locator('.jump-latest')).toContainText('新着');
    await page.screenshot({ path: evidencePath('init-keep-position.png') });

    // 「新着」を押せば最下段へ
    await page.locator('.jump-latest').click();
    expect(await atBottom(page)).toBe(true);
    await expect(page.locator('.jump-latest')).toHaveCount(0);
  });

  test('最下段を追っている間の init は今までどおり最下段へ', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    await openWithHistory(page, ws, lines(0, 300));

    ws.send(init(lines(0, 320)));
    await expect(page.locator('.reader-history > .tl')).toHaveCount(320);
    await page.waitForTimeout(300);
    expect(await atBottom(page)).toBe(true);
    await expect(page.locator('.jump-latest')).toHaveCount(0);
  });

  test('読んでいた行が新しい履歴から押し出されていれば、残っている最も古い行へ', async ({ page }) => {
    await setupMocks(page, { ...FAKE_ME, lang: 'en' });
    const ws = await fakeWs(page);
    await openWithHistory(page, ws, lines(0, 300));

    await scrollToRow(page, 20);
    expect((await topRow(page)).text).toBe('L20');

    // 溢れの後の init: daemon の履歴の窓は L100 から（L20 は押し出された）
    ws.send(init(lines(100, 400)));
    await expect(page.locator('.reader-history > .tl').first()).toHaveText('L100');
    await page.waitForTimeout(300);
    expect(await atBottom(page)).toBe(false);
    expect(await topRow(page)).toEqual({ idx: 0, text: 'L100' });
    // 英語表示の「新着」
    await expect(page.locator('.jump-latest')).toContainText('latest');
  });

  test('同じ文字の行が繰り返しても、読んでいた位置（何行目か）に留まる', async ({ page }) => {
    await setupMocks(page);
    const ws = await fakeWs(page);
    // 10 行ごとに同じ文字の行が繰り返す履歴（空行・区切り線の多い出力の代わり）
    const rep = i => `r${i % 10}`;
    await openWithHistory(page, ws, lines(0, 300, rep));

    await scrollToRow(page, 150);
    expect(await topRow(page)).toEqual({ idx: 150, text: 'r0' });

    // 同じ履歴 + 7 行の init
    ws.send(init(lines(0, 307, rep)));
    await expect(page.locator('.reader-history > .tl')).toHaveCount(307);
    await page.waitForTimeout(300);
    expect(await topRow(page)).toEqual({ idx: 150, text: 'r0' });
    expect(await atBottom(page)).toBe(false);
  });
});

// Issue #3047: ターミナルの WS に付けるタブごとの印（`/ws?client=`）。
//
// daemon は「同じ端末・同じペイン・同じ印」の WS が来たら、つなぎ直しとして前の購読を外す。
// だから PWA は ①つなぎ直しでも同じ印を送り ②同じ端末の別のタブは別の印を送る（互いを外し合わない）。
// API はすべて page.route でモックし、WS は `page.routeWebSocket` で受けてすぐ閉じる
// （閉じると PWA が 3 秒でつなぎ直す）。受けた WS の URL の印を比べる。
import { test, expect } from '@playwright/test';
import { TAKO_VERSION } from './support.js';

const BASE = `http://localhost:${process.env.TAKO_PWA_PORT || 5174}`;
const PANE_ID = 7;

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
      id: PANE_ID, title: 'shell', role: '', agent_type: 'plain',
      cwd: '/tmp/work', state: 'idle', surface: 'foreground',
      position: '1/1', tab_id: 1, tab_title: 'work', cols: 80, rows: 24,
      focused: true, tmux_target: 'tako-s7:0.0', preview: { lines: ['$ '] },
    },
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
  await page.route('**/api/health', route => json(route, { status: 'ok', version: TAKO_VERSION }));
  await page.route('**/manifest.json', route => json(route, { name: 'tako remote' }));
  await page.route('**/sw.js', route =>
    route.fulfill({ status: 200, contentType: 'application/javascript', body: '' })
  );
}

/** このページが作った WS の印を順に集める（受けたらすぐ閉じる = PWA は 3 秒でつなぎ直す） */
async function collectClientKeys(page) {
  const keys = [];
  await page.routeWebSocket('**/ws?*', ws => {
    const url = new URL(ws.url());
    if (url.searchParams.get('pane') === String(PANE_ID)) {
      keys.push(url.searchParams.get('client'));
    }
    ws.close();
  });
  return keys;
}

test('つなぎ直しは同じ印・別のタブは別の印を送る（#3047）', async ({ context }) => {
  const first = await context.newPage();
  await setupMocks(first);
  const firstKeys = await collectClientKeys(first);
  await first.goto(`${BASE}/#/panes/${PANE_ID}`);
  // 1 本目と、閉じた後の 3 秒のつなぎ直し（2 本目）まで待つ
  await expect.poll(() => firstKeys.length, { timeout: 15000 }).toBeGreaterThanOrEqual(2);
  expect(firstKeys[0]).toMatch(/^[0-9a-f]{16}$/);
  expect(firstKeys[1], 'つなぎ直しで印が変わった = daemon が前の購読を外せない').toBe(firstKeys[0]);

  // 同じ端末（同じブラウザの文脈）の別のタブ
  const second = await context.newPage();
  await setupMocks(second);
  const secondKeys = await collectClientKeys(second);
  await second.goto(`${BASE}/#/panes/${PANE_ID}`);
  await expect.poll(() => secondKeys.length, { timeout: 15000 }).toBeGreaterThanOrEqual(1);
  expect(secondKeys[0]).toMatch(/^[0-9a-f]{16}$/);
  expect(secondKeys[0], '別のタブが同じ印 = 同じ端末の 2 つのタブが互いを外し合う').not.toBe(firstKeys[0]);
});

// Issue #3120: スマホのターミナル・チャットの送信が失敗したら、入力欄の文字（と添付）を戻して理由を出す。
//
// 修正前は送る前に入力欄（チャットは添付も）を空にし、POST が 2xx・409（鍵の確認）以外で終わると
// 失敗を握りつぶして**文字も添付も戻さず、何も出さなかった**（利用者は送れたと思ったまま依頼が消える）。
// observe の端末はターミナルの入力欄が権限を見ずに出ていて、打った文字がすべて 403 で黙って消えた。
//
// ここで見ること（daemon はモック。`/input` の POST を 503 / 応答の前に切る / 403 / 400 にする）:
//   ① ターミナル: 503 → 文字が残り「送れませんでした」が出る
//   ② ターミナル: 応答の前に切れる → 文字が残り「届いたか分かりません」が出る・**自動で再送しない**
//   ③ チャット: 503 → 文字と添付が残り、エラーが出る
//   ④ チャット: 応答の前に切れる → 文字と添付が残り、自動で再送しない
//   ⑤ observe の端末: ターミナル・チャットの入力欄とキーが押せない
//   ⑥ 送信が 403（その場で降格）→ 文字が残り、権限を読み直して入力欄が押せなくなる
//   ⑦ キー（quick keys）の失敗も黙らない（400）
//   ⑧ 表示言語が英語（`/api/me` の `lang`）なら文言も英語
//
// **実データは一切見ない**（#927）。
//
// 実行:
//   cd web/tako-remote && npx playwright test e2e/send-failure-3120.spec.js
import { test, expect } from '@playwright/test';
import { evidencePath, TAKO_VERSION } from './support.js';

const IPHONE_VIEWPORT = { width: 390, height: 844 };
const BASE = `http://localhost:${process.env.TAKO_PWA_PORT || 5174}`;
const SHELL_PANE = 7;
const CLAUDE_PANE = 8;

function json(route, body, status = 200) {
  return route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
}

function fakeMe(role = 'interact', extra = {}) {
  return {
    registered: true, device_id: 'nPHONE3120', name: 'phone-a', role,
    login: 'tester@example.com', host: 'test-mac', version: TAKO_VERSION, app_connected: true,
    pending: false, denied: false, ...extra,
  };
}

const PANES = {
  api_version: 2,
  app_connected: true,
  panes: [
    { id: SHELL_PANE, title: 'zsh', agent_type: 'plain', tmux_target: 'tako-test:0.0', position: 'tab 1', state: 'idle' },
    {
      id: CLAUDE_PANE, title: 'fix-auth', agent_type: 'claude', tmux_target: 'tako-c:0.0', position: 'tab 2',
      state: 'idle', session_id: 'sess-3120', model: 'opus',
    },
  ],
};

/**
 * API をすべてモックする。`input(route, body)` が `/input` の POST の答えを決める
 * （既定は 200）。`posts` に PWA が `/input` へ送った本文が順に溜まる
 */
async function setupMocks(page, { me = () => fakeMe(), input = null } = {}) {
  const posts = [];
  const meCalls = [];
  // Playwright は後から足した route を先に当てるので、包括の口を最初に足す
  await page.route('**/api/**', route => json(route, {}));
  await page.route('**/api/me', route => { meCalls.push(Date.now()); return json(route, me()); });
  await page.route('**/api/v2/panes', route => json(route, PANES));
  await page.route('**/api/agents', route => json(route, { agents: [] }));
  await page.route('**/api/health', route => json(route, { status: 'ok', version: TAKO_VERSION }));
  await page.route('**/api/cards**', route => json(route, { pane: SHELL_PANE, cards: [], total: 0 }));
  await page.route('**/api/sessions/*/messages*', route => json(route, {
    session_id: 'sess-3120',
    messages: [
      { role: 'user', text: 'テストを直して', timestamp: '2026-12-08T10:00:00Z' },
      { role: 'assistant', text: '直しました。', timestamp: '2026-12-08T10:01:00Z' },
    ],
  }));
  await page.route('**/api/upload', route => json(route, { path: '/work/.tako-uploads/shot.png' }));
  await page.route('**/ws?*', route => route.abort());
  await page.route('**/manifest.json', route => json(route, { name: 'tako remote' }));
  await page.route('**/sw.js', route =>
    route.fulfill({ status: 200, contentType: 'application/javascript', body: '' })
  );
  await page.route('**/api/panes/*/input', route => {
    const body = route.request().postDataJSON() || {};
    posts.push(body);
    if (input) return input(route, body);
    return json(route, { ok: true });
  });
  return { posts, meCalls };
}

const fail503 = route => json(route, { error: 'tako が起動していない' }, 503);
const dropBeforeReply = route => route.abort('connectionreset');

async function openTerminal(page) {
  await page.goto(`${BASE}/#/panes/${SHELL_PANE}`);
  await page.waitForSelector('.term-input-field', { timeout: 10000 });
}

async function openChat(page) {
  await page.goto(`${BASE}/#/panes/${CLAUDE_PANE}`);
  await page.waitForSelector('.composer-input', { timeout: 10000 });
}

/** チャットに 1 件添付する（アップロードは成功・パスが入力欄に入る） */
async function attachOne(page) {
  await page.locator('.composer-btn-attach').click();
  await page.locator('.sheet-panel input[type=file]').setInputFiles({
    name: 'shot.png', mimeType: 'image/png', buffer: Buffer.from('fake-png'),
  });
  await expect(page.locator('.pending-attach')).toHaveCount(1);
  await expect(page.locator('.pending-attach-status')).toContainText('完了');
  // アップロードが済むと置き場のパスが入力欄のカーソル位置へ入り、次のフレームでカーソルを
  // パスの後ろへ動かす（requestAnimationFrame）。fill（全選択 → 入力）の間にその rAF が走ると
  // 選択が畳まれて打った文字がパスの後ろへ足される（テストの競合）ので、パスが入り、
  // その rAF が済んでから打つ（rAF は積んだ順に走るので 2 フレーム待てば済んでいる）
  await expect(page.locator('.composer-input')).toHaveValue(/\.tako-uploads\/shot\.png/);
  await page.evaluate(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))));
}

test.describe('#3120 送信の失敗で入力を失わない — モバイル', () => {
  test.use({ viewport: IPHONE_VIEWPORT });

  test('01. ターミナル: 503 なら文字が残り「送れませんでした」が出る', async ({ page }) => {
    const { posts } = await setupMocks(page, { input: fail503 });
    await openTerminal(page);
    await page.locator('.term-input-field').fill('cargo test --workspace');
    await page.locator('.term-send-btn').click();
    await expect.poll(() => posts.length).toBe(1);
    // 修正前はここで空（送る前に消し、失敗を握りつぶして戻さない）
    await expect(page.locator('.term-input-field')).toHaveValue('cargo test --workspace');
    const err = page.locator('[data-testid="send-error"]');
    await expect(err).toBeVisible();
    await expect(err).toContainText('送れませんでした');
    await expect(err).toContainText('tako が起動していない');
    await page.screenshot({ path: evidencePath('01-term-503.png'), fullPage: true });
    // 押すと消える
    await err.click();
    await expect(err).toHaveCount(0);
  });

  test('02. ターミナル: 応答の前に切れたら文字が残り「届いたか分かりません」・自動で再送しない', async ({ page }) => {
    const { posts } = await setupMocks(page, { input: dropBeforeReply });
    await openTerminal(page);
    await page.locator('.term-input-field').fill('git push');
    await page.locator('.term-send-btn').click();
    await expect.poll(() => posts.length).toBe(1);
    await expect(page.locator('.term-input-field')).toHaveValue('git push');
    const err = page.locator('[data-testid="send-error"]');
    await expect(err).toBeVisible();
    await expect(err).toContainText('届いたか分かりません');
    await page.screenshot({ path: evidencePath('02-term-dropped.png'), fullPage: true });
    // daemon が既に送っていれば二重になるので、勝手に送り直さない
    await page.waitForTimeout(1500);
    expect(posts).toHaveLength(1);
  });

  test('03. チャット: 503 なら文字と添付が残り、エラーが出る', async ({ page }) => {
    const { posts } = await setupMocks(page, { input: fail503 });
    await openChat(page);
    await attachOne(page);
    const composer = page.locator('.composer-input');
    await composer.fill('/work/.tako-uploads/shot.png\nこの画面のエラーを直して');
    await page.locator('.composer-send').click();
    await expect.poll(() => posts.length).toBe(1);
    await expect(composer).toHaveValue('/work/.tako-uploads/shot.png\nこの画面のエラーを直して');
    await expect(page.locator('.pending-attach')).toHaveCount(1);
    const err = page.locator('[data-testid="send-error"]');
    await expect(err).toBeVisible();
    await expect(err).toContainText('送れませんでした');
    await page.screenshot({ path: evidencePath('03-chat-503.png'), fullPage: true });
  });

  test('04. チャット: 応答の前に切れたら文字と添付が残り、自動で再送しない', async ({ page }) => {
    const { posts } = await setupMocks(page, { input: dropBeforeReply });
    await openChat(page);
    await attachOne(page);
    const composer = page.locator('.composer-input');
    await composer.fill('もう一度ビルドして');
    await page.locator('.composer-send').click();
    await expect.poll(() => posts.length).toBe(1);
    await expect(composer).toHaveValue('もう一度ビルドして');
    await expect(page.locator('.pending-attach')).toHaveCount(1);
    await expect(page.locator('[data-testid="send-error"]')).toContainText('届いたか分かりません');
    await page.screenshot({ path: evidencePath('04-chat-dropped.png'), fullPage: true });
    await page.waitForTimeout(1500);
    expect(posts).toHaveLength(1);
  });

  test('05. observe の端末はターミナル・チャットの入力欄とキーが押せない', async ({ page }) => {
    const { posts } = await setupMocks(page, { me: () => fakeMe('observe') });
    await openTerminal(page);
    // 修正前は押せて、打った文字が 403 で黙って消えた
    await expect(page.locator('.term-input-field')).toBeDisabled();
    await expect(page.locator('.term-send-btn')).toBeDisabled();
    await expect(page.locator('.quick-key').first()).toBeDisabled();
    await expect(page.locator('.term-input-field')).toHaveAttribute('placeholder', /見るだけ/);
    await page.screenshot({ path: evidencePath('05-observe-term.png'), fullPage: true });

    await openChat(page);
    await expect(page.locator('.composer-input')).toBeDisabled();
    await expect(page.locator('.composer-btn-attach')).toBeDisabled();
    expect(posts).toHaveLength(0);
  });

  test('06. 送信が 403（その場で降格）なら文字が残り、権限を読み直して入力欄が押せなくなる', async ({ page }) => {
    let demoted = false;
    const { posts, meCalls } = await setupMocks(page, {
      me: () => fakeMe(demoted ? 'observe' : 'interact'),
      input: route => { demoted = true; return json(route, { error: 'この端末の権限では入力できない' }, 403); },
    });
    await openTerminal(page);
    const before = meCalls.length;
    await page.locator('.term-input-field').fill('ls -la');
    await page.locator('.term-send-btn').click();
    await expect.poll(() => posts.length).toBe(1);
    await expect(page.locator('.term-input-field')).toHaveValue('ls -la');
    await expect(page.locator('[data-testid="send-error"]')).toContainText('この端末の権限では入力できない');
    // /api/me を取り直し、observe になった画面では入力欄が押せない
    await expect.poll(() => meCalls.length).toBeGreaterThan(before);
    await expect(page.locator('.term-input-field')).toBeDisabled();
    await page.screenshot({ path: evidencePath('06-term-403.png'), fullPage: true });
  });

  test('07. キー（quick keys）の失敗も黙らない', async ({ page }) => {
    const { posts } = await setupMocks(page, {
      input: route => json(route, { error: '選択肢のダイアログが出ている間はキーを送れない' }, 400),
    });
    await openTerminal(page);
    await page.locator('.quick-key', { hasText: 'esc' }).click();
    await expect.poll(() => posts.length).toBe(1);
    expect(posts[0].keys).toBe('Escape');
    await expect(page.locator('[data-testid="send-error"]')).toContainText('選択肢のダイアログ');
  });

  test('08. 表示言語が英語なら文言も英語（応答の前に切れた場合）', async ({ page }) => {
    await setupMocks(page, { me: () => fakeMe('interact', { lang: 'en' }), input: dropBeforeReply });
    await openTerminal(page);
    await page.locator('.term-input-field').fill('make');
    await page.locator('.term-send-btn').click();
    await expect(page.locator('.term-input-field')).toHaveValue('make');
    await expect(page.locator('[data-testid="send-error"]')).toContainText('Not sure it arrived');
  });

  test('09. 送れたときは今までどおり入力欄が空になりエラーは出ない', async ({ page }) => {
    const { posts } = await setupMocks(page);
    await openTerminal(page);
    await page.locator('.term-input-field').fill('echo ok');
    await page.locator('.term-send-btn').click();
    await expect.poll(() => posts.length).toBe(1);
    await expect(page.locator('.term-input-field')).toHaveValue('');
    await expect(page.locator('[data-testid="send-error"]')).toHaveCount(0);
  });
});

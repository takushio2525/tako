// Issue #3192: 改行が LF でないファイルをスマホで直して保存するときの、編集欄の側の振る舞い。
//
// `<textarea>` の `value` は CRLF と単独の CR を LF に直して返す（HTML の仕様）。改行を元のファイルに
// 合わせ直すのは daemon の仕事（`remote_files` の実 HTTP のテスト `remote_files_write_e2e`）で、ここでは
//   ① 打って消しただけでは「保存」が押せない（改行の違いを「変更あり」と数えない）
//   ② 直した本文と、読んだ時点の検証子を送る。続けて 2 回目は応答の検証子で送る
//   ③ 応答に本文が載っていれば（保存時整形が本文を変えた）、画面の本文をそれに差し替える
// を確かめる。
//
// 実行:
//   cd web/tako-remote && npm run e2e -- e2e/files-eol-3192.spec.js
import { test, expect } from '@playwright/test';
import { evidencePath, TAKO_VERSION } from './support.js';

const BASE = `http://localhost:${process.env.TAKO_PWA_PORT || 5174}`;
const ROOT = { id: 'aaaaaaaaaaaa', name: 'proj', tab: 1, tab_title: 'proj', ssh: false, kind: 'tree' };

function json(route, body, status = 200) {
  return route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) });
}

// `reply(n, body)` = n 回目の PUT への応答。戻り値の `puts` に PWA が送った body が溜まる
async function openEditor(page, text, reply = n => ({ saved: true, etag: `etag-${n}` })) {
  const puts = [];
  await page.route('**/api/me', route => json(route, {
    registered: true, device_id: 'test-iphone', name: 'iPhone', role: 'interact',
    login: 'user@example.com', host: 'test-mac', version: TAKO_VERSION, app_connected: true,
  }));
  await page.route('**/api/v2/panes', route => json(route, { api_version: 2, panes: [] }));
  await page.route('**/api/agents', route => json(route, { agents: [] }));
  await page.route('**/api/health', route => json(route, { status: 'ok', version: TAKO_VERSION }));
  await page.route('**/ws?*', route => route.abort());
  await page.route('**/sw.js', route =>
    route.fulfill({ status: 200, contentType: 'application/javascript', body: '' })
  );
  await page.route('**/api/files*', route => {
    const root = new URL(route.request().url()).searchParams.get('root');
    if (!root) return json(route, { roots: [ROOT] });
    return json(route, {
      root: ROOT.id, root_name: ROOT.name, root_kind: 'tree', path: '', abs: null, truncated: false,
      entries: [{ name: 'run.bat', dir: false, size: text.length, modified: 1757000000, symlink: false, escapes_root: false, hidden: false, unreadable: false }],
    });
  });
  await page.route('**/api/files/content*', route => {
    if (route.request().method() === 'PUT') {
      const body = route.request().postDataJSON();
      puts.push(body);
      return json(route, reply(puts.length, body));
    }
    return json(route, {
      root: ROOT.id, root_name: ROOT.name, root_kind: 'tree', path: 'run.bat',
      size: text.length, binary: false, truncated: false, text, etag: 'etag-0', ssh: false,
    });
  });

  await page.goto(`${BASE}/#/files`);
  await page.getByTestId(`tree-root-${ROOT.id}`).click();
  await page.getByTestId('entry-run.bat').click();
  await page.getByRole('button', { name: '編集' }).click();
  return puts;
}

const editor = page => page.locator('.file-editor');
const saveButton = page => page.locator('.file-edit-actions .btn-primary');

// 先頭へカーソルを置いて打つ（`fill` は本文を丸ごと入れ替えるので使わない）
async function typeAtTop(page, text) {
  await editor(page).focus();
  await editor(page).evaluate(el => el.setSelectionRange(0, 0));
  await page.keyboard.type(text);
}

test.describe('#3192 スマホの保存と改行', () => {
  test.use({ viewport: { width: 390, height: 844 } });

  for (const [name, text] of [
    ['CRLF', 'a\r\nb\r\nc\r\n'],
    ['単独の CR', 'a\rb\rc\r'],
    ['混在', 'a\r\nb\nc\rd\r\n'],
    ['LF', 'a\nb\nc\n'],
  ]) {
    test(`打って消しただけでは保存を押せない（${name}）`, async ({ page }) => {
      const puts = await openEditor(page, text);
      await expect(saveButton(page)).toBeDisabled();
      await typeAtTop(page, 'X');
      await expect(saveButton(page)).toBeEnabled();
      await page.keyboard.press('Backspace');
      await expect(editor(page)).toHaveValue(text.replace(/\r\n?/g, '\n'));
      await expect(saveButton(page)).toBeDisabled();
      expect(puts).toEqual([]);
    });
  }

  test('直した本文と検証子を送り、続けて 2 回目は応答の検証子で送る', async ({ page }) => {
    const puts = await openEditor(page, 'a\r\nb\r\n');
    await typeAtTop(page, 'X');
    await saveButton(page).click();
    await expect(page.locator('.file-notice.ok')).toHaveText('保存しました');
    await expect(page.locator('.file-preview')).toHaveText('Xa\nb\n');

    // 保存した直後にもう一度開いても、まだ何も変えていない
    await page.getByRole('button', { name: '編集' }).click();
    await expect(saveButton(page)).toBeDisabled();
    await typeAtTop(page, 'Y');
    await page.screenshot({ path: evidencePath('01-second-edit.png') });
    await saveButton(page).click();
    await expect(page.locator('.file-notice.ok')).toHaveText('保存しました');
    expect(puts).toEqual([
      { text: 'Xa\nb\n', etag: 'etag-0' },
      { text: 'YXa\nb\n', etag: 'etag-1' },
    ]);
  });

  test('応答に本文があれば画面の本文をそれに差し替える', async ({ page }) => {
    const puts = await openEditor(page, 'a\r\nb\r\n', n => (
      n === 1
        ? { saved: true, etag: 'etag-1', text: 'tidy\r\nb\r\n' }
        : { saved: true, etag: `etag-${n}` }
    ));
    await typeAtTop(page, 'X');
    await saveButton(page).click();
    await expect(page.locator('.file-preview')).toContainText('tidy');

    await page.getByRole('button', { name: '編集' }).click();
    await expect(editor(page)).toHaveValue('tidy\nb\n');
    await expect(saveButton(page)).toBeDisabled();
    await typeAtTop(page, 'Y');
    await saveButton(page).click();
    await expect(page.locator('.file-notice.ok')).toBeVisible();
    expect(puts[1]).toEqual({ text: 'Ytidy\nb\n', etag: 'etag-1' });
  });
});

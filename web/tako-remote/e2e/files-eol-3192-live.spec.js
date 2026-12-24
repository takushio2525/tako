// Issue #3192: **実 daemon** に繋いだ PWA で、ファイルを開く → 直す → 保存する、を続けて 2 回通す。
//
// `scripts/test-mobile-save-eol-3192.sh` だけが env を渡して走らせる（普段の `npm run e2e` では skip）。
// 書かれた中身（バイト列）はスクリプトの側が保存先のファイルで見る。ここは本物の `<textarea>` を通した
// 操作と、画面に出た結果だけを受け持つ。
//
// 経路: PWA は vite の dev サーバーから配り、`/api/*` だけを Playwright が実 daemon へ中継する
// （tailscale serve が足すのと同じ identity ヘッダを付ける。`resources-1999-live.spec.js` と同じ）。
//
// 結果は `TAKO_3192_SAVE <名前> <JSON>` の 1 行で標準出力へ出す（spec からファイルを書かない = #1749）。
//
// env:
//   TAKO_3192_LIVE_BASE   実 daemon の待ち受け（`http://127.0.0.1:<port>`）
//   TAKO_3192_LIVE_HOST   serve の名前（X-Forwarded-Host）
//   TAKO_3192_LIVE_PLAN   直すファイルの並びの JSON: [{ name, root, file, dropFirst }]
//                         （`dropFirst` = 最初の 1 文字 = BOM を消してから打つ）
import { test, expect } from '@playwright/test';
import { evidencePath } from './support.js';

const LIVE = process.env.TAKO_3192_LIVE_BASE || '';
const HOST = process.env.TAKO_3192_LIVE_HOST || '';
const PLAN = JSON.parse(process.env.TAKO_3192_LIVE_PLAN || '[]');
const BASE = `http://localhost:${process.env.TAKO_PWA_PORT || 5174}`;

test.skip(!LIVE, '実 daemon を通す確認は scripts/test-mobile-save-eol-3192.sh から走らせる');
test.use({ viewport: { width: 390, height: 844 } });

async function relay(page) {
  await page.route('**/api/**', async route => {
    const req = route.request();
    const url = new URL(req.url());
    const headers = { ...req.headers(), 'x-forwarded-for': '100.64.0.7', 'x-forwarded-host': HOST };
    delete headers.host;
    delete headers.origin;
    const resp = await route.fetch({ url: `${LIVE}${url.pathname}${url.search}`, headers });
    await route.fulfill({ response: resp });
  });
  await page.route('**/ws?*', route => route.abort());
  await page.route('**/sw.js', route =>
    route.fulfill({ status: 200, contentType: 'application/javascript', body: '' })
  );
}

for (const step of PLAN) {
  test(`${step.name}: 開いて直して保存する、を続けて 2 回`, async ({ page }) => {
    await relay(page);
    await page.goto(`${BASE}/#/files`);
    await page.getByTestId(`tree-root-${step.root}`).click();
    await page.getByTestId(`entry-${step.file}`).click();

    const editor = page.locator('.file-editor');
    const save = page.locator('.file-edit-actions .btn-primary');
    const notice = page.locator('.file-notice');
    const seen = { undoDisabled: null, saves: [] };
    for (const [i, key] of ['X', 'Y'].entries()) {
      if (!await editor.isVisible()) await page.getByRole('button', { name: '編集' }).click();
      await editor.focus();
      await editor.evaluate(el => el.setSelectionRange(0, 0));
      if (i === 0) {
        // 1 文字打って消しただけの状態で「保存」を押せるか
        await page.keyboard.type('Q');
        await expect(save).toBeEnabled();
        await page.keyboard.press('Backspace');
        await expect(editor).not.toHaveValue(/^Q/);
        seen.undoDisabled = await save.isDisabled();
        if (step.dropFirst) await page.keyboard.press('Delete');
      }
      await page.keyboard.type(key);
      await save.click();
      await expect(notice).toBeVisible({ timeout: 30000 });
      seen.saves.push((await notice.getAttribute('class')).includes('ok') ? 'ok' : 'error');
      await page.screenshot({ path: evidencePath(`${step.name}-${i + 1}.png`) });
    }
    console.log(`TAKO_3192_SAVE ${step.name} ${JSON.stringify(seen)}`);
  });
}

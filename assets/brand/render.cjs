// Renders the README banners and GitHub's social preview from brand.html,
// with Playwright: node assets/brand/render.cjs
const path = require('path');
const { chromium } = require('playwright');

(async () => {
  const browser = await chromium.launch();
  const cards = [
    ['banner', 2, 'banner.png'],
    ['banner-en', 2, 'banner-en.png'],
    ['social', 1, 'social-preview.png'],
  ];
  for (const [id, scale, out] of cards) {
    const page = await browser.newPage({ deviceScaleFactor: scale, viewport: { width: 1300, height: 700 } });
    await page.goto('file://' + path.join(__dirname, 'brand.html'));
    await page.evaluate(() => document.fonts.ready);
    await page.locator('#' + id).screenshot({ path: path.join(__dirname, out) });
    await page.close();
  }
  await browser.close();
})();

// Draws the installer's two pictures as BMPs (what Inno Setup reads), at 100 %
// and 200 % scale: the tall one on the first and last pages, and the small
// one at the top right of the others.
// Usage: node tools/windows/render-wizard-images.cjs   (Pillow writes the BMPs)
const { chromium } = require('playwright');
const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const root = path.join(__dirname, '../..');
const out = path.join(__dirname, 'images');
fs.mkdirSync(out, { recursive: true });
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'wizard-'));
const serif = path.join(root, 'assets/fonts/InstrumentSerif-Regular.ttf');
const icon = fs.readFileSync(path.join(root, 'assets/icon/colophon.svg'), 'utf8');

// The tall picture: the ribbon hanging from the top, the name under it.
const tall = `<html><head><style>
@font-face{font-family:S;src:url('file://${serif}')}
body{margin:0;width:164px;height:314px;background:#181715;position:relative;overflow:hidden}
.r{position:absolute;left:28px;top:0;width:14px;height:196px;background:#e3a857;
 clip-path:polygon(0 0,100% 0,100% 100%,50% calc(100% - 8px),0 100%)}
.w{position:absolute;left:26px;bottom:34px;font:400 30px/1 S;color:#efe9de}
</style></head><body><div class="r"></div><div class="w">Colophon</div></body></html>`;
const small = `<html><body style="margin:0;background:#fff">${icon.replace('<svg ', '<svg width="55" height="55" ')}</body></html>`;

(async () => {
  const browser = await chromium.launch();
  for (const scale of [1, 2]) {
    const page = await browser.newPage({ deviceScaleFactor: scale });
    await page.setViewportSize({ width: 164, height: 314 });
    await page.setContent(tall);
    await page.evaluate(() => document.fonts.ready);
    await page.screenshot({ path: path.join(tmp, `tall-${scale}.png`) });
    await page.setViewportSize({ width: 55, height: 55 });
    await page.setContent(small);
    await page.screenshot({ path: path.join(tmp, `small-${scale}.png`) });
    await page.close();
  }
  await browser.close();
  execFileSync('python3', ['-c', `
from PIL import Image
for name in ["tall", "small"]:
    for scale in [1, 2]:
        Image.open(f"${tmp}/{name}-{scale}.png").convert("RGB").save(f"${out}/{name}-{scale * 100}.bmp")
`]);
})();

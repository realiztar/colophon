// Renders assets/icon/colophon.svg into the PNGs and the Windows .ico
// beside it, with the Chromium that Playwright brings.
// Usage: node tools/desktop/render-icon.cjs   (Python with Pillow writes the .ico)
const { chromium } = require('playwright');
const { execFileSync } = require('child_process');
const fs = require('fs');
const os = require('os');
const path = require('path');

const dir = path.join(__dirname, '../../assets/icon');
const svg = fs.readFileSync(path.join(dir, 'colophon.svg'), 'utf8');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'icon-'));
const sizes = [16, 24, 32, 48, 64, 128, 256, 512];

(async () => {
  const browser = await chromium.launch();
  const page = await browser.newPage();
  for (const s of sizes) {
    await page.setViewportSize({ width: s, height: s });
    await page.setContent(`<body style="margin:0">${svg.replace('<svg ', `<svg width="${s}" height="${s}" `)}</body>`);
    await page.screenshot({ path: path.join(tmp, `${s}.png`), omitBackground: true });
  }
  await browser.close();
  fs.copyFileSync(path.join(tmp, '256.png'), path.join(dir, 'colophon-256.png'));
  fs.copyFileSync(path.join(tmp, '512.png'), path.join(dir, 'colophon-512.png'));
  execFileSync('python3', ['-c', `
from PIL import Image
sizes = [16, 24, 32, 48, 64, 128, 256]
imgs = [Image.open(f"${tmp}/{s}.png").convert("RGBA") for s in sizes]
imgs[-1].save("${dir}/colophon.ico", sizes=[(s, s) for s in sizes], append_images=imgs[:-1])
`]);
})();

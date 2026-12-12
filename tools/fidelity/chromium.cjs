// Renders an XHTML document in headless Chromium the way the reader lays it
// out in Blitz: 364 CSS px wide, at 2x, with the reader stylesheet applied.
//
//   node tools/fidelity/chromium.cjs DOC.xhtml READER.css OUT.png OUT.json
//
// The reader stylesheet is a user-agent sheet in Blitz. Here it goes into a
// cascade layer, which gives the same precedence against the book's CSS:
// below its normal declarations, above its !important ones.
const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright');

(async () => {
  const [doc, css, png, json] = process.argv.slice(2);
  if (!json) {
    console.error('usage: chromium.cjs DOC.xhtml READER.css OUT.png OUT.json');
    process.exit(2);
  }
  const browser = await chromium.launch();
  const page = await browser.newPage({ viewport: { width: 364, height: 800 }, deviceScaleFactor: 2 });
  await page.goto('file://' + path.resolve(doc));
  await page.addStyleTag({ content: `@layer reader { ${fs.readFileSync(css, 'utf8')} }` });
  await page.evaluate(() => document.fonts.ready);
  const sections = await page.$$eval('section[id]', (els) =>
    els.map((e) => {
      const r = e.getBoundingClientRect();
      return { id: e.id, top: r.top + window.scrollY, height: r.height };
    }),
  );
  // As wide as the viewport: content overflowing to the right is cut, as in the reader.
  const height = await page.evaluate(() => document.documentElement.scrollHeight);
  await page.screenshot({ path: png, fullPage: true, clip: { x: 0, y: 0, width: 364, height } });
  fs.writeFileSync(json, JSON.stringify(sections, null, 0).replace(/},{/g, '},\n{') + '\n');
  await browser.close();
})();

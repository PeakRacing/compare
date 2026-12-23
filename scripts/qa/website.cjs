// Run after python scripts/website.py --offline, with playwright-core on NODE_PATH.
const { chromium } = require('playwright-core');
const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { createServer } = require('node:http');
const { join } = require('node:path');

const server = createServer((req,res) => {
  const name = req.url.split('/compare/')[1] ?? 'missing';
  if (!['','style.css','icon.png','app.js','versions.js'].includes(name)) return res.writeHead(404).end();
  res.setHeader('Content-Type', name.endsWith('js') ? 'text/javascript' :
    name.endsWith('css') ? 'text/css' : name ? 'image/png' : 'text/html');
  res.end(readFileSync(join(__dirname,'../../.tmp/pages',name || 'index.html')));
});
const file = {size:123456,ext:'.exe',url:'https://example.org/package'};
const fixture = [{tag:'v1.0.0',date:'2026-01-01',url:'#changes',notes:{zh:'示例',en:'Example'},
  files:{windows:{installer:file,portable:{...file,url:'https://example.org/portable'},hashes:file}}}];

async function test(browser,width,locale) {
  const page=await browser.newPage({locale, viewport:{width,height:900},reducedMotion:'reduce',
    userAgent:'Mozilla/5.0 (Windows NT 10.0; Win64; x64)'});
  const errors=[];
  page.on('pageerror',err=>errors.push(err.message));
  const url='http://127.0.0.1:'+server.address().port+'/compare/';
  await page.goto(url);
  const check=async()=>assert.deepEqual(await page.evaluate(()=>[...document.querySelectorAll('body,main,nav,figure,.pair>div,.player')].filter(el=>el.scrollWidth>el.clientWidth+1).map(el=>el.outerHTML.slice(0,80))),[]);
  assert.equal(await page.locator('html').getAttribute('lang'),locale==='zh-CN'?'zh-CN':'en');
  await check();
  const rows=await page.locator('nav a[href^="#"]').evaluateAll(nodes=>nodes.map(n=>n.offsetTop));
  assert.equal(new Set(rows).size,1);
  await page.route('**/versions.js', route=>route.fulfill({contentType:'text/javascript',body:'window.compareReleases='+JSON.stringify(fixture)}));
  await page.reload();
  assert.equal(await page.locator('#primary a').count(),2);
  assert.equal(await page.locator('#primary a').last().getAttribute('href'),file.url.replace('package','portable'));
  assert.equal(await page.locator('.package a').count(),3);
  await check();
  if(process.env.SITE_PREVIEW)await page.screenshot({path:'.tmp/web-'+width+'.png'});
  await page.click('#theme');
  await page.click('#language');
  await check();
  const language=locale==='zh-CN'?'en':'zh-CN';
  await page.reload();
  assert.equal(await page.locator('html').getAttribute('lang'),language);
  assert.equal(await page.evaluate(()=>document.documentElement.style.colorScheme),'dark');
  await page.click('#play');
  await page.waitForFunction(()=>document.querySelectorAll('.diff').length===1);
  await page.click('#play');
  const pos=await page.locator('time').textContent();
  await page.click('#language');
  assert.equal(await page.locator('time').textContent(),pos);
  await page.click('#play');
  await page.waitForFunction(()=>document.querySelectorAll('.diff').length===0);
  await page.click('#restart');
  assert.equal(await page.locator('.diff').count(),2);
  assert.deepEqual(errors,[]);
  console.log(width,locale,'OK');
}
(async()=>{
  await new Promise(done=>server.listen(0,'127.0.0.1',done));
  const browser=await chromium.launch();
  try { await Promise.all([[320,'zh-CN'],[390,'en-US'],[1024,'en-US'],[1440,'zh-CN']].map(args=>test(browser,...args))); }
  finally { await browser.close(); }
})().catch(e=>{console.error(e);process.exitCode=1}).finally(()=>server.close());

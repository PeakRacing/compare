'use strict';
const $ = selector => document.querySelector(selector);
const all = selector => [...document.querySelectorAll(selector)];
const read = key => { try { return localStorage.getItem('compare-' + key); } catch { return null; } };
function save(key, value) {
  try { localStorage.setItem('compare-' + key, value); } catch { /* Private browsing */ }
}
let language = read('language') || (/^zh\b/i.test(navigator.language) ? 'zh' : 'en');
const t = (zh, en) => language === 'zh' ? zh : en;
const labels = all('[data-en]').map(el => [el, el.innerHTML]);
const releases = window.compareReleases || [];
const platforms = {windows:'Windows x64', macos:'macOS ARM64', linux:'Ubuntu 24.04 x64'};
const system = /Android|iPhone|iPad/.test(navigator.userAgent) ? null :
  /Windows/.test(navigator.userAgent) ? 'windows' : /Macintosh/.test(navigator.userAgent) ? 'macos' :
  /Linux/.test(navigator.userAgent) ? 'linux' : null;

function element(parent, tag, text = '', cls = '') {
  const el = document.createElement(tag);
  el.textContent = text;
  el.className = cls;
  parent.append(el);
  return el;
}

function downloads() {
  const primary = $('#primary'), list = $('#packages'), history = $('#history');
  [primary, list, history, $('#platform')].forEach(el => el.replaceChildren());
  for (const [os, name] of Object.entries(platforms)) {
    const release = releases.find(item => item.files[os]);
    const row = element(list, 'article', '', 'package');
    const heading = element(row, 'div');
    element(heading, 'h3', name);
    if (!release) {
      element(row, 'span', t('即将推出','Coming soon'));
      continue;
    }
    const {installer, portable, hashes} = release.files[os];
    const version = release.tag + ' · ' + release.date;
    element(heading, 'small', version);
    for (const [file, title] of [[installer,t('下载安装版','Download installer')],[portable,t('下载便携版','Get portable')]]) {
      const link = element(row, 'a', title);
      link.href = file.url;
      element(link, 'small', file.ext + ' · ' + (file.size / 1048576).toFixed(1) + ' MiB');
      if (os === system) {
        element(primary, 'a', title + ' ↓', file === installer ? 'action' : '').href = file.url;
        $('#platform').textContent = name + ' · ' + version;
      }
    }
    element(row, 'a', 'SHA-256').href = hashes.url;
  }
  if (!primary.childElementCount) {
    element(primary,'a',t('查看所有下载 ↓','View downloads ↓'),'action').href = '#downloads';
    if (system) $('#platform').textContent = platforms[system] + t(' 即将推出',' coming soon');
  }
  if (!releases.length) element(history,'p',t('首个公开版本准备中。','First release in preparation.'));
  for (const release of releases) {
    const row = element(history, 'article');
    element(row,'a',release.tag + ' ↗').href = release.url;
    element(row,'small',release.date);
    element(row,'p',release.notes[language]);
  }
}

const motion = matchMedia('(prefers-reduced-motion: reduce)');
const demo = $('.stage');
let paused = motion.matches, elapsed = 0, visible = true, timer, previous, lastFrame;
const captions = [
  ['两份配置文件，共两处差异。','Two files, two differences.'],
  ['将左侧网络设置复制到右侧。','Copy network settings to the right.'],
  ['两行一起更新，还剩一处差异。','Two lines updated. One change left.'],
  ['把右侧日志级别复制到左侧。','Copy the log level to the left.'],
  ['内容一致，改动尚未保存。','Both sides match. Changes are unsaved.']
];
function updateBlock(id, done, values) {
  $(id).classList.toggle('diff', !done);
  all(id + ' mark').forEach((el, i) => { el.textContent = values[i]; });
}
function draw() {
  const a = elapsed >= 4300, b = elapsed >= 8300;
  const cue = elapsed < 2050 ? 0 : !a ? 1 : elapsed < 6050 ? 2 : !b ? 3 : 4;
  if (cue !== lastFrame) {
    lastFrame = cue;
    $('#caption').textContent = t(...captions[cue]);
    $('#count').textContent = b ? t('内容一致','No differences') : a ? t('1 处差异','1 change') : t('2 处差异','2 changes');
    updateBlock('#network', a, a ? [15,2,15,2] : [15,2,30,4]);
    updateBlock('#logging', b, b ? ['warn','warn'] : ['info','warn']);
    $('.files div:first-child').classList.toggle('edited',b);
    $('.files div:last-child').classList.toggle('edited',a);
    all('i.active').forEach(el => el.classList.remove('active'));
  }
  const cursor = $('#cursor');
  cursor.style.display = (cue === 1 || cue === 3) && !motion.matches ? 'block' : 'none';
  if (cue === 1 || cue === 3) {
    const target = cue === 1 ? $('#network i') : $('#logging i:last-child');
    const dt = elapsed - (cue === 1 ? 2050 : 6050);
    target.classList.toggle('active', dt > 1300 || motion.matches);
    if (!motion.matches) {
      const offset = (cue === 1 ? 1 : -1) * Math.pow(Math.max(0,1-dt/1300),3);
      const box = target.getBoundingClientRect(), editor = $('.editor').getBoundingClientRect();
      cursor.style.transform = 'translate(' + (box.x+13-editor.x-editor.width/2+offset*90) + 'px,' +
        (box.y+13-editor.y-offset*40) + 'px) scale(' + (dt>1950?0.8:1) + ')';
    }
  }
  $('.track div').style.transform = 'scaleX(' + elapsed/12000 + ')';
  const clock = '0:' + String(Math.floor(elapsed/1000)).padStart(2,'0') + ' / 0:12';
  if ($('time').textContent !== clock) $('time').textContent = clock;
}
function tick(now) {
  if (previous && now - previous < 32) {
    timer = requestAnimationFrame(tick);
    return;
  }
  if (previous) elapsed = (elapsed + now - previous) % 12000;
  previous = now;
  draw();
  timer = requestAnimationFrame(tick);
}
function sync() {
  cancelAnimationFrame(timer);
  previous = null;
  $('#play').textContent = paused ? t('▶ 播放','▶ Play') : t('Ⅱ 暂停','Ⅱ Pause');
  draw();
  if (!paused && visible && !document.hidden) timer = requestAnimationFrame(tick);
}
$('#play').onclick = () => { paused = !paused; sync(); };
$('#restart').onclick = () => { elapsed = 0; paused = false; sync(); };
new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; sync(); }).observe(demo);
document.addEventListener('visibilitychange', sync);
motion.onchange = () => { paused = motion.matches; sync(); };
window.addEventListener('resize', draw);

function render() {
  document.documentElement.lang = t('zh-CN','en');
  document.title = t('Compare · 文件比较与合并','Compare · File comparison and merge');
  for (const [el, zh] of labels) el.innerHTML = t(zh,el.dataset.en);
  $('#language').textContent = t('English','中文');
  $('#theme').setAttribute('aria-label',t('切换主题','Toggle theme'));
  $('figure').setAttribute('aria-label',t('比较演示','Comparison demo'));
  downloads();
  lastFrame = null;
  sync();
}
$('#language').onclick = () => {
  language = t('en','zh');
  save('language',language);
  render();
};
const scheme = document.documentElement.style;
scheme.colorScheme = read('theme') || 'light dark';
$('#theme').onclick = () => {
  const dark = scheme.colorScheme === 'dark' ||
    (scheme.colorScheme === 'light dark' && matchMedia('(prefers-color-scheme: dark)').matches);
  scheme.colorScheme = dark ? 'light' : 'dark';
  save('theme',scheme.colorScheme);
};
render();

/**
 * 从外部启动应用：确认能打开，并测启动时间与内存。用独立的数据目录，不影响正在使用的 PeekIDE。
 *   node scripts/measure.mjs <可执行文件> [--runs 5] [--project <目录>] [--idle 5] [--json <文件>]
 *   --project sample 现建一个固定大小的样例仓库，各机器之间才好比较
 *   --shot <文件> 整个屏幕的截图；另外再启动一次，确认工具窗口能放进独立的系统窗口，截图名加 -panel
 * steps：setup 为后端准备好、page 为开始加载页面（都从进程启动算起），其余从开始加载页面算起。
 * 启动时间：从创建进程到界面画出第一帧。第一次要新建网页数据目录，单独列出，其余取中位数。内存：静置若干秒后，本程序与它的网页进程的私有内存之和。
 */
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const args = process.argv.slice(2);
const opt = (name, fallback) => {
  const i = args.indexOf(`--${name}`);
  return i < 0 ? fallback : args.splice(i, 2)[1];
};
const runs = Number(opt('runs', 5));
const idle = Number(opt('idle', 5));
let project = opt('project');
const json = opt('json');
// 整个屏幕的截图，只在流水线的机器上用。
const shotFile = opt('shot');
const shot = process.env.CI ? shotFile : undefined;
const limit = Number(opt('timeout', 90));
const exe = path.resolve(args[0] ?? '');
if (!fs.existsSync(exe)) throw new Error('usage: measure.mjs <executable> [--runs N] [--project dir] [--idle seconds] [--json file]');
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const median = (v) => v.toSorted((a, b) => a - b)[Math.floor(v.length / 2)];
const out = (cmd, a) => execFileSync(cmd, a, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'], maxBuffer: 1 << 26 });

/** 全部进程：[{ pid, ppid, name, bytes }]。各系统都取“只属于这个进程”的内存，加起来不会重复计算共享部分。 */
function processes() {
  if (process.platform === 'win32') {
    const script = 'Get-CimInstance Win32_Process | ForEach-Object { "$($_.ProcessId) $($_.ParentProcessId) $($_.PrivatePageCount) $($_.Name)" }';
    return out('powershell', ['-NoProfile', '-Command', script]).split(/\r?\n/).filter(Boolean).map((l) => {
      const [pid, ppid, bytes, ...name] = l.split(' ');
      return { pid: +pid, ppid: +ppid, bytes: +bytes, name: name.join(' ') };
    });
  }
  return out('ps', ['-axo', 'pid=,ppid=,rss=,comm=']).split('\n').filter(Boolean).map((l) => {
    const [pid, ppid, rss, ...name] = l.trim().split(/\s+/);
    let bytes = +rss * 1024;
    if (process.platform === 'linux')
      try {
        const m = fs.readFileSync(`/proc/${pid}/smaps_rollup`, 'utf8');
        bytes = [...m.matchAll(/^Private_(?:Clean|Dirty):\s+(\d+)/gm)].reduce((s, x) => s + x[1] * 1024, 0);
      } catch {
        // 不是自己的进程，读不到。
      }
    return { pid: +pid, ppid: +ppid, bytes, name: name.join(' ') };
  });
}

/** 应用自身、它的后代，以及 macOS 上由系统代为启动的网页进程。 */
function family(root, before) {
  const all = processes();
  const ids = new Set([root]);
  for (let grew = true; grew; ) {
    grew = false;
    for (const p of all) if (ids.has(p.ppid) && !ids.has(p.pid)) grew = !!ids.add(p.pid);
  }
  return all.filter((p) => ids.has(p.pid) || (process.platform === 'darwin' && /com\.apple\.WebKit/.test(p.name) && !before.has(p.pid)));
}

function capture(file) {
  const ps = `Add-Type -AssemblyName System.Drawing,System.Windows.Forms; $s=[Windows.Forms.Screen]::PrimaryScreen.Bounds; $b=New-Object Drawing.Bitmap $s.Width,$s.Height; [Drawing.Graphics]::FromImage($b).CopyFromScreen(0,0,0,0,$b.Size); $b.Save('${file}')`;
  try {
    if (process.platform === 'win32') out('powershell', ['-NoProfile', '-Command', ps]);
    else if (process.platform === 'darwin') out('screencapture', ['-x', file]);
    else out('import', ['-window', 'root', file]);
  } catch (e) {
    console.log(`no screenshot: ${e.message.split('\n')[0]}`);
  }
}

/** 300 个文件、40 次提交的仓库。 */
function sample(dir) {
  // Windows 版 git 打不开 \\.\nul，用一个真的空文件。
  const empty = `${dir}.gitconfig`;
  fs.writeFileSync(empty, '');
  const git = (...a) => execFileSync('git', ['-c', 'gc.auto=0', '-c', 'maintenance.auto=false', ...a], { cwd: dir, stdio: ['ignore', 'ignore', 'inherit'], env: { ...process.env, GIT_CONFIG_GLOBAL: empty, GIT_CONFIG_NOSYSTEM: '1', GIT_AUTHOR_NAME: 'Sample', GIT_AUTHOR_EMAIL: 's@example.com', GIT_COMMITTER_NAME: 'Sample', GIT_COMMITTER_EMAIL: 's@example.com' } });
  fs.mkdirSync(dir, { recursive: true });
  git('init', '-q', '-b', 'main');
  for (let c = 0; c < 40; c++) {
    for (let f = 0; f < 300; f += c ? 60 : 1) {
      const p = path.join(dir, `src/module${f % 12}/file${f}.ts`);
      fs.mkdirSync(path.dirname(p), { recursive: true });
      fs.writeFileSync(p, Array.from({ length: 80 }, (_, i) => `export const value${i} = ${i * f + (i === c ? c : 0)};`).join('\n') + '\n');
    }
    git('add', '-A');
    git('commit', '-q', '--no-gpg-sign', '-m', `Change ${c}`);
  }
  fs.appendFileSync(path.join(dir, 'src/module0/file0.ts'), '// local change\n');
  return dir;
}

/** 上次退出时查找窗口在独立窗口里：再启动时应当照样开出来，并且各自都画出了内容。 */
async function withPanel(dir) {
  const file = path.join(dir, 'data', 'settings.json');
  const s = JSON.parse(fs.readFileSync(file, 'utf8'));
  s.ui = { ...s.ui, [`layout.visible:${s.ui['shell.lastProject']}`]: { search: true, commit: true, git: true }, 'layout.viewMode': { search: 'window' }, 'layout.window.search': { x: 60, y: 60, w: 620, h: 380 } };
  fs.writeFileSync(file, JSON.stringify(s));
  return once(dir, { panel: true });
}

async function once(dir, { panel = false } = {}) {
  const ready = path.join(dir, 'ready');
  fs.rmSync(ready, { force: true });
  const before = new Set(process.platform === 'darwin' ? processes().map((p) => p.pid) : []);
  const start = performance.now();
  const app = spawn(exe, project ? [path.resolve(project)] : [], { env: { ...process.env, PEEKIDE_DATA_DIR: path.join(dir, 'data'), PEEKIDE_READY_FILE: ready }, stdio: ['ignore', 'pipe', 'pipe'] });
  let log = '';
  let exited = null;
  app.stdout.on('data', (d) => (log += d));
  app.stderr.on('data', (d) => (log += d));
  const exited_ = new Promise((r) => app.once('exit', (code, signal) => r((exited = `${code ?? signal}`))));
  try {
    while (!fs.existsSync(ready)) {
      if (exited !== null) throw new Error(`exited with ${exited} before the window was ready\n${log.slice(-3000)}`);
      if (performance.now() - start > limit * 1000) throw new Error(`the window was not ready after ${limit} s\n${log.slice(-3000)}`);
      await sleep(5);
    }
    const startMs = Math.round(performance.now() - start);
    if (panel)
      while (!JSON.parse(fs.readFileSync(ready, 'utf8')).window.startsWith('panel-')) {
        if (performance.now() - start > limit * 1000) throw new Error(`the panel window was not ready after ${limit} s\n${log.slice(-3000)}`);
        await sleep(50);
      }
    const { setup, page, marks } = JSON.parse(fs.readFileSync(ready, 'utf8'));
    await sleep(idle * 1000);
    if (exited !== null) throw new Error(`exited with ${exited} while idle\n${log.slice(-3000)}`);
    const picture = shot && (panel ? shot.replace(/(\.\w+)$/, '-panel$1') : shot);
    if (picture && !fs.existsSync(picture)) capture(path.resolve(picture));
    const list = family(app.pid, before);
    return { startMs, steps: { setup, page, ...marks }, memoryMb: Math.round(list.reduce((s, p) => s + p.bytes, 0) / 1048576), ownMb: Math.round((list.find((p) => p.pid === app.pid)?.bytes ?? 0) / 1048576), processes: list.length };
  } finally {
    if (exited === null) {
      if (process.platform === 'win32') try { out('taskkill', ['/T', '/F', '/PID', String(app.pid)]); } catch { /* 已经退出 */ }
      else app.kill('SIGKILL');
    }
    await exited_;
    await sleep(500);
  }
}

const results = [];
const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'peekide-measure-'));
if (project === 'sample') project = sample(path.join(dir, 'sample'));
const first = await once(dir);
console.log('first', JSON.stringify(first));
for (let i = 0; i < runs; i++) {
  results.push(await once(dir));
  console.log(`#${i + 1}`, JSON.stringify(results.at(-1)));
}
if (shotFile) console.log('panel', JSON.stringify(await withPanel(dir)));
const summary = {
  platform: `${process.platform}-${process.arch}`, cpus: os.cpus().length, runs, firstStartMs: first.startMs,
  startMs: median(results.map((r) => r.startMs)), memoryMb: median(results.map((r) => r.memoryMb)), ownMb: median(results.map((r) => r.ownMb)), processes: median(results.map((r) => r.processes)),
};
console.log(JSON.stringify(summary));
// 在 GitHub 上运行时写进这次运行的摘要页，各平台一眼可比。
if (process.env.GITHUB_STEP_SUMMARY)
  fs.appendFileSync(process.env.GITHUB_STEP_SUMMARY, `| Platform | First start | Start | Memory | Processes |\n| --- | --- | --- | --- | --- |\n| ${summary.platform} | ${summary.firstStartMs} ms | ${summary.startMs} ms | ${summary.memoryMb} MB | ${summary.processes} |\n`);
// 网页进程要过一会儿才放开自己的文件；实在删不掉也不影响结果，它们在临时目录里。
for (let left = 20; left && fs.existsSync(dir); left--)
  try {
    fs.rmSync(dir, { recursive: true, force: true });
  } catch {
    await sleep(300);
  }
if (json) fs.writeFileSync(json, JSON.stringify(summary, null, 2) + '\n');

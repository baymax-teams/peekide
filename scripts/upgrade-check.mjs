/**
 * 从改名前的 SlimStudio 升级上来：装上公开的旧版、用过一次，再照更新程序的做法换成新版，确认只剩一个程序、东西都在。
 * 会往系统里装东西，只在流水线的机器上用。
 *   node scripts/upgrade-check.mjs <新包所在的 bundle 目录>
 */
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

if (!process.env.CI) throw new Error('只在流水线的机器上运行');
const OLD = '0.6.3';
const bundle = path.resolve(process.argv[2]);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const out = (cmd, a, o = {}) => (execFileSync(cmd, a, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], ...o }) ?? '').trim();
const until = async (what, f, seconds = 60) => {
  for (const end = Date.now() + seconds * 1000; ; await sleep(400)) {
    const v = await f();
    if (v) return v;
    if (Date.now() > end) throw new Error(`等不到：${what}`);
  }
};
const check = (what, ok) => {
  if (!ok) throw new Error(`不对：${what}`);
  console.log('ok', what);
};
const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'upgrade check-')));
const find = (sub, end) => {
  const d = path.join(bundle, sub);
  return path.join(d, fs.readdirSync(d).find((f) => f.endsWith(end)));
};
async function download(name) {
  const to = path.join(dir, name);
  for (let i = 1; ; i++) {
    try {
      const r = await fetch(`https://github.com/baymax-teams/slimstudio/releases/download/v${OLD}/${name}`);
      if (!r.ok) throw new Error(`${r.status} ${name}`);
      fs.writeFileSync(to, Buffer.from(await r.arrayBuffer()));
      return to;
    } catch (e) {
      // 流水线机器连 GitHub 有时断上一两分钟（0.7.3 的正式打包就碰到过）。
      if (i === 7) throw e;
      await sleep(Math.min(60_000, 5000 * 2 ** (i - 1)));
    }
  }
}

const data = { win32: process.env.APPDATA, darwin: path.join(os.homedir(), 'Library/Application Support'), linux: path.join(os.homedir(), '.local/share') }[process.platform];
const [oldData, newData] = ['dev.slimstudio.desktop', 'dev.peekide.desktop'].map((n) => path.join(data, n));
const KEPT = { 'settings.json': '{"appearance":{"theme":"dark"}}', 'projects/demo/run.json': '{"configurations":[]}', 'tools/demo/program.txt': 'x' };
/** 用过旧版的样子。 */
function used() {
  for (const [f, text] of Object.entries(KEPT)) {
    fs.mkdirSync(path.dirname(path.join(oldData, f)), { recursive: true });
    fs.writeFileSync(path.join(oldData, f), text);
  }
}
async function carriedOver() {
  await until('设置和项目带过来', () => Object.keys(KEPT).every((f) => fs.existsSync(path.join(newData, f))));
  check('设置还是原来的', JSON.parse(fs.readFileSync(path.join(newData, 'settings.json'), 'utf8')).appearance.theme === 'dark');
  check('旧的设置留着', fs.existsSync(path.join(oldData, 'settings.json')));
}

async function windows() {
  const ps = (s) => out('powershell', ['-NoProfile', '-Command', `[Console]::OutputEncoding=[Text.Encoding]::UTF8; ${s}; exit 0`]);
  const get = (k, n = '') => ps(`$k = Get-Item -LiteralPath 'Registry::HKEY_CURRENT_USER\\${k}' -ErrorAction SilentlyContinue; if ($k) { $k.GetValue('${n}') }`);
  const has = (k) => ps(`Test-Path -LiteralPath 'Registry::HKEY_CURRENT_USER\\${k}'`) === 'True';
  const uninstall = (n) => `Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\${n}`;
  const userPath = () => get('Environment', 'Path').split(';').map((p) => p.toLowerCase());
  const [desktop, menu] = ps("[Environment]::GetFolderPath('Desktop'); [Environment]::GetFolderPath('Programs')").split(/\r?\n/);
  const before = userPath().join(';');
  const setup = await download(`SlimStudio_${OLD}_windows-${process.arch === 'arm64' ? 'aarch64' : 'x86_64'}-setup.exe`);
  const fresh = find('nsis', '-setup.exe');
  // 一次装在自己选的位置，桌面图标留着；一次装在默认位置，桌面图标删掉了。
  for (const [home, icon] of [['C:\\My Tools\\SlimStudio', true], ['', false]]) {
    console.log(`\n== ${home || '默认位置'}`);
    fs.rmSync(newData, { recursive: true, force: true });
    // NSIS 的 /D 必须在最后，而且不能带引号。
    out(setup, ['/S', ...(home ? [`/D=${home}`] : [])], { windowsVerbatimArguments: true });
    const was = get(uninstall('SlimStudio'), 'InstallLocation').replaceAll('"', '');
    check(`旧版装在 ${was}`, fs.existsSync(path.join(was, 'slimstudio.exe')) && (!home || was === home));
    spawn(path.join(was, 'slimstudio.exe'), [], { stdio: 'ignore', detached: true }).unref();
    await until('旧版登记好', () => has('Software\\Classes\\SlimStudio.File') && userPath().includes(was.toLowerCase()));
    ps('Stop-Process -Name slimstudio -Force');
    await sleep(1500);
    used();
    if (!icon) fs.rmSync(path.join(desktop, 'SlimStudio.lnk'), { force: true });
    check('旧版的快捷方式', fs.existsSync(path.join(menu, 'SlimStudio.lnk')) && fs.existsSync(path.join(desktop, 'SlimStudio.lnk')) === icon);

    // 与更新程序给的参数一样。
    out(fresh, ['/P', '/R', '/UPDATE', '/ARGS'], { windowsVerbatimArguments: true });
    const now = path.join(path.dirname(was), 'PeekIDE');
    check(`新版装在旁边：${now}`, fs.existsSync(path.join(now, 'peekide.exe')) && get(uninstall('PeekIDE'), 'InstallLocation').replaceAll('"', '') === now);
    console.log('旧目录里剩下', fs.existsSync(was) ? fs.readdirSync(was) : '没有了', '卸载登记', has(uninstall('SlimStudio')));
    check('旧程序没了', !fs.existsSync(was) && !has(uninstall('SlimStudio')));
    check('开始菜单换成新的', fs.existsSync(path.join(menu, 'PeekIDE.lnk')) && !fs.existsSync(path.join(menu, 'SlimStudio.lnk')));
    check(`桌面图标${icon ? '换成新的' : '没有多出来'}`, fs.existsSync(path.join(desktop, 'PeekIDE.lnk')) === icon && !fs.existsSync(path.join(desktop, 'SlimStudio.lnk')));
    await until('更新完自己打开', () => ps('(Get-Process peekide -ErrorAction SilentlyContinue).Path') === path.join(now, 'peekide.exe'));
    await carriedOver();
    await until('登记换成新的', () => has('Software\\Classes\\PeekIDE.File') && userPath().includes(now.toLowerCase()));
    check('旧的登记清掉了', !has('Software\\Classes\\SlimStudio.File') && !has('Software\\Classes\\slimstudio') && !has('Software\\SlimStudio\\Capabilities') && !userPath().includes(was.toLowerCase()));

    ps('Stop-Process -Name peekide -Force');
    await sleep(1500);
    out(path.join(now, 'uninstall.exe'), ['/S']);
    await until('卸载完', () => !fs.existsSync(path.join(now, 'peekide.exe')));
    check('卸载后什么都没留下', userPath().join(';') === before && !has('Software\\Classes\\peekide'));
  }
}

async function macos() {
  const [was, now] = ['/Applications/SlimStudio.app', '/Applications/PeekIDE.app'];
  // 前一步检查用新版打开过一次；它的数据目录在，就不会再从旧的搬。
  for (const a of [was, now, newData]) fs.rmSync(a, { recursive: true, force: true });
  const dmg = await download(`SlimStudio_${OLD}_macos-${process.arch === 'arm64' ? 'aarch64' : 'x86_64'}.dmg`);
  const mount = path.join(dir, 'mount');
  out('hdiutil', ['attach', dmg, '-nobrowse', '-readonly', '-mountpoint', mount]);
  out('ditto', [path.join(mount, 'SlimStudio.app'), was]);
  out('hdiutil', ['detach', mount]);
  used();
  // 更新程序把整个包的内容换掉，名字不动，再用 open 打开。
  fs.rmSync(path.join(was, 'Contents'), { recursive: true });
  out('ditto', [path.join(find('macos', '.app'), 'Contents'), path.join(was, 'Contents')]);
  out('open', ['-n', '-g', was]);
  await until('应用改了名字', () => fs.existsSync(now) && !fs.existsSync(was));
  const running = () => out('sh', ['-c', 'ps -axo command= | grep "/Contents/MacOS/peekide" | grep -v grep || true']);
  await until('从新位置打开', () => running().startsWith(`${now}/Contents/MacOS/peekide`));
  await carriedOver();
  await sleep(2000);
  check('只有一个进程', running().split('\n').length === 1);
  out('codesign', ['--verify', '--deep', now]);
  out('pkill', ['-f', 'PeekIDE.app/Contents/MacOS']);
}

async function linux() {
  const [deb, rpm] = await Promise.all(['deb', 'rpm'].map((e) => download(`SlimStudio_${OLD}_linux-x86_64.${e}`)));
  const root = (...a) => out('sudo', a, { stdio: ['ignore', 'inherit', 'inherit'] });
  root('apt-get', 'install', '-y', deb);
  check('旧版装好', fs.existsSync('/usr/bin/slimstudio'));
  // 更新程序用的就是 dpkg -i。
  root('dpkg', '-i', find('deb', '.deb'));
  const installed = out('sh', ['-c', "dpkg-query -W -f '${Package} ${db:Status-Abbrev}\\n' | grep -E '^(slim-studio|peek-ide) ' || true"]);
  console.log(installed);
  check('只剩新的包', /^peek-ide ii/m.test(installed) && !/^slim-studio ii/m.test(installed));
  check('程序换成新的', fs.existsSync('/usr/bin/peekide') && !fs.existsSync('/usr/bin/slimstudio'));
  used();
  const app = spawn('/usr/bin/peekide', [], { stdio: 'inherit' });
  await carriedOver();
  app.kill('SIGKILL');
  root('dpkg', '-r', 'peek-ide');

  fs.copyFileSync(rpm, path.join(dir, 'old.rpm'));
  fs.copyFileSync(find('rpm', '.rpm'), path.join(dir, 'new.rpm'));
  const names = out('docker', ['run', '--rm', '-v', `${dir}:/p:ro`, 'fedora:latest', 'sh', '-c', 'rpm -i --nodeps --nosignature /p/old.rpm && rpm -U --nodeps --nosignature /p/new.rpm && rpm -qa --qf "%{NAME}\\n" | grep -iE "slim|peek"']);
  console.log(names);
  check('rpm 也只剩新的包', /^peek-?ide$/i.test(names));
}

await { win32: windows, darwin: macos, linux }[process.platform]();
console.log('全部通过');
process.exit(0);

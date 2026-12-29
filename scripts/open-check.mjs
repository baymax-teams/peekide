/**
 * 真正装上应用，从系统里打开文件：确认登记生效、交给已有的窗口、没有连带打开上次的项目，卸载后清干净。
 * 会往系统里装东西，只在流水线的机器上用。
 *   node scripts/open-check.mjs <安装包：setup.exe | .app 目录 | .deb> <可执行文件，仅 Linux 用>
 */
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

if (!process.env.CI) throw new Error('只在流水线的机器上运行');
const [pkg, linuxExe] = process.argv.slice(2).map((p) => path.resolve(p));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const out = (cmd, a, o = {}) => execFileSync(cmd, a, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], ...o }).trim();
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

const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'open check-')));
const [a, b, c] = ['Order 订单.java', 'note.md', 'main.go'].map((n) => path.join(dir, n));
for (const f of [a, b, c]) fs.writeFileSync(f, Array.from({ length: 30 }, (_, i) => `line ${i + 1}`).join('\n'));
const ready = path.join(dir, 'ready');
const report = () => (fs.existsSync(ready) ? JSON.parse(fs.readFileSync(ready, 'utf8')) : null);
const link = (f, line) => `peekide://open?file=${encodeURIComponent(f)}&line=${line}`;

/** 列出系统推荐用来打开某种文件的程序：显示名与路径。 */
const HANDLERS = `param([string]$ext)
Add-Type -TypeDefinition @'
using System; using System.Collections.Generic; using System.Runtime.InteropServices;
[ComImport, Guid("F04061AC-1659-4a3f-A954-775AA57FC083"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)] public interface IAssocHandler { void GetName([MarshalAs(UnmanagedType.LPWStr)] out string s); void GetUIName([MarshalAs(UnmanagedType.LPWStr)] out string s); }
[ComImport, Guid("973810ae-9599-4b88-9e4d-6ee98c9552da"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)] public interface IEnumAssocHandlers { [PreserveSig] int Next(int n, out IAssocHandler h, out int got); }
public static class Handlers {
  [DllImport("shell32.dll", CharSet = CharSet.Unicode, PreserveSig = false)] static extern void SHAssocEnumHandlers(string ext, int filter, out IEnumAssocHandlers e);
  public static string[] List(string ext) { IEnumAssocHandlers e; SHAssocEnumHandlers(ext, 1, out e); var l = new List<string>(); IAssocHandler h; int got; while (e.Next(1, out h, out got) == 0 && got == 1) { string a, b; h.GetName(out a); h.GetUIName(out b); l.Add(b + " " + a); } return l.ToArray(); }
}
'@
[Console]::OutputEncoding = [Text.Encoding]::UTF8
[Handlers]::List($ext)
`;

/** 双击某种文件时系统会用哪个程序，一行一种。 */
const DEFAULTS = `param([string]$exts)
Add-Type -Namespace W -Name A -MemberDefinition '[DllImport("shlwapi.dll", CharSet=CharSet.Unicode)] static extern int AssocQueryStringW(int f, int s, string a, string e, System.Text.StringBuilder o, ref uint n); public static string Get(string ext) { uint n = 2048; var b = new System.Text.StringBuilder(2048); return AssocQueryStringW(0, 1, ext, null, b, ref n) == 0 ? b.ToString() : "-"; }'
[Console]::OutputEncoding = [Text.Encoding]::UTF8
foreach ($e in $exts.Split(',')) { "$e $([W.A]::Get($e))" }
`;

/** 与 AI 工具的用法一样：启动 peekide mcp，一行一条消息。设置里没打开，应当说明去哪里打开。 */
const talk = (exe, env = {}) => execFileSync(exe, ['mcp'], { encoding: 'utf8', timeout: 20000, env: { ...process.env, ...env }, input: [{ id: 1, method: 'initialize', params: {} }, { id: 2, method: 'tools/call', params: { name: 'list_projects' } }].map((m) => `${JSON.stringify({ jsonrpc: '2.0', ...m })}\n`).join('') });

/** 窗口先画出来再告诉我们；标签说明是单文件窗口。 */
const looseWindow = async () => check('用单文件窗口打开', (await until('窗口就绪', report)).window.startsWith('files-'));

async function windows() {
  const ps = (s) => out('powershell', ['-NoProfile', '-Command', `[Console]::OutputEncoding=[Text.Encoding]::UTF8; ${s}; exit 0`]);
  const get = (k, n = '') => ps(`$k = Get-Item -LiteralPath 'Registry::HKEY_CURRENT_USER\\${k}' -ErrorAction SilentlyContinue; if ($k) { $k.GetValue('${n}') }`);
  const has = (k, n) => ps(`$k = Get-Item -LiteralPath 'Registry::HKEY_CURRENT_USER\\${k}' -ErrorAction SilentlyContinue; [bool]($k -and $k.GetValueNames() -contains '${n}')`) === 'True';
  const titles = () => ps("(Get-Process peekide -ErrorAction SilentlyContinue | Where-Object MainWindowHandle -ne 0).MainWindowTitle -join '|'");
  // 双击时系统实际会用的程序。只看注册表里的默认值不够：那个值没变，双击也可能变成弹窗询问。
  const query = path.join(dir, 'default.ps1');
  fs.writeFileSync(query, DEFAULTS);
  const usual = () => out('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', query, '.md,.bat,.cmd,.py,.js,.java,.kt,.json,.conf,.txt']);
  const before = usual();
  console.log(before);
  const userPath = () => get('Environment', 'Path').split(';');
  const pathBefore = userPath();
  out(pkg, ['/S']);
  const home = get('Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\PeekIDE', 'InstallLocation').replaceAll('"', '');
  const exe = path.join(home, 'peekide.exe');
  check(`装在 ${home}`, fs.existsSync(exe));
  spawn(exe, ['--goto', `${a}:12:3`], { env: { ...process.env, PEEKIDE_READY_FILE: ready }, stdio: 'ignore', detached: true }).unref();
  await looseWindow();
  await until('标题是文件名', () => titles() === path.basename(a));
  await until('登记了打开方式', () => has('Software\\Classes\\.md\\OpenWithList\\peekide.exe', ''));
  check('登记的命令', get('Software\\Classes\\PeekIDE.File\\shell\\open\\command') === `"${exe}" "%1"`);
  await sleep(1500);
  const after = usual();
  if (after !== before) console.log(after);
  check('双击各类文件时用的程序都没变', after === before);
  await until('安装目录进了 PATH', () => userPath().includes(home));
  console.log('PATH', pathBefore, '->', userPath());
  check('PATH 里原来的都还在', pathBefore.every((p) => userPath().includes(p)));
  // AI 工具从 PATH 里找到它：正式版是窗口程序，标准输入输出也要能用。
  check('peekide mcp', talk('peekide', { PATH: `${home};${process.env.PATH}` }).includes('AI Access'));
  // 资源管理器右键的“打开方式”和 Qoder CN 的列表都来自这个接口，只列系统“推荐”的程序。
  const list = path.join(dir, 'handlers.ps1');
  fs.writeFileSync(list, HANDLERS);
  const offered = (ext) => out('powershell', ['-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', list, ext]).split(/\r?\n/);
  for (const ext of ['.md', '.java', '.go']) {
    const l = offered(ext);
    console.log(ext, l.join(' | '));
    check(`${ext} 的“打开方式”里有我们`, l.some((x) => x.toLowerCase().endsWith(exe.toLowerCase())));
  }
  // 资源管理器“打开方式”走的就是这条命令；交给已经开着的那一个。
  ps(`Start-Process -FilePath '${exe}' -ArgumentList '"${b}"'`);
  await until('第二个文件进了同一个窗口', () => titles() === path.basename(b));
  ps(`Start-Process '${link(c, 7)}'`);
  await until('链接也能打开', () => titles() === path.basename(c));
  check('只有一个进程', ps('(Get-Process peekide).Count') === '1');
  ps('Stop-Process -Name peekide -Force');
  await sleep(1500);
  out(path.join(home, 'uninstall.exe'), ['/S']);
  await until('卸载完', () => !fs.existsSync(exe));
  const left = ps(`@('Software\\Classes\\PeekIDE.File','Software\\Classes\\peekide','Software\\PeekIDE\\Capabilities','Software\\Classes\\Applications\\peekide.exe') | Where-Object { Test-Path "Registry::HKEY_CURRENT_USER\\$_" }`);
  check('卸载后 PATH 复原', userPath().join(';') === pathBefore.join(';'));
  check('卸载后没有留下登记', left === '' && !has('Software\\Classes\\.md\\OpenWithList\\peekide.exe', ''));
}

async function macos() {
  const app = '/Applications/PeekIDE.app';
  out('ditto', [pkg, app]);
  out('/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister', ['-f', app]);
  // 冷启动时文件由系统事件送来，可能比应用初始化还早。
  out('open', ['--env', `PEEKIDE_READY_FILE=${ready}`, '-a', app, a]);
  await looseWindow();
  fs.rmSync(ready);
  // 若连带打开了上次的项目或欢迎页，那个窗口准备好时会再写一次。
  await sleep(4000);
  check('冷启动只开了单文件窗口', !report());
  out('open', ['-a', app, b]);
  out('open', [link(c, 7)]);
  await sleep(4000);
  check('没有因此多开项目窗口', !report());
  out('screencapture', ['-x', 'screen-open.png']);
  // 退出全屏的动画做完以后，左上角给窗口按钮留的空位要恢复，不能让按钮盖住文字。
  const window = (s) => out('osascript', ['-e', `tell application "System Events" to tell process "PeekIDE" to ${s}`]);
  const corner = (name) => {
    const [x, y] = window('get position of window 1').split(', ');
    out('screencapture', ['-x', '-R', `${x},${y},360,44`, `screen-${name}.png`]);
    out('sips', ['-s', 'format', 'bmp', `screen-${name}.png`, '--out', path.join(dir, `${name}.bmp`)]);
    return fs.readFileSync(path.join(dir, `${name}.bmp`));
  };
  const was = corner('corner-before');
  for (const on of [true, false]) {
    window(`set value of attribute "AXFullScreen" of window 1 to ${on}`);
    await sleep(5000);
  }
  const now = corner('corner-after');
  const differ = was.length === now.length ? was.filter((v, i) => Math.abs(v - now[i]) > 40).length / was.length : 1;
  console.log('标题栏左侧的差别', differ);
  check('进出全屏后标题栏左侧与原来一样', differ < 0.02);
  const types = out('/usr/libexec/PlistBuddy', ['-c', 'Print CFBundleDocumentTypes', `${app}/Contents/Info.plist`]);
  // 设置里“安装 peekide 命令”放的就是这样一个链接。
  out('sudo', ['ln', '-sfn', `${app}/Contents/MacOS/peekide`, '/usr/local/bin/peekide']);
  check('peekide mcp', talk('/usr/local/bin/peekide').includes('AI Access'));
  check('声明了文件类型，且不抢默认', types.includes('public.source-code') && types.includes('Alternate') && !types.includes('Owner'));
  out('pkill', ['-f', 'PeekIDE.app/Contents/MacOS']);
}

async function linux() {
  out('dpkg-deb', ['-x', pkg, path.join(dir, 'deb')]);
  const apps = path.join(dir, 'deb/usr/share/applications');
  const entry = fs.readFileSync(path.join(apps, fs.readdirSync(apps)[0]), 'utf8');
  console.log(entry);
  check('声明了文件类型与链接', /MimeType=.*text\/x-java.*x-scheme-handler\/peekide/.test(entry));
  check('启动命令带上地址', /^Exec=.* %[UuFf]$/m.test(entry));
  check('装好就有 peekide 命令', fs.existsSync(path.join(dir, 'deb/usr/bin/peekide')));
  // 没有显示器的环境里也要能用。
  check('peekide mcp', talk(linuxExe, { DISPLAY: '' }).includes('AI Access'));
  const app = spawn(linuxExe, [`file://${encodeURI(a)}`], { env: { ...process.env, PEEKIDE_READY_FILE: ready, PEEKIDE_DATA_DIR: path.join(dir, 'data') }, stdio: 'inherit' });
  await looseWindow();
  await sleep(2500);
  out('import', ['-window', 'root', 'screen-open.png']);
  app.kill('SIGKILL');
}

await { win32: windows, darwin: macos, linux }[process.platform]();
console.log('全部通过');
process.exit(0);

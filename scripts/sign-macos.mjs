/**
 * macOS 安装包的签名与公证，在自己的电脑上运行（要有 gh、ssh、tar）：
 *   node scripts/sign-macos.mjs sign v0.6.0     一次做完：取回流水线编译的安装包，传到 Mac，签名、公证，传到草稿发布
 *
 * 密码在仓库的机密变量里，只有流水线拿得到，所以把那台 Mac 临时登记成仓库的运行机器，只接签名这一个任务（sign-macos.yml），做完就注销。
 * 这条路走不通时，改由人输一次密码：
 *   node scripts/sign-macos.mjs start v0.6.0    准备到输密码那一步，按提示连上 Mac 输入
 *   node scripts/sign-macos.mjs finish v0.6.0   取回签好的，核对后传到草稿发布，再让流水线补上更新签名与清单
 *
 * Mac 由环境变量 PEEKIDE_SIGN_HOST 指定（ssh 的主机名），工作目录为 PEEKIDE_SIGN_DIR；
 * 证书是哪一张写在那台 Mac 的 <工作目录>/identity.json，见 sign-macos.py。加 --rehearse 只演练，不用证书。
 */
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash, randomBytes } from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const REPO = 'baymax-teams/peekide';
const HOST = process.env.PEEKIDE_SIGN_HOST;
const DIR = process.env.PEEKIDE_SIGN_DIR ?? 'dev/peekide/sign';
const SESSION = 'slimsign';
const HERE = path.dirname(fileURLToPath(import.meta.url));

const args = process.argv.slice(2);
const rehearse = args.includes('--rehearse');
const [cmd, tag] = args.filter((a) => !a.startsWith('--'));
if (!['sign', 'start', 'finish'].includes(cmd) || !/^v\d+\.\d+\.\d+$/.test(tag ?? '') || !HOST || (cmd === 'sign' && rehearse)) {
  console.error('usage: PEEKIDE_SIGN_HOST=<ssh host> node scripts/sign-macos.mjs sign v1.2.3, or start|finish v1.2.3 [--rehearse]');
  process.exit(2);
}
const local = path.join(os.tmpdir(), `peekide-sign-${tag}`);
const remote = `${DIR}/${tag}`;

const gh = (...a) => execFileSync('gh', [...a, '-R', REPO], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
const api = (what, ...a) => execFileSync('gh', ['api', `repos/${REPO}/${what}`, ...a], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
const ssh = (script) => execFileSync('ssh', ['-o', 'BatchMode=yes', HOST, script], { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'] }).trim();
const sha = (f) => createHash('sha256').update(fs.readFileSync(f)).digest('hex');
/** 经由 tar 传一批文件：一条连接，路径不会被两边的系统各自解释。 */
function copy(from, to) {
  return new Promise((ok, no) => {
    const a = spawn(...from, { stdio: ['ignore', 'pipe', 'inherit'] });
    const b = spawn(...to, { stdio: ['pipe', 'inherit', 'inherit'] });
    a.stdout.pipe(b.stdin);
    a.on('error', no);
    b.on('error', no);
    let bad = false;
    a.on('close', (c) => (bad ||= c !== 0));
    b.on('close', (c) => (bad || c !== 0 ? no(new Error('传输中断')) : ok()));
  });
}
const overSsh = (script) => ['ssh', ['-o', 'BatchMode=yes', HOST, script]];

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

async function prepare() {
  const run = JSON.parse(gh('run', 'list', '--workflow', 'release.yml', '--branch', tag, '--limit', '1', '--json', 'databaseId,status'))[0];
  if (!run) throw new Error(`没有 ${tag} 的发布流水线`);
  fs.rmSync(local, { recursive: true, force: true });
  fs.mkdirSync(local, { recursive: true });
  console.log(`取回流水线 ${run.databaseId} 编译的安装包…`);
  const fetch = (name) => new Promise((ok, no) => spawn('gh', ['run', 'download', String(run.databaseId), '--name', name, '--dir', local, '-R', REPO], { stdio: 'inherit' }).on('error', no).on('close', (c) => (c ? no(new Error(`取不到 ${name}`)) : ok())));
  await Promise.all(['unsigned-macos-x86_64', 'unsigned-macos-aarch64'].map(fetch));
  const files = fs.readdirSync(local).filter((f) => f.endsWith('.dmg')).sort();
  if (files.length !== 2) throw new Error(`应当有两个 .dmg，实际是 ${files.join('、') || '没有'}`);
  fs.writeFileSync(path.join(local, 'SHA256SUMS'), files.map((f) => `${sha(path.join(local, f))}  ${f}\n`).join(''));
  fs.copyFileSync(path.join(HERE, 'sign-macos.py'), path.join(local, 'sign-macos.py'));

  console.log(`传到 ${HOST}…`);
  const list = [...files, 'SHA256SUMS', 'sign-macos.py'];
  await copy(['tar', ['-c', '-C', local, ...list]], overSsh(`rm -rf ${remote} && mkdir -p ${remote} && tar -x -C ${remote}`));
}

/** 做完的会自己退出并注销，等它一会儿；没有退出的才结束。那台 Mac 是共用的，只认这个目录里的程序。 */
const tidy = (dir) => `cd ${dir} || exit; for i in $(seq 30); do pgrep -f "$PWD/bin/Runner" > /dev/null || break; sleep 2; done; pkill -f "$PWD/bin/Runner"; rm -rf _work _diag runner.log`;

/** 一次性的运行机器：名字随机，只接一个任务，做完 GitHub 就自动注销它。返回收尾用的函数。 */
async function enlist(label) {
  const arch = ssh('uname -m') === 'arm64' ? 'arm64' : 'x64';
  const pack = JSON.parse(api('actions/runners/downloads')).find((d) => d.os === 'osx' && d.architecture === arch);
  const dir = `${DIR}/runner`;
  // 版本太旧的会被拒绝，所以每次都对一下；校验和由 GitHub 的接口给出。
  ssh(`set -e; mkdir -p ${dir}; cd ${dir}; if [ "$(cat version 2>/dev/null)" != ${pack.filename} ]; then echo '下载 GitHub 的运行程序…' >&2; find . -mindepth 1 -delete; curl -fL --retry 5 -C - -sS -o r.tgz ${pack.download_url}; echo '${pack.sha256_checksum}  r.tgz' | shasum -a 256 -c - >&2; tar -xzf r.tgz; rm r.tgz; echo ${pack.filename} > version; fi`);
  const { runner, encoded_jit_config: config } = JSON.parse(api('actions/runners/generate-jitconfig', '-X', 'POST', '-f', `name=${label}`, '-F', 'runner_group_id=1', '-f', `labels[]=${label}`, '-f', 'work_folder=_work'));
  const leave = () => {
    spawnSync('ssh', ['-o', 'BatchMode=yes', HOST, tidy(dir)], { stdio: 'ignore' });
    spawnSync('gh', ['api', '-X', 'DELETE', `repos/${REPO}/actions/runners/${runner.id}`], { stdio: 'ignore' });
    const left = JSON.parse(api('actions/runners')).total_count;
    console.log(left ? `注意：仓库里还登记着 ${left} 台机器，请到设置里看一眼` : `${HOST} 已注销`);
  };
  try {
    // 登记用的凭据经标准输入传过去，不出现在命令行里。
    const r = spawnSync('ssh', ['-o', 'BatchMode=yes', HOST, `cd ${dir} && IFS= read -r ACTIONS_RUNNER_INPUT_JITCONFIG && export ACTIONS_RUNNER_INPUT_JITCONFIG && { nohup ./run.sh > runner.log 2>&1 < /dev/null & }`], { input: `${config}\n`, stdio: ['pipe', 'inherit', 'inherit'] });
    if (r.status) throw new Error('运行程序没有启动');
  } catch (e) {
    leave();
    throw e;
  }
  return leave;
}

async function sign() {
  await prepare();
  const label = `peekide-sign-${randomBytes(6).toString('hex')}`;
  console.log(`把 ${HOST} 临时登记成仓库的运行机器：${label}`);
  const leave = await enlist(label);
  try {
    const before = Date.now() - 60_000;
    gh('workflow', 'run', 'sign-macos.yml', '--ref', tag, '-f', `tag=${tag}`, '-f', `runner=${label}`);
    console.log('签名与公证，通常几分钟…');
    for (const end = Date.now() + 90 * 60_000; ; await sleep(10_000)) {
      if (Date.now() > end) throw new Error('等了 90 分钟还没有做完');
      if (ssh(`cd ${remote} && [ -f DONE ] || [ -f FAILED ] && echo over || true`)) break;
      const run = JSON.parse(gh('run', 'list', '--workflow', 'sign-macos.yml', '--limit', '1', '--json', 'databaseId,status,conclusion,createdAt'))[0];
      if (run?.status === 'completed' && run.conclusion !== 'success' && Date.parse(run.createdAt) > before) throw new Error(`流水线 ${run.databaseId} 没有做完：${run.conclusion}`);
    }
  } finally {
    leave();
  }
  await finish();
}

async function start() {
  await prepare();
  const how = rehearse ? '--rehearse' : '--identity ../identity.json';
  // 解锁只对同一个会话有效，所以整件事都在一个 screen 里做；做完会话留着，好让人看到结果。
  ssh(`screen -S ${SESSION} -X quit >/dev/null 2>&1; cd ${remote} && screen -dmS ${SESSION} zsh -c '/usr/bin/python3 -I sign-macos.py ${how} .; echo; echo 可以关掉这个窗口了; exec zsh'`);
  console.log(rehearse ? `演练已开始，结果在 ${HOST}:${remote}/sign.log` : `\n现在请输一次签名钥匙串的密码：\n\n  ssh -t ${HOST} screen -r ${SESSION}\n\n看到“已解锁”之后就可以关掉窗口。约十分钟后运行：\n\n  node scripts/sign-macos.mjs finish ${tag}\n`);
}

async function finish() {
  const state = ssh(`cd ${remote} && if [ -f DONE ]; then echo done; elif [ -f FAILED ]; then echo failed; cat FAILED; else echo running; tail -n 5 sign.log; fi`);
  if (!state.startsWith('done')) throw new Error(state.replace(/^failed\n/, '签名没有成功：').replace(/^running\n?/, '还没有做完：\n'));
  const signed = path.join(local, 'signed');
  fs.rmSync(signed, { recursive: true, force: true });
  fs.mkdirSync(signed, { recursive: true });
  await copy(overSsh(`tar -c -C ${remote}/signed .`), ['tar', ['-x', '-C', signed]]);
  const files = [];
  for (const line of fs.readFileSync(path.join(signed, 'SHA256SUMS'), 'utf8').trim().split('\n')) {
    const [want, name] = line.split(/\s+/);
    if (sha(path.join(signed, name)) !== want) throw new Error(`${name} 传输后与校验和对不上`);
    files.push(path.join(signed, name));
  }
  const report = JSON.parse(fs.readFileSync(path.join(signed, 'report.json'), 'utf8'));
  for (const p of report.packages) console.log(`${p.arch}  ${p.version}  ${p.status ?? '演练'}  ${p.submission ?? ''}`);
  if (report.rehearsal || rehearse) return console.log(`演练结果在 ${signed}，没有上传`);
  if (files.length !== 4 || report.packages.some((p) => p.status !== 'Accepted' || p.version !== tag.slice(1))) throw new Error('签好的文件不齐，或者版本不对');
  if (gh('release', 'view', tag, '--json', 'isDraft', '--jq', '.isDraft') !== 'true') throw new Error(`${tag} 不是草稿，不能再换文件`);
  console.log('上传到草稿发布…');
  gh('release', 'upload', tag, ...files, '--clobber');
  // 核对用的脚本要和这个版本对得上，不能用主线上已经往前走了的。
  gh('workflow', 'run', 'release-macos.yml', '--ref', tag, '-f', `tag=${tag}`);
  console.log('已上传。流水线会在两种 macOS 机器上核对，再补上更新签名与清单；通过后标题里的“macOS pending”会去掉。');
}

if (spawnSync('gh', ['--version'], { stdio: 'ignore' }).status !== 0) throw new Error('需要 gh');
await { sign, start, finish }[cmd]().catch((e) => {
  console.error(e.message);
  process.exit(1);
});

#!/usr/bin/python3 -I
"""在 Mac 上给安装包（.dmg）签名并公证，得到可以直接发布的安装包和更新包。

    sign-macos.py --identity identity.json 目录          正式：中途要输一次钥匙串密码；流水线里由 PEEKIDE_APPLE_KEY 给出
    sign-macos.py --rehearse 目录                        演练：临时签名，不碰证书，不上传

目录里放流水线编译出来的 .dmg 与 SHA256SUMS；结果写到其中的 signed/，最后留下 DONE 或 FAILED。
identity.json：{"team": "…", "key": "证书的 SHA-1", "keychain": "钥匙串路径", "profile": "公证凭据的名字"}

只适合应用里只有一个可执行文件的情况。有 Framework、插件、辅助程序的要从内到外逐个签，这里会拒绝。
"""
import argparse, contextlib, fcntl, hashlib, json, os, plistlib, re, shlex, shutil, signal, struct, subprocess as sp, sys, time
from pathlib import Path

os.umask(0o022)
os.environ['PATH'] = '/usr/bin:/bin:/usr/sbin:/sbin'
# 固定用英文输出，下面要按内容判断。
os.environ['LANG'] = os.environ['LC_ALL'] = 'en_US.UTF-8'
# 立即从环境里拿掉，后面启动的程序都看不到它。
SECRET = os.environ.pop('PEEKIDE_APPLE_KEY', None)
MACHO = {0xfeedface, 0xfeedfacf, 0xcefaedfe, 0xcffaedfe, 0xcafebabe, 0xbebafeca}


LOG = None


def say(text):
    """写进日志，窗口还在的话也显示出来。"""
    line = f'{time.strftime("%H:%M:%S")} {text}'
    if LOG:
        with open(LOG, 'a', encoding='utf-8') as f:
            f.write(line + '\n')
    with contextlib.suppress(OSError):
        print(line, flush=True)


def ignore(*signals):
    for s in signals:
        signal.signal(s, signal.SIG_IGN)


def leave_window():
    """输完密码就与窗口脱离，之后关窗口、断网、按 Ctrl+C 都不影响。启动的程序也会照样忽略这些信号。"""
    ignore(signal.SIGHUP, signal.SIGINT, signal.SIGQUIT)
    with contextlib.suppress(OSError):
        os.setsid()


def run(*cmd, tries=1, **kw):
    for left in range(tries - 1, -1, -1):
        p = sp.run([str(c) for c in cmd], stdout=sp.PIPE, stderr=sp.STDOUT, **kw)
        text = p.stdout.decode(errors='replace')
        if p.returncode == 0:
            return text
        if left:
            time.sleep(4)
    raise RuntimeError(f'{Path(str(cmd[0])).name} {cmd[1]} 失败（{p.returncode}）：{text.strip()[-1500:]}')


def digest(p):
    h = hashlib.sha256()
    with open(p, 'rb') as f:
        for b in iter(lambda: f.read(1 << 20), b''):
            h.update(b)
    return h.hexdigest()


class Keychain:
    """专用钥匙串：由人输入密码解锁（流水线里由机密变量给出），用完一定锁上，并从搜索列表里撤下。"""

    def __init__(self, path):
        self.path = path

    def listed(self):
        return shlex.split(run('security', 'list-keychains', '-d', 'user'))

    def unlock(self):
        if SECRET is not None:
            # 没有终端时 security 从标准输入读密码；写在参数里的话，别的程序看得到。
            if sp.run(['security', 'unlock-keychain', self.path], input=(SECRET + '\n').encode(), stdout=sp.DEVNULL, stderr=sp.DEVNULL, start_new_session=True).returncode:
                raise RuntimeError('没有解锁：PEEKIDE_APPLE_KEY 不对')
            return
        print('\n' + '=' * 60 + '\n准备好了。下面请输入签名钥匙串的密码（输入时不显示）：\n' + '=' * 60, flush=True)
        for left in (2, 1, 0):
            # 不接管输入输出，密码直接交给系统的 security。
            if sp.run(['security', 'unlock-keychain', self.path]).returncode == 0:
                break
            if not left:
                raise RuntimeError('没有解锁')
        leave_window()

    @contextlib.contextmanager
    def open(self):
        with open(self.path, 'rb') as f:
            # 同一台机器上别的发布操作用的是同一把锁。
            try:
                fcntl.flock(f, fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                raise RuntimeError('这个钥匙串正被另一个发布操作使用')
            added = False
            try:
                self.unlock()
                before = self.listed()
                if self.path not in before:
                    added = True
                    run('security', 'list-keychains', '-d', 'user', '-s', *before, self.path)
                say('已解锁，后面不用再操作')
                yield
            finally:
                # 收尾不能再被打断。
                ignore(signal.SIGHUP, signal.SIGINT, signal.SIGQUIT, signal.SIGTERM)
                sp.run(['security', 'lock-keychain', self.path])
                if added:
                    run('security', 'list-keychains', '-d', 'user', '-s', *[k for k in self.listed() if k != self.path])
                say('钥匙串已锁上')


class Package:
    def __init__(self, dmg, work, out):
        self.dmg, self.name = dmg, dmg.stem
        self.dir = work / self.name
        self.rw, self.mount = self.dir / 'rw.dmg', self.dir / 'mount'
        self.signed = out / dmg.name
        self.archive = out / f'{self.name}.app.tar.gz'
        self.note = {}

    def prepare(self):
        """换成可写的映像，取出里面的应用。保留原来的窗口布局、图标与“应用程序”链接。"""
        self.mount.mkdir(parents=True)
        run('hdiutil', 'convert', self.dmg, '-format', 'UDRW', '-o', self.rw)
        now = int(run('hdiutil', 'resize', '-limits', self.rw).split()[1])
        run('hdiutil', 'resize', '-sectors', now + 40 * 2048, self.rw)
        self.attach()
        apps = list(self.mount.glob('*.app'))
        if len(apps) != 1:
            raise RuntimeError(f'{self.dmg.name} 里应当正好有一个应用')
        self.app = self.dir / apps[0].name
        run('ditto', apps[0], self.app)
        run('xattr', '-cr', self.app)
        info = plistlib.loads((self.app / 'Contents/Info.plist').read_bytes())
        main = self.app / 'Contents/MacOS' / info['CFBundleExecutable']
        others = [p for p in self.app.rglob('*') if p.is_file() and not p.is_symlink() and p != main and self.macho(p)]
        if others:
            raise RuntimeError('应用里还有别的程序，要从内到外逐个签：' + '、'.join(str(p.relative_to(self.app)) for p in others))
        rights = sp.run(['codesign', '-d', '--entitlements', ':-', self.app], stdout=sp.PIPE, stderr=sp.DEVNULL).stdout
        if rights.strip():
            raise RuntimeError('应用带着权限声明，请先确认发布版需要哪些')
        self.note.update(id=info['CFBundleIdentifier'], version=info['CFBundleShortVersionString'], arch=run('lipo', '-archs', main).strip())
        say(f'{self.name}：{self.note["id"]} {self.note["version"]} {self.note["arch"]}')

    @staticmethod
    def macho(p):
        with open(p, 'rb') as f:
            head = f.read(4)
        return len(head) == 4 and struct.unpack('>I', head)[0] in MACHO

    def attach(self):
        run('hdiutil', 'attach', '-nobrowse', '-noautoopen', '-readwrite', '-mountpoint', self.mount, self.rw)

    def detach(self):
        if os.path.ismount(self.mount):
            run('hdiutil', 'detach', self.mount, tries=5)

    def sign(self, key):
        # 演练时没有证书，时间戳也要不来。
        proof = ['--timestamp'] if key != '-' else []
        run('codesign', '--force', '--options', 'runtime', *proof, '--sign', key, self.app, tries=3)
        inside = self.mount / self.app.name
        shutil.rmtree(inside)
        run('ditto', self.app, inside)
        run('codesign', '--verify', '--deep', '--strict', inside)
        self.detach()
        run('hdiutil', 'convert', self.rw, '-format', 'UDZO', '-imagekey', 'zlib-level=9', '-o', self.signed)
        run('codesign', '--force', *proof, '--sign', key, self.signed, tries=3)
        self.note['cdhash'] = self.detail(self.app, 'CDHash=')
        say(f'{self.name}：应用与安装包都已签名')

    @staticmethod
    def detail(p, key):
        return next((l.split('=', 1)[1] for l in run('codesign', '-d', '--verbose=4', p).splitlines() if l.startswith(key)), '')

    def check(self, team):
        for p in (self.app, self.signed):
            text = run('codesign', '-d', '--verbose=4', p)
            for want in (f'TeamIdentifier={team}', 'Authority=Developer ID Application:', 'Timestamp='):
                if want not in text:
                    raise RuntimeError(f'{p.name} 的签名里缺少 {want}')

    def staple(self):
        """票据附在文件里，没有网络时也能通过检查。安装包的票据已经包含里面的应用，应用自己再附一份，更新包要用。"""
        for p in (self.signed, self.app):
            run('xcrun', 'stapler', 'staple', p, tries=5)
            run('xcrun', 'stapler', 'validate', p)
        seen = [run('spctl', '-a', '-t', 'exec', '-vv', self.app), run('spctl', '-a', '-t', 'open', '--context', 'context:primary-signature', '-vv', self.signed)]
        for text in seen:
            if 'source=Notarized Developer ID' not in text:
                raise RuntimeError('系统不认可：' + text.strip())
        say(f'{self.name}：票据已附上，系统检查为 Notarized Developer ID')

    def pack(self, stapled):
        # 不带扩展属性，否则解开后会多出 `._` 开头的文件，签名随之失效。
        run('tar', '--no-xattrs', '--no-mac-metadata', '-czf', self.archive, '-C', self.dir, self.app.name, env={**os.environ, 'COPYFILE_DISABLE': '1'})
        again = self.dir / 'again'
        again.mkdir()
        run('tar', '-xzf', self.archive, '-C', again)
        run('codesign', '--verify', '--deep', '--strict', again / self.app.name)
        if stapled:
            run('xcrun', 'stapler', 'validate', again / self.app.name)


def submission(p, auth):
    # 默认的“加速”线路在有些网络里丢包很重，一块都传不完；直连存储所在地慢一点，但是稳。
    return ['xcrun', 'notarytool', 'submit', str(p.signed), *auth, '--no-s3-acceleration', '--wait', '--timeout', '60m', '--no-progress', '--output-format', 'json']


def notarize(packages, who, tries=4):
    """几个一起提交。凭据在提交时读取，之后只是等结果。传断了趁钥匙串还开着马上重试。"""
    auth = ['--keychain-profile', who['profile'], '--keychain', who['keychain']]
    jobs, bad = {}, []

    def submit(p, n):
        files = [open(p.dir / f'submit{n}.{x}', 'w+b') for x in ('out', 'err')]
        jobs[p] = n, files, sp.Popen(submission(p, auth), stdin=sp.DEVNULL, stdout=files[0], stderr=files[1])

    try:
        for p in packages:
            say(f'{p.name}：正在上传给 Apple')
            submit(p, 1)
        while jobs:
            time.sleep(1)
            for p, (n, files, job) in list(jobs.items()):
                if job.poll() is None:
                    continue
                del jobs[p]
                texts = []
                for f in files:
                    f.seek(0)
                    texts.append(f.read().decode(errors='replace').strip())
                    f.close()
                try:
                    r = json.loads(texts[0])
                except ValueError:
                    r = {}
                if not r.get('id'):
                    why = (texts[1] or texts[0])[-200:]
                    # 只有网络问题值得重试；凭据不对，再试也一样。
                    if n < tries and re.search(r'HTTPClientError|deadline|timed? ?out|multipart|connection|network', texts[0] + texts[1], re.I):
                        say(f'{p.name}：没传完就断了，第 {n} 次重试')
                        submit(p, n + 1)
                        continue
                    r = {'status': f'没有传上去：{why}'}
                p.note.update(submission=r.get('id'), status=r.get('status'))
                say(f'{p.name}：{r.get("status")}（提交编号 {r.get("id")}）')
                if r.get('id'):
                    # 等得久了钥匙串会自己锁上，那时取不到日志，不影响结果。
                    with contextlib.suppress(sp.TimeoutExpired):
                        log = sp.run(['xcrun', 'notarytool', 'log', r['id'], *auth], stdin=sp.DEVNULL, stdout=sp.PIPE, stderr=sp.DEVNULL, timeout=60).stdout
                        (p.signed.parent / f'{p.name}.notary.json').write_bytes(log)
                if r.get('status') != 'Accepted':
                    bad.append(p.name)
    finally:
        for _, _, job in jobs.values():
            job.kill()
    if bad:
        raise RuntimeError('公证没有完成：' + '、'.join(bad))


def work(root, who):
    out, tmp = root / 'signed', root / 'work'
    for d in (out, tmp):
        shutil.rmtree(d, ignore_errors=True)
        d.mkdir()
    sums = dict(reversed(l.split(None, 1)) for l in (root / 'SHA256SUMS').read_text().splitlines() if l.strip())
    dmgs = sorted(root.glob('*.dmg'))
    if not dmgs:
        raise RuntimeError('目录里没有 .dmg')
    for d in dmgs:
        if digest(d) != sums.get(d.name):
            raise RuntimeError(f'{d.name} 与校验和对不上')
    packages = [Package(d, tmp, out) for d in dmgs]
    try:
        for p in packages:
            p.prepare()
        if who:
            found = run('security', 'find-identity', '-v', '-p', 'codesigning', who['keychain'])
            if who['key'] not in found:
                raise RuntimeError('钥匙串里没有这张证书，或者已经过期')
            with Keychain(who['keychain']).open():
                for p in packages:
                    p.sign(who['key'])
                    p.check(who['team'])
                notarize(packages, who)
            for p in packages:
                p.staple()
        else:
            for p in packages:
                p.sign('-')
        for p in packages:
            p.pack(bool(who))
    finally:
        for p in packages:
            with contextlib.suppress(RuntimeError):
                p.detach()
    files = sorted(p for p in out.iterdir() if p.name.endswith(('.dmg', '.app.tar.gz')))
    (out / 'SHA256SUMS').write_text(''.join(f'{digest(p)}  {p.name}\n' for p in files))
    (out / 'report.json').write_text(json.dumps({'rehearsal': not who, 'packages': [p.note for p in packages]}, indent=2, ensure_ascii=False))
    shutil.rmtree(tmp, ignore_errors=True)
    for p in files:
        say(f'  {p.name}  {p.stat().st_size / 1048576:.1f} MB')


def stopped(*_):
    raise KeyboardInterrupt('被中断')


def main():
    global LOG
    # 窗口被关掉时默认会直接结束，来不及锁上钥匙串；改成和 Ctrl+C 一样，把收尾做完。
    for s in (signal.SIGHUP, signal.SIGTERM):
        signal.signal(s, stopped)
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument('dir', type=Path)
    g = a.add_mutually_exclusive_group(required=True)
    g.add_argument('--identity', type=Path)
    g.add_argument('--rehearse', action='store_true')
    args = a.parse_args()
    root = args.dir.resolve(strict=True)
    who = None if args.rehearse else json.loads(args.identity.read_text())
    if who:
        who['keychain'] = os.path.expanduser(who['keychain'])
    for m in ('DONE', 'FAILED', 'sign.log'):
        (root / m).unlink(missing_ok=True)
    LOG = root / 'sign.log'
    try:
        # 等公证的时候不让机器睡过去；睡眠也会锁上钥匙串。
        awake = sp.Popen(['caffeinate', '-i', '-w', str(os.getpid())], start_new_session=True)
        work(root, who)
        awake.terminate()
    except (RuntimeError, OSError, ValueError, KeyError, KeyboardInterrupt) as e:
        say(f'没有完成：{str(e) or type(e).__name__}')
        (root / 'FAILED').write_text(str(e) or type(e).__name__)
        sys.exit(1)
    (root / 'DONE').write_text('')
    say('全部完成')


if __name__ == '__main__':
    main()

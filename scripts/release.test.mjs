// @vitest-environment node
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { expect, it } from 'vitest';
import { manifest, notes, publicName, targets, versions } from './release.mjs';

it('各处版本号一致，CHANGELOG 有当前版本，且分中英文两段', () => {
  const v = [...new Set(Object.values(versions()))];
  expect(v).toHaveLength(1);
  expect(notes(v[0]).split(/\n-{3,}\n/)).toHaveLength(2);
});

it('只取指定的那一版', () => {
  const text = '# C\n\n## 1.10.0 (x)\n\nten\n\n## 1.1.0\n\none\n';
  expect(notes('1.1.0', text)).toBe('one');
  expect(notes('1.10.0', text)).toBe('ten');
  expect(() => notes('1.1', text)).toThrow();
});

it('安装包改成能认出平台的名字，对应到更新程序要找的键', () => {
  const name = (f, p) => publicName(f, '1.0.0', p);
  expect(name('SlimStudio.app.tar.gz.sig', 'macos-aarch64')).toBe('SlimStudio_1.0.0_macos-aarch64.app.tar.gz.sig');
  expect(name('SlimStudio_1.0.0_arm64-setup.exe', 'windows-aarch64')).toBe('SlimStudio_1.0.0_windows-aarch64-setup.exe');
  expect(name('SlimStudio-1.0.0-1.x86_64.rpm', 'linux-x86_64')).toBe('SlimStudio_1.0.0_linux-x86_64.rpm');
  expect(name('installer.nsi', 'windows-x86_64')).toBeNull();
  expect(targets('SlimStudio_1.0.0_linux-x86_64.deb')).toEqual(['linux-x86_64-deb']);
  expect(targets('SlimStudio_1.0.0_macos-x86_64.dmg')).toEqual([]);
  // 清单里的键是更新程序认的，不能跟着文件名改。
  expect(targets('SlimStudio_1.0.0_macos-aarch64.app.tar.gz')).toEqual(['darwin-aarch64']);
});

it('清单要齐全：少一个平台就不发布', () => {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'release-'));
  const put = (f) => (fs.writeFileSync(path.join(dir, f), f), fs.writeFileSync(path.join(dir, `${f}.sig`), `sig ${f}\n`));
  put('SlimStudio_1.0.0_windows-x86_64-setup.exe');
  expect(() => manifest(dir, '1.0.0', 'n')).toThrow(/windows-aarch64.*linux-x86_64-rpm/);
  put('SlimStudio_1.0.0_windows-aarch64-setup.exe');
  for (const a of ['x86_64', 'aarch64']) put(`SlimStudio_1.0.0_macos-${a}.app.tar.gz`);
  for (const e of ['AppImage', 'deb', 'rpm']) put(`SlimStudio_1.0.0_linux-x86_64.${e}`);
  const { latest, sums } = manifest(dir, '1.0.0', 'n');
  // 已安装的应用按这些键找更新，一个字都不能变。
  expect(Object.keys(latest.platforms).sort()).toEqual(['darwin-aarch64', 'darwin-x86_64', 'linux-x86_64', 'linux-x86_64-deb', 'linux-x86_64-rpm', 'windows-aarch64', 'windows-x86_64']);
  expect(latest.platforms['darwin-x86_64'].url).toMatch(/SlimStudio_1\.0\.0_macos-x86_64\.app\.tar\.gz$/);
  expect(latest.platforms['linux-x86_64']).toEqual({ signature: 'sig SlimStudio_1.0.0_linux-x86_64.AppImage', url: 'https://github.com/baymax-teams/slimstudio/releases/download/v1.0.0/SlimStudio_1.0.0_linux-x86_64.AppImage' });
  expect(sums.trim().split('\n')).toHaveLength(7);
  fs.rmSync(dir, { recursive: true });
});

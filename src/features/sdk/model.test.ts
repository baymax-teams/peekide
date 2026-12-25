import { expect, it } from 'vitest';
import type { Sdk, SdkKind } from '@/api/contract';
import { shortVersion, specFor } from './model';

const sdk = (kind: SdkKind, version: string, home = version, vendor?: string): Sdk => ({ id: home, kind, version, home, vendor, source: 'detected' });

it('配置里尽量记版本而不是路径', () => {
  const all = [sdk('java', '1.8.0_191'), sdk('java', '17.0.2'), sdk('java', '17.0.9'), sdk('java', '21', '/a'), sdk('java', '21', '/b'), sdk('node', '22.1.0'), sdk('python', '3.12.1')];
  expect(all.map((s) => specFor(s, all))).toEqual(['8', '17.0.2', '17.0.9', '/a', '/b', '22', '3.12']);
  expect(shortVersion(sdk('rust', '1.93.1', '/r', 'stable-x86_64'))).toBe('stable-x86_64');
  expect(shortVersion(sdk('go', '1.26.4'))).toBe('1.26');
});

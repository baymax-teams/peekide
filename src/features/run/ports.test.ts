import { expect, it } from 'vitest';
import { matchPorts, mergePorts } from './PortsDialog';

const l = (port: number, pid: number, program: string, address = '0.0.0.0') => ({ port, pid, program, address });

it('按端口、进程号、程序名查找，IPv4 与 IPv6 合成一行', () => {
  const list = [l(8080, 9, 'C:\\jdk\\java.exe'), l(80, 5, '/usr/sbin/nginx'), l(8080, 9, 'C:\\jdk\\java.exe', '::'), l(5173, 80, 'node')];
  expect(matchPorts(list, '80').map((x) => x.port)).toEqual([8080, 80, 8080, 5173]);
  expect(matchPorts(list, 'JAVA').length).toBe(2);
  expect(mergePorts(list).map((x) => [x.port, x.addresses.length])).toEqual([[80, 1], [5173, 1], [8080, 2]]);
});

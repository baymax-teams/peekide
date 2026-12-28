import { describe, expect, it } from 'vitest';
import { onHost } from './openUrl';

describe('onHost', () => {
  it('sends the names of the server itself to the server', () => {
    for (const h of ['localhost', '127.0.0.1', '127.1.2.3', '0.0.0.0', '[::1]', '[::]']) expect(onHost(`http://${h}:8080/a?b#c`, '10.0.0.5')).toBe('http://10.0.0.5:8080/a?b#c');
  });
  it('leaves everything else alone', () => {
    for (const u of ['https://example.com/localhost', 'http://localhost.example.com/', 'http://10.0.0.6:80/', 'mailto:a@localhost', 'not a url']) expect(onHost(u, '10.0.0.5')).toBe(u);
  });
});

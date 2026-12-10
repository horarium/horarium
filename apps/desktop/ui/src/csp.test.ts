// @vitest-environment jsdom
import { expect, test } from 'vitest';

import html from '../index.html?raw';

test('the shipped page has a policy with no remote or inline sources', () => {
  const page = new DOMParser().parseFromString(html, 'text/html');
  const csp = page
    .querySelector('meta[http-equiv="Content-Security-Policy"]')
    ?.getAttribute('content');

  expect(csp).toMatch(/^default-src 'none';/);
  const sources = (csp ?? '')
    .split(';')
    .flatMap((directive) => directive.trim().split(' ').slice(1));
  expect(sources.filter((source) => source !== "'none'" && source !== "'self'")).toEqual([]);
});

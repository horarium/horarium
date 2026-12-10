import react from '@vitejs/plugin-react';
import { defineConfig } from 'vite';
import type { Plugin } from 'vite';

// The dev server needs more than the shipped page: the React refresh preamble is
// an inline script, styles are injected as <style> elements, and the reconnect
// check runs in a worker made from a blob. Nothing remote is added, and the
// production build keeps the policy written in index.html.
const DEV_CSP = [
  "default-src 'none'",
  "script-src 'self' 'unsafe-inline'",
  "style-src 'self' 'unsafe-inline'",
  "img-src 'self'",
  "connect-src 'self'",
  "worker-src 'self' blob:",
  "base-uri 'none'",
  "form-action 'none'",
].join('; ');

function devCsp(): Plugin {
  return {
    name: 'horarium-dev-csp',
    apply: (_config, env) => env.command === 'serve' && env.isPreview !== true,
    transformIndexHtml(html) {
      const policy = /(http-equiv="Content-Security-Policy"\s+content=")[^"]*(")/;
      if (!policy.test(html)) {
        throw new Error('index.html has no Content-Security-Policy meta tag to relax for dev');
      }
      return html.replace(policy, `$1${DEV_CSP}$2`);
    },
  };
}

export default defineConfig({
  plugins: [react(), devCsp()],
  // The polyfill calls fetch(), which the page's policy blocks.
  build: { modulePreload: { polyfill: false } },
});

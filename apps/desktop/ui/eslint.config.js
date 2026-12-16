import js from '@eslint/js';
import { defineConfig, globalIgnores } from 'eslint/config';
import reactHooks from 'eslint-plugin-react-hooks';
import tseslint from 'typescript-eslint';

// Invariant I8: window titles are untrusted, so nothing is parsed as markup.
const RAW_HTML = 'Render text as text: raw HTML is not allowed (invariant I8).';

export default defineConfig(globalIgnores(['dist', 'src/generated']), js.configs.recommended, {
  files: ['**/*.{ts,tsx}'],
  extends: [tseslint.configs.strictTypeChecked, reactHooks.configs.flat.recommended],
  languageOptions: {
    parserOptions: { projectService: true, tsconfigRootDir: import.meta.dirname },
  },
  rules: {
    '@typescript-eslint/restrict-template-expressions': ['error', { allowNumber: true }],
    'no-restricted-syntax': [
      'error',
      { selector: 'JSXAttribute[name.name="dangerouslySetInnerHTML"]', message: RAW_HTML },
      { selector: 'Property[key.name="dangerouslySetInnerHTML"]', message: RAW_HTML },
      {
        selector:
          'AssignmentExpression > MemberExpression.left[property.name=/^(inner|outer)HTML$/]',
        message: RAW_HTML,
      },
      {
        selector: 'CallExpression[callee.property.name="insertAdjacentHTML"]',
        message: RAW_HTML,
      },
    ],
  },
});
